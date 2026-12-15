//! The device interface every runtime uses.
//!
//! Register reads and writes use a context; deadline events carry tokens,
//! and saved state uses integer guest virtual time, structured records and
//! modeled refusals.

use crate::record::Record;
use std::sync::{
    Arc,
    atomic::{AtomicU16, AtomicU32},
};

/// One device-owned register read. `offset` is
/// relative to one declared device window. Clocked readers may decline a
/// read when their published state is no longer valid at the supplied tick.
#[derive(Clone)]
pub struct FastReadWord {
    pub offset: u64,
    pub value: FastReadValue,
}

/// Opaque device work that must be completed by a host runtime before guest
/// execution resumes. Device-specific request bytes stay outside checkpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostRequest {
    pub id: u64,
    pub kind: String,
    pub payload: Vec<u8>,
}
/// A clocked read at a guest tick: the value and the tick it holds until.
pub type ClockedRead = Arc<dyn Fn(u64) -> Option<(u32, u64)> + Send + Sync>;
#[derive(Clone)]
pub enum FastReadValue {
    AtomicU16(Arc<AtomicU16>),
    AtomicU32(Arc<AtomicU32>),
    ClockedU16(Arc<dyn Fn(u64) -> Option<u16> + Send + Sync>),
    /// The value at a guest tick and the first tick at which a scheduled
    /// event of the device may change it.
    ClockedU32(ClockedRead),
    /// Consume only prepublished data; decline before IRQ, DMA, deadline or
    /// other framework-visible effects. The device owns the shared cursor and
    /// includes it in checkpoints. Returning None must leave it unchanged.
    ConsumingU32(Arc<dyn Fn() -> Option<u32> + Send + Sync>),
}
impl FastReadValue {
    pub fn width(&self) -> u64 {
        match self {
            Self::AtomicU16(_) | Self::ClockedU16(_) => 2,
            _ => 4,
        }
    }
}
impl FastReadWord {
    pub fn atomic_u16(offset: u64, value: Arc<AtomicU16>) -> Self {
        Self {
            offset,
            value: FastReadValue::AtomicU16(value),
        }
    }
    pub fn atomic_u32(offset: u64, value: Arc<AtomicU32>) -> Self {
        Self {
            offset,
            value: FastReadValue::AtomicU32(value),
        }
    }

    pub fn consuming_u32(offset: u64, read: Arc<dyn Fn() -> Option<u32> + Send + Sync>) -> Self {
        Self {
            offset,
            value: FastReadValue::ConsumingU32(read),
        }
    }

    pub fn clocked_u32(offset: u64, read: ClockedRead) -> Self {
        Self {
            offset,
            value: FastReadValue::ClockedU32(read),
        }
    }
}

/// A board-wired per-core interrupt controller's physical inputs and output.
/// Delivery is serialized with guest execution. Changing an input wakes its
/// owning device; observing the IRQ output never acknowledges a source.
pub trait CoreInterrupts {
    fn pulse(&self, line: u32) -> Result<(), String>;
    fn level(&self, line: u32, high: bool) -> Result<(), String>;
    fn irq(&self) -> bool;
}

/// A physical level output connected by the checked board graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, tsify::Tsify)]
#[tsify(hashmap_as_object, missing_as_null)]
pub enum InterruptLine {
    Shared(u32),
    Core { core: usize, line: u32 },
}
impl InterruptLine {
    pub fn drive(self, cx: &mut Cx<'_>, high: bool) -> Result<(), String> {
        match self {
            Self::Shared(line) => {
                cx.set_irq(line, high);
                Ok(())
            }
            Self::Core { core, line } => cx.set_core_irq(core, line, high),
        }
    }
}

/// A board's host scene, shared by its runtime and its imaging models: a
/// `fujimod_emulator_imaging::frame::HostScene`, type-erased here because the
/// imaging crate builds on this one. The handle stays the same for the board's
/// life; a scene change replaces the picture inside it.
pub type HostSceneSlot = std::sync::Arc<dyn std::any::Any + Send + Sync>;

/// Services a runtime gives its devices.
pub trait Host {
    /// Guest virtual time in the board's unit (X70: virtual timer ticks, so the
    /// exact runtime and the HVF port agree).
    fn now(&self) -> u64;
    /// Stop the current guest run after its active instruction retires.
    /// Runtimes without an instruction boundary refuse asynchronous work.
    fn request_pause(&mut self) -> Result<(), String> {
        Err("host cannot pause guest execution for asynchronous work".into())
    }
    /// Stop the powered processors because the board's supply was released.
    fn power_off(&mut self) -> Result<(), String> {
        Err("host cannot model supply removal".into())
    }
    /// Worker count for pure host computation. Zero selects the exact serial
    /// path; workers never receive guest state or publish device effects.
    fn compute_workers(&self) -> usize {
        0
    }
    /// The board's host scene, the picture its imaging models present, when
    /// the runtime keeps one per board ([`HostSceneSlot`]). `None` leaves those
    /// models on their flat source.
    fn host_scene(&self) -> Option<HostSceneSlot> {
        None
    }
    /// Call `device.event(cx, token)` at board time `at`.
    fn schedule(&mut self, device: usize, at: u64, token: u64);
    /// Assert or release a level interrupt line (GIC-style boards).
    fn set_irq(&mut self, line: u32, level: bool);
    /// Latch an edge on interrupt `line` (GIC-style boards): it stays
    /// pending until acknowledged. Default: the line rises and falls.
    fn pulse_irq(&mut self, line: u32) {
        self.set_irq(line, true);
        self.set_irq(line, false);
    }
    /// Whether `set_irq(line, true)` then `set_irq(line, false)` would leave
    /// the interrupt controller exactly as it is. Default: never.
    fn irq_drive_is_quiet(&self, _line: u32) -> bool {
        false
    }
    /// Latch interrupt `line` for core `cpu` (per-core controllers, X70).
    fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String>;
    /// Drive a level input on a particular processor's interrupt controller.
    fn set_core_irq(&mut self, _cpu: usize, _line: u32, _level: bool) -> Result<(), String> {
        Err("per-core level interrupt input is not connected".into())
    }
    /// Drive a processor's hardware reset input through the engine.
    fn reset_core(&mut self, _cpu: usize, _asserted: bool) -> Result<(), String> {
        Err("processor reset input is not connected".into())
    }
    /// Select an explicitly wired memory decode. The runtime commits an MMIO
    /// request after the accessing instruction, with all processors stopped.
    fn select_memory(&mut self, _decoder: usize, _choice: usize) -> Result<(), String> {
        Err("memory decoder output is not connected".into())
    }
    /// Guest RAM by physical address (DMA).
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String>;
    /// Read the same DMA span, returning owned bytes only when they differ.
    fn ram_bytes_if_changed(
        &self,
        address: u64,
        previous: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        let mut bytes = vec![0; previous.len()];
        self.ram_read(address, &mut bytes)?;
        Ok((bytes != previous).then_some(bytes))
    }
    fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String>;
    /// Deliver captured pixels to host output transport. This cannot change
    /// guest time, device state or the model's image sequence.
    fn scanout(&mut self, _frame: crate::graphics::scanout::Frame) -> Result<(), String> {
        Err("scanout output is not connected".into())
    }
    /// Observational output status for host tooling.
    fn output_status(&mut self, _output: usize, _state: serde_json::Value) -> Result<(), String> {
        Ok(())
    }
    /// Append to the board's event log.
    fn record(&mut self, record: Record);
    /// Diagnostic output is observational; it must not advance guest time.
    fn log(&mut self, _line: &str) {}
    fn console(&mut self, _line: &str) {}
}

/// One device call's context: who accessed it, the host, and the outcome.
pub struct Cx<'a> {
    /// The accessing core; `usize::MAX` identifies a host event or input.
    pub cpu: usize,
    /// The guest PC of the access, when known.
    pub pc: u64,
    /// This device's index in the runtime's device table.
    pub device: usize,
    host: &'a mut dyn Host,
    refusal: Option<String>,
    unmodeled: bool,
    tick_override: Option<u64>,
    posted_writes: Vec<PostedWrite>,
}

/// A register write that a bus-master device issues to another device's MMIO window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostedWrite {
    pub address: u64,
    pub size: u8,
    pub value: u64,
}

impl<'a> Cx<'a> {
    pub fn new(host: &'a mut dyn Host, cpu: usize, pc: u64, device: usize) -> Self {
        Cx {
            cpu,
            pc,
            device,
            host,
            refusal: None,
            unmodeled: false,
            tick_override: None,
            posted_writes: Vec::new(),
        }
    }
    pub fn now(&self) -> u64 {
        self.tick_override.unwrap_or_else(|| self.host.now())
    }
    pub fn request_pause(&mut self) -> Result<(), String> {
        self.host.request_pause()
    }
    /// Signal that the connected board supply has actually turned off.
    pub fn power_off(&mut self) -> Result<(), String> {
        self.host.power_off()
    }
    /// Bounded strategy for pure, deterministic raster work. The owner still
    /// applies every resulting device effect on this context's thread.
    pub fn compute_workers(&self) -> usize {
        self.host.compute_workers()
    }
    /// The board's host scene ([`Host::host_scene`]).
    pub fn host_scene(&self) -> Option<HostSceneSlot> {
        self.host.host_scene()
    }
    /// Service a composite device's already-due effect at its declared tick.
    /// This changes only the child clock view; it never advances the runtime.
    pub fn at_tick(&mut self, tick: u64, effect: impl FnOnce(&mut Self)) {
        if tick > self.host.now() {
            self.fail("a device cannot service a future event early");
            return;
        }
        let previous = self.tick_override.replace(tick);
        effect(self);
        self.tick_override = previous;
    }
    pub fn schedule(&mut self, at: u64, token: u64) {
        self.host.schedule(self.device, at, token);
    }
    pub fn set_irq(&mut self, line: u32, level: bool) {
        self.host.set_irq(line, level);
    }
    pub fn pulse_irq(&mut self, line: u32) {
        self.host.pulse_irq(line);
    }
    pub fn irq_drive_is_quiet(&self, line: u32) -> bool {
        self.host.irq_drive_is_quiet(line)
    }
    pub fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String> {
        self.host.raise_irq(cpu, line)
    }
    pub fn set_core_irq(&mut self, cpu: usize, line: u32, level: bool) -> Result<(), String> {
        self.host.set_core_irq(cpu, line, level)
    }
    pub fn reset_core(&mut self, cpu: usize, asserted: bool) -> Result<(), String> {
        self.host.reset_core(cpu, asserted)
    }
    pub fn select_memory(&mut self, decoder: usize, choice: usize) -> Result<(), String> {
        self.host.select_memory(decoder, choice)
    }
    pub fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.host.ram_read(address, out)
    }
    /// DMA data whose consumer needs an owned buffer.
    pub fn ram_bytes(&self, address: u64, size: usize) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; size];
        self.host.ram_read(address, &mut bytes)?;
        Ok(bytes)
    }
    pub fn ram_bytes_if_changed(
        &self,
        address: u64,
        previous: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.host.ram_bytes_if_changed(address, previous)
    }
    pub fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.host.ram_write(address, bytes)
    }
    /// Queue an MMIO write to another device, issued by this device as a bus master
    /// (for example a register-list DMA). The runtime bus performs the queued writes in
    /// order, after this device call returns and before the accessing instruction
    /// continues. The board bus drains the queue after guest accesses and device
    /// events and refuses it on other paths; standalone test hosts must drain it
    /// themselves with [`Cx::take_posted_writes`].
    pub fn post_mmio_write(&mut self, address: u64, size: u8, value: u64) {
        self.posted_writes.push(PostedWrite {
            address,
            size,
            value,
        });
    }
    /// The MMIO writes this call queued, oldest first.
    pub fn take_posted_writes(&mut self) -> Vec<PostedWrite> {
        std::mem::take(&mut self.posted_writes)
    }
    pub fn scanout(&mut self, frame: crate::graphics::scanout::Frame) -> Result<(), String> {
        self.host.scanout(frame)
    }
    pub fn output_status(&mut self, output: usize, state: serde_json::Value) -> Result<(), String> {
        self.host.output_status(output, state)
    }
    pub fn record(&mut self, record: Record) {
        self.host.record(record);
    }
    pub fn log(&mut self, line: &str) {
        self.host.log(line);
    }
    pub fn console(&mut self, line: &str) {
        self.host.console(line);
    }
    /// An unsupported register is distinct from a failed modeled operation.
    /// The framework may continue it only in explicitly selected discovery.
    pub fn unmodeled(&mut self) {
        self.unsupported("unmodeled register");
    }
    /// A typed unsupported access, with evidence retained by discovery.
    /// Operational failures still use `fail` and stop in every mode.
    pub fn unsupported(&mut self, reason: impl Into<String>) {
        if self.refusal.is_none() {
            self.unmodeled = true;
            self.fail(reason);
        }
    }
    pub fn is_unmodeled(&self) -> bool {
        self.unmodeled
    }
    /// Refuse this access: the runtime stops with `reason`.
    /// The first refusal wins.
    pub fn fail(&mut self, reason: impl Into<String>) {
        if self.refusal.is_none() {
            self.refusal = Some(reason.into());
        }
    }
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }
    pub fn take_refusal(&mut self) -> Option<String> {
        self.refusal.take()
    }
}

/// A device's read result within an interval with unchanged inputs.
#[derive(Clone, Copy, Debug)]
pub struct ReadValidity {
    pub before: u64,
    /// A running countdown returns expiry minus the current tick minus one.
    /// Without an expiry, the accepted value is constant in this interval.
    pub countdown_expiry: Option<u64>,
}

/// Ownership of a device's state during a parallel execution window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceClass {
    /// The executing core owns the device instance or bank.
    CoreLocal,
    /// Published reads can be evaluated at the accessing core's guest tick.
    /// Writes and reads outside the published view still use device service.
    TimeFunction,
    /// Accesses require serialized device service.
    #[default]
    Shared,
}

/// A register-level device behind one or more address windows.
pub trait Device: Send + std::any::Any {
    fn name(&self) -> &'static str;
    fn class(&self) -> DeviceClass {
        DeviceClass::Shared
    }
    /// Host publication stamp, advanced only when `save()` would change.
    /// Devices without a stamp retain the serialized publication comparison.
    fn publication_generation(&self) -> Option<u64> {
        None
    }
    /// Frame count for a display timing output, when provided by this device.
    fn display_frame_count(&self, _output: usize) -> Result<u64, String> {
        Err("device does not provide display frame counts".into())
    }
    // Capabilities the model offers sessions (`crate::capability`).
    fn analog_inputs(&self) -> Option<&(dyn crate::capability::AnalogInputs + 'static)> {
        None
    }
    fn analog_inputs_mut(
        &mut self,
    ) -> Option<&mut (dyn crate::capability::AnalogInputs + 'static)> {
        None
    }
    fn gravity_input(&self) -> Option<&(dyn crate::capability::GravityInput + 'static)> {
        None
    }
    fn gravity_input_mut(
        &mut self,
    ) -> Option<&mut (dyn crate::capability::GravityInput + 'static)> {
        None
    }
    fn proximity_input(&self) -> Option<&(dyn crate::capability::ProximityInput + 'static)> {
        None
    }
    fn proximity_input_mut(
        &mut self,
    ) -> Option<&mut (dyn crate::capability::ProximityInput + 'static)> {
        None
    }
    fn gpio_inputs(&self) -> Option<&(dyn crate::capability::GpioInputs + 'static)> {
        None
    }
    fn gpio_inputs_mut(&mut self) -> Option<&mut (dyn crate::capability::GpioInputs + 'static)> {
        None
    }
    fn rotary_input(&self) -> Option<&(dyn crate::capability::RotaryInput + 'static)> {
        None
    }
    fn rotary_input_mut(&mut self) -> Option<&mut (dyn crate::capability::RotaryInput + 'static)> {
        None
    }
    fn serial_status(&self) -> Option<&(dyn crate::capability::SerialStatus + 'static)> {
        None
    }
    fn serial_status_mut(
        &mut self,
    ) -> Option<&mut (dyn crate::capability::SerialStatus + 'static)> {
        None
    }
    fn lens_aperture_ring(&self) -> Option<&(dyn crate::capability::LensApertureRing + 'static)> {
        None
    }
    fn lens_mount(&self) -> Option<&(dyn crate::capability::LensMount + 'static)> {
        None
    }
    fn lens_mount_mut(&mut self) -> Option<&mut (dyn crate::capability::LensMount + 'static)> {
        None
    }
    fn lens_aperture_ring_mut(
        &mut self,
    ) -> Option<&mut (dyn crate::capability::LensApertureRing + 'static)> {
        None
    }
    fn serial_backup_power(&self) -> Option<&(dyn crate::capability::SerialBackupPower + 'static)> {
        None
    }
    fn serial_backup_power_mut(
        &mut self,
    ) -> Option<&mut (dyn crate::capability::SerialBackupPower + 'static)> {
        None
    }
    fn touch_panel(&self) -> Option<&(dyn crate::capability::TouchPanel + 'static)> {
        None
    }
    fn touch_panel_mut(&mut self) -> Option<&mut (dyn crate::capability::TouchPanel + 'static)> {
        None
    }
    fn hdmi_output(&self) -> Option<&(dyn crate::capability::HdmiOutput + 'static)> {
        None
    }
    fn hdmi_output_mut(&mut self) -> Option<&mut (dyn crate::capability::HdmiOutput + 'static)> {
        None
    }
    fn usb_port(&self) -> Option<&(dyn crate::capability::UsbPort + 'static)> {
        None
    }
    fn usb_port_mut(&mut self) -> Option<&mut (dyn crate::capability::UsbPort + 'static)> {
        None
    }
    fn nand_store(&self) -> Option<&(dyn crate::capability::NandStore + 'static)> {
        None
    }
    fn nand_store_mut(&mut self) -> Option<&mut (dyn crate::capability::NandStore + 'static)> {
        None
    }
    fn flash_store(&self) -> Option<&(dyn crate::capability::FlashStore + 'static)> {
        None
    }
    fn flash_store_mut(&mut self) -> Option<&mut (dyn crate::capability::FlashStore + 'static)> {
        None
    }
    fn card_slot(&self) -> Option<&(dyn crate::capability::CardSlot + 'static)> {
        None
    }
    fn card_slot_mut(&mut self) -> Option<&mut (dyn crate::capability::CardSlot + 'static)> {
        None
    }
    /// Instruction fetches this device's windows answer from a snapshot.
    fn execute_in_place(&self) -> Option<&(dyn crate::capability::ExecuteInPlace + 'static)> {
        None
    }
    fn scanout_source(&self) -> Option<&(dyn crate::capability::ScanoutSource + 'static)> {
        None
    }
    fn scanout_source_mut(
        &mut self,
    ) -> Option<&mut (dyn crate::capability::ScanoutSource + 'static)> {
        None
    }
    fn frame_source(&self) -> Option<&(dyn crate::capability::FrameSource + 'static)> {
        None
    }
    fn frame_source_mut(&mut self) -> Option<&mut (dyn crate::capability::FrameSource + 'static)> {
        None
    }
    /// Whether the hardware clock for a gated mapping has started by this tick.
    /// This observational query may use a modeled peer or a due external input.
    fn mmio_clock_ready(&self, _window_base: u64, _now: u64) -> bool {
        false
    }

    /// Optional device-published reads for one register window. This
    /// query is observational: it must not settle time or change modeled
    /// state. Interactive runtimes may bypass `read` only while the declaration
    /// remains valid; ordinary exact execution keeps using the read callback.
    /// Atomic values may also serve as exact loop-proof inputs when they stay
    /// stable through the proof window. Clocked and consuming values never do.
    /// Consuming readers may advance only their device-owned FIFO cursor;
    /// completion and other framework effects must use the ordinary callback.
    fn fast_reads(&self, _window_base: u64, _window_size: u64) -> Vec<FastReadWord> {
        Vec::new()
    }
    /// Publications for concurrent processor windows. Devices can use the
    /// accessor's tick to decline a snapshot when a device deadline is due.
    fn windowed_fast_reads(&self, window_base: u64, window_size: u64) -> Vec<FastReadWord> {
        self.fast_reads(window_base, window_size)
    }
    /// Full typed mutable state, including pending operations and owned input
    /// parts. Unsupported models refuse; diagnostic `save()` is not a fallback.
    fn checkpoint(&self) -> Result<crate::checkpoint::Checkpoint, String> {
        Err(format!(
            "{} has no exact checkpoint implementation",
            self.name()
        ))
    }
    fn validate_checkpoint(&self, _state: &crate::checkpoint::Checkpoint) -> Result<(), String> {
        Err(format!(
            "{} has no exact checkpoint implementation",
            self.name()
        ))
    }
    /// Called with all processors stopped after the complete graph passes
    /// validation. Restore existing shared wiring in place; never replay MMIO.
    fn restore_checkpoint(&mut self, _state: &crate::checkpoint::Checkpoint) -> Result<(), String> {
        Err(format!(
            "{} has no exact checkpoint implementation",
            self.name()
        ))
    }
    /// Complete future-affecting state for comparison, including pending
    /// payloads and owned external inputs. Diagnostic summaries are separate.
    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Err(format!("{} has no complete state fingerprint", self.name()))
    }
    /// A read whose value at `now` is available without advancing the device.
    /// Returning a value guarantees that advancing and reading would leave
    /// device state, output signals, and its published deadlines unchanged.
    fn read_without_advance(&self, _address: u64, _size: u8, _now: u64) -> Option<u64> {
        None
    }
    /// Exclusive tick limit for reusing a read already accepted by
    /// `read_without_advance`, while the device and its inputs remain unchanged.
    fn projected_value_until(&self, _address: u64, _size: u8) -> Option<ReadValidity> {
        None
    }
    /// A future or absent `next_deadline(now)` stays identical as the clock
    /// advances toward that deadline, until the device or its inputs change.
    fn future_deadline_is_stable(&self) -> bool {
        false
    }
    /// Whether the model keeps state that `Cx::irq_drive_is_quiet` answered,
    /// so the board reports guest accesses to the interrupt controller with
    /// `interrupt_controller_accessed`.
    fn observes_interrupt_controller(&self) -> bool {
        false
    }
    /// A guest access to the interrupt controller completed at `now`, after
    /// every device event due by then. `quiet` answers as
    /// `Cx::irq_drive_is_quiet` now does. Returns whether `next_deadline`
    /// may have changed.
    fn interrupt_controller_accessed(&mut self, _now: u64, _quiet: &dyn Fn(u32) -> bool) -> bool {
        false
    }
    /// A read of `size` bytes at `address` (absolute, so one model can own
    /// several windows).
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64;
    /// Whether a read of `size` bytes at `address` is a stable status read:
    /// it changes nothing in the model, and every later read returns the same
    /// value until the model's `next_deadline`, a write to it or an event it
    /// is delivered. A board may then run a guest loop that only polls such
    /// reads in one step up to the next deadline.
    fn read_stable(&self, _address: u64, _size: u8) -> bool {
        false
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64);
    /// Optional side-effect-free admission check used only by explicit
    /// discovery before choosing a transport continuation. Strict execution
    /// always calls the ordinary register law.
    fn access_contract(&self, _address: u64, _size: u8, _value: Option<u64>) -> Option<String> {
        None
    }
    /// Register-level continuation of an unsupported access. Only the runtime
    /// in explicit discovery may invoke this; an applied result remains
    /// recorded as unsupported and never counts as a modeled operation.
    fn discovery_access(
        &mut self,
        _cx: &mut Cx<'_>,
        _address: u64,
        _size: u8,
        _value: Option<u64>,
    ) -> Option<u64> {
        None
    }
    /// True only for side-effect-free reads. Used for host polling backoff;
    /// checking this predicate must itself be observational.
    fn pollable(&self, _address: u64, _size: u8) -> bool {
        false
    }
    /// True only for a read that has no effect at all and whose value changes
    /// only at this model's own accesses and at device events the timeline
    /// delivers (deadlines of this or another model): never with guest time
    /// alone. The execution core may then leave out reads of a poll loop that
    /// repeats without change, up to the next event. Checking this predicate
    /// must itself be observational.
    fn poll_stable(&self, _address: u64, _size: u8) -> bool {
        false
    }
    /// Observational checkpoint state; restoring does not perform guest work.
    fn save(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
    /// Stopped-board diagnostics, separate from complete checkpoint payloads.
    fn diagnostic_state(&self) -> serde_json::Value {
        self.save()
    }
    /// Lossless diagnostic artifact with large buffers in caller-owned binary
    /// storage. Override to export large owned buffers before building JSON.
    /// Observation must not advance time or mutate the emulated device.
    fn export_state(
        &self,
        sink: &mut dyn crate::state::export::Sink,
    ) -> Result<serde_json::Value, String> {
        crate::state::export::compact(self.save(), sink)
    }
    /// Read an owned buffer without encoding binary data as JSON integers.
    /// This observation must not advance time or change device behavior.
    fn diagnostic_buffer(&self, name: &str) -> Result<&[u8], String> {
        Err(format!("{} has no diagnostic buffer {name}", self.name()))
    }
    fn restore(&mut self, state: &serde_json::Value) -> Result<(), String> {
        if state.is_null() {
            Ok(())
        } else {
            Err(format!("{} has no checkpoint state", self.name()))
        }
    }
    /// Explicit scene input, decoded by the framework, independent of firmware.
    /// Returns whether this model consumes the input.
    fn set_scene(&mut self, _scene: &serde_json::Value) -> Result<bool, String> {
        Ok(false)
    }
    /// Drain host artifact work when a run ends; no guest effects are allowed.
    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }
    /// A deadline set with `cx.schedule(at, token)` arrived.
    fn event(&mut self, _cx: &mut Cx<'_>, _token: u64) {}
    /// Take one opaque host request after the board has stopped its processors.
    fn take_host_request(&mut self) -> Option<HostRequest> {
        None
    }
    /// Whether this device is waiting for a host result before the guest can
    /// execute again.
    fn has_host_request(&self) -> bool {
        false
    }
    /// Apply a host result while the board is stopped. Implementations should
    /// validate the request ID and make the modeled completion visible only
    /// after the result has been accepted.
    fn complete_host_request(
        &mut self,
        _cx: &mut Cx<'_>,
        _id: u64,
        _result: &[u8],
    ) -> Result<(), String> {
        Err(format!("{} has no pending host request", self.name()))
    }
    /// Bring time bookkeeping up to `cx.now()` on guest-driven access or a
    /// due event. A quantum boundary alone must not advance a device.
    fn advance(&mut self, _cx: &mut Cx<'_>) {}
    /// The next board time at which this device has work, if any.
    fn next_deadline(&self, _now: u64) -> Option<u64> {
        None
    }
}
