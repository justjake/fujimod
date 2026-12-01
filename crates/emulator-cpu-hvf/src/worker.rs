//! A vCPU never leaves its owning thread. Callbacks execute on the Cpu owner;
//! while paused for one, this worker serves register/snapshot/stop RPCs.
use super::{NativeExit, ffi, machine::Machine};
use fujimod_emulator_cpu::{arm64::TranslationState, *};
use std::num::NonZeroU64;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
mod portable;
mod wall_budget;

/// Two loaded registers, optional base writeback, and the next PC.
pub type MmioUpdates = arrayvec::ArrayVec<(Register, u64), 4>;

pub enum Op {
    Read(Register),
    Write(Register, Vec<u8>),
    Translate(u64, Access),
    Snapshot,
    Restore(Box<Registers>),
    Interrupt(Interrupt, bool),
    Run(Run, ExecutionPolicy, bool, Option<Arc<NativeCohort>>),
    RunToNativeExit,
    StepCodeWrite,
    Resume(bool),
    /// Resume an ordered synchronous run without waiting for a separate ack.
    RunResume(bool),
    /// Retire a parked guest MMIO access: write these registers (loaded
    /// values, base writeback and the next PC), then continue the run.
    CompleteMmio(MmioUpdates),
    /// Complete MMIO in an ordered synchronous run; failures reach Event::Done.
    RunCompleteMmio(MmioUpdates),
    /// Device-published reads this vCPU may serve without its owner.
    FastWindows(Vec<FastWindow>),
    Shutdown,
}
/// One readable MMIO window with device-published reads. `offset` maps a
/// physical address to the callback offset space, as in the owner's window.
#[derive(Clone)]
pub struct FastWindow {
    pub base: u64,
    pub end: u64,
    pub offset: u64,
    /// Sorted by register offset, preserving declaration order within an offset.
    pub reads: Arc<[FastMmioRead]>,
    pub permissions: u32,
    pub shared: Option<Arc<dyn SharedMmio>>,
}
impl FastWindow {
    fn published_read(
        &self,
        offset: u64,
        size: u32,
        tick: Option<u64>,
    ) -> Option<(u64, Option<u64>)> {
        let first = self
            .reads
            .partition_point(|read| read.register_offset < offset);
        self.reads[first..]
            .iter()
            .take_while(|read| read.register_offset == offset)
            .find_map(|read| read.held_at(offset, size, tick))
    }
}
/// One decoded transfer of a trapped load/store, translated on the vCPU
/// thread. `ram` marks a transfer that touches mapped RAM; the owner then
/// returns the trap to the framework as before.
pub struct MmioTransfer {
    pub physical: u64,
    pub size: u8,
    pub register: u8,
    pub signed: bool,
    pub wide: bool,
    pub ram: bool,
    /// The store data register's value; zero for loads and XZR.
    pub store: u64,
}
/// A data abort decoded where the vCPU lives. `transfers` holds every
/// transfer prepared in order; `failure` is the error that stopped
/// preparation after them (fetch, decode, translation or register read).
pub struct MmioAccess {
    pub pc: u64,
    pub load: bool,
    pub simd: bool,
    pub transfers: arrayvec::ArrayVec<MmioTransfer, 2>,
    pub writeback: Option<(u8, u64)>,
    pub failure: Option<ExecutionError>,
    /// A data cache clean by address (`arm64::is_data_cache_clean_by_va`); it has no
    /// transfers.
    pub cache_clean: bool,
}
impl MmioTransfer {
    /// The architectural register value of a loaded device word.
    pub fn loaded(&self, raw: u64) -> u64 {
        let bits = u32::from(self.size) * 8;
        let mut value = raw & (u64::MAX >> (64 - bits));
        if self.signed {
            let shift = 64 - bits;
            value = ((value << shift) as i64 >> shift) as u64;
        }
        if !self.wide {
            value &= u32::MAX as u64;
        }
        value
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IsvMmio {
    physical: u64,
    size: u8,
    register: u8,
    load: bool,
    signed: bool,
    wide: bool,
}

impl IsvMmio {
    fn transfer(self) -> MmioTransfer {
        MmioTransfer {
            physical: self.physical,
            size: self.size,
            register: self.register,
            signed: self.signed,
            wide: self.wide,
            ram: false,
            store: 0,
        }
    }
}

/// Use the ISS only when the stage-2 data abort describes a scalar transfer
/// and HVF supplied the faulting IPA. The instruction decoder handles the
/// remaining cases, including writeback, pair, SIMD, and cache maintenance.
fn decode_mmio_from_esr(trap: &Trap) -> Option<IsvMmio> {
    let syndrome = trap.syndrome;
    const ISV: u64 = 1 << 24;
    const FNV_EA_CM_S1PTW: u64 = 0xf << 7;
    if syndrome >> 26 != 0x24
        || syndrome & ISV == 0
        || syndrome & FNV_EA_CM_S1PTW != 0
        || !(0x04..=0x0f).contains(&(syndrome & 0x3f))
    {
        return None;
    }
    let size = 1u8 << ((syndrome >> 22) & 3);
    let load = syndrome & (1 << 6) == 0;
    let signed = syndrome & (1 << 21) != 0;
    let wide = syndrome & (1 << 15) != 0;
    if (trap.physical_address & 0xfff) + u64::from(size) > 0x1000
        || (size == 8 && (!wide || signed))
        || (size < 8 && !signed && wide)
        || (signed && (!load || (size == 4 && !wide)))
    {
        return None;
    }
    Some(IsvMmio {
        physical: trap.physical_address,
        size,
        register: ((syndrome >> 16) & 0x1f) as u8,
        load,
        signed,
        wide,
    })
}

fn fast_counter_read(
    syndrome: u64,
    clock: Clock,
    progress: u64,
    counters: FastCounters,
) -> Option<(u32, u64)> {
    if syndrome >> 26 != 0x18 || syndrome & 1 == 0 {
        return None;
    }
    let register = arm::SystemRegister::from_trap_syndrome(syndrome)
        .encoding()
        .ok()?;
    let now = || clock.after(progress).ok().map(|clock| clock.now);
    let value = match register {
        0xdf00 => counters.counter_hz,
        0xdf01 => {
            architectural_counter_count(now()?, counters.counter_hz, counters.ticks_per_second)
                .ok()?
        }
        0xdce8 => counters.pmu_raw(now()?).ok()? as u64,
        _ => return None,
    };
    Some((((syndrome >> 5) & 31) as u32, value))
}

pub fn base_register(r: u8) -> Register {
    if r == 31 {
        Register::Sp
    } else {
        Register::X(r)
    }
}
pub enum Value {
    Empty,
    Bytes(Vec<u8>),
    Address(u64),
    Registers(Box<Registers>),
    NativeExit(NativeExit),
    CodeWriteStep(Option<Trap>),
}
pub enum Event {
    Before(u64),
    /// Any other architectural trap; the worker returns it from the run.
    Trap,
    /// A data abort with its instruction already decoded by the worker.
    Mmio(Trap, MmioAccess),
    CodeWrite(Trap),
    CodeWritten {
        address: u64,
        size: usize,
    },
    Done(Result<Exit, ExecutionError>),
}
#[derive(Clone)]
pub struct Registers {
    core: [u64; 35],
    vectors: [[u8; 16]; 32],
    system: Vec<(u16, u64)>,
    interrupts: [bool; 2],
    exclusive: fujimod_emulator_cpu::exclusive::Saved,
}
// Architecturally writable EL1 state. Excludes device/GIC acknowledgments,
// read-only feature registers and the backend's debug instrumentation.
const SYSTEM: &[u16] = &[
    0xc080, 0xc082, 0xc100, 0xc101, 0xc102, 0xc200, 0xc201, 0xc208, 0xc288, 0xc289, 0xc290, 0xc300,
    0xc3a0, 0xc510, 0xc518, 0xc600, 0xc681, 0xc684, 0xc708, 0xd000, 0xde82, 0xde83, 0xe208,
];
/// A Mach scheduling policy owned by the vCPU thread. Multicast peers
/// need overlapping host execution to make progress through shared memory.
struct RealtimeCohortWorker(u32);

impl RealtimeCohortWorker {
    fn enter(timebase: ffi::MachTimebaseInfo) -> Option<Self> {
        let thread = unsafe { ffi::pthread_mach_thread_np(ffi::pthread_self()) };
        // Reserve one native window with room for its entry and exit work.
        let computation = u32::try_from(mach_deadline(0, 200_000, timebase)).ok()?;
        let constraint = u32::try_from(mach_deadline(0, 300_000, timebase)).ok()?;
        let policy = ffi::MachTimeConstraintPolicy {
            period: 0,
            computation,
            constraint,
            preemptible: 1,
        };
        let status = unsafe {
            ffi::thread_policy_set(
                thread,
                ffi::THREAD_TIME_CONSTRAINT_POLICY,
                std::ptr::from_ref(&policy).cast(),
                (size_of::<ffi::MachTimeConstraintPolicy>() / size_of::<std::ffi::c_int>()) as u32,
            )
        };
        if status != 0 {
            return None;
        }
        Some(Self(thread))
    }
}

impl Drop for RealtimeCohortWorker {
    fn drop(&mut self) {
        unsafe {
            ffi::thread_policy_set(self.0, ffi::THREAD_STANDARD_POLICY, std::ptr::null(), 0);
            // The time-constraint policy clears the thread's QoS class.
            ffi::pthread_set_qos_class_self_np(ffi::QOS_CLASS_USER_INTERACTIVE, 0);
        }
    }
}

pub struct NativeCohort {
    pub start: Arc<RunStart>,
    members: Mutex<Vec<u64>>,
    reservation_unavailable: AtomicBool,
}

impl NativeCohort {
    pub fn new(start: Arc<RunStart>) -> Self {
        Self {
            start,
            members: Mutex::new(Vec::new()),
            reservation_unavailable: AtomicBool::new(false),
        }
    }

    pub fn add(&self, cpu: u64) {
        self.members.lock().unwrap().push(cpu);
    }

    fn close(&self) -> Result<(), String> {
        if self.start.close() {
            let members = self.members.lock().unwrap();
            unsafe {
                ffi::check(
                    ffi::hv_vcpus_exit(members.as_ptr(), members.len() as u32),
                    "close vCPU cohort",
                )?;
            }
        }
        Ok(())
    }
}

pub struct Shared {
    pub(super) execution_counters: Option<ExecutionCounters>,
    pub stop: AtomicBool,
    pub native_active: AtomicBool,
    pub deadline: AtomicBool,
    pub progress: AtomicU64,
    pub window_probe_finished_ns: AtomicU64,
    pub window_probe_queued_ns: AtomicU64,
    pub window_probe_first_io_ns: AtomicU64,
    interactive_time_scale_override: Option<u64>,
    pub limit: AtomicU64,
    /// Wall time the timer thread waits before it interrupts the vCPU again. The
    /// worker shrinks it to the execution budget still left after a preemption.
    pub wake_limit_ns: AtomicU64,
    pub measured: AtomicBool,
    pub budget_active: AtomicBool,
    pub budget_start_ticks: AtomicU64,
    pub budget_generation: AtomicU64,
    pub budget_shutdown: AtomicBool,
    pub budget_timer_kqueue: AtomicI32,
    pub budget_lock: Mutex<Option<Arc<NativeCohort>>>,
    /// The owner's guest-clock anchor for the next run. Interactive runs
    /// evaluate clocked device reads at anchor + executed time.
    pub guest_clock: Mutex<Option<(Clock, NonZeroU64)>>,
    pub fast_counters: Mutex<Option<FastCounters>>,
    pub interrupt_pins: Arc<InterruptPins>,
    pub interrupt_registers: std::sync::OnceLock<Arc<dyn InterruptRegisterPort>>,
    /// PC and PSTATE as the worker hands control to its owner: before each
    /// event, run completion and command reply. They stay exact until the
    /// owner lets the vCPU execute again, so the owner reads them without a
    /// worker round trip. `parked_valid` is false when publishing failed.
    pub parked_pc: AtomicU64,
    pub parked_pstate: AtomicU64,
    pub parked_valid: AtomicBool,
    run_wakeup: Mutex<Option<RunWakeup>>,
}
#[derive(Clone, Copy)]
enum FixedStage {
    CommandWake,
    IndependentEntrySetup,
    CohortEntrySetup,
    BudgetArm,
    TimerProgram,
    VcpuKick,
    CohortClose,
}

const FIXED_NAMES: [(&str, &str); 7] = [
    ("command_wake_ns", "command_wake_count"),
    (
        "independent_entry_setup_ns",
        "independent_entry_setup_count",
    ),
    ("cohort_entry_setup_ns", "cohort_entry_setup_count"),
    ("budget_arm_ns", "budget_arm_count"),
    ("timer_program_ns", "timer_program_count"),
    ("vcpu_kick_ns", "vcpu_kick_count"),
    ("cohort_close_ns", "cohort_close_count"),
];

impl Shared {
    fn fixed_started(&self) -> Option<u64> {
        (window_probe_enabled() && self.execution_counters.is_some()).then(window_probe_ns)
    }

    fn record_fixed(&self, stage: FixedStage, started: Option<u64>) {
        if let Some(started) = started
            && let Some(counters) = &self.execution_counters
        {
            counters.fixed_ns[stage as usize]
                .fetch_add(window_probe_ns().saturating_sub(started), Ordering::Relaxed);
            counters.fixed_count[stage as usize].fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub(super) struct ExecutionCounters {
    exit_reasons: [AtomicU64; 4],
    exception_classes: [AtomicU64; 64],
    elapsed_ns: AtomicU64,
    fixed_ns: [AtomicU64; 7],
    fixed_count: [AtomicU64; 7],
}
macro_rules! exception_class_counter_names {
    ($($ec:literal),+ $(,)?) => {
        [$(concat!("hv_vcpu_run_exit_reason_1_esr_ec_", stringify!($ec))),+]
    };
}
pub(super) const EXCEPTION_CLASS_COUNTER_NAMES: [&str; 64] = exception_class_counter_names![
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
    0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f,
    0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f,
];
impl Default for ExecutionCounters {
    fn default() -> Self {
        Self {
            exit_reasons: std::array::from_fn(|_| AtomicU64::new(0)),
            exception_classes: std::array::from_fn(|_| AtomicU64::new(0)),
            elapsed_ns: AtomicU64::new(0),
            fixed_ns: Default::default(),
            fixed_count: Default::default(),
        }
    }
}
impl ExecutionCounters {
    fn record_exit(&self, reason: u32, exception_class: Option<u8>) {
        let index = match reason {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 3,
        };
        self.exit_reasons[index].fetch_add(1, Ordering::Relaxed);
        if let Some(ec) = exception_class {
            self.exception_classes[usize::from(ec)].fetch_add(1, Ordering::Relaxed);
        }
    }
    pub(super) fn exit_reason(&self, index: usize) -> u64 {
        self.exit_reasons[index].load(Ordering::Relaxed)
    }
    pub(super) fn exception_class(&self, ec: usize) -> u64 {
        self.exception_classes[ec].load(Ordering::Relaxed)
    }
    pub(super) fn fixed_cost(&self, output: &mut std::collections::BTreeMap<&'static str, u64>) {
        if window_probe_enabled() {
            for (index, &(time, count)) in FIXED_NAMES.iter().enumerate() {
                output.insert(time, self.fixed_ns[index].load(Ordering::Relaxed));
                output.insert(count, self.fixed_count[index].load(Ordering::Relaxed));
            }
        }
    }

    pub(super) fn elapsed_ns(&self) -> u64 {
        self.elapsed_ns.load(Ordering::Relaxed)
    }
}
impl Default for Shared {
    fn default() -> Self {
        Self {
            execution_counters: std::env::var_os("FUJIMOD_EXECUTION_COUNTERS")
                .is_some()
                .then(ExecutionCounters::default),
            stop: AtomicBool::new(false),
            native_active: AtomicBool::new(false),
            deadline: AtomicBool::new(false),
            progress: AtomicU64::new(0),
            window_probe_finished_ns: AtomicU64::new(0),
            window_probe_queued_ns: AtomicU64::new(0),
            window_probe_first_io_ns: AtomicU64::new(0),
            interactive_time_scale_override: std::env::var("FUJIMOD_HVF_TIME_SCALE")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .map(|scale| scale.clamp(1, 16)),
            limit: AtomicU64::new(u64::MAX),
            wake_limit_ns: AtomicU64::new(u64::MAX),
            measured: AtomicBool::new(false),
            budget_active: AtomicBool::new(false),
            budget_start_ticks: AtomicU64::new(0),
            budget_generation: AtomicU64::new(0),
            budget_shutdown: AtomicBool::new(false),
            budget_timer_kqueue: AtomicI32::new(-1),
            budget_lock: Mutex::new(None),
            guest_clock: Mutex::new(None),
            fast_counters: Mutex::new(None),
            interrupt_pins: Arc::default(),
            interrupt_registers: std::sync::OnceLock::new(),
            parked_pc: AtomicU64::new(0),
            parked_pstate: AtomicU64::new(0),
            parked_valid: AtomicBool::new(false),
            run_wakeup: Mutex::new(None),
        }
    }
}
impl Shared {
    pub fn notify_budget_change(&self) -> Result<(), String> {
        let queue = self.budget_timer_kqueue.load(Ordering::Acquire);
        if queue < 0 {
            return Err("HVF budget timer kqueue is unavailable".into());
        }
        // EV_CLEAR keeps a trigger pending even if the timer thread has not
        // started waiting in kevent yet.
        let trigger = ffi::Kevent {
            ident: BUDGET_USER_IDENT,
            filter: ffi::EVFILT_USER,
            flags: 0,
            fflags: ffi::NOTE_TRIGGER,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        submit_kqueue_change(queue, &trigger)
    }

    pub fn set_run_wakeup(&self, wakeup: RunWakeup) {
        *self
            .run_wakeup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(wakeup);
    }

    fn notify_run_wakeup(&self) {
        if let Some(wakeup) = self
            .run_wakeup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            wakeup.notify();
        }
    }
}

/// One high-priority deadline timer for the lifetime of a vCPU core.
pub struct BudgetTimer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl BudgetTimer {
    pub fn new(cpu: u64, shared: Arc<Shared>) -> Result<Self, String> {
        let (ready_tx, ready_rx) = mpsc::channel();
        let timer_shared = shared.clone();
        let thread = thread::Builder::new()
            .name("camera-hvf-budget".into())
            .spawn(move || budget_timer(cpu, timer_shared, ready_tx))
            .map_err(|error| error.to_string())?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                shared,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(error) => {
                let _ = thread.join();
                Err(error.to_string())
            }
        }
    }
}

impl Drop for BudgetTimer {
    fn drop(&mut self) {
        self.shared.budget_shutdown.store(true, Ordering::Release);
        self.shared.budget_generation.fetch_add(1, Ordering::AcqRel);
        let _ = self.shared.notify_budget_change();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Marks one active interactive run for the persistent timer thread.
pub struct BudgetRun(Arc<Shared>);

impl BudgetRun {
    fn start(
        shared: Arc<Shared>,
        scale: u64,
        cohort: Option<Arc<NativeCohort>>,
    ) -> Result<Self, String> {
        {
            let mut active_cohort = shared
                .budget_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if shared.budget_shutdown.load(Ordering::Acquire)
                || shared.budget_timer_kqueue.load(Ordering::Acquire) < 0
            {
                return Err("HVF budget timer stopped".into());
            }
            shared
                .budget_start_ticks
                .store(unsafe { ffi::mach_absolute_time() }, Ordering::Release);
            shared.wake_limit_ns.store(
                guest_to_host_wait_ns(shared.limit.load(Ordering::Acquire), scale),
                Ordering::Release,
            );
            *active_cohort = cohort;
            shared.budget_active.store(true, Ordering::Release);
            shared.budget_generation.fetch_add(1, Ordering::AcqRel);
        }
        let notify_started = shared.fixed_started();
        let notified = shared.notify_budget_change();
        shared.record_fixed(FixedStage::BudgetArm, notify_started);
        if let Err(error) = notified {
            let _guard = shared
                .budget_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            shared.budget_active.store(false, Ordering::Release);
            shared.budget_generation.fetch_add(1, Ordering::AcqRel);
            return Err(error);
        }
        Ok(Self(shared))
    }
}

impl Drop for BudgetRun {
    fn drop(&mut self) {
        let mut cohort = self
            .0
            .budget_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // An expiry for this generation is now harmless. The next run or
        // shutdown wakes the timer to replace or remove any pending event.
        self.0.budget_active.store(false, Ordering::Release);
        self.0.budget_generation.fetch_add(1, Ordering::AcqRel);
        *cohort = None;
    }
}

fn budget_timer(cpu: u64, shared: Arc<Shared>, ready: mpsc::Sender<Result<(), String>>) {
    let qos = unsafe { ffi::pthread_set_qos_class_self_np(ffi::QOS_CLASS_USER_INTERACTIVE, 0) };
    if qos != 0 {
        let _ = ready.send(Err(format!("set HVF budget timer QoS: {qos}")));
        return;
    }

    let mut timebase = ffi::MachTimebaseInfo::default();
    let result = unsafe { ffi::mach_timebase_info(&mut timebase) };
    if result != 0 || timebase.numer == 0 || timebase.denom == 0 {
        let error = format!("read Mach timebase: {result}");
        let _ = ready.send(Err(error));
        return;
    }

    let queue = unsafe { ffi::kqueue() };
    if queue < 0 {
        let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
        return;
    }
    let user_filter = ffi::Kevent {
        ident: BUDGET_USER_IDENT,
        filter: ffi::EVFILT_USER,
        flags: ffi::EV_ADD | ffi::EV_CLEAR,
        fflags: 0,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    if let Err(error) = submit_kqueue_change(queue, &user_filter) {
        unsafe {
            let _ = ffi::close(queue);
        }
        let _ = ready.send(Err(error));
        return;
    }

    shared.budget_timer_kqueue.store(queue, Ordering::Release);
    if ready.send(Ok(())).is_err() {
        shared.budget_timer_kqueue.store(-1, Ordering::Release);
        unsafe {
            let _ = ffi::close(queue);
        }
        return;
    }

    let mut armed_generation = None;
    let mut fired_generation = None;
    loop {
        let (active, generation, limit_ns, start_ticks, deadline_reached, shutting_down) = {
            let _guard = shared
                .budget_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                shared.budget_active.load(Ordering::Acquire),
                shared.budget_generation.load(Ordering::Acquire),
                shared.wake_limit_ns.load(Ordering::Acquire),
                shared.budget_start_ticks.load(Ordering::Acquire),
                shared.deadline.load(Ordering::Acquire),
                shared.budget_shutdown.load(Ordering::Acquire),
            )
        };
        if shutting_down {
            break;
        }

        if let Some(armed) = armed_generation
            && (!active || armed != generation)
        {
            let delete = ffi::Kevent {
                ident: armed,
                filter: ffi::EVFILT_TIMER,
                flags: ffi::EV_DELETE,
                fflags: 0,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            let _ = submit_kqueue_change(queue, &delete);
            armed_generation = None;
        }

        if active
            && !deadline_reached
            && limit_ns != u64::MAX
            && armed_generation != Some(generation)
            && fired_generation != Some(generation)
        {
            // The generation in ident makes an already-queued old expiry stale.
            let timer = ffi::Kevent {
                ident: generation,
                filter: ffi::EVFILT_TIMER,
                flags: ffi::EV_ADD | ffi::EV_ENABLE | ffi::EV_ONESHOT,
                // A core can stay inside HVF through a whole budget without
                // an exit. Timer coalescing lets it overrun and holds up the
                // other workers at the window boundary.
                fflags: ffi::NOTE_MACHTIME | ffi::NOTE_ABSOLUTE | ffi::NOTE_CRITICAL,
                data: mach_deadline(start_ticks, limit_ns, timebase).min(i64::MAX as u64) as i64,
                udata: std::ptr::null_mut(),
            };
            let program_started = shared.fixed_started();
            let programmed = submit_kqueue_change(queue, &timer);
            shared.record_fixed(FixedStage::TimerProgram, program_started);
            if programmed.is_err() {
                shared.budget_shutdown.store(true, Ordering::Release);
                if active {
                    shared.deadline.store(true, Ordering::Release);
                    unsafe {
                        let _ = ffi::hv_vcpus_exit(&cpu, 1);
                    }
                }
                break;
            }
            armed_generation = Some(generation);
        }

        let mut events = [ffi::Kevent::default(); 2];
        let count = unsafe {
            ffi::kevent(
                queue,
                std::ptr::null(),
                0,
                events.as_mut_ptr(),
                events.len() as i32,
                std::ptr::null(),
            )
        };
        if count < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            shared.budget_shutdown.store(true, Ordering::Release);
            if shared.budget_active.load(Ordering::Acquire) {
                shared.deadline.store(true, Ordering::Release);
                unsafe {
                    let _ = ffi::hv_vcpus_exit(&cpu, 1);
                }
            }
            break;
        }
        if shared.budget_shutdown.load(Ordering::Acquire) {
            break;
        }

        let ready_events = &events[..count as usize];
        if let Some(event) = ready_events
            .iter()
            .find(|event| event.filter == ffi::EVFILT_TIMER)
        {
            let fired = event.ident;
            if armed_generation == Some(fired) {
                armed_generation = None;
                fired_generation = Some(fired);
            }
            let cohort = shared
                .budget_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !shared.budget_shutdown.load(Ordering::Acquire)
                && shared.budget_active.load(Ordering::Acquire)
                && shared.budget_generation.load(Ordering::Acquire) == fired
                && !shared.deadline.load(Ordering::Acquire)
            {
                shared.deadline.store(true, Ordering::Release);
                let kick_started = shared.fixed_started();
                if let Some(cohort) = &*cohort {
                    let _ = cohort.close();
                    shared.record_fixed(FixedStage::CohortClose, kick_started);
                } else {
                    unsafe {
                        let _ = ffi::hv_vcpus_exit(&cpu, 1);
                    }
                    shared.record_fixed(FixedStage::VcpuKick, kick_started);
                }
            }
        } else if ready_events
            .iter()
            .any(|event| event.filter == ffi::EVFILT_USER && event.ident == BUDGET_USER_IDENT)
        {
            continue;
        }
    }

    if let Some(armed) = armed_generation {
        let delete = ffi::Kevent {
            ident: armed,
            filter: ffi::EVFILT_TIMER,
            flags: ffi::EV_DELETE,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let _ = submit_kqueue_change(queue, &delete);
    }
    shared.budget_timer_kqueue.store(-1, Ordering::Release);
    unsafe {
        let _ = ffi::close(queue);
    }
}

fn submit_kqueue_change(queue: i32, event: &ffi::Kevent) -> Result<(), String> {
    loop {
        let result =
            unsafe { ffi::kevent(queue, event, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if result >= 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error.to_string());
        }
    }
}

const BUDGET_USER_IDENT: u64 = 0;

fn mach_nanoseconds(ticks: u64, timebase: ffi::MachTimebaseInfo) -> u64 {
    let ns = u128::from(ticks) * u128::from(timebase.numer) / u128::from(timebase.denom);
    ns.min(u128::from(u64::MAX)) as u64
}
fn mach_deadline(start: u64, limit_ns: u64, timebase: ffi::MachTimebaseInfo) -> u64 {
    let numerator = u128::from(limit_ns) * u128::from(timebase.denom);
    let ticks = numerator.div_ceil(u128::from(timebase.numer));
    start.saturating_add(ticks.min(u128::from(u64::MAX)) as u64)
}
fn host_to_guest_ns(host_ns: u64, scale: u64) -> u64 {
    host_ns.saturating_mul(scale.max(1))
}

fn guest_to_host_wait_ns(guest_ns: u64, scale: u64) -> u64 {
    if guest_ns == u64::MAX {
        u64::MAX
    } else {
        guest_ns.div_ceil(scale.max(1)).max(1)
    }
}

const LOOP_STAGES: [&str; 7] = [
    "prepare_entry",
    "native_entry",
    "account_progress",
    "other_exit",
    "published_read",
    "window_access",
    "owner_callback",
];
struct LoopProfile {
    random: u64,
    samples: [(u64, u128); LOOP_STAGES.len()],
}
impl LoopProfile {
    fn sample(&mut self) -> Option<Instant> {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random & 127 == 0).then(Instant::now)
    }
    fn add(&mut self, stage: usize, elapsed: Duration) {
        let (count, ns) = &mut self.samples[stage];
        *count += 1;
        *ns += elapsed.as_nanos();
    }
    fn section(&mut self, stage: usize, stamp: &mut Option<Instant>) {
        if let Some(start) = stamp {
            let now = Instant::now();
            self.add(stage, now - *start);
            *start = now;
        }
    }
}

struct Processor {
    cpu: u64,
    wall_budget: Option<wall_budget::Profile>,
    monitor: fujimod_emulator_cpu::exclusive::Owner,
    exit: *const ffi::Exit,
    vm: Arc<Machine>,
    shared: Arc<Shared>,
    interrupts: [bool; 2],
    fast_windows: Vec<FastWindow>,
    timebase: ffi::MachTimebaseInfo,
    cohort_reservation: Option<RealtimeCohortWorker>,
    /// Upper bound on the count a guest could have read in a previous run.
    virtual_counter_floor: u64,
    reply: mpsc::SyncSender<Result<Value, String>>,
    /// Host-only diagnostic: with `FUJIMOD_ACCESS_HISTOGRAM` set, device
    /// reads served in place, by physical address and PC.
    fast_read_histogram: std::cell::RefCell<Option<std::collections::HashMap<(u64, u64), u64>>>,
    loop_profile: Option<LoopProfile>,
    /// Poll rounds of an interactive run (`PollRound`); `FUJIMOD_POLL_LOOPS=0`
    /// turns them off.
    poll_rounds: bool,
    poll: Option<PollRound>,
    /// Counters: rounds skipped to a device change or the end of a run, and
    /// the guest nanoseconds they charged.
    poll_skips: u64,
    poll_skipped_ns: u64,
}
/// A device read served in place: the load's PC and physical address, the
/// value and the first tick at which a scheduled device event may change it.
struct Served {
    pc: u64,
    address: u64,
    value: u64,
    until: Option<u64>,
}
/// The last device read an interactive run served in place, as the start of
/// a poll round. Firmware that waits for a device reads its status in a
/// loop; a round from the read back to it that only computes in registers
/// (`a64_round::round_is_pure`) has no input but the registers and the
/// value. When two consecutive reads, with no owner callback between them,
/// are of the same address at the same PC, return the same clocked value
/// and find X0-X30, SP and PSTATE the same, and the round between them is
/// pure, every later round repeats it until the value can change. The run
/// then charges the guest time up to that tick, or to its limit, instead of
/// executing those rounds. The round's length is found once by
/// single-stepping it. Host-only: only interactive runs, which are not
/// repeatable, skip rounds.
struct PollRound {
    pc: u64,
    address: u64,
    value: u64,
    registers: [u64; 33],
    /// The traced round's proof, once made.
    proven: Option<bool>,
}
impl Processor {
    fn create(
        vm: Arc<Machine>,
        shared: Arc<Shared>,
        reply: mpsc::SyncSender<Result<Value, String>>,
    ) -> Result<Self, String> {
        let mut timebase = ffi::MachTimebaseInfo::default();
        let result = unsafe { ffi::mach_timebase_info(&mut timebase) };
        if result != 0 || timebase.numer == 0 || timebase.denom == 0 {
            return Err(format!("read Mach timebase: {result}"));
        }
        let mut cpu = 0;
        let mut exit = std::ptr::null();
        unsafe {
            ffi::check(
                ffi::hv_vcpu_create(&mut cpu, &mut exit, std::ptr::null()),
                "create vCPU",
            )?;
        }
        let monitor = vm
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned".to_string())
            .and_then(|mut monitors| monitors.register(64));
        let monitor = match monitor {
            Ok(monitor) => monitor,
            Err(error) => {
                unsafe {
                    let _ = ffi::hv_vcpu_destroy(cpu);
                }
                return Err(error);
            }
        };
        let p = Self {
            cpu,
            wall_budget: window_budget_enabled().then(|| wall_budget::Profile::new(cpu)),
            monitor,
            exit,
            vm,
            shared,
            interrupts: [false; 2],
            fast_windows: Vec::new(),
            timebase,
            cohort_reservation: None,
            virtual_counter_floor: 0,
            reply,
            loop_profile: std::env::var_os("FUJIMOD_HVF_LOOP_PROFILE").map(|_| LoopProfile {
                random: 0x9e3779b97f4a7c15 ^ cpu,
                samples: [(0, 0); LOOP_STAGES.len()],
            }),
            fast_read_histogram: std::cell::RefCell::new(
                std::env::var_os("FUJIMOD_ACCESS_HISTOGRAM").map(|_| Default::default()),
            ),
            poll_rounds: std::env::var_os("FUJIMOD_POLL_LOOPS").is_none_or(|v| v != "0"),
            poll: None,
            poll_skips: 0,
            poll_skipped_ns: 0,
        };
        unsafe {
            ffi::check(
                ffi::hv_vcpu_set_trap_debug_exceptions(cpu, true),
                "trap debug exceptions",
            )?;
            ffi::check(
                ffi::hv_vcpu_set_trap_debug_reg_accesses(cpu, true),
                "trap debug registers",
            )?;
            ffi::check(
                ffi::hv_vcpu_set_vtimer_mask(cpu, true),
                "mask host virtual timer",
            )?;
        }
        p.set_sys(ffi::MDSCR, 1)?;
        p.set_sys(ffi::SCTLR, 0x30d00800)?;
        p.set_reg(ffi::PSTATE, 0x3c5)?;
        Ok(p)
    }
    fn reg(&self, r: u32) -> Result<u64, String> {
        let mut v = 0;
        unsafe {
            ffi::check(ffi::hv_vcpu_get_reg(self.cpu, r, &mut v), "read register")?;
        }
        Ok(v)
    }
    fn set_reg(&self, r: u32, v: u64) -> Result<(), String> {
        unsafe { ffi::check(ffi::hv_vcpu_set_reg(self.cpu, r, v), "write register") }
    }
    fn sys(&self, r: u16) -> Result<u64, String> {
        let mut v = 0;
        unsafe {
            ffi::check(
                ffi::hv_vcpu_get_sys_reg(self.cpu, r, &mut v),
                "read system register",
            )?;
        }
        Ok(v)
    }
    fn set_sys(&self, r: u16, v: u64) -> Result<(), String> {
        unsafe {
            ffi::check(
                ffi::hv_vcpu_set_sys_reg(self.cpu, r, v),
                "write system register",
            )
        }
    }
    #[inline]
    fn run_vcpu(&self, operation: &'static str) -> Result<(), String> {
        let _native = self
            .vm
            .native_execution
            .read()
            .map_err(|_| "HVF execution gate poisoned")?;
        self.run_native(operation)
    }

    #[inline]
    fn run_native(&self, operation: &'static str) -> Result<(), String> {
        let Some(counters) = self.shared.execution_counters.as_ref() else {
            return unsafe { ffi::check(ffi::hv_vcpu_run(self.cpu), operation) };
        };

        if let Some(budget) = &self.wall_budget {
            budget.finish_handler();
        }
        let sample_guest = self
            .wall_budget
            .as_ref()
            .filter(|budget| budget.sample())
            .and_then(|_| self.exec_time().ok());
        let sample_thread = sample_guest
            .map(|_| unsafe { ffi::clock_gettime_nsec_np(ffi::CLOCK_THREAD_CPUTIME_ID) });
        // This interval brackets only hv_vcpu_run, including time spent executing guest code.
        let started = Instant::now();
        let result = unsafe { ffi::hv_vcpu_run(self.cpu) };
        let elapsed_ns = started.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        counters.elapsed_ns.fetch_add(elapsed_ns, Ordering::Relaxed);
        ffi::check(result, operation)?;
        let reason = unsafe { (*self.exit).reason };
        let exception_class = if reason == 1 {
            Some(((unsafe { (*self.exit).exception.syndrome } >> 26) & 0x3f) as u8)
        } else {
            None
        };
        counters.record_exit(reason, exception_class);
        if let Some(budget) = &self.wall_budget {
            budget.native_call(elapsed_ns);
            let mut access_timing = None;
            if let (Some(was_guest), Some(was_thread)) = (sample_guest, sample_thread) {
                let thread_ns = unsafe { ffi::clock_gettime_nsec_np(ffi::CLOCK_THREAD_CPUTIME_ID) }
                    .saturating_sub(was_thread);
                if let Ok(guest) = self.exec_time() {
                    let class = match exception_class {
                        Some(1) if unsafe { (*self.exit).exception.syndrome } & 1 != 0 => 67,
                        Some(ec) => usize::from(ec),
                        None => match reason {
                            0 => 64,
                            2 => 65,
                            _ => 66,
                        },
                    };
                    let guest_ns = guest.saturating_sub(was_guest);
                    access_timing = Some((window_probe_ns(), elapsed_ns, guest_ns));
                    budget.sample_exit(
                        class,
                        elapsed_ns,
                        thread_ns,
                        guest_ns,
                    );
                }
            }
            if exception_class.is_some_and(|class| matches!(class, 0x24 | 0x25)) {
                let trap = unsafe { (*self.exit).exception };
                budget.data_abort(trap.physical_address, trap.syndrome, access_timing);
            }
        }
        Ok(())
    }
    fn sp(&self) -> Result<u16, String> {
        Ok(if self.reg(ffi::PSTATE)? & 1 == 0 {
            ffi::SP0
        } else {
            ffi::SP1
        })
    }
    fn id(r: Register) -> Option<u32> {
        match r {
            Register::X(n @ 0..=30) => Some(n as u32),
            Register::Pc => Some(ffi::PC),
            Register::Pstate => Some(ffi::PSTATE),
            Register::Fpcr => Some(ffi::FPCR),
            Register::Fpsr => Some(ffi::FPSR),
            _ => None,
        }
    }
    fn framework_register(id: u16) -> bool {
        let r = arm::SystemRegister::from_encoding(id);
        r.crn == 15
            || matches!(id, 0xce82 | 0xce83)
            || r.crn == 14
            || r.crn == 9
            || (r.crn == 13 && r.op1 == 3 && r.crm >= 2)
            || (r.crn == 2 && r.op1 == 3 && r.crm == 4 && r.op2 <= 1)
            || id == 0xc230
            || (r.op0 == 3 && r.op1 == 0 && r.crn == 12 && (8..=15).contains(&r.crm))
    }
    /// Publish the PC and PSTATE the owner may read while this vCPU waits.
    fn publish_parked(&self) {
        let pc = self.reg(ffi::PC);
        let pstate = self.reg(ffi::PSTATE);
        if let (Ok(pc), Ok(pstate)) = (pc, pstate) {
            self.shared.parked_pc.store(pc, Ordering::Relaxed);
            self.shared
                .parked_pstate
                .store(pstate & !(1 << 21), Ordering::Relaxed);
            self.shared.parked_valid.store(true, Ordering::Release);
        } else {
            self.shared.parked_valid.store(false, Ordering::Release);
        }
    }
    fn read(&self, r: Register) -> Result<Vec<u8>, String> {
        if let Some(id) = Self::id(r) {
            let value = self.reg(id)?
                & if id == ffi::PSTATE {
                    !(1 << 21)
                } else {
                    u64::MAX
                };
            return Ok(value.to_le_bytes().to_vec());
        }
        match r {
            Register::Sp => Ok(self.sys(self.sp()?)?.to_le_bytes().to_vec()),
            Register::Arm64System(r) => {
                let id = r.encoding()?;
                if id == ffi::MDSCR {
                    return Ok(0u64.to_le_bytes().to_vec());
                }
                if Self::framework_register(id) {
                    return Err("architectural device registers belong to the framework".into());
                }
                Ok(self.sys(id)?.to_le_bytes().to_vec())
            }
            Register::V(n @ 0..=31) => {
                let mut value = [0; 16];
                unsafe {
                    ffi::check(
                        ffi::camera_hvf_get_simd(self.cpu, n as u32, value.as_mut_ptr()),
                        "read SIMD",
                    )?;
                }
                Ok(value.to_vec())
            }
            _ => Err(format!("HVF does not support register {r:?}")),
        }
    }
    fn write(&self, r: Register, bytes: &[u8]) -> Result<(), String> {
        if let Register::V(n @ 0..=31) = r {
            if bytes.len() != 16 {
                return Err("SIMD register requires 16 bytes".into());
            }
            return unsafe {
                ffi::check(
                    ffi::camera_hvf_set_simd(self.cpu, n as u32, bytes.as_ptr()),
                    "write SIMD",
                )
            };
        }
        if bytes.len() != 8 {
            return Err("AArch64 scalar register requires eight bytes".into());
        }
        let value = u64::from_le_bytes(bytes.try_into().unwrap());
        if let Some(id) = Self::id(r) {
            if id == ffi::PSTATE && (value & !0xf0000fcd != 0 || !matches!(value & 0x1f, 0 | 4 | 5))
            {
                return Err("HVF supports AArch64 EL0/EL1 PSTATE with BTYPE only".into());
            }
            return self.set_reg(id, value);
        }
        match r {
            Register::Sp => self.set_sys(self.sp()?, value),
            Register::Arm64System(r) => {
                let id = r.encoding()?;
                if id == ffi::MDSCR {
                    return if value == 0 {
                        Ok(())
                    } else {
                        Err("guest debug state is unsupported".into())
                    };
                }
                if Self::framework_register(id) {
                    return Err("architectural device registers belong to the framework".into());
                }
                self.set_sys(id, value)
            }
            _ => Err(format!("HVF does not support register {r:?}")),
        }
    }
    fn translation(&self) -> Result<TranslationState, String> {
        let sctlr = self.sys(ffi::SCTLR)?;
        let (tcr, ttbr0, ttbr1) = if sctlr & 1 != 0 {
            (self.sys(ffi::TCR)?, self.sys(0xc100)?, self.sys(0xc101)?)
        } else {
            // With the MMU disabled, walk() checks the exception level and
            // returns the input address before consulting any table register.
            (0, 0, 0)
        };
        Ok(TranslationState {
            sctlr,
            tcr,
            ttbr0,
            ttbr1,
            pstate: self.reg(ffi::PSTATE)?,
        })
    }
    fn table_word(&self, address: u64) -> Result<u64, String> {
        let mut bytes = [0; 8];
        self.vm.read(address, &mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }
    fn translate(&self, va: u64, access: Access) -> Result<u64, String> {
        self.translation()?
            .translate(va, access, |a| self.table_word(a))
    }
    fn exclusive(&self, pc: u64, d: arm64::Exclusive) -> Result<Option<Event>, String> {
        let address = if d.base == 31 {
            self.sys(self.sp()?)?
        } else {
            self.reg(d.base as u32)?
        };
        let size = d.bytes as usize * if d.pair { 2 } else { 1 };
        if address % size as u64 != 0 || (d.base == 31 && address % 16 != 0) {
            return Err("unaligned A64 exclusive access is unsupported".into());
        }
        let access = if d.load { Access::Read } else { Access::Write };
        let (pa, attr) = self
            .translation()?
            .walk(address, access, |a| self.table_word(a))?;
        let attr = attr.ok_or("exclusive access requires an MMU Normal-memory mapping")?;
        let mair = (self.sys(0xc510)? >> (attr * 8)) & 255;
        if mair & 0xf0 == 0 || mair & 15 == 0 || self.sys(ffi::SCTLR)? & (3 << 24) != 0 {
            return Err("Device/big-endian exclusive access is unsupported".into());
        }
        if self.translate(address + size as u64 - 1, access)? != pa + size as u64 - 1 {
            return Err("noncontiguous exclusive translation".into());
        }
        self.vm.check_access(pa, size, if d.load { 1 } else { 2 })?;
        let mut bytes = [0; 16];
        let mut event = None;
        if d.load {
            self.vm
                .exclusive_load(self.monitor, pa, &mut bytes[..size])?;
            for (i, rt) in [d.first, d.second]
                .into_iter()
                .take(if d.pair { 2 } else { 1 })
                .enumerate()
            {
                if rt != 31 {
                    let mut value = [0; 8];
                    value[..d.bytes as usize]
                        .copy_from_slice(&bytes[i * d.bytes as usize..(i + 1) * d.bytes as usize]);
                    self.set_reg(rt as u32, u64::from_le_bytes(value))?;
                }
            }
            if d.acquire_release {
                std::sync::atomic::fence(Ordering::Acquire);
            }
        } else {
            for (i, rt) in [d.first, d.second]
                .into_iter()
                .take(if d.pair { 2 } else { 1 })
                .enumerate()
            {
                let value = if rt == 31 { 0 } else { self.reg(rt as u32)? };
                bytes[i * d.bytes as usize..(i + 1) * d.bytes as usize]
                    .copy_from_slice(&value.to_le_bytes()[..d.bytes as usize]);
            }
            if d.acquire_release {
                std::sync::atomic::fence(Ordering::Release);
            }
            let success = self.vm.exclusive_store(self.monitor, pa, &bytes[..size])?;
            if success && self.vm.is_code_page(pa) {
                event = Some(Event::CodeWritten { address: pa, size });
            }
            if d.status != 31 {
                self.set_reg(d.status as u32, u64::from(!success))?;
            }
        }
        self.set_reg(ffi::PC, pc.wrapping_add(4))?;
        Ok(event)
    }
    fn observe_native_write(&self, word: u32, pc: u64) -> Result<(), String> {
        if !self.vm.has_exclusive() {
            return Ok(());
        }
        if word & 0x0a00_0000 == 0x0800_0000 {
            // Decode known scalar/SIMD/pair transfers. Unsupported memory
            // families conservatively lose every reservation before entry.
            match arm64::decode_load_store(word, pc, |r| {
                if r == 31 {
                    self.sys(self.sp()?)
                } else {
                    self.reg(r as u32)
                }
            }) {
                Ok(d) if !d.load => {
                    for t in d.transfers {
                        let mut at = t.address;
                        let mut left = t.size as usize;
                        while left != 0 {
                            let n = left.min(0x1000 - (at & 0xfff) as usize);
                            match self.translate(at, Access::Write) {
                                Ok(pa) => self.vm.written(Some((pa, n)))?,
                                Err(_) => self.vm.written(None)?,
                            }
                            at = at.wrapping_add(n as u64);
                            left -= n;
                        }
                    }
                }
                Ok(_) => (),
                Err(_) => self.vm.written(None)?,
            }
        }
        if word & 0xffff_ffe0 == 0xd50b_7420 {
            self.vm.written(None)?;
        } // DC ZVA
        if word == 0xd69f_03e0 || word & 0xff00_0000 == 0xd400_0000 {
            self.vm.clear_exclusive(self.monitor); // ERET / synchronous exception
        }
        Ok(())
    }
    fn snapshot(&self) -> Result<Registers, String> {
        let (irq, fiq) = self.interrupt_levels();
        let mut out = Registers {
            core: [0; 35],
            vectors: [[0; 16]; 32],
            system: Vec::new(),
            interrupts: [irq, fiq],
            exclusive: self.vm.save_exclusive(self.monitor),
        };
        for (r, v) in out.core.iter_mut().enumerate() {
            *v = self.reg(r as u32)?;
        }
        out.core[ffi::PSTATE as usize] &= !(1 << 21);
        for (r, v) in out.vectors.iter_mut().enumerate() {
            unsafe {
                ffi::check(
                    ffi::camera_hvf_get_simd(self.cpu, r as u32, v.as_mut_ptr()),
                    "snapshot SIMD",
                )?;
            }
        }
        for &r in SYSTEM {
            out.system.push((r, self.sys(r)?));
        }
        Ok(out)
    }
    fn restore(&mut self, state: Registers) -> Result<(), String> {
        for (r, v) in state.core.iter().enumerate() {
            self.set_reg(r as u32, *v)?;
        }
        for (r, v) in state.vectors.iter().enumerate() {
            unsafe {
                ffi::check(
                    ffi::camera_hvf_set_simd(self.cpu, r as u32, v.as_ptr()),
                    "restore SIMD",
                )?;
            }
        }
        for (r, v) in state.system {
            self.set_sys(r, v)?;
        }
        self.interrupts = state.interrupts;
        if self.shared.interrupt_registers.get().is_some() {
            self.shared
                .interrupt_pins
                .publish(state.interrupts[0], state.interrupts[1]);
        }
        self.virtual_counter_floor = 0;
        self.vm.restore_exclusive(self.monitor, state.exclusive);
        Ok(())
    }
    fn interrupt_levels(&self) -> (bool, bool) {
        if self.shared.interrupt_registers.get().is_some() {
            self.shared.interrupt_pins.levels()
        } else {
            (self.interrupts[0], self.interrupts[1])
        }
    }
    fn deliver_interrupt(&self) -> Result<(), String> {
        let (irq_level, fiq_level) = self.interrupt_levels();
        if !irq_level && !fiq_level {
            return Ok(());
        }
        let pstate = self.reg(ffi::PSTATE)? & !(1 << 21);
        let fiq = fiq_level && pstate & (1 << 6) == 0;
        let irq = irq_level && pstate & (1 << 7) == 0;
        if !fiq && !irq {
            return Ok(());
        }
        self.vm.clear_exclusive(self.monitor);
        if pstate & !0xf0000fcd != 0 {
            return Err(
                "HVF interrupt entry supports AArch64 EL0/EL1 PSTATE with BTYPE only".into(),
            );
        }
        let mode = pstate & 0x1f;
        let offset = match mode {
            0 => 0x400,
            4 => 0,
            5 => 0x200,
            _ => return Err("HVF IRQ delivery supports AArch64 EL0/EL1 only".into()),
        } + if fiq { 0x100 } else { 0x80 };
        self.set_sys(0xc200, pstate)?;
        self.set_sys(0xc201, self.reg(ffi::PC)?)?;
        self.set_reg(ffi::PC, self.sys(0xc600)?.wrapping_add(offset))?;
        self.set_reg(ffi::PSTATE, (pstate & 0xf0000000) | 0x3c5)
    }
    fn paused(&mut self, commands: &mpsc::Receiver<Op>) -> Result<bool, String> {
        loop {
            let op = handoff_recv(commands).map_err(|_| "HVF owner disconnected in callback")?;
            if let Op::Resume(handled) = op {
                let _ = self.reply.send(Ok(Value::Empty));
                return Ok(handled);
            }
            if let Op::RunResume(handled) = op {
                return Ok(handled);
            }
            if let Op::CompleteMmio(updates) = op {
                let result = updates
                    .iter()
                    .try_for_each(|&(register, value)| self.write(register, &value.to_le_bytes()));
                let _ = self.reply.send(result.clone().map(|()| Value::Empty));
                result?;
                return Ok(true);
            }
            if let Op::RunCompleteMmio(updates) = op {
                updates.iter().try_for_each(|&(register, value)| {
                    self.write(register, &value.to_le_bytes())
                })?;
                return Ok(true);
            }
            if matches!(op, Op::Run(..)) {
                return Err("cannot run a CPU inside its callback".into());
            }
            let result = if matches!(op, Op::Shutdown) {
                Err("cannot destroy a CPU inside its callback".into())
            } else {
                self.execute(op)
            };
            self.publish_parked();
            let _ = self.reply.send(result);
        }
    }
    fn run(
        &mut self,
        request: Run,
        policy: ExecutionPolicy,
        observe: bool,
        start: Option<Arc<NativeCohort>>,
        events: &mpsc::SyncSender<Event>,
        commands: &mpsc::Receiver<Op>,
    ) -> Result<Exit, ExecutionError> {
        match policy {
            ExecutionPolicy::Exact => {
                let mdscr = self.sys(ffi::MDSCR)?;
                self.set_sys(ffi::MDSCR, mdscr | 1)?;
                self.run_exact(request, observe, events, commands)
            }
            ExecutionPolicy::Interactive => self.run_interactive(request, start, events, commands),
        }
    }
    /// Decode a data abort's instruction where the vCPU state lives, so the
    /// owner receives one event instead of fetching, decoding and
    /// translating through register RPCs.
    fn prepare_mmio(&self) -> MmioAccess {
        let mut access = MmioAccess {
            pc: 0,
            load: false,
            simd: false,
            transfers: arrayvec::ArrayVec::new(),
            writeback: None,
            failure: None,
            cache_clean: false,
        };
        let result = (|| -> Result<(), ExecutionError> {
            let pc = self.reg(ffi::PC)?;
            access.pc = pc;
            let mut word = [0; 4];
            // The vCPU is stopped throughout this decode. The instruction
            // and its data operands share translation controls, while each
            // address walk reads its own descriptors and checks permissions.
            let translation = self.translation()?;
            let pa = translation.translate(pc, Access::Fetch, |a| self.table_word(a))?;
            self.vm.read(pa, &mut word)?;
            self.vm.check_access(pa, 4, 4)?;
            let word = u32::from_le_bytes(word);
            if arm64::is_data_cache_clean_by_va(word) {
                access.cache_clean = true;
                return Ok(());
            }
            let decoded = arm64::decode_load_store(word, pc, |r| {
                if r == 31 {
                    self.sys(self.sp()?)
                } else {
                    self.reg(r as u32)
                }
            })
            .map_err(ExecutionError::InvalidInstruction)?;
            access.load = decoded.load;
            access.simd = decoded.simd;
            access.writeback = decoded.writeback;
            let kind = if decoded.load {
                Access::Read
            } else {
                Access::Write
            };
            for t in decoded.transfers {
                let physical = translation.translate(t.address, kind, |a| self.table_word(a))?;
                let ram = self
                    .vm
                    .overlaps(physical, physical.saturating_add(t.size as u64))?;
                let store = if decoded.load || decoded.simd || ram || t.register == 31 {
                    0
                } else {
                    self.reg(t.register as u32)?
                };
                access.transfers.push(MmioTransfer {
                    physical,
                    size: t.size,
                    register: t.register,
                    signed: t.signed,
                    wide: t.wide,
                    ram,
                    store,
                });
                if ram {
                    break;
                }
            }
            Ok(())
        })();
        access.failure = result.err();
        access
    }
    fn prepare_mmio_from_isv(&self, isv: IsvMmio) -> Result<MmioAccess, ExecutionError> {
        let pc = self.reg(ffi::PC)?;
        let mut transfer = isv.transfer();
        transfer.ram = self.vm.overlaps(
            isv.physical,
            isv.physical.saturating_add(u64::from(isv.size)),
        )?;
        if !isv.load && !transfer.ram && isv.register != 31 {
            transfer.store = self.reg(u32::from(isv.register))?;
        }
        let mut transfers = arrayvec::ArrayVec::new();
        transfers.push(transfer);
        Ok(MmioAccess {
            pc,
            load: isv.load,
            simd: false,
            transfers,
            writeback: None,
            failure: None,
            cache_clean: false,
        })
    }

    fn fast_mmio_isv(
        &self,
        isv: IsvMmio,
        tick: Option<u64>,
    ) -> Result<Option<Served>, ExecutionError> {
        if !isv.load {
            return Ok(None);
        }
        let transfer = isv.transfer();
        let Some((raw, until)) = self.fast_mmio_value(&transfer, tick)? else {
            return Ok(None);
        };
        self.write_mmio_load(&transfer, raw)?;
        let pc = self.reg(ffi::PC)?;
        self.set_reg(ffi::PC, pc.wrapping_add(4))?;
        Ok(Some(Served {
            pc,
            address: transfer.physical,
            value: raw,
            until,
        }))
    }

    /// Serve a single scalar device load from a published read in an
    /// interactive run, at this core's guest clock. Anything else, including
    /// a declined read, stays an owner callback.
    fn fast_mmio(
        &self,
        trap: &Trap,
        access: &MmioAccess,
        tick: Option<u64>,
    ) -> Result<Option<Served>, ExecutionError> {
        let [t] = access.transfers.as_slice() else {
            return Ok(None);
        };
        if access.failure.is_some()
            || !access.load
            || access.simd
            || t.ram
            || t.size > 8
            || t.physical != trap.physical_address
        {
            return Ok(None);
        }
        let Some((raw, until)) = self.fast_mmio_value(t, tick)? else {
            return Ok(None);
        };
        self.write_mmio_load(t, raw)?;
        if let Some((r, v)) = access.writeback {
            self.write(base_register(r), &v.to_le_bytes())?;
        }
        self.set_reg(ffi::PC, access.pc.wrapping_add(4))?;
        Ok(Some(Served {
            pc: access.pc,
            address: t.physical,
            value: raw,
            // A written-back base register changes every round.
            until: until.filter(|_| access.writeback.is_none()),
        }))
    }

    fn fast_mmio_value(
        &self,
        transfer: &MmioTransfer,
        tick: Option<u64>,
    ) -> Result<Option<(u64, Option<u64>)>, ExecutionError> {
        let address = transfer.physical;
        let Some(end) = address.checked_add(u64::from(transfer.size)) else {
            return Ok(None);
        };
        let at = self
            .fast_windows
            .partition_point(|window| window.base <= address);
        let Some(window) = at
            .checked_sub(1)
            .map(|index| &self.fast_windows[index])
            .filter(|window| end <= window.end && window.permissions & 1 != 0)
        else {
            return Ok(None);
        };
        if self.vm.overlaps(address, end)? {
            return Ok(None);
        }
        let offset = window.offset + (address - window.base);
        let value = window.published_read(offset, u32::from(transfer.size), tick);
        if value.is_some()
            && let Some(histogram) = self.fast_read_histogram.borrow_mut().as_mut()
        {
            let pc = self.reg(ffi::PC).unwrap_or(0);
            *histogram.entry((address, pc)).or_default() += 1;
        }
        Ok(value)
    }

    fn window_mmio(
        &self,
        access: &MmioAccess,
        tick: Option<u64>,
    ) -> Result<Option<bool>, ExecutionError> {
        let (Some(tick), [transfer]) = (tick, access.transfers.as_slice()) else {
            return Ok(None);
        };
        if access.failure.is_some() || access.simd || transfer.ram {
            return Ok(None);
        }
        let address = transfer.physical;
        let size = u32::from(transfer.size);
        let index = self
            .fast_windows
            .partition_point(|window| window.base <= address);
        let Some(window) = index.checked_sub(1).map(|index| &self.fast_windows[index]) else {
            return Ok(None);
        };
        let permission = if access.load { 1 } else { 2 };
        if address
            .checked_add(u64::from(size))
            .is_none_or(|end| end > window.end)
            || window.permissions & permission == 0
        {
            return Ok(None);
        }
        let Some(port) = &window.shared else {
            return Ok(None);
        };
        let value = (!access.load).then_some(transfer.store);
        let offset = window.offset + (address - window.base);
        let Some(result) = port.access_native(tick, offset, size, value) else {
            return Ok(None);
        };
        let (word, stop) = result?;
        if access.load {
            self.write_mmio_load(transfer, word)?;
        }
        if let Some((register, value)) = access.writeback {
            self.write(base_register(register), &value.to_le_bytes())?;
        }
        self.set_reg(ffi::PC, access.pc.wrapping_add(4))?;
        Ok(Some(stop))
    }

    fn window_interrupt_register(&self, syndrome: u64) -> Result<Option<bool>, String> {
        let Some(port) = self.shared.interrupt_registers.get() else {
            return Ok(None);
        };
        let register = arm::SystemRegister::from_trap_syndrome(syndrome).encoding()?;
        if !arm64::interrupt_controller_register(register) {
            return Ok(None);
        }
        arm64::validate_framework_register_access(register, self.reg(ffi::PSTATE)?)?;
        let rt = ((syndrome >> 5) & 31) as u32;
        let read = syndrome & 1 != 0;
        let value = if read {
            None
        } else if rt == 31 {
            Some(0)
        } else {
            Some(self.reg(rt)?)
        };
        // HVF runs guest EL0/1 in the non-secure world.
        let Some((word, stop)) = port.access(register, value, false, true)? else {
            return Ok(Some(true));
        };
        if read && rt != 31 {
            self.set_reg(rt, word)?;
        }
        self.set_reg(ffi::PC, self.reg(ffi::PC)?.wrapping_add(4))?;
        Ok(Some(stop))
    }

    fn write_mmio_load(&self, transfer: &MmioTransfer, raw: u64) -> Result<(), String> {
        if transfer.register != 31 {
            self.set_reg(u32::from(transfer.register), transfer.loaded(raw))?;
        }
        Ok(())
    }

    fn fast_sysreg_read(
        &self,
        syndrome: u64,
        clock: Clock,
        progress: u64,
        counters: FastCounters,
    ) -> Result<bool, ExecutionError> {
        let Some((rt, value)) = fast_counter_read(syndrome, clock, progress, counters) else {
            return Ok(false);
        };
        if rt != 31 {
            self.set_reg(rt, value)?;
        }
        self.set_reg(ffi::PC, self.reg(ffi::PC)?.wrapping_add(4))?;
        Ok(true)
    }

    /// Report an architectural trap; data aborts carry their decoded access.
    fn trap_event(&self, trap: Trap) -> Event {
        if self.vm.is_code_write(trap) {
            Event::CodeWrite(trap)
        } else if matches!(trap.syndrome >> 26, 0x24 | 0x25) {
            Event::Mmio(trap, self.prepare_mmio())
        } else {
            Event::Trap
        }
    }
    fn send_event(
        &self,
        events: &mpsc::SyncSender<Event>,
        event: Event,
        disconnected: &'static str,
    ) -> Result<(), ExecutionError> {
        self.publish_parked();
        events
            .send(event)
            .map_err(|_| ExecutionError::Backend(disconnected.into()))?;
        self.shared.notify_run_wakeup();
        Ok(())
    }
    fn run_exact(
        &mut self,
        request: Run,
        observe: bool,
        events: &mpsc::SyncSender<Event>,
        commands: &mpsc::Receiver<Op>,
    ) -> Result<Exit, ExecutionError> {
        self.shared.progress.store(0, Ordering::Relaxed);
        self.shared.measured.store(true, Ordering::Relaxed);
        self.shared.stop.store(false, Ordering::Release);
        if request.instructions == Some(0) {
            return Ok(Exit::Stopped);
        }
        if request.begin & 3 != 0 {
            return Err(ExecutionError::InvalidInstruction(
                "unaligned AArch64 entry PC".into(),
            ));
        }
        self.set_reg(ffi::PC, request.begin)?;
        let until = request
            .watchdog_us
            .checked_sub(1)
            .map(|_| Instant::now() + Duration::from_micros(request.watchdog_us));
        let limit = request.instructions.map(|n| n as u64).unwrap_or(u64::MAX);
        self.shared.limit.store(limit, Ordering::Release);
        while self.shared.progress.load(Ordering::Relaxed)
            < self.shared.limit.load(Ordering::Acquire)
        {
            if self.shared.stop.load(Ordering::Acquire)
                || until.is_some_and(|at| Instant::now() >= at)
            {
                return Ok(Exit::Stopped);
            }
            self.deliver_interrupt()?;
            let pc = self.reg(ffi::PC)?;
            if request.until == Some(pc) {
                return Ok(Exit::Stopped);
            }
            if observe {
                self.send_event(events, Event::Before(pc), "HVF observer disconnected")?;
                self.paused(commands)?;
                if self.shared.stop.load(Ordering::Acquire) {
                    return Ok(Exit::Stopped);
                }
                if self.reg(ffi::PC)? != pc {
                    continue;
                }
            }
            // Clock/PMU and ICC accesses belong to the framework. Decode them
            // before native entry so host clocks or a host GIC cannot leak in.
            let mut bytes = [0; 4];
            let pa = self.translate(pc, Access::Fetch)?;
            self.vm
                .read(pa, &mut bytes)
                .map_err(|message| ExecutionError::Memory {
                    fault: Fault::FetchUnmapped,
                    message,
                })?;
            self.vm
                .check_access(pa, 4, 4)
                .map_err(|message| ExecutionError::Memory {
                    fault: Fault::FetchProtected,
                    message,
                })?;
            let word = u32::from_le_bytes(bytes);
            let hint = match word {
                0xd503207f => Some(fujimod_emulator_cpu::Hint::WaitForInterrupt),
                0xd503205f => Some(fujimod_emulator_cpu::Hint::WaitForEvent),
                0xd503209f => Some(fujimod_emulator_cpu::Hint::SendEvent),
                0xd50320bf => Some(fujimod_emulator_cpu::Hint::SendEventLocal),
                _ => None,
            };
            if let Some(hint) = hint {
                self.set_reg(ffi::PC, pc.wrapping_add(4))?;
                self.shared.progress.fetch_add(1, Ordering::Relaxed);
                return Ok(Exit::Hint(hint));
            }
            if let Some(d) =
                arm64::decode_exclusive(word).map_err(ExecutionError::InvalidInstruction)?
            {
                let event = self.exclusive(pc, d)?;
                self.shared.progress.fetch_add(1, Ordering::Relaxed);
                if let Some(event) = event {
                    self.send_event(events, event, "HVF code write owner disconnected")?;
                    self.paused(commands)?;
                }
                continue;
            }
            if word & 0xffff_f0ff == 0xd503_305f {
                // CLREX #imm
                self.vm.clear_exclusive(self.monitor);
                self.set_reg(ffi::PC, pc.wrapping_add(4))?;
                self.shared.progress.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            {
                if word & 0xffd00000 == 0xd5100000 && Self::framework_register((word >> 5) as u16) {
                    let syndrome = (0x18 << 26)
                        | (1 << 25)
                        | ((((word >> 19) & 3) as u64) << 20)
                        | ((((word >> 5) & 7) as u64) << 17)
                        | ((((word >> 16) & 7) as u64) << 14)
                        | ((((word >> 12) & 15) as u64) << 10)
                        | (((word & 31) as u64) << 5)
                        | ((((word >> 8) & 15) as u64) << 1)
                        | ((word >> 21) & 1) as u64;
                    self.shared.progress.fetch_add(1, Ordering::Relaxed);
                    let trap = Trap {
                        syndrome,
                        virtual_address: 0,
                        physical_address: 0,
                    };
                    self.send_event(events, Event::Trap, "HVF trap owner disconnected")?;
                    if !self.paused(commands)? {
                        return Ok(Exit::Trap(trap));
                    }
                    continue;
                }
            }
            self.observe_native_write(word, pc)?;
            let exit = loop {
                let pstate = self.reg(ffi::PSTATE)?;
                self.set_reg(ffi::PSTATE, pstate | (1 << 21))?;
                self.run_vcpu("run")?;
                self.set_reg(ffi::PSTATE, self.reg(ffi::PSTATE)? & !(1 << 21))?;
                let exit = unsafe { *self.exit };
                // The SDK latches cancellation issued while stopped for the
                // next entry. Drain that old latch without repeating entry
                // observations. An active cancellation sets stop first.
                if exit.reason != 0 || self.shared.stop.load(Ordering::Acquire) {
                    break exit;
                }
            };
            match exit.reason {
                0 if self.shared.stop.load(Ordering::Acquire) => {
                    self.shared.measured.store(false, Ordering::Relaxed);
                    return Err(
                        "host canceled a native instruction; its entry count is unavailable".into(),
                    );
                }

                1 => {
                    self.shared.progress.fetch_add(1, Ordering::Relaxed);
                    if exit.exception.syndrome >> 26 == 0x32 {
                        continue;
                    }
                    let trap = Trap {
                        syndrome: exit.exception.syndrome,
                        virtual_address: exit.exception.virtual_address,
                        physical_address: exit.exception.physical_address,
                    };
                    let event = self.trap_event(trap);
                    self.send_event(events, event, "HVF trap owner disconnected")?;
                    if !self.paused(commands)? {
                        return Ok(Exit::Trap(trap));
                    }
                }
                2 => return Err("masked host virtual timer unexpectedly activated".into()),
                n => {
                    return Err(ExecutionError::Backend(format!(
                        "unknown HVF exit reason {n}"
                    )));
                }
            }
        }
        Ok(Exit::Stopped)
    }
    /// Guest time this run has executed in nanoseconds, from the
    /// hypervisor's per-vCPU execution clock. Wall time the thread spends
    /// preempted or paused for an owner callback is not guest work: charging
    /// it lets a core the host did not schedule advance a whole barrier round
    /// past its peers. The arm64 SDK (`hv_vcpu.h`) reports this clock in
    /// mach_absolute_time units, 125/3 ns each on Apple silicon, not in
    /// nanoseconds.
    fn exec_time(&self) -> Result<u64, ExecutionError> {
        let mut time = 0;
        unsafe {
            ffi::check(
                ffi::hv_vcpu_get_exec_time(self.cpu, &mut time),
                "read execution time",
            )?;
        }
        Ok(mach_nanoseconds(time, self.timebase))
    }
    /// Fixed windows charge worker CPU time so servicing a synchronous device
    /// access advances the processor clock. A parked thread uses no CPU time.
    fn interactive_time(&self, use_worker_clock: bool) -> Result<u64, ExecutionError> {
        if use_worker_clock {
            let elapsed = unsafe { ffi::clock_gettime_nsec_np(ffi::CLOCK_THREAD_CPUTIME_ID) };
            if elapsed == 0 {
                return Err(format!(
                    "read HVF worker CPU time: {}",
                    std::io::Error::last_os_error()
                )
                .into());
            }
            return Ok(elapsed);
        }
        self.exec_time()
    }

    /// Progress charges the execution clock and any proven skipped rounds.
    fn update_interactive_progress(
        &self,
        started: u64,
        scale: u64,
        skipped: u64,
        use_worker_clock: bool,
    ) -> Result<u64, ExecutionError> {
        let progress = host_to_guest_ns(
            self.interactive_time(use_worker_clock)?
                .saturating_sub(started),
            scale,
        )
        .saturating_add(skipped);
        self.shared.progress.fetch_max(progress, Ordering::Relaxed);
        Ok(progress)
    }
    /// Stop at the execution budget. A wall timer that fired while the thread
    /// was not running only interrupts the vCPU; the worker re-arms it for the
    /// budget that execution has not consumed yet.
    fn interactive_budget_spent(&self, progress: u64, scale: u64) -> Result<bool, ExecutionError> {
        let limit = self.shared.limit.load(Ordering::Acquire);
        if progress >= limit {
            return Ok(true);
        }
        if self.shared.deadline.load(Ordering::Acquire) {
            {
                let _guard = self
                    .shared
                    .budget_lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                self.shared.deadline.store(false, Ordering::Release);
                self.shared
                    .budget_start_ticks
                    .store(unsafe { ffi::mach_absolute_time() }, Ordering::Release);
                self.shared.wake_limit_ns.store(
                    guest_to_host_wait_ns(limit.saturating_sub(progress), scale),
                    Ordering::Release,
                );
                self.shared.budget_generation.fetch_add(1, Ordering::AcqRel);
            }
            self.shared
                .notify_budget_change()
                .map_err(ExecutionError::Backend)?;
        }
        Ok(false)
    }
    /// Native CNTVCT and CNTFRQ run at the Mach counter frequency. Set
    /// their origin to guest time here; HVF still advances CNTVCT at the
    /// native rate until the next anchor, even with a scaled run budget.
    fn anchor_virtual_counter(&self, clock: Clock, counters: FastCounters) -> Result<u64, String> {
        let native_hz =
            1_000_000_000 * u64::from(self.timebase.denom) / u64::from(self.timebase.numer);
        let count = architectural_counter_count(clock.now, native_hz, counters.ticks_per_second)?
            .max(self.virtual_counter_floor);
        let offset = unsafe { ffi::mach_absolute_time() }.wrapping_sub(count);
        unsafe {
            ffi::check(
                ffi::hv_vcpu_set_vtimer_offset(self.cpu, offset),
                "anchor native virtual counter",
            )?;
        }
        Ok(offset)
    }

    fn disable_single_step(&self) -> Result<(), String> {
        let mdscr = self.sys(ffi::MDSCR)?;
        if mdscr & 1 != 0 {
            self.set_sys(ffi::MDSCR, mdscr & !1)?;
        }
        let pstate = self.reg(ffi::PSTATE)?;
        if pstate & (1 << 21) != 0 {
            self.set_reg(ffi::PSTATE, pstate & !(1 << 21))?;
        }
        Ok(())
    }
    /// After a device read served in place: whether it repeats the last one
    /// with the same registers after a pure round (`PollRound`), and if so
    /// the tick its value holds until. The first repeat traces the round.
    fn poll_round(&mut self, served: Served) -> Result<Option<u64>, ExecutionError> {
        let Some(until) = served.until.filter(|_| self.poll_rounds) else {
            self.poll = None;
            return Ok(None);
        };
        if self.interrupt_levels() != (false, false) {
            self.poll = None;
            return Ok(None);
        }
        let mut registers = [0; 33];
        for (index, slot) in registers.iter_mut().enumerate() {
            *slot = match index {
                0..=30 => self.reg(index as u32)?,
                31 => self.sys(self.sp()?)?,
                _ => self.reg(ffi::PSTATE)?,
            };
        }
        let repeat = self.poll.as_ref().is_some_and(|last| {
            last.pc == served.pc
                && last.address == served.address
                && last.value == served.value
                && last.registers == registers
        });
        if !repeat {
            self.poll = Some(PollRound {
                pc: served.pc,
                address: served.address,
                value: served.value,
                registers,
                proven: None,
            });
            return Ok(None);
        }
        match self.poll.as_ref().and_then(|last| last.proven) {
            Some(true) => Ok(Some(until)),
            Some(false) => Ok(None),
            None => {
                let pure = self.trace_round(served.pc, registers[30])?;
                if let Some(last) = self.poll.as_mut() {
                    last.proven = Some(pure);
                }
                Ok(None)
            }
        }
    }
    /// Single-step from just after the load at `pc` until execution comes
    /// back to it, stepping only instructions a pure round may hold, and
    /// prove the round of that length (`a64_round::round_is_pure`).
    fn trace_round(&self, pc: u64, lr: u64) -> Result<bool, String> {
        let mdscr = self.sys(ffi::MDSCR)?;
        self.set_sys(ffi::MDSCR, mdscr | 1)?;
        let result = (|| {
            let mut steps = 1;
            loop {
                if self.shared.stop.load(Ordering::Acquire) {
                    return Ok(false);
                }
                let at = self.reg(ffi::PC)?;
                if at == pc {
                    let mut read = |address| self.instruction(address);
                    return Ok(a64_round::round_is_pure(&mut read, pc, steps, lr));
                }
                if steps >= a64_round::LONGEST_ROUND {
                    return Ok(false);
                }
                match self.instruction(at) {
                    Some(word) if a64_round::computes_in_registers(word) => {}
                    _ => return Ok(false),
                }
                self.set_reg(ffi::PSTATE, self.reg(ffi::PSTATE)? | (1 << 21))?;
                self.run_vcpu("trace poll round")?;
                let exit = unsafe { *self.exit };
                match exit.reason {
                    // A canceled entry may not have executed it.
                    0 if self.reg(ffi::PC)? == at => continue,
                    0 => {}
                    1 if exit.exception.syndrome >> 26 == 0x32 => {}
                    reason => {
                        return Err(format!(
                            "HVF poll round trace exit {reason} syndrome {:#x}",
                            exit.exception.syndrome
                        ));
                    }
                }
                steps += 1;
            }
        })();
        self.set_sys(ffi::MDSCR, mdscr & !1)?;
        self.disable_single_step()?;
        result
    }
    fn instruction(&self, address: u64) -> Option<u32> {
        let physical = self.translate(address, Access::Fetch).ok()?;
        let mut word = [0; 4];
        self.vm.read(physical, &mut word).ok()?;
        Some(u32::from_le_bytes(word))
    }
    fn probe_first_io(&self, pending: &mut bool) {
        if std::mem::take(pending) {
            self.shared
                .window_probe_first_io_ns
                .store(window_probe_ns(), Ordering::Release);
        }
    }

    fn run_interactive(
        &mut self,
        request: Run,
        start: Option<Arc<NativeCohort>>,
        events: &mpsc::SyncSender<Event>,
        commands: &mpsc::Receiver<Op>,
    ) -> Result<Exit, ExecutionError> {
        let mut first_entry = self.shared.fixed_started();
        let mut first_io_pending = first_entry.is_some();
        if first_io_pending {
            self.shared
                .window_probe_first_io_ns
                .store(0, Ordering::Relaxed);
        }
        self.shared.progress.store(0, Ordering::Relaxed);
        self.shared.measured.store(true, Ordering::Relaxed);
        if request.instructions == Some(0) {
            return Ok(Exit::Stopped);
        }
        if request.begin & 3 != 0 {
            return Err(ExecutionError::InvalidInstruction(
                "unaligned AArch64 entry PC".into(),
            ));
        }
        self.set_reg(ffi::PC, request.begin)?;
        self.deliver_interrupt()?;
        if let Some(until) = request.until
            && self.reg(ffi::PC)? == until
        {
            return Ok(Exit::Stopped);
        }
        let limit = request.instructions.map(|n| n as u64).unwrap_or(u64::MAX);
        self.shared.limit.store(limit, Ordering::Release);

        // Synchronous MMIO uses the same worker as the guest instructions.
        let use_worker_clock = self
            .fast_windows
            .iter()
            .any(|window| window.shared.is_some());
        let mut progress = 0;
        let mut skipped = 0;
        self.poll = None;
        let window_clock = *self
            .shared
            .guest_clock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let counters = *self
            .shared
            .fast_counters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (clock, window_scale) =
            window_clock.map_or((None, 1), |(clock, scale)| (Some(clock), scale.get()));
        let scale = self
            .shared
            .interactive_time_scale_override
            .unwrap_or(window_scale);
        self.disable_single_step()?;
        if let Some(cohort) = &start {
            if self.cohort_reservation.is_none() {
                self.cohort_reservation = RealtimeCohortWorker::enter(self.timebase);
            }
            if self.cohort_reservation.is_none() {
                cohort
                    .reservation_unavailable
                    .store(true, Ordering::Release);
            }
            cohort.start.arrive();
            // A partially reserved group would let the promoted workers
            // run ahead of peers with ordinary scheduling.
            if cohort.reservation_unavailable.load(Ordering::Acquire) {
                self.cohort_reservation = None;
            }
        }
        let mut virtual_counter_offset = match (clock, counters) {
            (Some(clock), Some(counters)) => Some(self.anchor_virtual_counter(clock, counters)?),
            _ => None,
        };
        let started = self.interactive_time(use_worker_clock)?;
        let _budget = BudgetRun::start(self.shared.clone(), scale, start.clone())
            .map_err(ExecutionError::Backend)?;
        let mut event_sample: Option<(Instant, usize)> = None;
        loop {
            if let Some((start, stage)) = event_sample.take() {
                self.loop_profile
                    .as_mut()
                    .unwrap()
                    .add(stage, start.elapsed());
            }
            let mut stamp = self.loop_profile.as_mut().and_then(LoopProfile::sample);
            if self.shared.stop.load(Ordering::Acquire)
                || start.as_ref().is_some_and(|cohort| cohort.start.closed())
            {
                return Ok(Exit::Stopped);
            }
            if self.interactive_budget_spent(progress, scale)? {
                if let Some(start) = &start {
                    start.close()?;
                }
                return Ok(Exit::Stopped);
            }

            self.deliver_interrupt()?;
            self.shared.native_active.store(true, Ordering::Release);
            if self.shared.stop.load(Ordering::Acquire)
                || start.as_ref().is_some_and(|cohort| cohort.start.closed())
            {
                self.shared.native_active.store(false, Ordering::Release);
                return Ok(Exit::Stopped);
            }
            if stamp.is_some() {
                self.loop_profile.as_mut().unwrap().section(0, &mut stamp);
            }
            if let Some(at) = first_entry.take() {
                let stage = if start.is_some() {
                    FixedStage::CohortEntrySetup
                } else {
                    FixedStage::IndependentEntrySetup
                };
                self.shared.record_fixed(stage, Some(at));
            }
            if let Some(budget) = &self.wall_budget {
                budget.enter_native();
            }
            let run_result = self.run_vcpu("run");
            if stamp.is_some() {
                self.loop_profile.as_mut().unwrap().section(1, &mut stamp);
            }
            self.shared.native_active.store(false, Ordering::Release);
            run_result?;
            if let Some(offset) = virtual_counter_offset {
                // Sample before owner callbacks. Time parked after an exit
                // could not have been observed by this vCPU.
                self.virtual_counter_floor =
                    unsafe { ffi::mach_absolute_time() }.wrapping_sub(offset);
            }
            progress =
                self.update_interactive_progress(started, scale, skipped, use_worker_clock)?;
            let exit = unsafe { *self.exit };
            if self.shared.stop.load(Ordering::Acquire)
                || start.as_ref().is_some_and(|cohort| cohort.start.closed())
            {
                return Ok(Exit::Stopped);
            }
            if self.interactive_budget_spent(progress, scale)? {
                if let Some(start) = &start {
                    start.close()?;
                }
                return Ok(Exit::Stopped);
            }
            if stamp.is_some() {
                self.loop_profile.as_mut().unwrap().section(2, &mut stamp);
            }
            event_sample = stamp.map(|start| (start, 3));
            match exit.reason {
                0 => continue,
                1 => {
                    let ec = exit.exception.syndrome >> 26;
                    if ec == 0x01 {
                        let pc = self.reg(ffi::PC)?;
                        self.set_reg(ffi::PC, pc.wrapping_add(4))?;
                        if exit.exception.syndrome & 1 != 0 {
                            continue;
                        }
                        return Ok(Exit::Hint(Hint::WaitForInterrupt));
                    }
                    if ec == 0x32 {
                        continue;
                    }
                    let trap = Trap {
                        syndrome: exit.exception.syndrome,
                        virtual_address: exit.exception.virtual_address,
                        physical_address: exit.exception.physical_address,
                    };
                    if ec == 0x18
                        && let (Some(clock), Some(counters)) = (clock, counters)
                        && self.fast_sysreg_read(trap.syndrome, clock, progress, counters)?
                    {
                        continue;
                    }
                    if ec == 0x18 {
                        self.probe_first_io(&mut first_io_pending);
                    }
                    if ec == 0x18
                        && let Some(stop) = self.window_interrupt_register(trap.syndrome)?
                    {
                        if stop {
                            return Ok(Exit::Stopped);
                        }
                        continue;
                    }
                    let code_write = self.vm.is_code_write(trap);
                    let event = if code_write {
                        Event::CodeWrite(trap)
                    } else if matches!(ec, 0x24 | 0x25) {
                        let tick = clock
                            .and_then(|clock| clock.after(progress).ok())
                            .map(|clock| clock.now);
                        let (served, access) = if let Some(isv) = decode_mmio_from_esr(&trap) {
                            match self.fast_mmio_isv(isv, tick)? {
                                Some(served) => (Some(served), None),
                                None => (None, Some(self.prepare_mmio_from_isv(isv)?)),
                            }
                        } else {
                            let access = self.prepare_mmio();
                            match self.fast_mmio(&trap, &access, tick)? {
                                Some(served) => (Some(served), None),
                                None => (None, Some(access)),
                            }
                        };
                        if let Some(served) = served {
                            if let Some(budget) = &self.wall_budget {
                                budget.local_mmio();
                            }
                            if let Some((_, stage)) = event_sample.as_mut() {
                                *stage = 4;
                            }
                            if let Some(clock) = clock
                                && let Some(until) = self.poll_round(served)?
                            {
                                // Charge the rounds up to the first tick at
                                // which the value can change, or the limit.
                                let to = clock
                                    .ratio
                                    .budget(clock.now, clock.phase, until)?
                                    .min(limit);
                                if to > progress {
                                    skipped += to - progress;
                                    self.poll_skips += 1;
                                    self.poll_skipped_ns += to - progress;
                                    progress = to;
                                    self.shared.progress.fetch_max(progress, Ordering::Relaxed);
                                    if let Some(counters) = counters {
                                        virtual_counter_offset =
                                            Some(self.anchor_virtual_counter(
                                                clock.after(progress)?,
                                                counters,
                                            )?);
                                    }
                                }
                            }
                            continue;
                        }
                        let access = access.ok_or("HVF device read lost its access")?;
                        self.probe_first_io(&mut first_io_pending);
                        if let Some(stop) = self.window_mmio(&access, tick)? {
                            if let Some(budget) = &self.wall_budget {
                                budget.local_mmio();
                            }
                            if let Some((_, stage)) = event_sample.as_mut() {
                                *stage = 5;
                            }
                            self.poll = None;
                            if stop {
                                return Ok(Exit::Stopped);
                            }
                            continue;
                        }
                        Event::Mmio(trap, access)
                    } else {
                        Event::Trap
                    };
                    // The owner may act on this callback: a round must
                    // start after it.
                    self.poll = None;
                    if let Some(cohort) = &start {
                        cohort.close()?;
                        self.cohort_reservation = None;
                    }
                    if let Some((_, stage)) = event_sample.as_mut() {
                        *stage = 6;
                    }
                    self.probe_first_io(&mut first_io_pending);
                    let pause_start = self.wall_budget.as_ref().map(|_| window_probe_ns());
                    self.send_event(events, event, "HVF trap owner disconnected")?;
                    let handled = self.paused(commands)?;
                    if let (Some(budget), Some(started)) = (&self.wall_budget, pause_start) {
                        budget.pause(started);
                    }
                    if !handled {
                        return Ok(Exit::Trap(trap));
                    }
                    if code_write {
                        progress = self.update_interactive_progress(
                            started,
                            scale,
                            skipped,
                            use_worker_clock,
                        )?;
                    }
                }
                2 => return Err("masked host virtual timer unexpectedly activated".into()),
                n => {
                    return Err(ExecutionError::Backend(format!(
                        "unknown HVF exit reason {n}"
                    )));
                }
            }
        }
    }
    fn run_to_native_exit(&self) -> Result<NativeExit, String> {
        self.disable_single_step()?;
        if self.shared.stop.load(Ordering::Acquire) {
            return Ok(NativeExit::Canceled);
        }
        self.run_vcpu("run diagnostic")?;
        let exit = unsafe { *self.exit };
        match exit.reason {
            0 => Ok(NativeExit::Canceled),
            1 => Ok(NativeExit::Exception(Trap {
                syndrome: exit.exception.syndrome,
                virtual_address: exit.exception.virtual_address,
                physical_address: exit.exception.physical_address,
            })),
            2 => Ok(NativeExit::VirtualTimer),
            reason => Err(format!("unknown HVF diagnostic exit reason {reason}")),
        }
    }
    /// The owner holds the VM execution gate with all peers parked. Arm
    /// single-step so only the faulting instruction can use the open page.
    fn step_code_write(&self) -> Result<Option<Trap>, String> {
        let mdscr = self.sys(ffi::MDSCR)?;
        let pc = self.reg(ffi::PC)?;
        self.set_sys(ffi::MDSCR, mdscr | 1)?;
        let result = (|| {
            loop {
                self.set_reg(ffi::PSTATE, self.reg(ffi::PSTATE)? | (1 << 21))?;
                self.run_native("retry watched store")?;
                let exit = unsafe { *self.exit };
                match exit.reason {
                    // An async barrier may have left a canceled-entry latch.
                    0 if self.reg(ffi::PC)? == pc => continue,
                    0 if self.reg(ffi::PC)? == pc.wrapping_add(4) => return Ok(None),
                    1 if exit.exception.syndrome >> 26 == 0x32 => return Ok(None),
                    1 => {
                        return Ok(Some(Trap {
                            syndrome: exit.exception.syndrome,
                            virtual_address: exit.exception.virtual_address,
                            physical_address: exit.exception.physical_address,
                        }));
                    }
                    reason => return Err(format!("unexpected HVF code store retry exit {reason}")),
                }
            }
        })();
        let restore = self.set_reg(ffi::PSTATE, self.reg(ffi::PSTATE)? & !(1 << 21));
        self.set_sys(ffi::MDSCR, mdscr)?;
        restore?;
        result
    }
    fn execute(&mut self, op: Op) -> Result<Value, String> {
        match op {
            Op::Read(r) => Ok(Value::Bytes(self.read(r)?)),
            Op::Write(r, b) => {
                self.write(r, &b)?;
                Ok(Value::Empty)
            }
            Op::Translate(a, k) => Ok(Value::Address(self.translate(a, k)?)),
            Op::RunToNativeExit => Ok(Value::NativeExit(self.run_to_native_exit()?)),
            Op::StepCodeWrite => Ok(Value::CodeWriteStep(self.step_code_write()?)),
            Op::Snapshot => Ok(Value::Registers(Box::new(self.snapshot()?))),
            Op::Restore(s) => {
                self.restore(*s)?;
                Ok(Value::Empty)
            }
            Op::Interrupt(line, level) => {
                self.interrupts[usize::from(line == Interrupt::Fiq)] = level;
                Ok(Value::Empty)
            }
            Op::FastWindows(windows) => {
                self.fast_windows = windows;
                Ok(Value::Empty)
            }
            _ => Err("invalid HVF command in this state".into()),
        }
    }
}
impl Drop for Processor {
    fn drop(&mut self) {
        if let Some(profile) = &self.loop_profile {
            for (stage, &(samples, ns)) in LOOP_STAGES.iter().zip(&profile.samples) {
                eprintln!(
                    "FUJIMOD HVF loop stage cpu={} stage={stage} samples={samples} ns={ns}",
                    self.cpu
                );
            }
        }
        if self.poll_skips != 0 {
            eprintln!(
                "FUJIMOD poll rounds: vCPU {} skipped {} times, {} guest ns",
                self.cpu, self.poll_skips, self.poll_skipped_ns
            );
        }
        if let Some(histogram) = self.fast_read_histogram.get_mut().take() {
            let mut rows: Vec<_> = histogram.into_iter().collect();
            rows.sort_by_key(|&(key, n)| (std::cmp::Reverse(n), key));
            let total: u64 = rows.iter().map(|(_, n)| n).sum();
            eprintln!(
                "FUJIMOD fast read histogram: vCPU {} served {total} device reads in place",
                self.cpu
            );
            for ((address, pc), n) in rows.into_iter().take(12) {
                eprintln!(
                    "FUJIMOD fast read histogram: vCPU {} read {address:#x} pc={pc:#x} count={n}",
                    self.cpu
                );
            }
        }
        self.vm
            .monitors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unregister(self.monitor);
        unsafe {
            let _ = ffi::hv_vcpu_destroy(self.cpu);
        }
    }
}
pub fn serve(
    vm: Arc<Machine>,
    shared: Arc<Shared>,
    commands: mpsc::Receiver<Op>,
    reply: mpsc::SyncSender<Result<Value, String>>,
    events: mpsc::SyncSender<Event>,
    ready: mpsc::Sender<Result<u64, String>>,
) {
    // A camera core is never descheduled. Firmware rendezvous assume a
    // spinning peer keeps pace, so a vCPU must not yield to background host
    // work while it runs guest code.
    let qos = unsafe { ffi::pthread_set_qos_class_self_np(ffi::QOS_CLASS_USER_INTERACTIVE, 0) };
    if qos != 0 {
        let _ = ready.send(Err(format!("set HVF vCPU QoS: {qos}")));
        return;
    }
    let mut p = match Processor::create(vm, shared, reply) {
        Ok(p) => p,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(p.cpu));
    loop {
        // A reserved worker may reuse its reservation for the next cohort.
        // Block in the channel so it consumes no reservation while idle.
        let op = if p.cohort_reservation.is_some() {
            commands.recv()
        } else {
            handoff_recv(&commands)
        };
        let Ok(op) = op else { break };
        if !matches!(&op, Op::Run(_, ExecutionPolicy::Interactive, _, Some(_))) {
            p.cohort_reservation = None;
        }
        match op {
            Op::Shutdown => {
                let _ = p.reply.send(Ok(Value::Empty));
                break;
            }
            Op::Run(request, policy, observe, start) => {
                let queued = if window_probe_enabled() {
                    p.shared.window_probe_queued_ns.swap(0, Ordering::AcqRel)
                } else {
                    0
                };
                if queued != 0 {
                    p.shared.record_fixed(FixedStage::CommandWake, Some(queued));
                }
                let profile_run = policy == ExecutionPolicy::Interactive;
                if let Some(budget) = p.wall_budget.as_ref().filter(|_| profile_run) {
                    budget.begin(queued, p.exec_time().ok());
                }
                let result = p.run(request, policy, observe, start, &events, &commands);
                p.publish_parked();
                if let Some(budget) = p.wall_budget.as_ref().filter(|_| profile_run) {
                    budget.finish(p.exec_time().ok());
                }
                if window_probe_enabled() {
                    p.shared
                        .window_probe_finished_ns
                        .store(window_probe_ns(), Ordering::Release);
                }
                let _ = events.send(Event::Done(result));
                p.shared.notify_run_wakeup();
            }
            op => {
                let result = p.execute(op);
                p.publish_parked();
                let _ = p.reply.send(result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_progress_and_wait_preserve_deadlines_and_unbounded_runs() {
        assert_eq!(host_to_guest_ns(40_000_000, 1), 40_000_000);
        assert_eq!(guest_to_host_wait_ns(40_000_000, 1), 40_000_000);
        assert_eq!(host_to_guest_ns(10_000_000, 4), 40_000_000);
        assert_eq!(guest_to_host_wait_ns(40_000_000, 4), 10_000_000);
        assert_eq!(guest_to_host_wait_ns(40_000_001, 4), 10_000_001);
        assert_eq!(guest_to_host_wait_ns(0, 4), 1);
        assert_eq!(host_to_guest_ns(u64::MAX, 16), u64::MAX);
        assert_eq!(guest_to_host_wait_ns(u64::MAX, 16), u64::MAX);
        assert_eq!(guest_to_host_wait_ns(u64::MAX - 1, 16), 1 << 60);
    }

    #[test]
    fn counter_reads_use_the_guest_clock_and_decline_writes() {
        fn syndrome(encoding: u16, rt: u64) -> u64 {
            let r = arm::SystemRegister::from_encoding(encoding);
            (0x18 << 26)
                | (1 << 25)
                | (u64::from(r.op0) << 20)
                | (u64::from(r.op2) << 17)
                | (u64::from(r.op1) << 14)
                | (u64::from(r.crn) << 10)
                | (rt << 5)
                | (u64::from(r.crm) << 1)
                | 1
        }
        let clock = Clock {
            now: 48,
            phase: 0,
            ratio: timeline::Ratio::new(2, 1).unwrap(),
        };
        let counters = FastCounters {
            counter_hz: 8,
            ticks_per_second: 4,
            pmu_hz: 32,
            pmu_control: 9,
            pmu_enabled: true,
            pmu_offset: 10,
            pmu_anchor: 40,
        };
        for (register, value) in [(0xdf00, 8), (0xdf01, 120), (0xdce8, 12)] {
            for rt in [0, 31] {
                let read = syndrome(register, rt);
                assert_eq!(
                    fast_counter_read(read, clock, 24, counters),
                    Some((rt as u32, value))
                );
                assert_eq!(fast_counter_read(read & !1, clock, 24, counters), None);
            }
        }
        assert_eq!(
            fast_counter_read(syndrome(0xdf11, 0), clock, 0, counters),
            None
        );
        assert_eq!(
            fast_counter_read(syndrome(0xdce8, 0), Clock { now: 10, ..clock }, 0, counters),
            None
        );
    }

    #[test]
    fn published_lookup_tries_matching_descriptors_in_order() {
        use std::sync::atomic::{AtomicU16, AtomicU32};

        let reads = [
            FastMmioRead::atomic_u32(4, Arc::new(AtomicU32::new(3))),
            FastMmioRead::clocked_u32(8, Arc::new(|tick| (tick < 20).then_some((7, 20)))),
            FastMmioRead::atomic_u16(8, Arc::new(AtomicU16::new(8))),
            FastMmioRead::atomic_u32(8, Arc::new(AtomicU32::new(9))),
            FastMmioRead::atomic_u32(12, Arc::new(AtomicU32::new(10))),
        ];
        for read in &reads {
            read.set_enabled(true);
        }
        let window = FastWindow {
            base: 0,
            end: 16,
            offset: 0,
            reads: Arc::from(reads),
            permissions: 1,
            shared: None,
        };
        assert_eq!(window.published_read(8, 4, Some(19)), Some((7, Some(20))));
        assert_eq!(window.published_read(8, 4, Some(20)), Some((9, None)));
        assert_eq!(window.published_read(8, 2, Some(19)), Some((8, None)));
        assert_eq!(window.published_read(6, 4, Some(19)), None);
        assert_eq!(window.published_read(12, 2, Some(19)), None);
    }

    #[test]
    fn isv_accepts_scalar_transfers_and_declines_incomplete_syndromes() {
        let syndrome = (0x24 << 26)
            | (1 << 25)
            | (1 << 24)
            | (1 << 22)
            | (1 << 21)
            | (31 << 16)
            | (1 << 15)
            | 0x07;
        let trap = Trap {
            syndrome,
            virtual_address: 0x456,
            physical_address: 0x8456,
        };
        assert_eq!(
            decode_mmio_from_esr(&trap),
            Some(IsvMmio {
                physical: 0x8456,
                size: 2,
                register: 31,
                load: true,
                signed: true,
                wide: true,
            })
        );
        for bit in [26, 24, 10, 9, 8, 7, 6, 5] {
            assert_eq!(
                decode_mmio_from_esr(&Trap {
                    syndrome: syndrome ^ (1 << bit),
                    ..trap
                }),
                None,
                "syndrome bit {bit}",
            );
        }
        assert_eq!(
            decode_mmio_from_esr(&Trap {
                physical_address: 0x8fff,
                ..trap
            }),
            None,
        );
        assert_eq!(
            decode_mmio_from_esr(&Trap {
                syndrome: syndrome ^ (1 << 21),
                ..trap
            }),
            None,
        );
    }
}
