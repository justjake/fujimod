use super::InterruptRegisters;
use fujimod_emulator_cpu::{InterruptPins, InterruptRegisterPort};
use fujimod_emulator_devices::gic::{
    InterruptController, ProcessorSecurity, SoftwareInterruptWork,
};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
// An adaptive (parking_lot) lock; window workers contend on it.
type Mutex<T> = fujimod_emulator_cpu::exclusive::SpinMutex<T>;

/// The distributor is shared by guest register accesses and device IRQ inputs.
/// Publish its pins before releasing the distributor lock so an older output
/// cannot overwrite a concurrent assertion or deassertion.
#[derive(Clone)]
pub(in crate::board) struct SharedGic {
    model: Arc<Mutex<Model>>,
    pins: Arc<[Arc<InterruptPins>]>,
    registers: InterruptRegisters,
    /// A worker's guest access changed the controller outside the owner's
    /// access path: devices that skip no-op line drives must re-check them.
    guest_accessed: Arc<AtomicBool>,
    /// Wakes the window owner when a core's interrupt pins rise, so a core
    /// asleep in WFI can be dispatched before the window ends.
    owner_wakeup: Arc<std::sync::OnceLock<fujimod_emulator_cpu::RunWakeup>>,
}

struct Model {
    controller: Box<dyn InterruptController>,
    admitted_software_work: Option<SoftwareInterruptWork>,
}

impl Model {
    fn awaiting_software_interrupt_grants(&self) -> bool {
        self.admitted_software_work
            .is_some_and(|admitted| admitted < self.controller.software_interrupt_work())
    }
}

impl SharedGic {
    pub(in crate::board) fn new(
        controller: Box<dyn InterruptController>,
        pins: Vec<Arc<InterruptPins>>,
        registers: InterruptRegisters,
    ) -> Self {
        Self {
            model: Arc::new(Mutex::new(Model {
                controller,
                admitted_software_work: None,
            })),
            pins: pins.into(),
            registers,
            guest_accessed: Arc::new(AtomicBool::new(false)),
            owner_wakeup: Arc::default(),
        }
    }

    pub(in crate::board) fn set_owner_wakeup(&self, wakeup: fujimod_emulator_cpu::RunWakeup) {
        let _ = self.owner_wakeup.set(wakeup);
    }

    /// Set whenever a worker's guest access reaches the controller directly.
    pub(in crate::board) fn guest_accessed(&self) -> Arc<AtomicBool> {
        self.guest_accessed.clone()
    }

    pub(in crate::board) fn maps(&self, core: usize, start: u64, bytes: usize) -> bool {
        let end = start.saturating_add(bytes as u64);
        matches!(
            self.registers,
            InterruptRegisters::GicV2 { .. } | InterruptRegisters::GicV3 { .. }
        ) && core < self.pins.len()
            && self
                .registers
                .ranges(self.pins.len())
                .into_iter()
                .any(|(base, length)| start < base + length && end > base)
    }

    pub(in crate::board) fn mmio(
        &self,
        core: usize,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Option<Result<(u64, bool), String>> {
        let target = self.registers.select(self.pins.len(), core, address)?;
        Some(self.update(|model| {
            let before = model.software_interrupt_work();
            let result = target.access(model, size, value)?;
            self.guest_accessed.store(true, Ordering::Release);
            Ok((result, model.software_interrupt_work() != before))
        }))
    }

    pub(in crate::board) fn set_cohort(
        &self,
        admitted: Option<SoftwareInterruptWork>,
    ) -> Result<(), String> {
        let mut model = self.model.lock().map_err(|_| "shared GIC lock poisoned")?;
        model.admitted_software_work = admitted;
        self.publish_pins(&*model.controller)
    }

    pub(in crate::board) fn register_port(
        &self,
        core: usize,
    ) -> Option<Arc<dyn InterruptRegisterPort>> {
        self.pins.get(core)?;
        Some(Arc::new(RegisterPort {
            gic: self.clone(),
            core,
        }))
    }

    fn update<T>(
        &self,
        f: impl FnOnce(&mut dyn InterruptController) -> Result<T, String>,
    ) -> Result<T, String> {
        self.update_state(|model| f(&mut *model.controller))
    }

    fn update_state<T>(
        &self,
        f: impl FnOnce(&mut Model) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut model = self.model.lock().map_err(|_| "shared GIC lock poisoned")?;
        let result = f(&mut model)?;
        // A newly pending SGI can wake its peers once the board has joined
        // the previous cohort and installed software interrupt grants.
        if model.awaiting_software_interrupt_grants() {
            for pins in self.pins.iter() {
                if pins.levels() != (false, false) {
                    pins.publish(false, false);
                }
            }
        } else {
            self.publish_pins(&*model.controller)?;
        }
        Ok(result)
    }

    fn publish_pins(&self, model: &dyn InterruptController) -> Result<(), String> {
        let mut rose = false;
        for (core, pins) in self.pins.iter().enumerate() {
            let (irq, fiq) = model.pins(core)?;
            let old = pins.levels();
            if old != (irq, fiq) {
                pins.publish(irq, fiq);
                rose |= (irq && !old.0) || (fiq && !old.1);
            }
        }
        if rose && let Some(wakeup) = self.owner_wakeup.get() {
            wakeup.notify();
        }
        Ok(())
    }
}

struct RegisterPort {
    gic: SharedGic,
    core: usize,
}

impl InterruptRegisterPort for RegisterPort {
    fn access(
        &self,
        register: u16,
        value: Option<u64>,
        el3: bool,
        non_secure: bool,
    ) -> Result<Option<(u64, bool)>, String> {
        self.gic.guest_accessed.store(true, Ordering::Release);
        self.gic.update_state(|state| {
            if state.awaiting_software_interrupt_grants() {
                return Ok(None);
            }
            let model = &mut *state.controller;
            let before = model.software_interrupt_work();
            if model.tracks_processor_security() {
                model.set_processor_security(self.core, ProcessorSecurity { el3, non_secure })?;
            }
            let result = model.system(self.core, register, value)?;
            Ok(Some((result, model.software_interrupt_work() != before)))
        })
    }
}

impl InterruptController for SharedGic {
    fn pins(&self, core: usize) -> Result<(bool, bool), String> {
        self.model.lock().unwrap().controller.pins(core)
    }
    fn sgi_pending(&self, core: usize) -> Result<bool, String> {
        self.model.lock().unwrap().controller.sgi_pending(core)
    }
    fn software_interrupt_work(&self) -> SoftwareInterruptWork {
        self.model
            .lock()
            .unwrap()
            .controller
            .software_interrupt_work()
    }
    fn eligible(&self, core: usize) -> Result<Option<usize>, String> {
        self.model.lock().unwrap().controller.eligible(core)
    }
    fn spi_drive_is_quiet(&self, id: usize) -> bool {
        self.model.lock().unwrap().controller.spi_drive_is_quiet(id)
    }
    fn set_spi(&mut self, id: usize, high: bool) -> Result<(), String> {
        self.update(|model| model.set_spi(id, high))
    }
    fn pulse_spi(&mut self, id: usize) -> Result<(), String> {
        self.update(|model| model.pulse_spi(id))
    }
    fn set_ppi(&mut self, core: usize, id: usize, high: bool) -> Result<(), String> {
        self.update(|model| model.set_ppi(core, id, high))
    }
    fn system(&mut self, core: usize, register: u16, value: Option<u64>) -> Result<u64, String> {
        self.update(|model| model.system(core, register, value))
    }
    fn tracks_processor_security(&self) -> bool {
        self.model
            .lock()
            .unwrap()
            .controller
            .tracks_processor_security()
    }
    fn set_processor_security(
        &mut self,
        core: usize,
        security: ProcessorSecurity,
    ) -> Result<(), String> {
        self.update(|model| model.set_processor_security(core, security))
    }
    fn distributor(
        &mut self,
        core: usize,
        offset: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        self.update(|model| model.distributor(core, offset, size, value))
    }
    fn cpu_interface(
        &mut self,
        core: usize,
        offset: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        self.update(|model| model.cpu_interface(core, offset, size, value))
    }
    fn redistributor(
        &mut self,
        core: usize,
        offset: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        self.update(|model| model.redistributor(core, offset, size, value))
    }
    fn save(&self) -> Value {
        self.model.lock().unwrap().controller.save()
    }
    fn restore(&mut self, state: &Value) -> Result<(), String> {
        self.update(|model| model.restore(state))
    }
    fn boxed_clone(&self) -> Box<dyn InterruptController> {
        self.model.lock().unwrap().controller.boxed_clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::gic::SecurityStates;
    use fujimod_emulator_ip_arm::gicv3::Gic;

    #[test]
    fn software_interrupt_raised_by_mmio_waits_for_admission_before_acknowledge() {
        const REDISTRIBUTOR: u64 = 0x20000;
        const STRIDE: u64 = 0x20000;
        let mut controller = Gic::new(vec![0, 1], 64, SecurityStates::One).unwrap();
        controller.distributor(0, 4, Some(7)).unwrap();
        controller.redistributor(1, 0x14, 4, Some(0)).unwrap();
        controller.redistributor(1, 0x10100, 4, Some(1)).unwrap();
        controller.system(1, 0xc230, Some(255)).unwrap();
        controller.system(1, 0xc666, Some(1)).unwrap();
        let receiver_pins = Arc::new(InterruptPins::default());
        let controller = SharedGic::new(
            Box::new(controller),
            vec![Arc::default(), receiver_pins.clone()],
            InterruptRegisters::GicV3 {
                distributor: 0,
                redistributor: REDISTRIBUTOR,
                stride: STRIDE,
            },
        );
        let receiver = controller.register_port(1).unwrap();
        controller
            .set_cohort(Some(SoftwareInterruptWork::None))
            .unwrap();
        let write = controller.mmio(0, REDISTRIBUTOR + STRIDE + 0x10200, 4, Some(1));
        assert_eq!(write.unwrap().unwrap(), (1, true));
        assert!(controller.sgi_pending(1).unwrap());
        assert_eq!(receiver_pins.levels(), (false, false));
        assert_eq!(receiver.access(0xc640, None, false, false).unwrap(), None);

        controller
            .set_cohort(Some(SoftwareInterruptWork::Unicast))
            .unwrap();
        assert_eq!(receiver_pins.levels(), (false, true));
        assert_eq!(
            receiver.access(0xc640, None, false, false).unwrap(),
            Some((0, false))
        );
        assert_eq!(
            receiver.access(0xc641, Some(0), false, false).unwrap(),
            Some((0, true))
        );
        assert_eq!(receiver_pins.levels(), (false, false));
    }
}
