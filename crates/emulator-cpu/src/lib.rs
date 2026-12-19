//! CPU execution mechanisms. The runtime owns memory, devices and guest time;
//! a backend owns only its processors and translation/execution machinery.
//!
//! Backend handles and ABI register numbers never cross this boundary. Host
//! watchdogs only cancel execution; their elapsed time is not guest time.
use std::any::Any;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

pub mod a32_round;
pub mod a64_round;
pub mod a64_spin;
pub mod arm;
pub mod arm64;
pub mod armv7a;
pub mod armv7r;
pub mod code;
pub mod domain;
pub mod events;
pub mod exclusive;
pub mod loop_proof;
pub mod loops;
pub mod memory;
pub mod timeline;
mod turn;
pub use turn::{RunCohort, RunTurn};
#[cfg(target_os = "emscripten")]
mod wasm_backing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Architecture {
    Arm32,
    Arm64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Model {
    #[serde(rename = "cortex-r5f")]
    CortexR5F,
    #[serde(rename = "cortex-a7")]
    CortexA7,
    #[serde(rename = "cortex-m4")]
    CortexM4,
    #[serde(rename = "armv8a")]
    ArmV8A,
}
impl Model {
    pub fn architecture(self) -> Architecture {
        match self {
            Self::ArmV8A => Architecture::Arm64,
            _ => Architecture::Arm32,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity(u64);
impl Identity {
    /// Opaque process-local identity for diagnostics. Values carry no ordering
    /// or persistence guarantee.
    pub fn get(self) -> u64 {
        self.0
    }

    pub fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookId {
    pub owner: Identity,
    pub key: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Diagnostic {
    ExceptionSyndrome,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Register {
    Diagnostic(Diagnostic),
    Arm32(arm::Register),
    X(u8),
    Pc,
    Sp,
    Pstate,
    Fpcr,
    Fpsr,
    V(u8),
    Arm64System(arm::SystemRegister),
    /// Inactive monitor stack bank. SP_EL3 has no MRS/MSR encoding.
    SpEl3,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryRegion {
    pub begin: u64,
    /// Last mapped address, inclusive.
    pub end: u64,
    pub permissions: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub begin: u64,
    pub until: Option<u64>,
    /// Host cancellation only. Zero disables the watchdog.
    pub watchdog_us: u64,
    /// None runs until a requested stop or an architectural exit. Some(0)
    /// performs no execution and leaves the processor's PC unchanged.
    pub instructions: Option<usize>,
}
/// One bounded asynchronous run, scoped to the processor that started it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunToken {
    owner: Identity,
    sequence: u64,
}

impl RunToken {
    pub const fn new(owner: Identity, sequence: u64) -> Self {
        Self { owner, sequence }
    }
    pub const fn owner(self) -> Identity {
        self.owner
    }
    pub const fn sequence(self) -> u64 {
        self.sequence
    }
}
/// Nonblocking state for a run started with [`Cpu::start_run`].
#[derive(Clone, Debug)]
pub enum RunStatus {
    Running,
    /// A guest callback is held until the owner explicitly services it.
    CallbackPending,
    /// Completion remains observable until the next run starts.
    Complete(Result<Exit, ExecutionError>),
}
#[derive(Default)]
struct WakeupState {
    published: std::sync::atomic::AtomicU64,
    waiters: std::sync::atomic::AtomicUsize,
    #[cfg(not(target_os = "windows"))]
    gate: Mutex<()>,
    #[cfg(not(target_os = "windows"))]
    changed: Condvar,
}
#[cfg(target_os = "windows")]
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(period_ms: u32) -> u32;
}
#[cfg(target_os = "windows")]
#[link(name = "synchronization")]
unsafe extern "system" {
    fn WaitOnAddress(
        address: *const std::ffi::c_void,
        compare_address: *const std::ffi::c_void,
        address_size: usize,
        dw_milliseconds: u32,
    ) -> i32;
    fn WakeByAddressAll(address: *const std::ffi::c_void);
}

/// How long a thread waiting for its peer's answer spins before it blocks.
/// A blocked thread takes several microseconds to wake, as long as a whole
/// turn of guest work; `FUJIMOD_HANDOFF_SPIN_US` sets the spin (0 blocks at
/// once).
pub fn handoff_spin() -> std::time::Duration {
    static SPIN: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();
    *SPIN.get_or_init(|| {
        #[cfg(target_os = "windows")]
        unsafe {
            // Avoid Windows' default 15.6 ms timer tick on worker park/wake.
            timeBeginPeriod(1);
        }
        std::time::Duration::from_micros(
            std::env::var("FUJIMOD_HANDOFF_SPIN_US")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(150),
        )
    })
}
/// Receive a peer's message, spinning for `handoff_spin` before blocking.
pub fn handoff_recv<T>(
    receiver: &std::sync::mpsc::Receiver<T>,
) -> Result<T, std::sync::mpsc::RecvError> {
    let spin = handoff_spin();
    if !spin.is_zero() {
        for _ in 0..64 {
            match receiver.try_recv() {
                Ok(value) => return Ok(value),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err(std::sync::mpsc::RecvError);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => std::hint::spin_loop(),
            }
        }
        let started = std::time::Instant::now();
        loop {
            for _ in 0..256 {
                match receiver.try_recv() {
                    Ok(value) => return Ok(value),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        return Err(std::sync::mpsc::RecvError);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => std::hint::spin_loop(),
                }
            }
            if started.elapsed() >= spin {
                break;
            }
        }
    }
    receiver.recv()
}
/// Lossless event notification shared by the owner and asynchronous CPUs.
#[derive(Clone, Default)]
pub struct RunWakeup(Arc<WakeupState>);
impl RunWakeup {
    pub fn generation(&self) -> u64 {
        self.0.published.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn notify(&self) {
        self.0.published.fetch_add(1, Ordering::SeqCst);
        // The waiter registers before rechecking the generation. With both
        // pairs sequentially consistent, it must see the publication if
        // the publisher saw no waiters.
        if self.0.waiters.load(Ordering::SeqCst) != 0 {
            #[cfg(target_os = "windows")]
            unsafe {
                WakeByAddressAll((&self.0.published as *const std::sync::atomic::AtomicU64).cast());
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _gate = self
                    .0
                    .gate
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                self.0.changed.notify_all();
            }
        }
    }
    pub fn wait_for_change(&self, observed: u64) {
        let spin = handoff_spin();
        if !spin.is_zero() {
            for _ in 0..64 {
                if self.0.published.load(std::sync::atomic::Ordering::Acquire) != observed {
                    return;
                }
                std::hint::spin_loop();
            }
            let started = std::time::Instant::now();
            while started.elapsed() < spin {
                for _ in 0..256 {
                    if self.0.published.load(std::sync::atomic::Ordering::Acquire) != observed {
                        return;
                    }
                    std::hint::spin_loop();
                }
            }
        } else if self.0.published.load(std::sync::atomic::Ordering::Acquire) != observed {
            return;
        }
        #[cfg(target_os = "windows")]
        {
            self.0.waiters.fetch_add(1, Ordering::SeqCst);
            while self.0.published.load(Ordering::SeqCst) == observed {
                unsafe {
                    WaitOnAddress(
                        (&self.0.published as *const std::sync::atomic::AtomicU64).cast(),
                        (&observed as *const u64).cast(),
                        std::mem::size_of::<u64>(),
                        u32::MAX,
                    );
                }
            }
            self.0.waiters.fetch_sub(1, Ordering::SeqCst);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let mut gate = self
                .0
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.0.waiters.fetch_add(1, Ordering::SeqCst);
            while self.0.published.load(Ordering::SeqCst) == observed {
                gate = self
                    .0
                    .changed
                    .wait(gate)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            self.0.waiters.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Threads prepare their native entries before releasing the group together.
pub struct RunStart {
    remaining: std::sync::atomic::AtomicUsize,
    ready: RunWakeup,
    closed: AtomicBool,
}

impl RunStart {
    pub fn new(participants: usize) -> Self {
        assert!(participants > 0);
        Self {
            remaining: std::sync::atomic::AtomicUsize::new(participants),
            ready: RunWakeup::default(),
            closed: AtomicBool::new(false),
        }
    }

    pub fn arrive(&self) {
        if self.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.release();
        } else {
            self.ready.wait_for_change(0);
        }
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Returns true for the participant that closes the group.
    pub fn close(&self) -> bool {
        !self.closed.swap(true, Ordering::AcqRel)
    }

    /// Release admitted runs if another participant could not start.
    pub fn release(&self) {
        self.ready.notify();
    }
}

#[cfg(test)]
mod run_wakeup_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn releasing_an_incomplete_cohort_wakes_its_ready_workers() {
        let cohort = Arc::new(RunStart::new(2));
        let member = cohort.clone();
        let (finished, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            member.arrive();
            finished.send(()).unwrap();
        });
        assert!(result.recv_timeout(Duration::from_millis(10)).is_err());
        cohort.release();
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn a_notification_during_the_check_to_park_transition_is_not_lost() {
        let wakeup = RunWakeup::default();
        let (ready, await_ready) = mpsc::sync_channel(0);
        let (changed, await_changed) = mpsc::sync_channel(0);
        let reader = wakeup.clone();
        let worker = std::thread::spawn(move || {
            for _ in 0..128 {
                let observed = reader.generation();
                ready.send(observed).unwrap();
                reader.wait_for_change(observed);
                changed.send(reader.generation()).unwrap();
            }
        });
        let timeout = Duration::from_secs(3);
        for _ in 0..128 {
            let observed = await_ready.recv_timeout(timeout).unwrap();
            wakeup.notify();
            assert_eq!(await_changed.recv_timeout(timeout).unwrap(), observed + 1);
        }
        worker.join().unwrap();
    }

    #[test]
    fn concurrent_publishers_release_every_waiter() {
        let wakeup = RunWakeup::default();
        let start = Arc::new(std::sync::Barrier::new(5));
        let (finished, results) = mpsc::channel();
        let waiters: Vec<_> = (0..2)
            .map(|_| {
                let reader = wakeup.clone();
                let start = start.clone();
                let finished = finished.clone();
                std::thread::spawn(move || {
                    let observed = reader.generation();
                    start.wait();
                    reader.wait_for_change(observed);
                    finished.send(reader.generation()).unwrap();
                })
            })
            .collect();
        let publishers: Vec<_> = (0..2)
            .map(|_| {
                let publisher = wakeup.clone();
                let start = start.clone();
                std::thread::spawn(move || {
                    start.wait();
                    publisher.notify();
                })
            })
            .collect();
        start.wait();
        for publisher in publishers {
            publisher.join().unwrap();
        }
        assert_eq!(wakeup.generation(), 2);
        for _ in 0..2 {
            assert!(results.recv_timeout(Duration::from_secs(3)).unwrap() > 0);
        }
        for waiter in waiters {
            waiter.join().unwrap();
        }
    }
}
/// Instruction accounting behavior selected by the execution owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecutionPolicy {
    /// Stop at the requested instruction boundary and preserve exact progress.
    #[default]
    Exact,
    /// Permit backend-defined block-boundary overshoot for interactive runs.
    Interactive,
}
impl ExecutionPolicy {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Interactive => "interactive",
        }
    }
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "exact" => Ok(Self::Exact),
            "interactive" => Ok(Self::Interactive),
            _ => Err(format!("unknown CPU execution policy: {value}")),
        }
    }
}
/// Guest-clock anchor for architectural registers implemented by a backend.
/// Its phase and ratio are supplied by the execution owner, never host time.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Clock {
    pub now: u64,
    pub phase: u64,
    pub ratio: crate::timeline::Ratio,
}
impl Clock {
    pub fn after(self, entries: u64) -> Result<Self, String> {
        let (ticks, phase) = self.ratio.advance_phase(self.phase, entries)?;
        let now = self
            .now
            .checked_add(u64::try_from(ticks).map_err(|_| "CPU guest clock span overflow")?)
            .ok_or("CPU guest clock exhausted")?;
        Ok(Self { now, phase, ..self })
    }
}
/// A device region a backend may serve inside translated code, on the
/// thread that runs the processor. The handler answers an access at a
/// region offset, or declines with None and the backend takes its ordinary
/// device path, which must then see the same access as if the handler had
/// not been called.
#[derive(Clone)]
pub struct InlineDevice {
    pub base: u64,
    pub bytes: u64,
    pub access: std::rc::Rc<dyn Fn(u64, u8, Option<u64>) -> Option<u64>>,
}

/// Exact count-clock pair at an ordered board frontier with no processor lag.
#[derive(Clone, Copy)]
pub struct DeviceReadAnchor {
    pub entries: u64,
    pub clock: Clock,
}

#[derive(Clone, Copy)]
pub struct ProjectedDeviceRead {
    pub value: u64,
    pub window: Option<ProjectedDeviceWindow>,
}

#[derive(Clone, Copy)]
pub struct ProjectedDeviceWindow {
    pub before: u64,
    pub countdown_expiry: Option<u64>,
    pub source: usize,
    pub account: unsafe fn(usize, u64, *mut c_void),
    /// Optional live device epoch word validated on every repeated/inline read.
    pub generation: Option<(*const std::sync::atomic::AtomicU32, u32)>,
}

/// A side-effect-free device read at an exact guest tick. An optional window
/// permits consecutive reads until its exclusive frontier within this CPU
/// run. The processor accounts for those reads before returning to the board
/// or making any different device access.
pub type DeviceReadProjection =
    unsafe fn(u64, u32, u64, *mut c_void) -> Option<ProjectedDeviceRead>;

/// Read-only state published by an A-profile architectural counter model.
/// The owner continues to handle writes, timer controls, and interrupts.
#[derive(Clone, Copy, Debug)]
pub struct FastCounters {
    pub counter_hz: u64,
    pub ticks_per_second: u64,
    pub pmu_hz: u64,
    pub pmu_control: u32,
    pub pmu_enabled: bool,
    pub pmu_offset: u64,
    pub pmu_anchor: u64,
}

impl FastCounters {
    /// Cycle count before architectural wrap, shared with PMU overflow logic.
    pub fn pmu_raw(self, now: u64) -> Result<u128, String> {
        let elapsed = now
            .checked_sub(self.pmu_anchor)
            .ok_or("PMU clock moved backward")?;
        let cycles = if self.pmu_control & 1 != 0 && self.pmu_enabled {
            (u128::from(elapsed) * u128::from(self.pmu_hz))
                .checked_div(u128::from(self.ticks_per_second))
                .ok_or("invalid architectural counter clock")?
                / if self.pmu_control & 8 != 0 { 64 } else { 1 }
        } else {
            0
        };
        Ok(u128::from(self.pmu_offset) + cycles)
    }
}

/// Convert a guest tick to an architectural counter value.
pub fn architectural_counter_count(
    now: u64,
    counter_hz: u64,
    ticks_per_second: u64,
) -> Result<u64, String> {
    if ticks_per_second == 0 {
        return Err("invalid architectural counter clock".into());
    }
    // The common product fits 64 bits; the wide form is the same value.
    if let Some(product) = now.checked_mul(counter_hz) {
        return Ok(product / ticks_per_second);
    }
    // floor((a * t + b) * h / t) = a * h + floor(b * h / t) for b < t.
    let (whole, rest) = (now / ticks_per_second, now % ticks_per_second);
    if let Some(count) = rest.checked_mul(counter_hz).and_then(|part| {
        whole
            .checked_mul(counter_hz)?
            .checked_add(part / ticks_per_second)
    }) {
        return Ok(count);
    }
    u64::try_from(now as u128 * counter_hz as u128 / ticks_per_second as u128)
        .map_err(|_| "architectural counter overflow".into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Fetch,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupt {
    Irq,
    Fiq,
}

/// An exit request backed by the native engine's atomic halt word.
pub struct RunExitSignal {
    word: AtomicU32,
    mask: u32,
}

impl RunExitSignal {
    pub fn new(mask: u32) -> Self {
        Self {
            word: AtomicU32::new(0),
            mask,
        }
    }

    pub fn request(&self) {
        self.word.fetch_or(self.mask, Ordering::Release);
    }

    pub fn halt_word(&self) -> &AtomicU32 {
        &self.word
    }
}

/// Interrupt levels published to a processor from another host thread.
#[derive(Default)]
pub struct InterruptPins {
    levels: AtomicU32,
    exit: OnceLock<Arc<RunExitSignal>>,
}

impl InterruptPins {
    pub fn set_exit_signal(&self, signal: Arc<RunExitSignal>) -> Result<(), String> {
        self.exit
            .set(signal)
            .map_err(|_| "interrupt pins already have an exit signal".into())
    }

    pub fn levels(&self) -> (bool, bool) {
        let bits = self.levels.load(Ordering::Acquire);
        (bits & 1 != 0, bits & 2 != 0)
    }

    pub fn publish(&self, irq: bool, fiq: bool) {
        let bits = u32::from(irq) | (u32::from(fiq) << 1);
        if let Some(signal) = self.exit.get() {
            if self.levels.swap(bits, Ordering::Release) != bits {
                signal.request();
            }
        } else {
            self.levels.store(bits, Ordering::Release);
        }
    }

    pub fn set(&self, line: Interrupt, asserted: bool) {
        let mask = match line {
            Interrupt::Irq => 1,
            Interrupt::Fiq => 2,
        };
        let previous = if asserted {
            self.levels.fetch_or(mask, Ordering::Release)
        } else {
            self.levels.fetch_and(!mask, Ordering::Release)
        };
        if (previous & mask != 0) != asserted
            && let Some(signal) = self.exit.get()
        {
            signal.request();
        }
    }
}
/// Guest accesses to a mapped device. Offsets are relative to the mapping;
/// widths are in bytes. Host inspection never invokes these callbacks.
#[derive(Clone, Copy)]
pub struct Mmio {
    pub read: unsafe fn(u64, u32, *mut c_void) -> u64,
    pub write: unsafe fn(u64, u32, u64, *mut c_void),
    pub data: *mut c_void,
}
/// A mapped access that may be serviced directly by a CPU worker.
pub trait SharedMmio: Send + Sync {
    /// An unowned access returns None before applying any effects.
    fn access(
        &self,
        tick: u64,
        offset: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<u64, String>>;

    /// Until this worker returns, only it can execute guest instructions
    /// or change a device publication. The owner grants this after joining
    /// every other worker for the current window.
    fn clocked_polls_are_isolated(&self) -> bool {
        false
    }

    /// Serve a native access and report whether admission changed.
    fn access_native(
        &self,
        tick: u64,
        offset: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<(u64, bool), String>> {
        self.access(tick, offset, size, value)
            .map(|result| result.map(|word| (word, false)))
    }

    /// A core-local device may also use registers of its owning processor.
    fn access_on(
        &self,
        _cpu: &dyn Cpu,
        tick: u64,
        offset: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<Result<u64, String>> {
        self.access(tick, offset, size, value)
    }

    /// Optional side-effect-free read projection for worker-owned devices.
    fn project_read(&self, _tick: u64, _offset: u64, _size: u32) -> Option<ProjectedDeviceRead> {
        None
    }
}

/// Interrupt-controller system registers accessed directly by their CPU worker.
pub trait InterruptRegisterPort: Send + Sync {
    /// Returns the value and whether the scheduler must reconsider software
    /// interrupt work. None asks the scheduler to retry an unstarted access.
    fn access(
        &self,
        register: u16,
        value: Option<u64>,
        el3: bool,
        non_secure: bool,
    ) -> Result<Option<(u64, bool)>, String>;
}
/// A device-published register value or bounded FIFO word that can be read
/// directly by an execution backend. Clocked values are evaluated against an
/// approximate guest tick and may decline reads outside their valid interval.
/// A clocked read returns its value and the first tick at which a scheduled
/// device event may change it; bus accesses can change it sooner.
#[derive(Clone)]
pub struct FastMmioRead {
    pub register_offset: u64,
    kind: FastMmioReadKind,
    enabled: Arc<AtomicBool>,
}
#[derive(Clone)]
enum FastMmioReadKind {
    AtomicU16(Arc<AtomicU16>),
    AtomicU32(Arc<AtomicU32>),
    ClockedU16(Arc<dyn Fn(u64) -> Option<u16> + Send + Sync>),
    ClockedU32(ClockedRead),
    ConsumingU32(Arc<dyn Fn() -> Option<u32> + Send + Sync>),
}
/// A clocked read at a guest tick: the value and the tick it holds until.
pub type ClockedRead = Arc<dyn Fn(u64) -> Option<(u32, u64)> + Send + Sync>;
impl FastMmioRead {
    pub fn atomic_u16(register_offset: u64, value: Arc<AtomicU16>) -> Self {
        Self {
            register_offset,
            kind: FastMmioReadKind::AtomicU16(value),
            enabled: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn atomic_u32(register_offset: u64, value: Arc<AtomicU32>) -> Self {
        Self {
            register_offset,
            kind: FastMmioReadKind::AtomicU32(value),
            enabled: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn clocked_u32(register_offset: u64, read: ClockedRead) -> Self {
        Self {
            register_offset,
            kind: FastMmioReadKind::ClockedU32(read),
            enabled: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn clocked_u16(
        register_offset: u64,
        read: Arc<dyn Fn(u64) -> Option<u16> + Send + Sync>,
    ) -> Self {
        Self {
            register_offset,
            kind: FastMmioReadKind::ClockedU16(read),
            enabled: Arc::new(AtomicBool::new(false)),
        }
    }
    /// Consume a prepublished word; the device retains all completion effects.
    pub fn consuming_u32(
        register_offset: u64,
        read: Arc<dyn Fn() -> Option<u32> + Send + Sync>,
    ) -> Self {
        Self {
            register_offset,
            kind: FastMmioReadKind::ConsumingU32(read),
            enabled: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }
    pub fn has_clocked_deadline(&self) -> bool {
        matches!(self.kind, FastMmioReadKind::ClockedU32(_))
    }
    /// Return a constant snapshot only for the exact declared access width.
    /// Clocked and consuming reads are excluded from instruction-loop proofs.
    pub fn read(&self, offset: u64, size: u32) -> Option<u64> {
        if offset != self.register_offset || size != self.width() {
            return None;
        }
        match &self.kind {
            FastMmioReadKind::AtomicU16(value) => Some(u64::from(value.load(Ordering::Acquire))),
            FastMmioReadKind::AtomicU32(value) => Some(u64::from(value.load(Ordering::Acquire))),
            FastMmioReadKind::ClockedU16(_)
            | FastMmioReadKind::ClockedU32(_)
            | FastMmioReadKind::ConsumingU32(_) => None,
        }
    }
    fn width(&self) -> u32 {
        match self.kind {
            FastMmioReadKind::AtomicU16(_) | FastMmioReadKind::ClockedU16(_) => 2,
            _ => 4,
        }
    }
    /// Return a fast value for the declared access width in the enabled policy.
    /// Clocked descriptors receive the backend's approximate guest tick.
    pub fn read_at(&self, offset: u64, size: u32, tick: Option<u64>) -> Option<u64> {
        self.held_at(offset, size, tick).map(|(value, _)| value)
    }
    /// `read_at` with the first tick at which a scheduled device event may
    /// change a clocked value. Other values have no such promise: the
    /// device can change them at any moment, so they hold only at `tick`.
    pub fn held_at(&self, offset: u64, size: u32, tick: Option<u64>) -> Option<(u64, Option<u64>)> {
        if !self.enabled.load(Ordering::Acquire) {
            return None;
        }
        self.published_held_at(offset, size, tick)
    }
    /// Evaluate the publication after an execution owner has checked its
    /// interactive policy, access observation and guest clock.
    pub fn published_at(&self, offset: u64, size: u32, tick: Option<u64>) -> Option<u64> {
        self.published_held_at(offset, size, tick)
            .map(|(value, _)| value)
    }
    pub fn published_held_at(
        &self,
        offset: u64,
        size: u32,
        tick: Option<u64>,
    ) -> Option<(u64, Option<u64>)> {
        if offset != self.register_offset || size != self.width() {
            return None;
        }
        match &self.kind {
            FastMmioReadKind::AtomicU16(value) => {
                Some((u64::from(value.load(Ordering::Acquire)), None))
            }
            FastMmioReadKind::AtomicU32(value) => {
                Some((u64::from(value.load(Ordering::Acquire)), None))
            }
            FastMmioReadKind::ClockedU16(read) => read(tick?).map(|value| (u64::from(value), None)),
            FastMmioReadKind::ClockedU32(read) => {
                read(tick?).map(|(value, until)| (u64::from(value), Some(until)))
            }
            FastMmioReadKind::ConsumingU32(read) => read().map(|value| (u64::from(value), None)),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    ReadUnmapped,
    WriteUnmapped,
    FetchUnmapped,
    ReadProtected,
    WriteProtected,
    FetchProtected,
}
#[derive(Clone, Copy, Debug)]
pub struct Trap {
    pub syndrome: u64,
    pub virtual_address: u64,
    pub physical_address: u64,
}
/// Architectural hint completed by the backend. PC already names the next
/// instruction, and the hint contributes one entered instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    WaitForInterrupt,
    WaitForEvent,
    SendEvent,
    SendEventLocal,
}
#[derive(Clone, Copy, Debug)]
pub enum Exit {
    /// A framework-owned instruction has not entered. PC names its unchanged
    /// entry and progress excludes it; the owner completes and charges it.
    BeforeInstruction(u32),
    /// A Thumb branch completed with the given EXC_RETURN target.
    MProfileExceptionReturn(u32),
    Stopped,
    Hint(Hint),
    Trap(Trap),
    Timer,
}
/// Owner work needed between M-profile instructions, with the core stopped
/// and its retired instruction count available.
#[derive(Clone, Copy)]
pub enum MProfileObservation {
    Instruction {
        pc: u32,
        first: u16,
    },
    /// An instruction changed inputs to interrupt admission or scheduling.
    Recheck {
        pc: u32,
    },
}

#[derive(Clone, Copy)]
pub enum MProfileAction {
    /// Continue, executing the observed instruction if there is one.
    Execute,
    /// End the batch before the next instruction.
    Stop,
    /// End the batch and count the instruction already emulated by the owner.
    Emulated,
}

pub type MProfileObserver<'a> =
    dyn FnMut(MProfileObservation) -> Result<MProfileAction, ExecutionError> + 'a;

/// An exception exit that the local controller may settle within the run.
pub type MProfileExitObserver<'a> = dyn FnMut(Exit) -> Result<Option<Exit>, ExecutionError> + 'a;

/// An architectural controller executing with its CPU's thread-local handle.
pub trait LocalMProfile: Send + Sync {
    fn run(
        &self,
        cpu: &dyn Cpu,
        request: Run,
        paused: &dyn Fn() -> bool,
    ) -> Result<Exit, ExecutionError>;
}

/// Owner-side observation of a remotely executing M-profile batch.
#[derive(Clone, Copy)]
pub struct MProfileBatchCallback {
    pub observe:
        unsafe fn(*mut c_void, MProfileObservation) -> Result<MProfileAction, ExecutionError>,
    pub data: *mut c_void,
}

#[derive(Clone, Debug)]
pub enum ExecutionError {
    InvalidInstruction(String),
    Memory { fault: Fault, message: String },
    Backend(String),
}
impl ExecutionError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidInstruction(_) => "invalid-instruction",
            Self::Memory { fault, .. } => match fault {
                Fault::ReadUnmapped => "read-unmapped",
                Fault::WriteUnmapped => "write-unmapped",
                Fault::FetchUnmapped => "fetch-unmapped",
                Fault::ReadProtected => "read-protected",
                Fault::WriteProtected => "write-protected",
                Fault::FetchProtected => "fetch-protected",
            },
            Self::Backend(_) => "backend",
        }
    }
}
impl std::fmt::Display for ExecutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidInstruction(message)
            | Self::Memory { message, .. }
            | Self::Backend(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for ExecutionError {}
impl From<String> for ExecutionError {
    fn from(message: String) -> Self {
        Self::Backend(message)
    }
}
impl From<&str> for ExecutionError {
    fn from(message: &str) -> Self {
        Self::Backend(message.into())
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Features {
    /// Runs can be started, polled and paused without blocking the owner.
    pub asynchronous_runs: bool,
    /// Architectural counters consume an explicit guest-clock anchor per run.
    pub guest_clock: bool,
    pub instruction_limit: bool,
    /// RAM map/unmap/protect and backing-write notifications affect every
    /// CPU in the owning VM. MMIO callbacks remain per processor.
    pub shared_physical_maps: bool,
    /// Bounded runs expose their entered-instruction count through
    /// `instruction_progress`, including while stopped in a callback.
    pub instruction_progress: bool,
    /// Framework-owned architectural operations exit directly from run;
    /// the scheduler does not need an instruction hook to discover them.
    pub architectural_exits: bool,
    /// A callback can lower the current run's total entered-instruction cap.
    pub tighten_instruction_limit: bool,
    pub translation_filter: bool,
    pub block_accounting: bool,
    /// The block accounting record includes the opt-in Thumb coarse page.
    pub thumb_block_accounting: bool,
    /// Thumb precharged blocks publish exact span metadata for recovery.
    pub thumb_block_recovery: bool,
    pub watched_stores: bool,
    /// Store addresses in Hook::Memory have already passed the CPU MMU.
    /// Board mappings (such as a companion memory alias) still apply.
    pub physical_store_hooks: bool,
    /// Supports post-instruction `Hook::CompletedStore` notifications.
    pub completed_store_hooks: bool,
    pub backing_observation: bool,
    pub store_pc_control: bool,
    /// The backend reports each store that covers translated bytes
    /// (`observe_code_stores`), before retiring that translation.
    pub code_store_observation: bool,
    /// Stores by any processor of the owning VM to ranges chosen with
    /// `watch_stores_of_peers` stop that processor before the store lands,
    /// and the owner learns of them through `take_peer_store_hits` once
    /// every processor is parked. Native runs, whose stores have no hook,
    /// use this to learn what a parked processor's peers write.
    pub peer_store_watch: bool,
}
#[derive(Clone, Copy, Debug)]
pub enum HookRange {
    All,
    Inclusive { begin: u64, end: u64 },
}
#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub address: u64,
    pub bytes: u32,
    pub thumb: Option<bool>,
    /// The backend proved that the translated block can only change local
    /// registers and control flow.
    pub local_only: bool,
}
/// The externally selected input phase used by optional guest block profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GuestProfilePhase {
    /// Guest execution while no physical key or touch input is active.
    #[default]
    Idle,
    /// Guest execution while a physical key or touch input is active.
    Key,
}
/// Exact instruction totals accumulated at executed guest block starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct GuestBlockCount {
    pub address: u64,
    pub entries: u64,
    pub idle_instructions: u64,
    pub key_instructions: u64,
}
/// Where one processor's L1 data cache filled and wrote back lines, and the
/// time that cost. Counters are observations: reading or resetting them never
/// changes execution.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DataCacheProfile {
    /// Cached loads and stores the model followed.
    pub accesses: u64,
    /// Lines filled from memory.
    pub fills: u64,
    /// Dirty lines written back to memory, by eviction or a clean.
    pub write_backs: u64,
    /// Instruction entries the fills and write-backs cost.
    pub stall_entries: u64,
    /// Bytes of physical address space each granule covers.
    pub granule_bytes: u64,
    /// Every granule with a fill or a write-back, in address order.
    pub granules: Vec<DataCacheGranule>,
}
/// Fills and write-backs of the lines in one granule of physical memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DataCacheGranule {
    /// Physical address of the granule's first byte.
    pub address: u64,
    pub fills: u64,
    pub write_backs: u64,
}
/// General registers x0..x7 captured when a watched address was entered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct GuestEntrySample {
    pub address: u64,
    pub registers: [u64; 8],
}
#[derive(Clone, Copy)]
pub enum Hook {
    Instruction {
        callback: unsafe fn(u64, u32, *mut c_void),
        data: *mut c_void,
        range: HookRange,
    },
    Block {
        callback: unsafe fn(Block, *mut c_void),
        data: *mut c_void,
        range: HookRange,
    },
    Exception {
        callback: unsafe fn(arm::Exception, *mut c_void),
        data: *mut c_void,
    },
    /// Request an owner barrier before a processor operation that cannot
    /// overlap another guest core safely, such as a watched store or exclusive.
    /// This boundary is used by Interactive execution, where guest cores may
    /// overlap. Exact execution serializes processor runs and skips the hook.
    Synchronization {
        callback: unsafe fn(*mut c_void),
        data: *mut c_void,
    },
    /// Publish a store after its instruction completes, before another guest
    /// instruction enters. Access is always Write; failed stores do not publish.
    CompletedStore {
        callback: unsafe fn(Access, u64, i32, i64, *mut c_void),
        data: *mut c_void,
        range: HookRange,
    },
    Memory {
        callback: unsafe fn(Access, u64, i32, i64, *mut c_void),
        data: *mut c_void,
        read: bool,
        write: bool,
        range: HookRange,
    },
    /// Runs before each nonempty public `write_memory` mutation. While the
    /// callback runs, the R-profile CPU refuses hook registration or removal.
    HostWrite {
        callback: unsafe fn(u64, usize, *mut c_void),
        data: *mut c_void,
        range: HookRange,
    },
    Fault {
        callback: unsafe fn(Fault, u64, i32, i64, *mut c_void) -> bool,
        data: *mut c_void,
    },
}
unsafe fn memory_restart_boundary_noop(_: Access, _: u64, _: i32, _: i64, _: *mut c_void) {}
#[derive(Clone, Copy, Debug)]
pub enum InstructionDisposition {
    Execute,
    /// Execute normally, and permit native mode-4 accounting while ITSTATE
    /// is active. The instruction must be pure register/flag computation.
    ExecuteItSafe,
    Observe,
    ObserveAndEndBlock,
    /// Execute the instruction in translated code, then end its translated
    /// block. Backends without native support must observe and end instead.
    ExecuteAndEndBlock,
    /// The instruction observer performs the instruction, including a failed
    /// condition's no-op, and leaves the PC at the instruction only to stop
    /// before it. The backend translates no body and ends the block after it.
    Replace,
}
#[derive(Clone, Copy, Debug)]
pub struct Translation {
    pub instruction: InstructionDisposition,
    pub observe_block: bool,
}
#[derive(Clone, Copy)]
pub struct TranslationHooks {
    pub classify: unsafe fn(*mut c_void, u64, u32) -> Translation,
    pub restart: unsafe fn(*mut c_void, u64),
    pub data: *mut c_void,
}
/// Optional ARM32 block-budget accelerator. The instruction-span ring and its
/// lifetime belong to the runtime. Fields match the published accelerator ABI;
/// the runtime accesses this record only while execution is stopped/in a hook.
/// `enabled` selects exact ring accounting (1), coarse interactive accounting
/// without ring writes (2), or disabled accounting (0). Thumb coarse mode (3)
/// is available through [`ThumbBlockAccounting`] when the backend advertises
/// that capability.
#[repr(C)]
pub struct BlockAccounting {
    pub budget: i64,
    pub head: u64,
    pub ring: *mut u64,
    pub mask: u64,
    pub enabled: u64,
    pub pause_requested: *const AtomicU32,
}
/// Optional extension to [`BlockAccounting`] for Thumb coarse accounting.
/// The nested prefix preserves the existing block accounting layout; backends
/// expose this larger record only when `Features::thumb_block_accounting` is
/// true.
#[repr(C)]
pub struct ThumbBlockAccounting {
    pub accounting: BlockAccounting,
    pub thumb_page: u64,
}
/// Optional append-only record for recovering precharged Thumb blocks and
/// tracking proven 1 KiB pages across the low 1 MiB (`0x0000_0000..0x0010_0000`).
/// Available only when [`Features::thumb_block_recovery`] is true; a zero
/// `last_block_bytes` means there is no current recovery record.
#[repr(C)]
pub struct ThumbBlockRecoveryAccounting {
    pub thumb_accounting: ThumbBlockAccounting,
    pub last_block_start: u64,
    pub last_block_remaining_budget: i64,
    pub last_block_bytes: u32,
    pub last_block_icount: u32,
    pub thumb_page_bitmap: [u64; 16],
}
const _: () = {
    assert!(std::mem::size_of::<BlockAccounting>() == 48);
    assert!(std::mem::size_of::<ThumbBlockAccounting>() == 56);
    assert!(std::mem::offset_of!(ThumbBlockAccounting, thumb_page) == 48);
    assert!(std::mem::size_of::<ThumbBlockRecoveryAccounting>() == 208);
    assert!(std::mem::offset_of!(ThumbBlockRecoveryAccounting, last_block_start) == 56);
    assert!(std::mem::offset_of!(ThumbBlockRecoveryAccounting, last_block_remaining_budget) == 64);
    assert!(std::mem::offset_of!(ThumbBlockRecoveryAccounting, last_block_bytes) == 72);
    assert!(std::mem::offset_of!(ThumbBlockRecoveryAccounting, last_block_icount) == 76);
    assert!(std::mem::offset_of!(ThumbBlockRecoveryAccounting, thumb_page_bitmap) == 80);
};
/// A checkpoint associated with an owning processor. Durable export carries
/// data only; `Cpu::import_snapshot` binds that data to a receiving processor.
pub trait Snapshot: Any {
    fn owner(&self) -> Identity;
    fn as_any(&self) -> &dyn Any;
    fn export(&self) -> Result<Vec<u8>, String> {
        Err("processor snapshot has no durable encoding".into())
    }
}
/// One thread-affine processor. This trait is deliberately not Send/Sync.
/// The owner serializes execution, inspection, maps and callback installation.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackingObserver {
    pub backing: NonNull<u8>,
    pub bytes: usize,
    pub bitmap: NonNull<AtomicU64>,
    pub page_shift: u32,
    /// One bit per bitmap word that holds a set bit, when the owner scans
    /// large bitmaps through it.
    pub summary: Option<NonNull<AtomicU64>>,
}

/// One contiguous guest view of board-owned RAM. Aliases must return the
/// same canonical physical address and pointer for each underlying byte.
#[derive(Clone, Copy, Debug)]
pub struct RamMapping {
    pub address: u64,
    pub physical: u64,
    pub bytes: usize,
    pub permissions: u32,
    pub backing: NonNull<u8>,
}

/// Resolve only declared physical RAM. A missing view leaves an unmapped
/// access to the normal fault path. Implementations run on the CPU owner.
pub trait RamPager {
    fn resolve(&self, address: u64) -> Result<Option<RamMapping>, String>;
    /// Return the next view made resident by another CPU or host operation.
    /// Drain each processor's pending views before translation, since hardware
    /// page-table reads bypass guest data-access fault hooks.
    fn next_resident(&self) -> Option<u64> {
        None
    }
}

pub trait Cpu {
    fn identity(&self) -> Identity;
    /// Start optional per-block guest instruction profiling. Backends without
    /// block entry observations may leave the profile unavailable.
    fn start_guest_profile(&self) -> Result<(), String> {
        Ok(())
    }
    /// Mark the phase for subsequent guest block entries.
    fn guest_profile_phase(&self, _phase: GuestProfilePhase) -> Result<(), String> {
        Ok(())
    }
    /// Watch these function entry addresses during the next guest profile and keep
    /// the registers of their first entries. Backends without entry observations
    /// ignore it.
    fn watch_guest_entries(&self, _addresses: &[u64]) -> Result<(), String> {
        Ok(())
    }
    /// The registers captured at watched entries of the profile that just finished.
    fn take_guest_entry_samples(&self) -> Result<Vec<GuestEntrySample>, String> {
        Ok(Vec::new())
    }
    /// Finish an active guest profile and return its per-block totals.
    fn finish_guest_profile(&self) -> Result<Option<Vec<GuestBlockCount>>, String> {
        Ok(None)
    }
    /// The data-cache profile since the processor started or its last reset,
    /// when the processor times its data cache.
    fn data_cache_profile(&self) -> Result<Option<DataCacheProfile>, String> {
        Ok(None)
    }
    /// Start a new data-cache profile. Execution and the cache are unchanged.
    fn reset_data_cache_profile(&self) -> Result<(), String> {
        Ok(())
    }
    /// ARMv7-A exception entries the backend performed itself, if it enters
    /// any (a counted backend takes IRQs at block entry and engine aborts).
    fn exception_entries(&self) -> Option<armv7a::Entries> {
        None
    }
    /// Set the wired affinity for a backend that implements MPIDR reads.
    /// The board supplies these reads for backends that use its instruction observer.
    fn set_armv7a_affinity(&self, _mpidr: u32) -> Result<(), String> {
        Ok(())
    }
    /// Write the configuration base into the engine's own CP15 CBAR and set
    /// the guest clock rate of its local PMU cycle counter, for windows that
    /// run without the board owning those reads.
    fn set_armv7a_native_cbar(&self, _cbar: u32, _cycles_per_tick: u64) -> Result<(), String> {
        Ok(())
    }
    /// Exit before every ARM-state LDREX/STREX (all widths) and CLREX, so the
    /// board performs them against its cluster-wide exclusive monitor (exact
    /// execution), or run them natively (`false`).
    fn set_armv7a_owner_exclusives(&self, _on: bool) -> Result<(), String> {
        Err("backend does not exit before ARMv7-A exclusives".into())
    }
    /// Supply the same reservation owner and monitor used by the ordered board.
    /// Engines that adopt this domain must observe every conflicting guest store.
    fn set_armv7a_exclusive_context(&self, _monitors: exclusive::Shared, _owner: exclusive::Owner) {
    }
    /// Answer CBAR reads (`armv7a::cbar_read`) with the wired peripheral
    /// base in the engine instead of stopping before them. Returns whether
    /// the backend does.
    fn set_armv7a_configuration_base(&self, _base: u32) -> bool {
        false
    }
    /// Complete ARM-state SEV in the engine while `events` allows it
    /// (`armv7a::SendEvents`), instead of stopping before it. Returns whether
    /// the backend does; otherwise every SEV stops for the board.
    fn set_armv7a_send_events(&self, _events: std::sync::Arc<armv7a::SendEvents>) -> bool {
        false
    }
    /// Select the board's MPIDR execution path before a scheduler run.
    fn select_armv7a_affinity_policy(&self, _policy: ExecutionPolicy) -> Result<(), String> {
        Ok(())
    }
    /// Configure instruction-proven loops; statistics remain observational.
    fn set_loop_mode(&self, mode: loops::LoopMode) -> Result<(), String> {
        if mode == loops::LoopMode::Disabled {
            Ok(())
        } else {
            Err("backend has no exact loop acceleration".into())
        }
    }
    /// The execution owner caps this run at the first device, DMA, interrupt
    /// or runnable-peer event. The processor may perform its own memory and
    /// device accesses within the window. If one can change that bound, the
    /// backend must reenter the scheduler before running more instructions.
    /// The permission expires when the bounded run returns.
    fn set_loop_window(&self, _stable: bool) -> Result<(), String> {
        Ok(())
    }
    /// The execution owner asks that a run end after a store-exclusive that
    /// succeeds, so runnable peers take their turn before the processor
    /// continues past a lock or flag it has just claimed. A serialized
    /// scheduler would otherwise let the claimant run on for the rest of its
    /// slice while peers still have to observe the state before the claim.
    /// Backends without the option keep running to their instruction target.
    fn set_exclusive_store_yield(&self, _on: bool) -> Result<(), String> {
        Ok(())
    }
    /// Select how a bounded run handles its instruction target. Backends that
    /// do not support coarse interactive execution keep exact behavior only.
    fn set_execution_policy(&self, policy: ExecutionPolicy) -> Result<(), String> {
        match policy {
            ExecutionPolicy::Exact => Ok(()),
            ExecutionPolicy::Interactive => {
                Err("processor backend does not support interactive execution policy".into())
            }
        }
    }
    /// How many hooks are installed on this processor, when the backend
    /// installs each one natively. An owner uses it to see observers it did
    /// not install itself.
    fn hook_count(&self) -> Option<usize> {
        None
    }
    /// Host address of the external backing this processor maps at `address`,
    /// when one mapping covers all `bytes`. Reads through it see what the
    /// processor's own memory reads see. The pointer stays valid until the
    /// processor's memory maps change; the owner serializes its use with
    /// execution. Backends that cannot name it return None.
    fn backing_pointer(&self, _address: u64, _bytes: usize) -> Option<NonNull<u8>> {
        None
    }
    /// External mutable backing covered by a whole-board keyframe. Private
    /// memory retained by the processor snapshot is excluded. Unknown owners
    /// refuse, so a board cannot silently omit independently mapped RAM.
    fn checkpoint_backings(&self) -> Result<Vec<(NonNull<u8>, usize)>, String> {
        Err("processor cannot prove keyframe backing ownership".into())
    }
    /// Complete architectural state and external backing geometry for direct
    /// comparison. The durable snapshot encoding retains banked registers and
    /// context that plain register reads cannot reconstruct.
    fn state(&self) -> Result<CpuState, String> {
        let saved = self.snapshot(None)?;
        let architecture = saved.export()?;
        let mut backings = self
            .checkpoint_backings()
            .unwrap_or_default()
            .into_iter()
            .map(|(_, bytes)| bytes)
            .collect::<Vec<_>>();
        backings.sort_unstable();
        Ok(CpuState {
            architecture,
            backings,
        })
    }
    /// Logical reservations shared by processors in one physical address space.
    /// Framework architectural adapters join this domain through checked RAM views.
    fn exclusive_domain(&self) -> Option<exclusive::Shared> {
        None
    }
    /// Whether every relevant write reaches the exclusive domain without a
    /// board store observer.
    fn reports_exclusive_writes(&self) -> bool {
        self.exclusive_domain().is_some()
    }
    /// The owner's write hooks only clear reservations in `domain`. A backend
    /// that accepts (returns true) may skip them while no reservation in
    /// `domain` is live, provided its stores reach the hooks again as soon
    /// as one becomes live. `None` restores ordinary hooks.
    fn gate_store_hooks(&self, _domain: Option<exclusive::Shared>) -> Result<bool, String> {
        Ok(false)
    }

    /// Reservation identity of a mapped address, shared by all bus aliases.
    /// Private RAM must use a domain that no bus alias can name.
    fn exclusive_address(
        &self,
        mapped: u64,
        _bytes: usize,
        _access: Access,
    ) -> Result<u64, String> {
        Ok(mapped)
    }
    fn model(&self) -> Model;
    fn features(&self) -> Features;
    fn set_guest_clock(&self, _clock: Clock) -> Result<(), String> {
        Err("backend does not consume a guest-clock anchor".into())
    }
    /// The scheduler supplies `true` only while every peer is parked for
    /// this run. The processor owner clears it when the run ends.
    fn set_window_sole_processor(&self, _sole: bool) {}
    /// Anchor a fixed window. Backends that budget by native time can scale
    /// their progress independently of the board's device clock.
    fn set_window_guest_clock(
        &self,
        clock: Clock,
        _native_time_scale: std::num::NonZeroU64,
    ) -> Result<(), String> {
        self.set_guest_clock(clock)
    }
    /// Serve `device` inside translated code. Returns whether the backend
    /// installed it; one that does not keeps every access on its callbacks.
    fn set_inline_device(&self, _device: InlineDevice) -> Result<bool, String> {
        Ok(false)
    }
    /// The backend uses worker-side MMIO routes to prove isolated poll rounds.
    fn supports_isolated_clocked_polls(&self) -> bool {
        false
    }
    fn supports_projected_device_reads(&self) -> bool {
        false
    }
    fn set_device_read_anchor(&self, _anchor: Option<DeviceReadAnchor>) {}

    /// Move a device domain onto this processor's execution thread. Domain
    /// windows are then served there; the owner reaches the domain through
    /// requests and reads its accumulated report at synchronization points.
    fn owns_domain_thread(&self) -> bool {
        false
    }
    fn adopt_domain(
        &self,
        _service: Box<dyn domain::DomainService>,
        _windows: Vec<domain::DomainWindow>,
        _core: usize,
    ) -> Result<(), String> {
        Err("this processor backend cannot own a device domain".into())
    }
    /// Effects, wakes and position the adopted domain accumulated.
    fn take_domain_report(&self) -> Option<domain::DomainReport> {
        None
    }
    /// Place the adopted domain's clock at this processor position.
    fn set_domain_anchor(&self, _anchor: Option<domain::DomainAnchor>) {}
    /// Run one domain request on the processor thread.
    fn domain_request(&self, _request: Box<dyn Any + Send>) -> Result<Box<dyn Any + Send>, String> {
        Err("this processor backend owns no device domain".into())
    }
    /// Post a domain notice whose reply the owner does not read.
    fn domain_notice(&self, _notice: Box<dyn Any + Send>) -> Result<(), String> {
        Err("this processor backend owns no device domain".into())
    }

    fn set_fast_counters(&self, _counters: Option<FastCounters>) -> Result<(), String> {
        Ok(())
    }
    fn set_interrupt_register_port(
        &self,
        _port: Arc<dyn InterruptRegisterPort>,
    ) -> Result<(), String> {
        Err("CPU worker does not support interrupt-controller registers".into())
    }
    fn set_window_events(
        &self,
        _events: Arc<events::WindowEvents>,
        _core: usize,
    ) -> Result<(), String> {
        Err("CPU worker does not support window events".into())
    }
    fn read_register(&self, register: Register, out: &mut [u8]) -> Result<usize, String>;
    /// Read 4- or 8-byte registers at one stop, in order, as `read_register`
    /// reads each. A backend that serves several in one engine call
    /// overrides it.
    fn read_scalars(&self, registers: &[Register], values: &mut [u64]) -> Result<(), String> {
        if registers.len() != values.len() {
            return Err("register and value counts differ".into());
        }
        for (&register, value) in registers.iter().zip(values) {
            let mut bytes = [0; 8];
            if !matches!(self.read_register(register, &mut bytes)?, 4 | 8) {
                return Err("invalid scalar register width".into());
            }
            *value = u64::from_le_bytes(bytes);
        }
        Ok(())
    }
    fn write_register(&self, register: Register, bytes: &[u8]) -> Result<(), String>;
    fn coprocessor(&self, register: arm::Coprocessor, value: Option<u64>) -> Result<u64, String>;
    fn read_memory(&self, address: u64, bytes: &mut [u8]) -> Result<(), String>;
    /// Translate using this CPU's architectural MMU and access permissions.
    /// Host inspection refuses device accesses, including page-table reads.
    fn translate(&self, address: u64, access: Access) -> Result<u64, String>;
    /// Resolve a store callback to the CPU's physical address exactly once.
    fn store_hook_address(&self, address: u64) -> Result<u64, String> {
        if self.features().physical_store_hooks {
            Ok(address)
        } else {
            self.translate(address, Access::Write)
        }
    }
    /// Read through the architectural MMU with the specified access rights.
    /// This is observational: a range touching MMIO returns an error.
    fn read_virtual(&self, address: u64, access: Access, bytes: &mut [u8]) -> Result<(), String>;
    fn write_memory(&self, address: u64, bytes: &[u8]) -> Result<(), String>;
    /// Notify a write through shared external backing (DMA or a peer backend).
    /// Required for backends with logical exclusive monitors. Prefer
    /// write_memory for host writes; it performs this notification itself.
    fn memory_written(&self, _address: u64, _bytes: usize) -> Result<(), String> {
        Err("backend does not support external memory-write notification".into())
    }
    /// A committed write to physical backing, bypassing CPU-private mappings.
    /// # Safety
    /// `backing` must address `bytes` live bytes of the declared physical RAM,
    /// with execution serialized as for map_backing. The range may be hidden
    /// by private processor RAM and need not be mapped at `physical` on this CPU.
    unsafe fn backing_written(
        &self,
        physical: u64,
        _backing: NonNull<u8>,
        bytes: usize,
    ) -> Result<(), String> {
        if self.features().shared_physical_maps {
            self.memory_written(physical, bytes)?;
        }
        self.invalidate_code(None)
    }
    fn memory_regions(&self) -> Result<Vec<MemoryRegion>, String>;
    /// # Safety
    /// The backing must stay allocated at this address, and guest writes must
    /// be permitted by its Rust ownership, until this mapping is removed or
    /// the backend address space is destroyed. An owning VM can extend that
    /// lifetime beyond its CPUs. Mappings must not race execution/inspection
    /// on any processor sharing the address space. External writers must use
    /// the backend's memory_written notification when it maintains logical
    /// exclusive monitors; stopping CPUs alone does not invalidate a monitor.
    unsafe fn map_backing(
        &self,
        address: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String>;
    /// Permanently freeze an externally owned physical backing view until CPU
    /// destruction. Host writes, ordinary aliases, permission escalation
    /// and restores that could bypass this policy must refuse. Unmapping a
    /// view or replacing it with different backing does not thaw the source. Ordinary read-only
    /// mappings retain their existing privileged host initialization behavior.
    /// # Safety
    /// The allocation must use interior mutability and remain alive until CPU
    /// destruction. All mappings/writers of these bytes must use this contract;
    /// raw pointer writes are forbidden after the first frozen mapping. Mapping
    /// changes on all CPUs sharing the allocation must be serialized.
    unsafe fn map_frozen_backing(
        &self,
        _address: u64,
        _bytes: usize,
        _permissions: u32,
        _backing: NonNull<u8>,
    ) -> Result<(), String> {
        Err("backend does not support frozen backing mappings".into())
    }
    /// Resolve missing physical RAM on first use, before retrying the access.
    /// A pager may be installed once, before execution.
    ///
    /// # Safety
    /// Every mapping returned by the pager must satisfy the lifetime, alias
    /// identity, and serialization requirements of map_physical. Resolution
    /// must not reenter CPU execution or alter existing mappings.
    unsafe fn install_ram_pager(&self, _pager: std::rc::Rc<dyn RamPager>) -> Result<(), String> {
        Err("backend does not support on-demand physical RAM".into())
    }
    /// Map backing with its canonical physical RAM identity. Address aliases
    /// must preserve that identity for code writes and exclusive reservations.
    /// # Safety
    /// The lifetime, ownership and serialization requirements of map_backing
    /// apply. `physical` must identify these same backing bytes on every core.
    unsafe fn map_physical(
        &self,
        address: u64,
        physical: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        if address != physical && self.exclusive_domain().is_some() {
            return Err("backend does not support canonical physical RAM aliases".into());
        }
        unsafe { self.map_backing(address, bytes, permissions, backing) }
    }
    /// Replace an existing external RAM window while retaining private CPU
    /// overlays. All processors sharing the memory must be stopped.
    /// # Safety
    /// The backing and identity requirements of map_physical apply. Both
    /// the old and new backing must remain alive through this transaction.
    unsafe fn replace_physical(
        &self,
        _address: u64,
        _physical: u64,
        _bytes: usize,
        _permissions: u32,
        _backing: NonNull<u8>,
    ) -> Result<(), String> {
        Err("backend does not support physical RAM window replacement".into())
    }
    fn map_zeroed(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String>;
    /// # Safety
    /// Callback data must remain valid until the whole mapping is removed or
    /// the CPU is destroyed. Callbacks must not unwind and must obey the
    /// owner's bounded reentrancy rules. Partial unmaps retain this lifetime.
    unsafe fn map_mmio(&self, address: u64, bytes: usize, callbacks: Mmio) -> Result<(), String>;
    /// Map MMIO with device-published register reads. Other reads and every
    /// write continue through `callbacks`.
    /// # Safety
    /// The callback requirements of `map_mmio` apply. Published reads must
    /// remain valid at every guest-time boundary. Consuming readers must decline
    /// before a read needs owner callbacks, deadlines, DMA or IRQ effects.
    unsafe fn map_mmio_fast(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        _fast_reads: Vec<FastMmioRead>,
    ) -> Result<(), String> {
        unsafe { self.map_mmio(address, bytes, callbacks) }
    }
    /// Map a worker-side route that can decline and use the owner callback.
    ///
    /// # Safety
    /// The callback and publication requirements of `map_mmio_fast` apply.
    unsafe fn map_mmio_shared(
        &self,
        _address: u64,
        _bytes: usize,
        _callbacks: Mmio,
        _fast_reads: Vec<FastMmioRead>,
        _shared: Arc<dyn SharedMmio>,
    ) -> Result<(), String> {
        Err("backend does not support worker-side MMIO".into())
    }
    /// # Safety
    /// The callback requirements of `map_mmio_fast` apply. A successful
    /// projected read may not advance or otherwise change the device or board.
    unsafe fn map_mmio_projected(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
        _project: DeviceReadProjection,
    ) -> Result<(), String> {
        unsafe { self.map_mmio_fast(address, bytes, callbacks, fast_reads) }
    }
    fn unmap(&self, address: u64, bytes: usize) -> Result<(), String>;
    fn protect(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String>;
    fn invalidate_code(&self, range: Option<(u64, u64)>) -> Result<(), String>;
    /// Recheck translated code after backing could have changed without a
    /// write notification. The owner must quiesce all backing writers first.
    fn revalidate_code(&self) -> Result<(), String> {
        self.invalidate_code(None)
    }
    fn run(&self, request: Run) -> Result<Exit, ExecutionError>;
    /// Run until the controller stops the batch, an architectural exit occurs,
    /// or the instruction budget expires. Internal translation and replay
    /// boundaries do not need an observation.
    fn run_mprofile_batch(
        &self,
        _request: Run,
        _observe: &mut MProfileObserver<'_>,
    ) -> Result<Exit, ExecutionError> {
        Err("backend does not support M-profile batches".into())
    }
    fn run_mprofile_batch_with_exits(
        &self,
        _request: Run,
        _observe: &mut MProfileObserver<'_>,
        _exit: &mut MProfileExitObserver<'_>,
    ) -> Result<Exit, ExecutionError> {
        Err("backend does not support M-profile exception handling during a batch".into())
    }
    /// Start a run without waiting for its next callback or completion.
    fn start_run(&self, _request: Run) -> Result<RunToken, ExecutionError> {
        Err(ExecutionError::Backend(
            "backend does not support asynchronous runs".into(),
        ))
    }
    /// Queue a run alongside peers that will enter native execution together.
    fn try_start_window_run(
        &self,
        request: Run,
        _start: Option<Arc<RunStart>>,
    ) -> Result<Option<RunToken>, ExecutionError> {
        self.try_start_run(request)
    }
    /// Whether the worker can enforce nonoverlapping grants of counted instructions.
    fn supports_instruction_grants(&self) -> bool {
        false
    }
    /// Recommended counted grant size for this backend, in guest instructions.
    fn instruction_grant_hint(&self) -> Option<std::num::NonZeroU64> {
        None
    }
    /// Wake a running native backend after the owner publishes a pause.
    fn run_exit_signal(&self) -> Option<Arc<RunExitSignal>> {
        None
    }
    /// Execute an admitted turn on the backend's host thread.
    fn run_with_turn(&self, _request: Run, _turn: RunTurn) -> Result<Exit, ExecutionError> {
        Err("backend does not support shared instruction credit".into())
    }
    /// Start a run whose block admissions honor shared instruction credit.
    fn start_turn(&self, _request: Run, _turn: RunTurn) -> Result<RunToken, ExecutionError> {
        Err("backend does not support shared instruction credit".into())
    }
    fn start_local_mprofile(
        &self,
        _request: Run,
        _controller: Arc<dyn LocalMProfile>,
    ) -> Result<RunToken, ExecutionError> {
        Err("backend does not support a worker-local M-profile controller".into())
    }
    /// Start a batch and return its token before serving observations.
    /// # Safety
    /// Callback data must remain valid on the owner thread through run
    /// completion, including cancellation. The worker must never dereference it.
    unsafe fn start_mprofile_batch(
        &self,
        _request: Run,
        _callback: MProfileBatchCallback,
    ) -> Result<RunToken, ExecutionError> {
        Err("backend does not support asynchronous M-profile batches".into())
    }
    /// Observe one asynchronous run without dispatching pending callbacks.
    fn poll_run(&self, _run: RunToken) -> Result<RunStatus, ExecutionError> {
        Err(ExecutionError::Backend(
            "backend does not support asynchronous runs".into(),
        ))
    }
    /// Attempt to start a run, returning None if peers must first be parked
    /// to install shared execution state.
    fn try_start_run(&self, request: Run) -> Result<Option<RunToken>, ExecutionError> {
        self.start_run(request).map(Some)
    }
    /// Request a pause at the next backend block boundary.
    fn request_pause(&self, _run: RunToken) -> Result<(), ExecutionError> {
        Err(ExecutionError::Backend(
            "backend does not support asynchronous pauses".into(),
        ))
    }
    /// Dispatch exactly one callback parked by [`Cpu::poll_run`].
    fn service_pending_callback(&self, _run: RunToken) -> Result<(), ExecutionError> {
        Err(ExecutionError::Backend(
            "backend does not support owner-serviced callbacks".into(),
        ))
    }
    /// Whether the callback parked by [`Cpu::poll_run`] may be serviced and
    /// its run resumed while peers execute.
    fn pending_callback_runs_beside_peers(&self, _run: RunToken) -> bool {
        false
    }
    /// Whether a run may start while peers execute.
    fn runs_beside_peers(&self) -> bool {
        true
    }
    /// Replace the backing ranges (host address, bytes) whose stores every
    /// processor of the VM reports: a store to one stops its processor
    /// before the store lands, and the owner completes it while all
    /// processors are parked. Every processor must be parked.
    /// # Safety
    /// Each range must be live backing that stays mapped until a later call
    /// replaces it or the backend is destroyed.
    unsafe fn watch_stores_of_peers(&self, _ranges: &[(usize, usize)]) -> Result<(), String> {
        Err("backend cannot watch peer stores".into())
    }
    /// Take the host-address ranges that stores completed since the last
    /// call wrote to, within the ranges `watch_stores_of_peers` set. Ranges
    /// cover whole protection granules, not just the bytes stored.
    fn take_peer_store_hits(&self) -> Vec<(usize, usize)> {
        Vec::new()
    }
    /// Reject one callback parked by [`Cpu::poll_run`] without invoking its
    /// owner callback. This lets a failed cluster barrier drain worker threads
    /// without permitting additional device or memory effects.
    fn cancel_pending_callback(&self, _run: RunToken) -> Result<(), ExecutionError> {
        Err(ExecutionError::Backend(
            "backend does not support callback cancellation".into(),
        ))
    }
    /// Install the owner's shared wakeup before starting asynchronous runs.
    fn set_run_wakeup(&self, _wakeup: RunWakeup) -> Result<(), String> {
        Err("backend does not support asynchronous run wakeups".into())
    }
    /// Lower the current run's total entered-instruction limit, including
    /// entries already measured in that run. Never extends the original cap.
    fn tighten_instruction_limit(&self, _total_entries: u64) -> Result<(), String> {
        Err("backend cannot tighten an active instruction limit".into())
    }
    /// Instructions entered in the current/most recent run, when measured.
    /// None means this run has no backend count; the runtime may maintain its
    /// own count through execution observations. Reading never changes it.
    fn instruction_progress(&self) -> Option<u64> {
        None
    }
    /// Virtual time the current run spent waiting, in entry-equivalent units.
    /// A worker publishes this with its callbacks and completion.
    fn idle_progress(&self) -> u64 {
        0
    }
    fn stop(&self) -> Result<(), String>;
    /// Ask a window worker to stop at its next translated block entry.
    fn stop_after_current_block(&self) -> Result<(), String> {
        Err("CPU does not support stopping after a window block".into())
    }
    /// Recheck M-profile exceptions after the current MMIO instruction.
    fn recheck_mprofile_interrupts_after_access(&self) -> Result<(), String> {
        let progress = self
            .instruction_progress()
            .ok_or("M-profile MMIO progress is unavailable")?;
        self.tighten_instruction_limit(progress)
    }
    /// Explicit isolated-call interception: omit the current instruction entry.
    /// Valid only inside an instruction observer, before any guest effects.
    fn stop_before_instruction(&self) -> Result<(), String> {
        Err("backend cannot intercept an instruction entry".into())
    }
    /// Declared R-profile CP14 identity input, changed only while paused.
    fn rprofile_identity(&self, _value: Option<u32>) -> Result<u32, String> {
        Err("backend has no R-profile identity input".into())
    }
    fn interrupt_pins(&self) -> Option<Arc<InterruptPins>> {
        None
    }
    fn set_interrupt(&self, _line: Interrupt, _asserted: bool) -> Result<(), String> {
        Err("this backend does not expose architectural interrupt inputs".into())
    }
    /// The SCR_EL3.NS input to an AArch64 CPU interface. A backend with
    /// only a Non-secure virtual processor supplies that state directly.
    fn aarch64_scr_ns(&self) -> Result<bool, String> {
        let mut bytes = [0; 8];
        self.read_register(
            Register::Arm64System(arm::SystemRegister::from_encoding(0xf088)),
            &mut bytes,
        )?;
        Ok(u64::from_le_bytes(bytes) & 1 != 0)
    }
    /// Stop each run before the first block entered after the processor
    /// enters or leaves EL3, ahead of interrupt delivery, so the owner can
    /// update inputs that depend on the processor's Security state.
    fn stop_on_el3_transitions(&self) -> Result<(), String> {
        Err("this backend cannot stop on EL3 transitions".into())
    }
    /// `previous` permits sharing immutable private-memory pages between
    /// keyframes. It must belong to this CPU; backends without private RAM
    /// may ignore it. Physical board RAM is captured by the execution owner.
    fn snapshot(&self, previous: Option<&dyn Snapshot>) -> Result<Box<dyn Snapshot>, String>;
    fn restore(&self, snapshot: &dyn Snapshot) -> Result<(), String>;
    /// Decode and validate detached checkpoint data without changing live state.
    /// The returned checkpoint belongs to this CPU and is applied by `restore`.
    fn import_snapshot(&self, _bytes: &[u8]) -> Result<Box<dyn Snapshot>, String> {
        Err("processor cannot import durable snapshots".into())
    }
    /// # Safety
    /// Callback data must remain valid until the hook is removed or the CPU
    /// is destroyed; callbacks must not unwind and must obey the owner's
    /// bounded reentrancy rules.
    unsafe fn install_hook(&self, hook: Hook) -> Result<HookId, String>;

    /// Install the execution owner's instruction-boundary callback. The owner
    /// supplies the run budget and stable window. The callback sees each
    /// instruction that can require owner work inside the window. Guest
    /// observers still see their requested instruction boundaries.
    ///
    /// # Safety
    /// The callback and data must obey the instruction-hook lifetime contract.
    unsafe fn install_scheduler_hook(
        &self,
        callback: unsafe fn(u64, u32, *mut c_void),
        data: *mut c_void,
    ) -> Result<HookId, String> {
        unsafe {
            self.install_hook(Hook::Instruction {
                callback,
                data,
                range: HookRange::All,
            })
        }
    }
    /// Install a mapped memory boundary that ends translated blocks before
    /// the selected accesses. Backends with native restart-only hooks can
    /// avoid a host callback; other backends use an inert memory hook.
    fn install_memory_restart_boundary(&self, range: HookRange) -> Result<HookId, String> {
        unsafe {
            self.install_hook(Hook::Memory {
                callback: memory_restart_boundary_noop,
                data: std::ptr::null_mut(),
                read: true,
                write: true,
                range,
            })
        }
    }
    fn remove_hook(&self, hook: HookId) -> Result<(), String>;
    /// Install one observer group without running the processor between hooks.
    /// On failure, remove the observers already installed by this call.
    ///
    /// # Safety
    /// Every callback context must satisfy install_hook's lifetime contract.
    unsafe fn install_hooks(&self, hooks: &[Hook]) -> Result<Vec<HookId>, String> {
        let mut installed = Vec::with_capacity(hooks.len());
        for &hook in hooks {
            match unsafe { self.install_hook(hook) } {
                Ok(id) => installed.push(id),
                Err(error) => {
                    self.remove_hooks(&installed)?;
                    return Err(error);
                }
            }
        }
        Ok(installed)
    }
    /// Retire an observer group before its callback contexts are released.
    fn remove_hooks(&self, hooks: &[HookId]) -> Result<(), String> {
        for &hook in hooks {
            self.remove_hook(hook)?;
        }
        Ok(())
    }
    /// # Safety
    /// The callback context must outlive installation, as for install_hook.
    unsafe fn translation_hooks(&self, hooks: Option<TranslationHooks>) -> Result<(), String>;
    /// Report each store that covers bytes a translation was made from, with
    /// the physical first byte and width, before that translation is retired.
    /// None removes the observer. A store on a code page that covers no
    /// translated byte never reports.
    ///
    /// # Safety
    /// The callback context must outlive installation, as for install_hook.
    unsafe fn observe_code_stores(
        &self,
        _callback: Option<unsafe fn(*mut c_void, u64, usize)>,
        _data: *mut c_void,
    ) -> Result<(), String> {
        Err("CPU backend has no code-store observer".into())
    }
    fn retry_block(&self, instructions: u32) -> Result<(), String>;
    fn request_restart(&self) -> Result<(), String>;
    fn accounting(&self) -> Option<NonNull<BlockAccounting>>;
    /// Returns the extended accounting record only when the backend reports
    /// `thumb_block_accounting`.
    fn thumb_accounting(&self) -> Option<NonNull<ThumbBlockAccounting>> {
        None
    }
    /// Returns the recovery extension only when the backend reports
    /// `thumb_block_recovery`.
    fn thumb_recovery_accounting(&self) -> Option<NonNull<ThumbBlockRecoveryAccounting>> {
        None
    }
    /// # Safety
    /// The bitmap is writable and covers every backing page; both buffers
    /// outlive observation and are accessed only under the owner's CPU rules.
    unsafe fn observe_backings(&self, ranges: &[BackingObserver]) -> Result<(), String>;
    fn watch_stores(&self, address: u64, bytes: u64) -> Result<(), String>;
    fn hook_watched(&self, hook: HookId, watched: bool) -> Result<(), String>;
    fn precise_store_pc(&self, on: bool) -> Result<(), String>;
    fn exit_counters(&self) -> Result<std::collections::BTreeMap<&'static str, u64>, String>;
}

/// Directly comparable processor state. Identity and allocation order are not
/// part of it; the durable architecture encoding and backing sizes are.
#[derive(Clone, Debug, PartialEq)]
pub struct CpuState {
    pub architecture: Vec<u8>,
    pub backings: Vec<usize>,
}

#[cfg(test)]
mod fast_mmio_read_tests {
    use super::*;

    #[test]
    fn halfword_snapshots_require_the_declared_width_and_policy() {
        let value = Arc::new(AtomicU16::new(0x1234));
        let read = FastMmioRead::atomic_u16(2, value.clone());
        assert_eq!(read.read(2, 2), Some(0x1234));
        assert_eq!(read.read_at(2, 2, None), None);
        read.set_enabled(true);
        for size in [1, 4] {
            assert_eq!(read.read_at(2, size, None), None);
        }
        assert_eq!(read.read_at(0, 2, None), None);
        value.store(0xabcd, Ordering::Release);
        assert_eq!(read.read_at(2, 2, None), Some(0xabcd));
    }

    #[test]
    fn consuming_reads_never_run_for_inspection_disabled_policies_or_other_widths() {
        let consumed = Arc::new(AtomicU32::new(0));
        let count = consumed.clone();
        let read = FastMmioRead::consuming_u32(
            0x20,
            Arc::new(move || Some(count.fetch_add(1, Ordering::Relaxed))),
        );
        assert_eq!(read.read(0x20, 4), None);
        assert_eq!(read.read_at(0x20, 4, None), None);
        read.set_enabled(true);
        assert_eq!(read.read_at(0x20, 2, None), None);
        assert_eq!(read.read_at(0x21, 4, None), None);
        assert_eq!(read.read_at(0x20, 4, None), Some(0));
        assert_eq!(read.read(0x20, 4), None);
        read.set_enabled(false);
        assert_eq!(read.read_at(0x20, 4, None), None);
        assert_eq!(consumed.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn clocked_reads_are_not_constant_loop_inputs_and_decline_past_validity() {
        let read = FastMmioRead::clocked_u32(
            0x20,
            Arc::new(|tick| (tick < 20).then_some((tick as u32, tick + 1))),
        );
        assert_eq!(read.read(0x20, 4), None);
        assert_eq!(read.read_at(0x20, 4, Some(19)), None);
        read.set_enabled(true);
        assert_eq!(read.read(0x20, 4), None);
        assert_eq!(read.read_at(0x20, 4, None), None);
        assert_eq!(read.read_at(0x20, 4, Some(19)), Some(19));
        assert_eq!(read.read_at(0x20, 4, Some(20)), None);
        assert_eq!(read.read_at(0x21, 4, Some(19)), None);
        assert_eq!(read.read_at(0x20, 2, Some(19)), None);
    }

    #[test]
    fn atomic_snapshots_remain_constant_inputs_for_exact_loop_proofs() {
        let value = Arc::new(AtomicU32::new(7));
        let read = FastMmioRead::atomic_u32(0x30, value);
        assert_eq!(read.read(0x30, 4), Some(7));
        assert_eq!(read.read_at(0x30, 4, None), None);
        read.set_enabled(true);
        assert_eq!(read.read_at(0x30, 4, None), Some(7));
    }
}
