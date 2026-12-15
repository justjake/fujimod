//! Guest MMIO executed on CPU workers. The board owns devices between windows
//! to advance deadlines, publish outputs and inspect or checkpoint state.
use super::interrupts::shared::SharedGic;
use super::memory::DmaView;
use super::mprofile::{ProfileSlot, window::Inputs};
use super::run_report::{AccessCost, AccessSample};
use fujimod_emulator_cpu::{
    Cpu, ProjectedDeviceRead, ProjectedDeviceWindow, SharedMmio,
    timeline::{Event, Target},
};
use fujimod_emulator_cpu_unicorn::memory::{ExclusiveWindow, SharedMemory};
use fujimod_emulator_devices::{
    Cx, Device, Host, PostedWrite, Record, gic::InterruptController, graph::Mapping,
    graphics::scanout::Frame,
};
use std::collections::HashMap;
/// Worker-device locks spin briefly before parking (parking_lot).
type DeviceLock<T> = fujimod_emulator_cpu::exclusive::SpinMutex<T>;
use std::ffi::c_void;
use std::sync::{
    Arc, Mutex, OnceLock, RwLock,
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};

unsafe fn noop_projected_account(_: usize, _: u64, _: *mut c_void) {}

type Model = Option<Box<dyn Device>>;
pub(super) type DmaWrite = (u64, u64, Vec<u8>);

/// CPU callbacks only see the worker slot. The board transfers the model
/// while every CPU is stopped and recovers it before observing the bus.
pub(super) struct DeviceSlot {
    pub(super) board: Model,
    pub(super) worker: Arc<DeviceLock<WorkerDevice>>,
}
pub(super) struct WorkerDevice {
    model: Model,
    touched: bool,
    access_cost: AccessCost,
    measure_accesses: bool,
}
impl DeviceSlot {
    pub(super) fn new(model: Box<dyn Device>, measure_accesses: bool) -> Self {
        Self {
            board: Some(model),
            worker: Arc::new(DeviceLock::new(WorkerDevice {
                model: None,
                touched: false,
                access_cost: AccessCost::default(),
                measure_accesses,
            })),
        }
    }
    pub(super) fn lend(&mut self) {
        let mut slot = self.worker.lock().unwrap();
        debug_assert!(slot.model.is_none());
        slot.model = self.board.take();
    }
    pub(super) fn recover(&mut self) -> bool {
        let mut slot = self.worker.lock().unwrap();
        self.board = slot.model.take();
        std::mem::take(&mut slot.touched)
    }
    pub(super) fn worker_access_cost(&self) -> AccessCost {
        self.worker.lock().unwrap().access_cost
    }
}
impl std::ops::Deref for DeviceSlot {
    type Target = dyn Device;
    #[inline]
    fn deref(&self) -> &Self::Target {
        self.board
            .as_deref()
            .expect("device has not reached the window barrier")
    }
}
impl std::ops::DerefMut for DeviceSlot {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.board
            .as_deref_mut()
            .expect("device has not reached the window barrier")
    }
}

pub(super) struct Route {
    pub(super) mapping: Mapping,
    pub(super) id: usize,
    pub(super) target: Arc<DeviceLock<WorkerDevice>>,
}
#[derive(Default)]
pub(super) struct WindowServices {
    current: RwLock<Option<Window>>,
    /// The board's host scene, for the imaging models a window serves.
    host_scene: RwLock<Option<fujimod_emulator_devices::HostSceneSlot>>,
    gic: OnceLock<SharedGic>,
    processor_memory: OnceLock<SharedMemory>,
    clocked_poll_core: AtomicUsize,
    device_epochs: OnceLock<Arc<[AtomicU32]>>,
}

struct Window {
    dma: DmaView,
    workers: usize,
    pending: Mutex<Pending>,
    previous_writes: usize,
    earliest: Vec<AtomicU64>,
    dma_pending: Vec<AtomicBool>,
    dma_poll_stop: AtomicBool,
    device_epochs: Arc<[AtomicU32]>,
    gic: Option<SharedGic>,
    mprofile: Vec<Option<Arc<Inputs>>>,
    host_scene: Option<fujimod_emulator_devices::HostSceneSlot>,
}

const DMA_PAGE_BYTES: u64 = 4096;

#[derive(Default)]
struct Pending {
    // Accesses may consume scheduled events while the window is active.
    // Keep their slots so the write index remains valid until the barrier.
    effects: Vec<Option<(u64, Effect)>>,
    writes: HashMap<u64, Vec<usize>>,
}

impl Pending {
    fn push(&mut self, tick: u64, effect: Effect) {
        if let Effect::Write(address, bytes) = &effect
            && !bytes.is_empty()
        {
            let last = address.saturating_add(bytes.len() as u64 - 1);
            for page in *address / DMA_PAGE_BYTES..=last / DMA_PAGE_BYTES {
                let writes = self.writes.entry(page).or_default();
                let at = writes
                    .partition_point(|&index| self.effects[index].as_ref().unwrap().0 <= tick);
                writes.insert(at, self.effects.len());
            }
        }
        self.effects.push(Some((tick, effect)));
    }

    fn overlay(&self, tick: u64, address: u64, end: u64, out: &mut [u8]) {
        if self.writes.is_empty() || address == end {
            return;
        }
        for page in address / DMA_PAGE_BYTES..=(end - 1) / DMA_PAGE_BYTES {
            let Some(writes) = self.writes.get(&page) else {
                continue;
            };
            let page_address = page * DMA_PAGE_BYTES;
            let start = address.max(page_address);
            let stop = end.min(page_address.saturating_add(DMA_PAGE_BYTES));
            let page_bytes = &mut out[(start - address) as usize..(stop - address) as usize];
            for &index in writes {
                let Some((at, Effect::Write(target, bytes))) = &self.effects[index] else {
                    unreachable!("DMA index refers to a non-write effect");
                };
                if *at > tick {
                    break;
                }
                overlay_write(start, stop, page_bytes, *target, bytes);
            }
        }
    }
}

fn overlay_write(address: u64, end: u64, out: &mut [u8], target: u64, bytes: &[u8]) {
    let start = address.max(target);
    let stop = end.min(target.saturating_add(bytes.len() as u64));
    if start < stop {
        let offset = (start - address) as usize;
        let source = (start - target) as usize;
        let count = (stop - start) as usize;
        out[offset..offset + count].copy_from_slice(&bytes[source..source + count]);
    }
}
impl WindowServices {
    pub(super) fn set_host_scene(&self, scene: fujimod_emulator_devices::HostSceneSlot) {
        *self.host_scene.write().unwrap() = Some(scene);
    }

    pub(super) fn admit_clocked_polls(&self, core: Option<usize>) {
        self.clocked_poll_core
            .store(core.map_or(0, |core| core + 1), Ordering::Release);
    }

    pub(super) fn install_processor_memory(&self, memory: SharedMemory) {
        assert!(self.processor_memory.set(memory).is_ok());
    }

    pub(super) fn begin_processor_window(&self) -> Result<Option<ExclusiveWindow<'_>>, String> {
        self.processor_memory
            .get()
            .map(SharedMemory::begin_exclusive_window)
            .transpose()
    }

    pub(super) fn install_gic(&self, gic: SharedGic) {
        assert!(self.gic.set(gic).is_ok());
    }

    pub(super) fn maps_gic(&self, core: usize, base: u64, bytes: usize) -> bool {
        self.gic
            .get()
            .is_some_and(|gic| gic.maps(core, base, bytes))
    }

    pub(super) fn set_gic_cohort(
        &self,
        admitted: Option<fujimod_emulator_devices::gic::SoftwareInterruptWork>,
    ) -> Result<(), String> {
        self.gic
            .get()
            .map_or(Ok(()), |gic| gic.set_cohort(admitted))
    }

    pub(super) fn begin(
        &self,
        dma: DmaView,
        workers: usize,
        devices: usize,
        events: Vec<Event>,
        processors: &[Option<ProfileSlot>],
        previous_writes: Vec<DmaWrite>,
    ) {
        let mut window = self.current.write().unwrap();
        assert!(window.is_none());
        let count = previous_writes.len();
        let mut pending = Pending::default();
        for (tick, address, bytes) in previous_writes {
            pending.push(tick, Effect::Write(address, bytes));
        }
        let device_epochs = self
            .device_epochs
            .get_or_init(|| {
                (0..devices)
                    .map(|_| AtomicU32::new(1))
                    .collect::<Vec<_>>()
                    .into()
            })
            .clone();
        for epoch in device_epochs.iter() {
            epoch.fetch_add(1, Ordering::Release);
        }
        let next = Window {
            dma,
            workers,
            pending: Mutex::new(pending),
            previous_writes: count,
            earliest: (0..devices).map(|_| AtomicU64::new(u64::MAX)).collect(),
            dma_pending: (0..devices).map(|_| AtomicBool::new(false)).collect(),
            dma_poll_stop: AtomicBool::new(false),
            device_epochs,
            gic: self.gic.get().cloned(),
            mprofile: processors
                .iter()
                .map(|profile| profile.as_ref().map(|_| Arc::default()))
                .collect(),
            host_scene: self.host_scene.read().unwrap().clone(),
        };
        for event in events {
            if let Target::DeviceEvent(device) = event.target {
                next.earliest[device].fetch_min(event.at, Ordering::Relaxed);
                next.pending
                    .lock()
                    .unwrap()
                    .push(event.at, Effect::Existing(event));
            }
        }
        *window = Some(next);
    }

    pub(super) fn inputs(&self, core: usize) -> Option<Arc<Inputs>> {
        self.current
            .read()
            .unwrap()
            .as_ref()?
            .mprofile
            .get(core)?
            .clone()
    }

    pub(super) fn finish(
        &self,
        processors: &mut [Option<ProfileSlot>],
    ) -> (Vec<DmaWrite>, Vec<(u64, Effect)>) {
        let Some(window) = self.current.write().unwrap().take() else {
            return (Vec::new(), Vec::new());
        };
        for (inputs, profile) in window.mprofile.into_iter().zip(processors) {
            if let (Some(inputs), Some(profile)) = (inputs, profile) {
                inputs.apply(&mut profile.lock());
            }
        }
        let mut effects = window.pending.into_inner().unwrap().effects.into_iter();
        let previous_writes = effects
            .by_ref()
            .take(window.previous_writes)
            .map(|effect| match effect {
                Some((tick, Effect::Write(address, bytes))) => (tick, address, bytes),
                _ => unreachable!("previous window's DMA slot changed"),
            })
            .collect();
        (previous_writes, effects.flatten().collect())
    }

    pub(super) fn has_dma_poll_stop(&self) -> bool {
        self.current
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|w| w.dma_poll_stop.load(Ordering::Acquire))
    }
}

impl Window {
    fn publish(&self, device: usize, tick: u64, effects: Vec<Effect>) -> Result<(), String> {
        if effects.is_empty() {
            return Ok(());
        }
        if effects
            .iter()
            .any(|effect| matches!(effect, Effect::Write(..) | Effect::Posted(_)))
        {
            self.dma_pending[device].store(true, Ordering::Release);
        }
        let deliver = !self.dma_pending[device].load(Ordering::Acquire);
        let mut gic = self.gic.clone().filter(|_| deliver);
        let mut pending = self.pending.lock().unwrap();
        for effect in effects {
            if deliver {
                let input = match effect {
                    Effect::CoreLevel(core, line, high) => Some((core, line, Some(high))),
                    Effect::CorePulse(core, line) => Some((core, line, None)),
                    _ => None,
                };
                if let Some((core, line, level)) = input
                    && let Some(Some(inputs)) = self.mprofile.get(core)
                {
                    inputs.publish(line, level)?;
                    continue;
                }
            }
            if let Some(gic) = gic.as_mut() {
                match effect {
                    Effect::SpiLevel(line, high) => {
                        gic.set_spi(line as usize, high)?;
                        continue;
                    }
                    Effect::SpiPulse(line) => {
                        gic.pulse_spi(line as usize)?;
                        continue;
                    }
                    _ => (),
                }
            }
            if let Some((device, at, _)) = effect.scheduled() {
                self.earliest[device].fetch_min(at, Ordering::Release);
                if let Some(epoch) = self.device_epochs.get(device) {
                    epoch.fetch_add(1, Ordering::Release);
                }
            }
            pending.push(tick, effect);
        }
        Ok(())
    }

    /// Settle only the accessing device. The barrier still delivers the
    /// resulting DMA, pins and other external effects in guest-time order.
    fn take_due(&self, device: usize, tick: u64) -> Option<(u64, u64)> {
        let earliest = &self.earliest[device];
        if earliest.load(Ordering::Acquire) > tick {
            return None;
        }
        let mut pending = self.pending.lock().unwrap();
        let next = pending
            .effects
            .iter()
            .enumerate()
            .filter_map(|(index, effect)| {
                let (_, effect) = effect.as_ref()?;
                let (target, at, token) = effect.scheduled()?;
                (target == device).then_some((at, index, token))
            })
            .min();
        earliest.store(next.map_or(u64::MAX, |(at, _, _)| at), Ordering::Release);
        let (at, index, token) = next.filter(|(at, _, _)| *at <= tick)?;
        if let Some((_, Effect::Existing(event))) = pending.effects[index].take() {
            pending.push(at, Effect::Consumed(event));
        }
        Some((at, token))
    }
}

pub(super) struct Port {
    pub(super) services: Arc<WindowServices>,
    pub(super) routes: Vec<Route>,
    pub(super) core: usize,
    pub(super) base: u64,
    pub(super) interrupts: bool,
}
impl SharedMmio for Port {
    fn clocked_polls_are_isolated(&self) -> bool {
        self.services.clocked_poll_core.load(Ordering::Acquire) == self.core + 1
    }

    fn access_on(
        &self,
        cpu: &dyn Cpu,
        tick: u64,
        offset: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<u64, String>> {
        let address = self.base.checked_add(offset)?;
        super::mprofile::window::access(cpu, tick, address, size, value).or_else(|| {
            self.access_native_at(tick, address, size, value)
                .map(|result| {
                    let (word, changed) = result?;
                    if changed {
                        cpu.stop_after_current_block()?;
                    }
                    Ok(word)
                })
        })
    }

    fn access_native(
        &self,
        tick: u64,
        offset: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<(u64, bool), String>> {
        self.access_native_at(tick, self.base.checked_add(offset)?, size, value)
    }

    fn access(
        &self,
        tick: u64,
        offset: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<u64, String>> {
        let address = self.base.checked_add(offset)?;
        let window = self.services.current.read().unwrap();
        self.access_device(window.as_ref()?, tick, address, size, value)
            .map(|result| result.map(|(word, _)| word))
    }

    fn project_read(&self, tick: u64, offset: u64, size: u32) -> Option<ProjectedDeviceRead> {
        if size != 4 || self.interrupts {
            return None;
        }
        let address = self.base.checked_add(offset)?;
        let end = address.checked_add(4)?;
        let route = self
            .routes
            .iter()
            .find(|r| r.mapping.base <= address && end <= r.mapping.base + r.mapping.size)?;
        let window = self.services.current.read().unwrap();
        let window = window.as_ref()?;
        let due = window.earliest[route.id].load(Ordering::Acquire);
        if tick >= due {
            return None;
        }
        let mut slot = route.target.lock().unwrap();
        let model = slot.model.as_deref()?;
        let value = model.read_without_advance(address, 4, tick)?;
        let validity = model.projected_value_until(address, 4)?;
        let before = validity
            .before
            .min(validity.countdown_expiry.unwrap_or(u64::MAX))
            .min(due);
        if before <= tick {
            return None;
        }
        slot.touched = true;
        let epoch_slot = window.device_epochs.get(route.id)?;
        let expected = epoch_slot.load(Ordering::Acquire);
        let gen_ptr: *const AtomicU32 = epoch_slot;
        Some(ProjectedDeviceRead {
            value: value & 0xffff_ffff,
            window: Some(ProjectedDeviceWindow {
                before,
                countdown_expiry: validity.countdown_expiry,
                source: route.id,
                account: noop_projected_account,
                generation: Some((gen_ptr, expected)),
            }),
        })
    }
}

impl Port {
    fn access_native_at(
        &self,
        tick: u64,
        address: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<(u64, bool), String>> {
        // The same window protects controller accesses and device routes.
        // A broad MMIO mapping can contain both, so acquire it just once.
        let window = self.services.current.read().unwrap();
        let window = window.as_ref()?;
        if self.interrupts
            && let Some(gic) = window.gic.as_ref()
            && let Some(result) = gic.mmio(self.core, address, u8::try_from(size).ok()?, value)
        {
            return Some(result);
        }
        self.access_device(window, tick, address, size, value)
    }

    fn access_device(
        &self,
        window: &Window,
        tick: u64,
        address: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<(u64, bool), String>> {
        let end = address.checked_add(u64::from(size))?;
        let route = self
            .routes
            .iter()
            .find(|r| r.mapping.base <= address && end <= r.mapping.base + r.mapping.size)?;
        let mut slot = route.target.lock().unwrap();
        let WorkerDevice {
            model,
            touched,
            access_cost,
            measure_accesses,
        } = &mut *slot;
        let model = model.as_deref_mut()?;
        if !matches!(size, 1 | 2 | 4 | 8) {
            return Some(Err("invalid worker MMIO access width".into()));
        }
        let _sample = AccessSample::new(access_cost, *measure_accesses);
        let mask = u64::MAX >> (64 - size * 8);
        *touched = true;
        while let Some((at, token)) = window.take_due(route.id, tick) {
            if let Some(epoch) = window.device_epochs.get(route.id) {
                epoch.fetch_add(1, Ordering::Release);
            }
            let mut host = AccessHost {
                tick: at,
                window,
                effects: Vec::new(),
            };
            let mut cx = Cx::new(&mut host, self.core, 0, route.id);
            model.event(&mut cx, token);
            let result = access_outcome(&mut cx);
            let posted = cx.take_posted_writes();
            drop(cx);
            host.effects.extend(posted.into_iter().map(Effect::Posted));
            if let Err(error) = window.publish(route.id, at, host.effects) {
                return Some(Err(error));
            }
            if let Err(reason) = result {
                return Some(Err(format!(
                    "{} event {token} at tick {at}: {reason}",
                    model.name()
                )));
            }
        }
        if value.is_none()
            && let Some(word) = model.read_without_advance(address, size as u8, tick)
        {
            let stop = window.dma_pending[route.id].load(Ordering::Acquire);
            if stop {
                window.dma_poll_stop.store(true, Ordering::Release);
            }
            return Some(Ok((word & mask, stop)));
        }
        if let Some(epoch) = window.device_epochs.get(route.id) {
            epoch.fetch_add(1, Ordering::Release);
        }
        let mut host = AccessHost {
            tick,
            window,
            effects: Vec::new(),
        };
        let mut cx = Cx::new(&mut host, self.core, 0, route.id);
        // Settle the accessed model at its accessor's tick. The barrier
        // still advances board time and delivers effects to other models.
        model.advance(&mut cx);
        let advanced = access_outcome(&mut cx);
        let result = if advanced.is_err() {
            0
        } else if let Some(word) = value {
            model.write(&mut cx, address, size as u8, word & mask);
            0
        } else {
            model.read(&mut cx, address, size as u8) & mask
        };
        let outcome = advanced.and_then(|()| access_outcome(&mut cx));
        let posted = cx.take_posted_writes();
        drop(cx);
        host.effects.extend(posted.into_iter().map(Effect::Posted));
        if let Err(error) = window.publish(route.id, tick, host.effects) {
            return Some(Err(error));
        }
        if let Err(message) = outcome {
            return Some(Err(format!(
                "{} CPU{} {} {address:#x}/{size} at tick {tick}: {message}",
                model.name(),
                self.core,
                if value.is_some() { "write" } else { "read" },
            )));
        }
        let stop = value.is_none() && window.dma_pending[route.id].load(Ordering::Acquire);
        if stop {
            window.dma_poll_stop.store(true, Ordering::Release);
        }
        Some(Ok((result, stop)))
    }
}

fn access_outcome(cx: &mut Cx<'_>) -> Result<(), String> {
    if let Some(reason) = cx.take_refusal() {
        return Err(reason);
    }
    if cx.is_unmodeled() {
        return Err("unmodeled access".into());
    }
    Ok(())
}

pub(super) enum Effect {
    Schedule { device: usize, at: u64, token: u64 },
    Existing(Event),
    Consumed(Event),
    SpiLevel(u32, bool),
    SpiPulse(u32),
    CoreLevel(usize, u32, bool),
    CorePulse(usize, u32),
    Reset(usize, bool),
    Decode(usize, usize),
    Write(u64, Vec<u8>),
    Frame(Frame),
    Output(usize, serde_json::Value),
    Record(Record),
    Console(String),
    Log(String),
    Posted(PostedWrite),
    Pause,
    PowerOff,
}
impl Effect {
    fn scheduled(&self) -> Option<(usize, u64, u64)> {
        match *self {
            Self::Schedule { device, at, token }
            | Self::Existing(Event {
                target: Target::DeviceEvent(device),
                at,
                token,
                ..
            }) => Some((device, at, token)),
            _ => None,
        }
    }

    pub(super) fn apply(
        self,
        bus: &mut super::bus::Bus,
        host: &mut super::Services<'_>,
    ) -> Result<(), String> {
        match self {
            Self::Existing(_) | Self::Consumed(_) => unreachable!("worker event bookkeeping"),
            Self::Schedule { device, at, token } => {
                host.schedule(device, at.max(host.now()), token)
            }
            Self::SpiLevel(line, high) => host.set_irq(line, high),
            Self::SpiPulse(line) => host.pulse_irq(line),
            Self::CoreLevel(core, line, high) => host.set_core_irq(core, line, high)?,
            Self::CorePulse(core, line) => host.raise_irq(core, line)?,
            Self::Reset(core, asserted) => host.reset_core(core, asserted)?,
            Self::Decode(decoder, choice) => host.select_memory(decoder, choice)?,
            Self::Write(address, bytes) => host.ram_write(address, &bytes)?,
            Self::Frame(frame) => host.scanout(frame)?,
            Self::Output(output, value) => host.output_status(output, value)?,
            Self::Record(record) => host.record(record),
            Self::Console(line) => host.console(&line),
            Self::Log(line) => host.log(&line),
            Self::Posted(write) => {
                bus.access(
                    host,
                    usize::MAX,
                    0,
                    write.address,
                    write.size,
                    Some(write.value),
                )?;
            }
            Self::Pause => host.host_pause.set(true),
            Self::PowerOff => host.power_off()?,
        }
        Ok(())
    }
}

struct AccessHost<'a> {
    tick: u64,
    window: &'a Window,
    effects: Vec<Effect>,
}
impl Host for AccessHost<'_> {
    fn now(&self) -> u64 {
        self.tick
    }
    fn host_scene(&self) -> Option<fujimod_emulator_devices::HostSceneSlot> {
        self.window.host_scene.clone()
    }
    fn request_pause(&mut self) -> Result<(), String> {
        self.effects.push(Effect::Pause);
        Ok(())
    }
    fn power_off(&mut self) -> Result<(), String> {
        self.effects.push(Effect::PowerOff);
        Ok(())
    }
    fn compute_workers(&self) -> usize {
        self.window.workers
    }
    fn schedule(&mut self, device: usize, at: u64, token: u64) {
        self.effects.push(Effect::Schedule { device, at, token });
    }
    fn set_irq(&mut self, line: u32, high: bool) {
        self.effects.push(Effect::SpiLevel(line, high));
    }
    fn pulse_irq(&mut self, line: u32) {
        self.effects.push(Effect::SpiPulse(line));
    }
    fn raise_irq(&mut self, core: usize, line: u32) -> Result<(), String> {
        self.effects.push(Effect::CorePulse(core, line));
        Ok(())
    }
    fn set_core_irq(&mut self, core: usize, line: u32, high: bool) -> Result<(), String> {
        self.effects.push(Effect::CoreLevel(core, line, high));
        Ok(())
    }
    fn reset_core(&mut self, core: usize, asserted: bool) -> Result<(), String> {
        self.effects.push(Effect::Reset(core, asserted));
        Ok(())
    }
    fn select_memory(&mut self, decoder: usize, choice: usize) -> Result<(), String> {
        self.effects.push(Effect::Decode(decoder, choice));
        Ok(())
    }
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.window.dma.read(address, out)?;
        let end = address
            .checked_add(out.len() as u64)
            .ok_or("DMA read overflow")?;
        self.window
            .pending
            .lock()
            .unwrap()
            .overlay(self.tick, address, end, out);
        for effect in &self.effects {
            if let Effect::Write(target, bytes) = effect {
                overlay_write(address, end, out, *target, bytes);
            }
        }
        Ok(())
    }
    fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.window.dma.check_write(address, bytes.len())?;
        self.effects.push(Effect::Write(address, bytes.to_vec()));
        Ok(())
    }
    fn scanout(&mut self, frame: Frame) -> Result<(), String> {
        self.effects.push(Effect::Frame(frame));
        Ok(())
    }
    fn output_status(&mut self, output: usize, status: serde_json::Value) -> Result<(), String> {
        self.effects.push(Effect::Output(output, status));
        Ok(())
    }
    fn record(&mut self, record: Record) {
        self.effects.push(Effect::Record(record));
    }
    fn console(&mut self, line: &str) {
        self.effects.push(Effect::Console(line.into()));
    }
    fn log(&mut self, line: &str) {
        self.effects.push(Effect::Log(line.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_window_dma_is_visible_to_device_reads_before_publication() {
        let services = WindowServices::default();
        let memory = super::super::memory::Memory::default();
        services.begin(
            memory.dma_view(),
            0,
            0,
            Vec::new(),
            &[],
            vec![(10, 0, vec![7])],
        );
        {
            let current = services.current.read().unwrap();
            let window = current.as_ref().unwrap();
            let mut pending = window.pending.lock().unwrap();
            pending.push(20, Effect::Write(0, vec![9]));
            let mut bytes = [0];
            pending.overlay(10, 0, 1, &mut bytes);
            assert_eq!(bytes, [7]);
            pending.overlay(20, 0, 1, &mut bytes);
            assert_eq!(bytes, [9]);
        }
        let (previous, current) = services.finish(&mut []);
        assert_eq!(previous, [(10, 0, vec![7])]);
        assert!(matches!(&current[..], [(20, Effect::Write(0, bytes))] if bytes == &[9]));
    }

    #[test]
    fn dma_reads_overlay_only_due_writes_in_guest_time_order() {
        let mut pending = Pending::default();
        let boundary = DMA_PAGE_BYTES;
        pending.push(30, Effect::Write(boundary, vec![3, 4]));
        pending.push(10, Effect::Log("not a DMA write".into()));
        pending.push(20, Effect::Write(boundary - 1, vec![1, 2, 9]));
        pending.push(20, Effect::Write(boundary - 1, vec![5]));
        pending.effects[1].take();

        let mut bytes = [0; 5];
        pending.overlay(20, boundary - 2, boundary + 3, &mut bytes);
        assert_eq!(bytes, [0, 5, 2, 9, 0]);
        pending.overlay(30, boundary - 2, boundary + 3, &mut bytes);
        assert_eq!(bytes, [0, 5, 3, 4, 0]);
    }
}
