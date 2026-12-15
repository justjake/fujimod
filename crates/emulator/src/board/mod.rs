//! Board execution and device scheduling above the CPU backend boundary.
#[cfg(test)]
mod a53_model_tests;
#[cfg(test)]
mod accounting_equivalence_tests;
pub mod aprofile;
pub mod armv7a;
pub mod bus;
mod callback_timing;
mod code_shadow;
#[cfg(test)]
mod code_shadow_tests;
pub mod continuation;
pub mod decoder;
#[cfg(test)]
mod decoder_tests;
pub mod discovery;
pub mod domain;
mod execute_in_place;
#[cfg(test)]
mod execute_in_place_tests;
pub mod factory;
pub mod harness;
#[cfg(test)]
mod harness_device_policy_tests;
#[cfg(test)]
mod harness_store_tests;
mod host;
mod interactive;
pub mod keyframe;
mod loops;
pub mod memory;
#[cfg(test)]
mod memory_tests;
pub mod mprofile;
mod mprofile_blocks;
#[cfg(test)]
mod mprofile_blocks_tests;
pub mod observation;
#[cfg(test)]
mod observation_tests;
mod observe;
#[cfg(not(target_os = "emscripten"))]
mod parallel_bus;
mod poll_loops;
#[cfg(test)]
mod poll_tests;
pub mod preservation;
#[cfg(test)]
mod preservation_tests;
pub mod read_watch;
#[cfg(test)]
mod restart_tests;
pub mod run_report;
mod schedule;
mod startup;
pub use startup::StartupDeviceWrite;
#[cfg(test)]
mod schedule_tests;
#[cfg(test)]
mod settle_access_tests;
mod spin_wait;
mod state;
#[cfg(test)]
mod store_hook_tests;
#[cfg(test)]
mod tests;
mod thumb_accounting;
#[cfg(test)]
mod translation_device_tests;
#[cfg(test)]
mod translation_execution_tests;
#[cfg(test)]
mod translation_matrix_tests;
#[cfg(test)]
mod translation_tests;
mod windows;
#[cfg(test)]
mod workers_tests;
pub mod write_watch;
use bus::Bus;
pub use fujimod_emulator_cpu::GuestProfilePhase;
use fujimod_emulator_cpu::timeline::{Ratio, Target, Timeline};
use fujimod_emulator_cpu::{
    Access, Cpu, ExecutionPolicy, Exit, Hook, HookId, HookRange, Interrupt, Mmio, Model, Register,
    Run, arm64,
};
use fujimod_emulator_devices::{Host, Record};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

pub use state::{BoardState, FrameState, ProcessorState};

mod interrupts;
pub use interrupts::{InterruptMap, InterruptRegisters};
struct CoreInterruptMap {
    device: usize,
    inputs: Box<dyn fujimod_emulator_devices::bus::CoreInterrupts>,
}
/// Whether the board observes every instruction entry of this processor
/// (`before`), instead of settling its entries in batches.
fn observes_every_instruction(cpu: &dyn Cpu) -> bool {
    let features = cpu.features();
    !(features.architectural_exits
        && features.instruction_progress
        && features.tighten_instruction_limit)
}
fn mprofile_batches(cpu: &dyn Cpu) -> bool {
    cpu.model() == Model::CortexM4 && !observes_every_instruction(cpu)
}
fn device_workers(policy: ExecutionPolicy, preference: usize) -> usize {
    match policy {
        ExecutionPolicy::Exact => 0,
        ExecutionPolicy::Interactive => preference,
    }
}
fn prepare_device_workers(policy: ExecutionPolicy, preference: usize) -> Result<(), String> {
    let count = device_workers(policy, preference);
    if fujimod_emulator_devices::work::worker_count() != count {
        fujimod_emulator_devices::work::configure(count)?;
    }
    Ok(())
}

fn engine_run_boundary(
    timeline: &Timeline,
    instruction_limit: u64,
    until: Option<u64>,
    lag: u64,
) -> Result<fujimod_perf::EngineEndReason, String> {
    use fujimod_perf::EngineEndReason;

    let ratio = timeline.ratio();
    let now = timeline.now();
    let phase = timeline.phase();
    let event = timeline.next_event();
    let event_budget = event
        .map(|event| {
            ratio
                .budget(now, phase, event.at)
                .map(|budget| budget.saturating_add(lag))
        })
        .transpose()?
        .unwrap_or(u64::MAX);
    let until_budget = until
        .map(|until| {
            ratio
                .budget(now, phase, until)
                .map(|budget| budget.saturating_add(lag))
        })
        .transpose()?
        .unwrap_or(u64::MAX);

    if event_budget <= instruction_limit && event_budget <= until_budget {
        return Ok(match event.map(|event| event.target) {
            Some(Target::DeviceEvent(_) | Target::DeviceDeadline(_) | Target::DomainEvent) => {
                EngineEndReason::DeviceDeadline
            }
            _ => EngineEndReason::OtherExit,
        });
    }
    if instruction_limit <= until_budget {
        Ok(EngineEndReason::QuantumOrInstructionBudget)
    } else {
        Ok(EngineEndReason::OtherExit)
    }
}

fn engine_end_reason(
    exit: Option<Exit>,
    instructions: u64,
    instruction_limit: u64,
    boundary: fujimod_perf::EngineEndReason,
    watch_or_observer_stop: bool,
    failed: bool,
    interrupted_by_scheduler: bool,
) -> fujimod_perf::EngineEndReason {
    use fujimod_perf::EngineEndReason;

    if watch_or_observer_stop {
        return EngineEndReason::WatchOrObserverStop;
    }
    if !failed {
        match exit {
            Some(Exit::Stopped) if instructions >= instruction_limit => {
                return match boundary {
                    EngineEndReason::QuantumOrInstructionBudget
                    | EngineEndReason::DeviceDeadline => boundary,
                    _ => EngineEndReason::OtherExit,
                };
            }
            Some(Exit::Stopped) if !interrupted_by_scheduler => {
                return EngineEndReason::WatchOrObserverStop;
            }
            _ => (),
        }
    }
    EngineEndReason::OtherExit
}

#[derive(Clone, Copy)]
enum StoreObserverReason {
    ExplicitWriteWatchOverlap,
    MProfileAliasWrite,
    LiveExclusiveReservation,
    RestartAttempt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunCode {
    Unknown,
    Running(usize),
    DmaStopped(usize),
}
impl RunCode {
    fn is_running(self, core: usize) -> bool {
        self == Self::Running(core)
    }
    fn is_dma_stopped(self, core: usize) -> bool {
        self == Self::DmaStopped(core)
    }
    fn keeps_shadow(self, core: usize) -> bool {
        self.is_running(core) || self.is_dma_stopped(core)
    }
}

#[derive(Clone, Default)]
struct StoreObserverCounters {
    callbacks_total: u64,
    completed_callbacks: u64,
    early_restart_attempts: u64,
    failed_before_classification: u64,
    callbacks_with_any_observed_reason: u64,
    callbacks_with_multiple_observed_reasons: u64,
    no_recorded_reason: u64,
    explicit_write_watch_overlaps: u64,
    mprofile_alias_writes: u64,
    code_shadow_store_checks: u64,
    live_exclusive_reservation_before_write: u64,
}

impl StoreObserverCounters {
    fn observe_reason(&mut self, reason: StoreObserverReason) {
        let counter = match reason {
            StoreObserverReason::ExplicitWriteWatchOverlap => {
                &mut self.explicit_write_watch_overlaps
            }
            StoreObserverReason::MProfileAliasWrite => &mut self.mprofile_alias_writes,
            StoreObserverReason::LiveExclusiveReservation => {
                &mut self.live_exclusive_reservation_before_write
            }
            StoreObserverReason::RestartAttempt => &mut self.early_restart_attempts,
        };
        *counter = counter.saturating_add(1);
    }

    fn finish_observation(&mut self, reasons: u8, complete: bool) {
        if reasons != 0 {
            self.callbacks_with_any_observed_reason =
                self.callbacks_with_any_observed_reason.saturating_add(1);
        }
        if reasons > 1 {
            self.callbacks_with_multiple_observed_reasons = self
                .callbacks_with_multiple_observed_reasons
                .saturating_add(1);
        }
        if complete {
            self.completed_callbacks = self.completed_callbacks.saturating_add(1);
            if reasons == 0 {
                self.no_recorded_reason = self.no_recorded_reason.saturating_add(1);
            }
        }
    }

    fn json(&self) -> Value {
        serde_json::json!({
            "callbacks_total": self.callbacks_total,
            "completed_callbacks": self.completed_callbacks,
            "early_restart_attempts": self.early_restart_attempts,
            "failed_before_classification": self.failed_before_classification,
            "callbacks_with_any_observed_reason": self.callbacks_with_any_observed_reason,
            "callbacks_with_multiple_observed_reasons": self.callbacks_with_multiple_observed_reasons,
            "no_recorded_reason": self.no_recorded_reason,
            "explicit_write_watch_overlaps": self.explicit_write_watch_overlaps,
            "mprofile_alias_writes": self.mprofile_alias_writes,
            "code_shadow_store_checks": self.code_shadow_store_checks,
            "live_exclusive_reservation_before_write": self.live_exclusive_reservation_before_write,
            "reason_counts_are_nonexclusive": true,
        })
    }
}

struct State {
    /// Shared with the bus that watches device publications, so it may move
    /// with a domain to the processor thread that services it.
    continuation: std::sync::Arc<std::sync::Mutex<continuation::Stops>>,
    host_pause: Rc<Cell<bool>>,
    execution_policy: ExecutionPolicy,
    // Host computation preference; absent from fingerprints and keyframes.
    device_workers: usize,
    // The picture the board's imaging models present: a host input, absent from
    // fingerprints, keyframes and checkpoints. `None`: the flat stand-in.
    host_scene: Option<fujimod_emulator_devices::HostSceneSlot>,
    // Host run boundary, not a device deadline or persistent modeled state.
    clock_limit: Option<u64>,
    power_off: bool,
    memory: Rc<memory::Memory>,
    bus: Bus,
    domain: Option<domain::Service>,
    timeline: Timeline,
    interrupts: Option<InterruptMap>,
    core_interrupts: Vec<Option<CoreInterruptMap>>,
    interrupt_changed: Vec<bool>,
    released: Vec<bool>,
    release_state_changed: bool,
    /// An interrupt input, a reset or a processor deadline changed since the
    /// last pin push. Host-only: a push with this clear changes nothing.
    pins_dirty: bool,
    waiting: Vec<bool>,
    /// Released cores that wait in WFI until an SGI is pending for them (see factory).
    parked_until_sgi: Vec<bool>,
    waiting_event: Vec<bool>,
    events: Vec<bool>,
    window_events: Option<std::sync::Arc<fujimod_emulator_cpu::events::WindowEvents>>,
    /// Set by window workers' direct interrupt-controller accesses.
    gic_guest_accessed: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pins: Vec<(bool, bool)>,
    interrupt_delivery: Vec<bool>,
    instructions: Vec<u64>,
    epoch_instructions: Vec<u64>,
    accounted: Vec<u64>,
    deadlines: Vec<Option<u64>>,
    generations: Vec<u64>,
    error: Option<String>,
    records: Vec<Record>,
    irq_observations: Option<(usize, Vec<Value>)>,
    console: Vec<String>,
    frames: std::collections::BTreeMap<usize, fujimod_emulator_devices::graphics::scanout::Frame>,
    run_timing: run_report::Timing,
    outputs: std::collections::BTreeMap<usize, Value>,
    mprofile: Vec<Option<mprofile::ProfileSlot>>,
    aprofile: Vec<Option<aprofile::Profile>>,
    armv7a: Vec<Option<armv7a::Profile>>,
    /// ARMv7-A engines that complete an SEV nothing waits for themselves.
    send_events: Vec<Option<std::sync::Arc<fujimod_emulator_cpu::armv7a::SendEvents>>>,
    // Observational, outside keyframes: IRQ and disabled-VFP entries the
    // board performed on ARMv7-A cores.
    armv7a_entries: Vec<fujimod_emulator_cpu::armv7a::Entries>,
    entry_points: Vec<Vec<Weak<observation::EntryPoints>>>,
    implementation_cluster: aprofile::cortex_a53::Registers,
    unmodeled_system: std::collections::BTreeMap<(usize, u16, u64), (u64, u64)>,
    processor_deadlines: Vec<Option<u64>>,
    processor_generations: Vec<u64>,
    reset_contexts: Vec<Option<Box<dyn fujimod_emulator_cpu::Snapshot>>>,
    exclusive: fujimod_emulator_cpu::exclusive::Shared,
    // Consecutive resumes of this processor share unchanged external backing.
    // DmaStopped preserves the stop reason for end-of-slice shadow handling,
    // while remaining a peer boundary for every later reader.
    code_run: RunCode,
    // Host-only: Exact can finish a slice after a DMA that touches none of the
    // running M-profile processor's mapped RAM, then mark the next peer epoch.
    code_write_deferred: bool,
    // Host-only: proves an M-profile processor's translations still match
    // memory after a peer ran, so its code cache survives the peer's slice.
    code_shadow: Vec<Option<code_shadow::CodeShadow>>,
    // Host-only: block execution of M-profile processors.
    blocks: Vec<Option<mprofile_blocks::Blocks>>,
    // Host-only: entries the instruction observer saw in the current engine
    // run, as the engine's own counter counts them.
    run_entries: Vec<u64>,
    // Host-only: poll loop fast-forward of AArch64 processors.
    polls: poll_loops::Polls,
    // Host-only: AArch64 processors held in a proven RAM spin.
    spins: spin_wait::Spins,
    // Host-only: lets an instruction observer skip interrupt bookkeeping
    // that provably has nothing to do.
    settled: Settled,
    active_slice: Option<schedule::Slice>,
    parallel: Option<interactive::Epoch>,
    #[cfg(not(target_os = "emscripten"))]
    overlap: Option<windows::OverlapEffects>,
    decoders: decoder::Decoders,
    /// The isolated caller's device policy, while a harness session holds one.
    device_guard: Option<harness::DeviceGuard>,
    memory_access: bool,
    mprofile_loops: loops::MProfileLoops,
    access_histogram: Option<access_histogram::SharedStatistics>,
    store_observer: Option<Vec<StoreObserverCounters>>,
    callback_service_time: Option<callback_timing::SharedStatistics>,
}
/// Host-only record that pushing interrupt pins and refreshing processor
/// deadlines is a fixed point.
///
/// An instruction observer repeats both before every instruction. Between two
/// instructions of one run, their inputs change only through a device event,
/// an MMIO or system access, an architectural entry the observer itself
/// performs, or guest time reaching a generic timer compare. Every such
/// change clears this record; while it stands, both calls would recompute the
/// values already stored, so the observer skips them.
struct Settled {
    /// The last full pin push left every value as it found it, so repeating
    /// it at the same timer outputs changes nothing.
    pass: bool,
    /// Both calls are a fixed point until guest time reaches `until`.
    armed: bool,
    until: u64,
    /// While armed: the M-profile processor whose observer armed this found
    /// no exception ready. Its pending scan finds the same until this record
    /// is cleared.
    idle: Option<usize>,
    /// Recompute every `verify`th skipped call and refuse any difference;
    /// zero never verifies. Debug builds verify every skip.
    verify: u32,
    skipped: u32,
    /// Observer entries that skipped, and that ran, the bookkeeping.
    skips: u64,
    full: u64,
}
impl Settled {
    fn new() -> Self {
        Self {
            pass: false,
            armed: false,
            until: 0,
            idle: None,
            verify: std::env::var("FUJIMOD_VERIFY_SETTLED")
                .ok()
                .and_then(|period| period.parse().ok())
                .unwrap_or(u32::from(cfg!(debug_assertions))),
            skipped: 0,
            skips: 0,
            full: 0,
        }
    }
    #[inline]
    fn clear(&mut self) {
        self.pass = false;
        self.armed = false;
        self.idle = None;
    }
    /// The fixed-point record, to restore after an access that changed
    /// nothing it covers.
    #[inline]
    fn record(&self) -> (bool, bool, u64, Option<usize>) {
        (self.pass, self.armed, self.until, self.idle)
    }
    #[inline]
    fn restore(&mut self, (pass, armed, until, idle): (bool, bool, u64, Option<usize>)) {
        (self.pass, self.armed, self.until, self.idle) = (pass, armed, until, idle);
    }
    /// Whether to recompute this skipped call.
    #[inline]
    fn verifies(&mut self) -> bool {
        if self.verify == 0 {
            return false;
        }
        self.skipped = self.skipped.wrapping_add(1);
        self.skipped.is_multiple_of(self.verify)
    }
}
struct Binding {
    state: Rc<RefCell<State>>,
    callback_service_time: Option<callback_timing::SharedStatistics>,
    cpus: Weak<Vec<Rc<dyn Cpu>>>,
    mmio_callback_counts: Rc<RefCell<Vec<u64>>>,
    core: usize,
    base: u64,
    // This backend's clock is owned by the ordered board. Its descriptors
    // are evaluated after the access reaches the bus timeline.
    published_reads: Vec<fujimod_emulator_cpu::FastMmioRead>,
    shared_mmio: Option<std::sync::Arc<dyn fujimod_emulator_cpu::SharedMmio>>,
    published_hits: Cell<u64>,
    /// The store hook is installed only so a store clears a reservation a
    /// concurrently running peer may hold. While no reservation is live, a
    /// store does what it would do without the hook: nothing.
    stores_clear_reservations_only: Cell<bool>,
}

/// High bit marking a projected-read source that lives on the domain bus.
const DOMAIN_SOURCE: usize = 1 << (usize::BITS - 1);

/// Device-published reads a CPU mapping receives from every bus that owns
/// part of its physical page.
fn bus_fast_reads(
    bus: &bus::Bus,
    domain: Option<&domain::Service>,
    physical: u64,
    bytes: usize,
) -> Vec<(u64, fujimod_emulator_devices::bus::FastReadValue)> {
    let in_shared = bus.contains_range(physical, bytes);
    let in_domain = domain.is_some_and(|domain| domain.owns_range(physical, bytes));
    let mut reads = Vec::new();
    if !in_domain {
        reads.extend(bus.fast_reads(physical, bytes));
    }
    if let Some(domain) = domain.filter(|_| !in_shared) {
        reads.extend(domain.fast_reads(physical, bytes));
    }
    reads.sort_by_key(|(offset, _)| *offset);
    reads
}

/// The descriptors a processor receives for one page.
struct FastPathPlan {
    all: Vec<fujimod_emulator_cpu::FastMmioRead>,
    engine: Vec<fujimod_emulator_cpu::FastMmioRead>,
    published: Vec<fujimod_emulator_cpu::FastMmioRead>,
}
fn fast_path_plan(
    reads: Vec<(u64, fujimod_emulator_devices::bus::FastReadValue)>,
    is_m4: bool,
) -> FastPathPlan {
    let mut all = Vec::new();
    let mut engine = Vec::new();
    let mut published = Vec::new();
    for (offset, value) in reads {
        let (read, atomic) = match value {
            fujimod_emulator_devices::bus::FastReadValue::AtomicU16(value) => (
                fujimod_emulator_cpu::FastMmioRead::atomic_u16(offset, value),
                true,
            ),
            fujimod_emulator_devices::bus::FastReadValue::AtomicU32(value) => (
                fujimod_emulator_cpu::FastMmioRead::atomic_u32(offset, value),
                true,
            ),
            fujimod_emulator_devices::bus::FastReadValue::ClockedU16(read) => (
                fujimod_emulator_cpu::FastMmioRead::clocked_u16(offset, read),
                false,
            ),
            fujimod_emulator_devices::bus::FastReadValue::ClockedU32(read) => (
                fujimod_emulator_cpu::FastMmioRead::clocked_u32(offset, read),
                false,
            ),
            fujimod_emulator_devices::bus::FastReadValue::ConsumingU32(read) => (
                fujimod_emulator_cpu::FastMmioRead::consuming_u32(offset, read),
                false,
            ),
        };
        all.push(read.clone());
        if is_m4 && !atomic {
            // Clocked and consuming reads on an M-profile processor need
            // the board's settled bus tick or side-effect ordering.
            published.push(read);
        } else {
            engine.push(read);
        }
    }
    FastPathPlan {
        all,
        engine,
        published,
    }
}

/// Whether neither bus is observing, so published and projected reads may
/// bypass ordinary device callbacks.
fn board_loop_window(state: &State) -> bool {
    state.bus.loop_window()
        && state
            .domain
            .as_ref()
            .is_none_or(|domain| domain.loop_window())
}

/// Why a core's on-demand store hook is installed.
#[derive(Clone, Copy, Debug)]
struct StoreHookNeed {
    /// A peer running concurrently may hold a reservation this core's stores clear.
    concurrent_reservations: bool,
    /// An explicit write watch is armed.
    watching: bool,
    /// A framework reservation is live at the run's start.
    reserved: bool,
    /// A peer is held in a spin on RAM this core's stores may change.
    spinning: bool,
}
impl StoreHookNeed {
    fn installed(self) -> bool {
        self.concurrent_reservations || self.watching || self.reserved || self.spinning
    }
    /// A store has work only while a reservation is live.
    fn clears_reservations_only(self) -> bool {
        self.concurrent_reservations && !self.watching && !self.reserved && !self.spinning
    }
}

fn callback_service_sample(
    binding: &Binding,
    cpus: &[Rc<dyn Cpu>],
    kind: callback_timing::CallbackKind,
) -> Option<callback_timing::SampledCallback> {
    let statistics = binding.callback_service_time.as_ref()?;
    if cpus[binding.core].model() != fujimod_emulator_cpu::Model::CortexM4 {
        return None;
    }
    callback_timing::count(statistics, binding.core, kind)
}

/// Memory class the MAIR attribute of a translated page selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemoryKind {
    Normal,
    Device,
}
/// Classify one MAIR attribute byte. `None` is the MMU-disabled Device regime.
/// Every attribute the walker cannot classify refuses instead of guessing.
fn memory_kind(mair: u64, attribute: Option<u8>) -> Result<MemoryKind, String> {
    let Some(index) = attribute else {
        return Ok(MemoryKind::Device);
    };
    let attribute = ((mair >> (8 * u32::from(index & 7))) & 0xff) as u8;
    match attribute & 0xc0 {
        0x00 => Ok(MemoryKind::Device),
        // Write-through, write-back and allocation hints behave alike without
        // modeled caches, so every non-Device encoding is ordinary RAM.
        _ => Ok(MemoryKind::Normal),
    }
}
type ShootingScreenObserver = Box<dyn Fn(&Board) -> bool>;

/// Devices and callbacks have one owner. Interactive native processors run
/// concurrently between barriers; exact execution uses ordered slices.
pub struct Board {
    cpus: Rc<Vec<Rc<dyn Cpu>>>,
    state: Rc<RefCell<State>>,
    shooting_screen_observer: Option<ShootingScreenObserver>,
    access_histogram: Option<access_histogram::SharedStatistics>,
    run_wakeup: fujimod_emulator_cpu::RunWakeup,
    // Native hooks hold raw pointers into each box; boxing keeps them stable as the Vec grows.
    #[allow(clippy::vec_box)]
    bindings: Vec<Box<Binding>>,
    hooks: Vec<(usize, HookId)>,
    /// The owner of every hook the execution core holds or may hold for
    /// itself, in construction order: the synchronization barrier, the
    /// instruction observer and the board store hook. Which of them are
    /// installed at an instant, and whether block execution replaced the
    /// observer, is a host choice; snapshots and keyframes bind to this list
    /// and to the hooks other owners installed (`hook_wiring`).
    execution_hooks: Vec<usize>,
    /// Per core, the synchronization barrier's hook.
    barrier_hooks: Vec<Option<HookId>>,
    /// Per core, the instruction observer's hook (`before`), when installed.
    observer_hooks: Vec<Option<HookId>>,
    /// Per core, the hooks that block execution installed.
    block_hooks: Vec<Vec<HookId>>,
    /// Per core, the board store hook (`written`) when it is always installed.
    store_hooks: Vec<Option<HookId>>,
    /// Host run control: M-profile processors may run in block execution.
    /// Off unless the board's owner asks for it (`set_block_execution`): a
    /// processor in block execution has no instruction observer, so the
    /// M-profile loop windows (`loops`) do not run for it.
    block_execution: Cell<bool>,
    /// Host run control: poll loops of M-profile processors in block
    /// execution are fast-forwarded. The caller selects this per board.
    poll_loops: Cell<bool>,
    /// Per core: its board store hook is installed only while it has work,
    /// and the installed hook.
    store_hooks_on_demand: Vec<Option<Option<HookId>>>,
    /// Host-only: how often an on-demand store hook was installed.
    store_hook_installs: Cell<u64>,
    /// Native MMIO maps as (core, address, bytes, physical base).
    mmio: Vec<(usize, u64, usize, u64)>,
    /// Atomic fast-read descriptors installed directly on Cortex-M4 MMIO maps.
    m4_engine_reads: Vec<fujimod_emulator_cpu::FastMmioRead>,
    mmio_callback_counts: Rc<RefCell<Vec<u64>>>,
    parallel_window_ticks: Option<windows::WindowTicks>,
    #[cfg(not(target_os = "emscripten"))]
    window_services: std::sync::Arc<parallel_bus::WindowServices>,
    interactive_windows: Cell<u64>,
    interactive_host_duration_ns: Cell<u128>,
    /// Per processor: ordered slices outside interactive windows and the
    /// host time from preparing each to its end.
    ordered_slices: RefCell<Vec<(u64, u128)>>,
    next_core: Cell<usize>,
    slice_left: Cell<usize>,
    quantum: Cell<Option<usize>>,
    // CPUs must be destroyed before the VM, and the VM before borrowed RAM.
    retained_engines: Option<factory::Engines>,
    physical_memory: Rc<memory::Memory>,
    host_pause: Rc<Cell<bool>>,
    // Passive host reporting; excluded from modeled state and checkpoints.
    progress_observer: Option<Box<dyn FnMut(u64)>>,
    guest_profile_active: Cell<bool>,
    isolated_core: Cell<Option<usize>>,
    /// An isolated caller session is open: its store hook must see every
    /// guest store, so exclusives stay in the engine.
    isolated_caller: Cell<bool>,
    // Host run control and its outcome; excluded from modeled state.
    idle_stop: Cell<bool>,
    idle_stopped: Cell<bool>,
    continuation: Option<Box<continuation::StoreWatch>>,
    /// Processor address views of RAM, from the checked graph.
    mappings: Vec<factory::MemoryMap>,
    read_set: RefCell<Option<continuation::ReadSet>>,
    // Native hooks hold raw pointers into each box; boxing keeps them stable as the Vec grows.
    #[allow(clippy::vec_box)]
    watches: Vec<Box<observe::Watch>>,
    /// The CPU hooks of `watches`, in installation order.
    watch_hooks: Vec<observe::WatchHook>,
    /// The `--watch-reads` observer, when armed.
    read_watch: Option<read_watch::ReadWatch>,
    /// A watch recorded a first entry since the hooks were last fitted.
    watch_recorded: Rc<Cell<bool>>,
    /// The board instruction count before which recorded watches keep their
    /// hooks, and the interval to the next such count.
    watch_prune: Cell<(u64, u64)>,
    entries: Rc<RefCell<observe::Entries>>,
    // Native hooks hold raw pointers into each box; boxing keeps them stable as the Vec grows.
    #[allow(clippy::vec_box)]
    discovery_stub_contexts: Vec<Box<discovery::CalleeStubContext>>,
    translation_cache_size_bytes: u32,
    /// Execute-in-place pages, by physical page (`ExecuteInPlace`).
    xip: RefCell<std::collections::BTreeMap<u64, XipPage>>,
    /// Cores whose window run stopped at a fetch from a device page, with
    /// the fetch address, for the owner to map after the window.
    window_fetches: RefCell<Vec<(usize, u64)>>,
    /// Per (core, virtual page), the MMIO binding an execute-in-place page
    /// returns to once its copy is stale. Native maps hold raw pointers.
    xip_bindings: RefCell<std::collections::BTreeMap<(usize, u64), Box<Binding>>>,
    /// Global device ids to the bus and local id that own each device.
    devices: Vec<bus::DeviceSlot>,
}
/// A device page copied for execution, and where each processor maps it.
struct XipPage {
    data: Box<[u8; 4096]>,
    device: usize,
    epoch: u64,
    maps: Vec<(usize, u64)>,
}
impl Board {
    /// Per processor translation cache size selected when the board was built.
    pub fn translation_cache_size_bytes(&self) -> u32 {
        self.translation_cache_size_bytes
    }
    /// Host parallelism used for Interactive device computations. Defaults to
    /// zero on every target; Exact stays inline for any preference.
    pub fn device_worker_preference(&self) -> usize {
        self.state.borrow().device_workers
    }
    pub fn device_worker_count(&self) -> usize {
        device_workers(self.execution_policy(), self.device_worker_preference())
    }
    fn device_slot(&self, id: usize) -> Result<bus::DeviceSlot, String> {
        if self.devices.is_empty() {
            return Ok(bus::DeviceSlot {
                domain: None,
                device: id,
            });
        }
        self.devices
            .get(id)
            .cloned()
            .ok_or_else(|| format!("device {id} is not on this board"))
    }
    /// The global device id a bus-local device is exposed under.
    fn global_device(&self, domain: Option<&str>, device: usize) -> Option<usize> {
        if self.devices.is_empty() {
            return domain.is_none().then_some(device);
        }
        self.devices
            .iter()
            .position(|slot| slot.domain.as_deref() == domain && slot.device == device)
    }
    /// Attach the domain split from the graph and its global device map.
    pub fn attach_domain(
        &mut self,
        seed: domain::DomainSeed,
        slots: Vec<bus::DeviceSlot>,
        core: usize,
    ) -> Result<(), String> {
        let shared = self.state.borrow().bus.len();
        if slots.len() != shared + seed.device_count() {
            return Err("domain device map does not cover the board".into());
        }
        if slots.iter().any(|slot| match &slot.domain {
            None => slot.device >= shared,
            Some(name) => name != seed.name() || slot.device >= seed.device_count(),
        }) {
            return Err("domain device map names a device outside its bus".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        if slots
            .iter()
            .any(|slot| !seen.insert((slot.domain.clone(), slot.device)))
        {
            return Err("domain device map repeats a device".into());
        }
        let mut state = self.state.borrow_mut();
        if state.domain.is_some() {
            return Err("board already has a device domain".into());
        }
        let start = state.timeline.now();
        let ratio = state.timeline.ratio();
        let mut domain = domain::Domain::new(seed, core, start, ratio)?;
        domain.synchronize_proxy(&mut state.timeline)?;
        state.domain = Some(domain::Service::inline(domain));
        self.devices = slots;
        Ok(())
    }
    /// Browser CPUs serve the attached device domain inline.
    #[cfg(target_os = "emscripten")]
    pub fn adopt_domain_thread(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// Move the device domain onto its processor's execution thread when that
    /// backend owns devices there. Boards whose processor cannot own a domain
    /// keep serving it from this thread.
    #[cfg(not(target_os = "emscripten"))]
    pub fn adopt_domain_thread(&mut self) -> Result<(), String> {
        let Some(service) = self.state.borrow_mut().domain.take() else {
            return Ok(());
        };
        let domain::Service::Inline(domain) = service else {
            self.state.borrow_mut().domain = Some(service);
            return Ok(());
        };
        let core = domain.core();
        let windows = self.domain_windows(core, &domain);
        // Per-access owner harnesses read every device access as it happens;
        // a device list on another thread keeps those accesses away from them.
        let adopt = self
            .cpus
            .get(core)
            .is_some_and(|cpu| cpu.owns_domain_thread())
            && !windows.is_empty()
            && !domain.bus().has_host_requests()
            && {
                let state = self.state.borrow();
                state.device_guard.is_none() && state.access_histogram.is_none()
            };
        if !adopt {
            self.state.borrow_mut().domain = Some(domain::Service::inline(*domain));
            return Ok(());
        }
        let at = self.state.borrow().timeline.processor_clock(core)?;
        let entries = self.cpus[core].instruction_progress().unwrap_or(0);
        let meta = domain::RemoteMeta::of(&domain);
        let mut state = self.state.borrow_mut();
        let (owner_profile, profile) = state.mprofile[core]
            .take()
            .ok_or("device domain has no M-profile controller")?
            .share();
        state.mprofile[core] = Some(owner_profile);
        let ram = domain::worker::SharedRam::view(&self.physical_memory, state.exclusive.clone());
        drop(state);
        let worker = domain::worker::WorkerDomain::new(*domain, ram, &windows, at, Some(profile));
        self.cpus[core].set_domain_anchor(Some(fujimod_emulator_cpu::domain::DomainAnchor {
            clock: at,
            entries,
            published: false,
            wait: fujimod_emulator_cpu::domain::DomainWait::Yield,
        }));
        self.cpus[core].adopt_domain(Box::new(worker), windows, core)?;
        let channel = Box::new(std::rc::Rc::downgrade(&self.cpus[core]));
        self.state.borrow_mut().domain = Some(domain::Service::Thread(Box::new(
            domain::Remote::new(meta, channel),
        )));
        Ok(())
    }
    /// The processor's mapped pages that physical domain windows own.
    #[cfg(not(target_os = "emscripten"))]
    fn domain_windows(
        &self,
        core: usize,
        domain: &domain::Domain,
    ) -> Vec<fujimod_emulator_cpu::domain::DomainWindow> {
        let ranges = domain.bus().declared_ranges();
        self.mmio
            .iter()
            .filter(|&&(owner, _, bytes, physical)| {
                owner == core
                    && (physical == 0xe0000000
                        || ranges
                            .iter()
                            .any(|&(lo, hi)| physical < hi && lo < physical + bytes as u64))
            })
            .map(|&(_, address, bytes, physical)| {
                let published = self
                    .bindings
                    .iter()
                    .find(|binding| binding.core == core && binding.base == physical)
                    .map(|binding| binding.published_reads.clone())
                    .unwrap_or_default();
                fujimod_emulator_cpu::domain::DomainWindow {
                    address,
                    physical,
                    bytes: bytes as u64,
                    published,
                }
            })
            .collect()
    }
    /// Take device work that paused guest execution for an external async host
    /// operation. Each request is paired with its owning device index.
    pub fn take_host_requests(
        &mut self,
    ) -> Result<Vec<(usize, fujimod_emulator_devices::bus::HostRequest)>, String> {
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| "host requests require a stopped board")?;
        if state.active_slice.is_some() || state.parallel.is_some() || state.memory_access {
            return Err("host requests require a stopped board".into());
        }
        let mut requests = state
            .bus
            .take_host_requests()
            .into_iter()
            .map(|(device, request)| -> Result<_, String> {
                Ok((
                    self.global_device(None, device)
                        .ok_or("host request from an unmapped device")?,
                    request,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(domain) = &mut state.domain {
            let name = domain.name().to_owned();
            for (device, request) in domain.take_host_requests() {
                requests.push((
                    self.global_device(Some(&name), device)
                        .ok_or("host request from an unmapped device")?,
                    request,
                ));
            }
        }
        Ok(requests)
    }
    /// Deliver an async host result to the device that published its request.
    pub fn complete_host_request(
        &mut self,
        device: usize,
        id: u64,
        result: &[u8],
    ) -> Result<(), String> {
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| "host result requires a stopped board")?;
        if state.active_slice.is_some() || state.parallel.is_some() || state.memory_access {
            return Err("host result requires a stopped board".into());
        }
        let slot = self.device_slot(device)?;
        match slot.domain {
            None => state.with_host(&self.cpus, |bus, host| {
                bus.complete_host_request(host, slot.device, id, result)
            })?,
            Some(_) => {
                state.with_domain_host(&self.cpus, |host, domain| {
                    domain.complete_host_request(host, slot.device, id, result)
                })?;
                state.relay_domain_links(&self.cpus)?;
            }
        }
        self.host_pause.set(false);
        state.refresh_deadlines()?;
        state.refresh_processors()
    }
    /// Give the board's imaging models this host scene, the picture they
    /// present ([`fujimod_emulator_devices::HostSceneSlot`]). The handle is
    /// kept for the board's life; a host changes the picture inside it, which
    /// the next frame reads. Without one the models show the flat stand-in.
    /// A host input: no fingerprint, keyframe or checkpoint holds it.
    pub fn install_host_scene(&mut self, scene: fujimod_emulator_devices::HostSceneSlot) {
        #[cfg(not(target_os = "emscripten"))]
        self.window_services.set_host_scene(scene.clone());
        self.state.borrow_mut().host_scene = Some(scene);
    }
    /// The host scene [`Board::install_host_scene`] gave the board.
    pub fn host_scene(&self) -> Option<fujimod_emulator_devices::HostSceneSlot> {
        self.state.borrow().host_scene.clone()
    }
    /// Drain derived work before changing a stopped owner's executor. Joining
    /// computation never publishes its DMA payload or interrupts.
    pub fn set_device_workers(&mut self, count: usize) -> Result<(), String> {
        if !matches!(count, 0 | 2) {
            return Err("device workers must be 0 or 2".into());
        }
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| "device workers require a stopped board")?;
        if state.active_slice.is_some() || state.parallel.is_some() || state.memory_access {
            return Err("device workers require a stopped board".into());
        }
        prepare_device_workers(state.execution_policy, count)?;
        state.device_workers = count;
        Ok(())
    }
    pub fn execution_policy(&self) -> ExecutionPolicy {
        self.state.borrow().execution_policy
    }
    /// Change policy only at a whole-board pause. Board keyframes restore
    /// the scheduler and CPU execution policies together.
    pub fn set_execution_policy(&mut self, policy: ExecutionPolicy) -> Result<(), String> {
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| "policy requires a stopped board")?;
        if state.active_slice.is_some() || state.parallel.is_some() || state.memory_access {
            return Err("policy requires a stopped board".into());
        }
        let previous = state.execution_policy;
        if previous == policy {
            return prepare_device_workers(policy, state.device_workers);
        }
        for (index, cpu) in self.cpus.iter().enumerate() {
            if let Err(error) = cpu.set_execution_policy(policy) {
                for cpu in &self.cpus[..index] {
                    cpu.set_execution_policy(previous)?;
                }
                return Err(error);
            }
        }
        if let Err(error) = prepare_device_workers(policy, state.device_workers) {
            for cpu in self.cpus.iter() {
                cpu.set_execution_policy(previous)?;
            }
            return Err(error);
        }
        state.execution_policy = policy;
        let enable_m4_reads = policy == ExecutionPolicy::Interactive && board_loop_window(&state);
        for read in &self.m4_engine_reads {
            read.set_enabled(enable_m4_reads);
        }
        for shadow in state.code_shadow.iter_mut().flatten() {
            shadow.invalidate();
        }
        state.settled.clear();
        self.slice_left.set(0);
        Ok(())
    }
    pub fn new(
        cpus: Vec<Box<dyn Cpu>>,
        bus: Bus,
        ratio: Ratio,
        interrupts: Option<InterruptMap>,
        released: Vec<bool>,
        memory: memory::Memory,
    ) -> Result<Self, String> {
        Self::new_at(
            cpus, bus, ratio, interrupts, released, memory, 0, None, None,
        )
    }

    /// Construct fresh processors and devices on a continuing host timeline.
    fn new_at(
        cpus: Vec<Box<dyn Cpu>>,
        bus: Bus,
        ratio: Ratio,
        interrupts: Option<InterruptMap>,
        released: Vec<bool>,
        memory: memory::Memory,
        start_tick: u64,
        previous_instructions: Option<Vec<u64>>,
        parallel_window_ticks: Option<windows::WindowTicks>,
    ) -> Result<Self, String> {
        if cpus.is_empty() || cpus.len() != released.len() || !released.iter().any(|r| *r) {
            return Err("invalid released processor set".into());
        }
        let instructions = previous_instructions.unwrap_or_else(|| vec![0; cpus.len()]);
        if instructions.len() != cpus.len()
            || instructions
                .iter()
                .try_fold(0u64, |sum, n| sum.checked_add(*n))
                .is_none()
        {
            return Err("invalid prior processor instruction counts".into());
        }
        if let Some(g) = &interrupts {
            g.validate(cpus.len())?;
        }
        let epoch_instructions = instructions.clone();
        let n = cpus.len();
        let reset_contexts = cpus
            .iter()
            .map(|cpu| {
                if cpu.model() == fujimod_emulator_cpu::Model::CortexM4 {
                    cpu.snapshot(None).map(Some)
                } else {
                    Ok(None)
                }
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut domains = cpus.iter().filter_map(|c| c.exclusive_domain());
        let exclusive = domains.next().unwrap_or_default();
        if domains.any(|d| !std::sync::Arc::ptr_eq(&d, &exclusive)) {
            return Err("board processors have different physical exclusive domains".into());
        }
        let count = bus.len();
        // `deadlines` keeps what the bus reports (`refresh_deadlines`).
        let mut bus = bus;
        bus.owner_keeps_deadlines();
        let memory = Rc::new(memory);
        let mmio_callback_counts = Rc::new(RefCell::new(vec![0; n]));
        let register_access_histogram = access_histogram::new();
        let execution_counters_enabled = std::env::var_os("FUJIMOD_EXECUTION_COUNTERS").is_some();
        let store_observer =
            execution_counters_enabled.then(|| vec![StoreObserverCounters::default(); n]);
        let callback_service_time = execution_counters_enabled.then(|| callback_timing::new(n));
        let continuation =
            std::sync::Arc::new(std::sync::Mutex::new(continuation::Stops::default()));
        let host_pause = Rc::new(Cell::new(false));
        let state = Rc::new(RefCell::new(State {
            continuation,
            host_pause: host_pause.clone(),
            execution_policy: ExecutionPolicy::Exact,
            device_workers: 0,
            host_scene: None,
            clock_limit: None,
            power_off: false,
            memory: memory.clone(),
            bus,
            domain: None,
            timeline: Timeline::new_at(ratio, n, start_tick)?,
            interrupts,
            core_interrupts: (0..n).map(|_| None).collect(),
            interrupt_changed: vec![false; n],
            released,
            release_state_changed: false,
            pins_dirty: true,
            waiting: vec![false; n],
            parked_until_sgi: vec![false; n],
            waiting_event: vec![false; n],
            events: vec![false; n],
            window_events: None,
            gic_guest_accessed: None,
            pins: vec![(false, false); n],
            interrupt_delivery: vec![true; n],
            instructions,
            epoch_instructions,
            accounted: vec![0; n],
            deadlines: vec![None; count],
            generations: vec![0; count],
            error: None,
            records: vec![],
            irq_observations: None,
            console: vec![],
            frames: Default::default(),
            run_timing: Default::default(),
            outputs: Default::default(),
            mprofile: (0..n).map(|_| None).collect(),
            aprofile: (0..n).map(|_| None).collect(),
            armv7a: (0..n).map(|_| None).collect(),
            send_events: (0..n).map(|_| None).collect(),
            armv7a_entries: vec![Default::default(); n],
            entry_points: (0..n).map(|_| Vec::new()).collect(),
            implementation_cluster: Default::default(),
            unmodeled_system: Default::default(),
            processor_deadlines: vec![None; n],
            processor_generations: vec![0; n],
            reset_contexts,
            exclusive,
            code_run: RunCode::Unknown,
            code_write_deferred: false,
            code_shadow: (0..n).map(|_| None).collect(),
            blocks: (0..n).map(|_| None).collect(),
            run_entries: vec![0; n],
            polls: poll_loops::Polls::new(n),
            spins: spin_wait::Spins::new(n),
            settled: Settled::new(),
            active_slice: None,
            parallel: None,
            #[cfg(not(target_os = "emscripten"))]
            overlap: None,
            decoders: decoder::Decoders::default(),
            device_guard: None,
            memory_access: false,
            mprofile_loops: loops::MProfileLoops::new(n),
            access_histogram: register_access_histogram.clone(),
            store_observer: store_observer.clone(),
            callback_service_time: callback_service_time.clone(),
        }));
        let mut board = Self {
            run_wakeup: Default::default(),
            host_pause,
            progress_observer: None,
            shooting_screen_observer: None,
            guest_profile_active: Cell::new(false),
            isolated_core: Cell::new(None),
            isolated_caller: Cell::new(false),
            idle_stop: Cell::new(false),
            idle_stopped: Cell::new(false),
            continuation: None,
            mappings: vec![],
            read_set: RefCell::new(None),
            watches: vec![],
            watch_hooks: vec![],
            read_watch: None,
            watch_recorded: Default::default(),
            watch_prune: Cell::new((0, 1 << 20)),
            entries: Default::default(),
            discovery_stub_contexts: vec![],
            translation_cache_size_bytes: 0,
            xip: RefCell::new(Default::default()),
            window_fetches: RefCell::new(Vec::new()),
            xip_bindings: RefCell::new(Default::default()),
            cpus: Rc::new(cpus.into_iter().map(Rc::from).collect()),
            state,
            access_histogram: register_access_histogram,
            bindings: vec![],
            hooks: vec![],
            execution_hooks: vec![],
            barrier_hooks: vec![None; n],
            observer_hooks: vec![None; n],
            block_hooks: vec![vec![]; n],
            store_hooks: vec![None; n],
            block_execution: Cell::new(false),
            poll_loops: Cell::new(true),
            store_hooks_on_demand: vec![None; n],
            store_hook_installs: Cell::new(0),
            mmio: vec![],
            m4_engine_reads: vec![],
            mmio_callback_counts,
            parallel_window_ticks,
            #[cfg(not(target_os = "emscripten"))]
            window_services: Default::default(),
            interactive_windows: Cell::new(0),
            ordered_slices: RefCell::new(vec![(0, 0); n]),
            interactive_host_duration_ns: Cell::new(0),
            next_core: Cell::new(0),
            slice_left: Cell::new(0),
            quantum: Cell::new(None),
            retained_engines: None,
            physical_memory: memory,
            devices: Vec::new(),
        };
        for core in 0..n {
            if board.cpus[core].features().asynchronous_runs {
                board.cpus[core].set_run_wakeup(board.run_wakeup.clone())?;
            }
            let binding = Box::new(Binding {
                state: board.state.clone(),
                callback_service_time: callback_service_time.clone(),
                cpus: Rc::downgrade(&board.cpus),
                mmio_callback_counts: board.mmio_callback_counts.clone(),
                core,
                base: 0,
                published_reads: vec![],
                shared_mmio: None,
                published_hits: Cell::new(0),
                stores_clear_reservations_only: Cell::new(false),
            });
            let data = (&*binding as *const Binding).cast_mut().cast();
            let features = board.cpus[core].features();
            if features.asynchronous_runs {
                let hook = unsafe {
                    board.cpus[core].install_hook(Hook::Synchronization {
                        callback: synchronization_barrier,
                        data,
                    })?
                };
                board.hooks.push((core, hook));
                board.execution_hooks.push(core);
                board.barrier_hooks[core] = Some(hook);
            }
            // Fixed-window A64 workers settle device deadlines at the barrier.
            // They need architectural exits and entry accounting, while a
            // mid-slice device deadline can only shorten an ordered run.
            let windowed_a64 = parallel_window_ticks.is_some()
                && matches!(board.cpus[core].model(), Model::ArmV8A | Model::CortexA7)
                && features.architectural_exits
                && features.instruction_progress;
            let observes_every = !windowed_a64 && observes_every_instruction(&*board.cpus[core]);
            let security_tracked = board
                .state
                .borrow()
                .interrupts
                .as_ref()
                .is_some_and(|g| core < g.cores && g.gic.tracks_processor_security());
            if security_tracked && !observes_every {
                // Unbatched processors redeliver it before every instruction.
                board.cpus[core].stop_on_el3_transitions()?;
            }
            if observes_every {
                let hook = unsafe { board.cpus[core].install_scheduler_hook(before, data)? };
                board.hooks.push((core, hook));
                board.execution_hooks.push(core);
                board.observer_hooks[core] = Some(hook);
            }
            board.bindings.push(binding);
            if !board.cpus[core].features().shared_physical_maps
                && board.cpus.iter().any(|c| {
                    c.features().shared_physical_maps
                        || matches!(
                            c.model(),
                            fujimod_emulator_cpu::Model::CortexM4
                                | fujimod_emulator_cpu::Model::CortexA7
                        )
                })
            {
                // A tracked batch engine already reports writes through its
                // backing, including aliases. The board observes its ordinary
                // stores only for reservations and explicit write watches.
                board.execution_hooks.push(core);
                let cpu = &*board.cpus[core];
                if cpu.model() != fujimod_emulator_cpu::Model::CortexM4
                    || board.physical_memory.all_code_writers_report && mprofile_batches(cpu)
                {
                    board.store_hooks_on_demand[core] = Some(None);
                } else {
                    let hook = unsafe {
                        board.cpus[core].install_hook(Hook::Memory {
                            callback: written,
                            data,
                            read: false,
                            write: true,
                            range: HookRange::All,
                        })?
                    };
                    board.hooks.push((core, hook));
                    board.store_hooks[core] = Some(hook);
                }
            }
        }
        board.state.borrow_mut().refresh_deadlines()?;
        Ok(board)
    }
    pub fn cpu(&self, index: usize) -> Result<&dyn Cpu, String> {
        self.cpus
            .get(index)
            .map(|c| &**c)
            .ok_or_else(|| "absent processor".into())
    }
    pub fn instruction_counts(&self) -> Vec<u64> {
        self.state.borrow().instructions.clone()
    }
    /// Existing CPU backend counters, including the R-profile set when used.
    /// These are observations and never enter guest state.
    pub fn exit_counters(
        &self,
    ) -> Vec<Result<std::collections::BTreeMap<&'static str, u64>, String>> {
        self.cpus.iter().map(|cpu| cpu.exit_counters()).collect()
    }
    /// Whether the processors constructed for this epoch have executed.
    pub fn epoch_is_unexecuted(&self) -> bool {
        let state = self.state.borrow();
        state.instructions == state.epoch_instructions
    }
    /// Serviced board MMIO callbacks, indexed by processor.
    pub fn mmio_trap_callback_counts(&self) -> Vec<u64> {
        self.mmio_callback_counts.borrow().clone()
    }
    /// Interactive run windows completed by the board scheduler.
    pub fn interactive_window_count(&self) -> u64 {
        self.interactive_windows.get()
    }
    /// Mean host duration of completed interactive windows, in nanoseconds.
    pub fn mean_interactive_window_host_duration_ns(&self) -> Option<u64> {
        let count = self.interactive_windows.get();
        (count != 0).then(|| {
            u64::try_from(self.interactive_host_duration_ns.get() / u128::from(count))
                .unwrap_or(u64::MAX)
        })
    }
    /// Processor address views of RAM, as continuation watches take them.
    pub fn mappings(&self) -> &[factory::MemoryMap] {
        &self.mappings
    }
    /// Processor address views dispatched through the device bus, as
    /// (core, address, bytes, physical base).
    pub fn mmio_mappings(&self) -> &[(usize, u64, usize, u64)] {
        &self.mmio
    }
    pub fn now(&self) -> u64 {
        self.state.borrow().timeline.now()
    }
    /// Supply the modeled clock rate used by this session's runner.
    pub fn set_report_tick_rate(&self, ticks_per_second: u64) {
        if let Some(rate) = std::num::NonZeroU64::new(ticks_per_second) {
            self.state.borrow_mut().run_timing.set_tick_rate(rate);
        }
    }
    /// Record a first presented frame for a runner that polls a scanout device.
    pub fn note_first_frame(&self) {
        let mut state = self.state.borrow_mut();
        let now = state.timeline.now();
        state.run_timing.first_frame(now);
    }
    /// Record a shooting screen confirmed by the host's boot observer.
    pub fn note_shooting_screen(&self) {
        let mut state = self.state.borrow_mut();
        let now = state.timeline.now();
        state.run_timing.shooting_screen(now);
    }
    /// Check for a shooting screen at existing stopped execution boundaries.
    pub fn observe_shooting_screen(&mut self, observer: impl Fn(&Board) -> bool + 'static) {
        self.shooting_screen_observer = Some(Box::new(observer));
    }
    /// Read host timing and device costs at a stopped board boundary.
    pub fn run_report(&self) -> Result<run_report::RunReport, String> {
        let state = self.state.borrow();
        let mut devices = state.bus.device_costs(None);
        if let Some(domain) = &state.domain {
            devices.extend(domain.device_costs()?);
        }
        Ok(state
            .run_timing
            .report(devices, state.instructions.len(), state.power_off))
    }
    /// Whether a connected device has removed the board supply.
    pub fn is_powered_off(&self) -> bool {
        self.state.borrow().power_off
    }
    /// Opt in to ending a run once a device deadline passes with every
    /// released core still waiting, instead of skipping further idle time.
    pub fn set_idle_stop(&self, enabled: bool) {
        self.idle_stop.set(enabled);
    }
    /// Whether the last run ended with every released core waiting and either
    /// no pending deadline or, under `set_idle_stop`, a deadline that woke none.
    pub fn idle_stopped(&self) -> bool {
        self.idle_stopped.get()
    }
    /// Advance only the unpowered interval. Old CPU and device events cannot run.
    pub fn advance_unpowered(&mut self, at: u64) -> Result<(), String> {
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| "board is executing")?;
        if !state.power_off || state.active_slice.is_some() || state.parallel.is_some() {
            return Err("unpowered advance requires a stopped, unpowered board".into());
        }
        let State {
            timeline,
            deadlines,
            processor_deadlines,
            domain,
            bus,
            ..
        } = &mut *state;
        timeline.advance_unpowered(at)?;
        deadlines.fill(None);
        bus.owner_cleared_deadlines();
        processor_deadlines.fill(None);
        bus.take_external_wakes();
        if let Some(domain) = domain {
            domain.advance_unpowered(timeline, at)?;
        }
        Ok(())
    }
    /// Begin block-level guest observations while all processors are stopped.
    pub fn start_guest_profile(&self) -> Result<(), String> {
        self.start_guest_profile_watching(&[])
    }
    /// Begin the profile and also keep the registers at the first entries of the
    /// given function addresses on every processor that can observe them.
    pub fn start_guest_profile_watching(&self, watch: &[u64]) -> Result<(), String> {
        if self.guest_profile_active.get() {
            return Err("guest profile is already active".into());
        }
        let mut started = Vec::<usize>::new();
        for (index, cpu) in self.cpus.iter().enumerate() {
            let begun = cpu
                .watch_guest_entries(watch)
                .and_then(|()| cpu.start_guest_profile());
            if let Err(error) = begun {
                for started_index in started {
                    let _ = self.cpus[started_index].finish_guest_profile();
                }
                return Err(format!("processor {index} guest profile: {error}"));
            }
            started.push(index);
        }
        self.guest_profile_active.set(true);
        Ok(())
    }
    /// Finish block-level guest observations after a board run.
    pub fn guest_profile(&self) -> Value {
        let cores: Vec<_> = self
            .cpus
            .iter()
            .enumerate()
            .filter_map(|(core, cpu)| match cpu.finish_guest_profile() {
                Ok(Some(blocks)) => {
                    let entries = cpu.take_guest_entry_samples().unwrap_or_default();
                    Some(serde_json::json!({"core": core, "blocks": blocks, "entries": entries}))
                }
                Ok(None) => None,
                Err(error) => Some(serde_json::json!({"core": core, "error": error})),
            })
            .collect();
        self.guest_profile_active.set(false);
        serde_json::json!({
            "version": 1,
            "phase_semantics": {
                "idle": "no physical key or touch input is active",
                "key": "a physical key or touch input is active"
            },
            "cores": cores
        })
    }
    /// Set the phase used for subsequent optional guest profile entries.
    pub fn set_guest_profile_phase(&self, phase: GuestProfilePhase) -> Result<(), String> {
        if !self.guest_profile_active.get() {
            return Ok(());
        }
        for cpu in self.cpus.iter() {
            cpu.guest_profile_phase(phase)?;
        }
        Ok(())
    }
    /// Observation only: every released processor is waiting for an input.
    /// Device deadlines may still wake a processor in a later run.
    /// The earliest tick a device has scheduled work for.
    pub fn next_device_deadline(&self) -> Option<u64> {
        self.state
            .borrow()
            .deadlines
            .iter()
            .flatten()
            .copied()
            .min()
    }
    pub fn quiescent(&self) -> bool {
        let state = self.state.borrow();
        state
            .released
            .iter()
            .zip(&state.waiting)
            .all(|(&released, &waiting)| !released || waiting)
    }
    pub fn read_register(&self, core: usize, register: Register) -> Result<u64, String> {
        scalar(self.cpu(core)?, register)
    }
    pub fn write_register(
        &self,
        core: usize,
        register: Register,
        value: u64,
    ) -> Result<(), String> {
        set(self.cpu(core)?, register, value)
    }
    /// Whether this processor runs with EL1 stage-1 translation enabled.
    ///
    /// Only AArch64 processors have that translation; every other model keeps
    /// the flat address view its backend applies.
    fn translation_enabled(&self, core: usize) -> Result<bool, String> {
        if self.cpu(core)?.model() != Model::ArmV8A {
            return Ok(false);
        }
        Ok(self.aarch64_register(core, "SCTLR_EL1")? & 1 != 0)
    }
    fn aarch64_register(&self, core: usize, name: &str) -> Result<u64, String> {
        self.read_register(core, Register::Arm64System(arm64::system_register(name)?))
    }
    /// EL1 stage-1 inputs for the address half that `address` selects.
    fn translation_state(
        &self,
        core: usize,
        address: u64,
    ) -> Result<arm64::TranslationState, String> {
        let upper = address & (1 << 55) != 0;
        Ok(arm64::TranslationState {
            sctlr: self.aarch64_register(core, "SCTLR_EL1")?,
            tcr: self.aarch64_register(core, "TCR_EL1")?,
            ttbr0: if upper {
                0
            } else {
                self.aarch64_register(core, "TTBR0_EL1")?
            },
            ttbr1: if upper {
                self.aarch64_register(core, "TTBR1_EL1")?
            } else {
                0
            },
            pstate: self.read_register(core, Register::Pstate)?,
        })
    }
    fn table_word(&self, address: u64) -> Result<u64, String> {
        let mut word = [0u8; 8];
        self.physical_memory.read_host(address, &mut word)?;
        Ok(u64::from_le_bytes(word))
    }
    fn ram_contains(&self, address: u64, length: u64) -> bool {
        let end = address.saturating_add(length);
        self.physical_memory
            .regions()
            .iter()
            .any(|(base, backing)| *base <= address && end <= *base + backing.len() as u64)
    }
    /// Resolve a guest span to physical memory through EL1 stage-1 tables.
    ///
    /// `None` means translation is disabled, so the guest address is already
    /// physical. A translated span must reach contiguous Normal-memory pages
    /// inside modeled RAM, and its MAIR attribute must not change inside the
    /// span. Table reads are observational, and the walker refuses every
    /// translation feature it does not model.
    fn translated_span(
        &self,
        core: usize,
        address: u64,
        length: u64,
        access: Access,
    ) -> Result<Option<u64>, String> {
        if !self.translation_enabled(core)? {
            return Ok(None);
        }
        let mair = self.aarch64_register(core, "MAIR_EL1")?;
        let mut offset = 0;
        let mut first: Option<u64> = None;
        let mut kind: Option<MemoryKind> = None;
        while offset < length {
            let at = address + offset;
            let state = self.translation_state(core, at)?;
            let (physical, attribute) = state.walk(at, access, |table| self.table_word(table))?;
            let page = memory_kind(mair, attribute)?;
            if let Some(kind) = kind {
                if page != kind {
                    return Err(format!(
                        "AArch64 {access:?} at {address:#x}: span crosses a memory attribute change"
                    ));
                }
            } else {
                kind = Some(page);
            }
            match first {
                None => first = Some(physical),
                Some(base) if physical != base + offset => {
                    return Err(format!(
                        "AArch64 {access:?} at {address:#x}: translated pages are not contiguous"
                    ));
                }
                Some(_) => {}
            }
            offset += (0x1000 - (at & 0xfff)).min(length - offset);
        }
        let base = first.unwrap_or(address);
        if kind == Some(MemoryKind::Device) {
            return Err(format!(
                "AArch64 {access:?} at {address:#x}: translated Device access at {base:#x} is only performed by the running core's MMIO path"
            ));
        }
        if !self.ram_contains(base, length) {
            return Err(format!(
                "AArch64 {access:?} at {address:#x}: translated address {base:#x} is outside modeled RAM; translated device access is not modeled"
            ));
        }
        Ok(Some(base))
    }
    /// Translate one guest address, returning it unchanged when translation is
    /// disabled. This is the single seam guest fetch and data access share.
    pub fn guest_physical(&self, core: usize, address: u64, access: Access) -> Result<u64, String> {
        Ok(self
            .translated_span(core, address, 1, access)?
            .unwrap_or(address))
    }
    /// Read guest memory through the shared translation seam.
    pub fn read_guest_memory(
        &self,
        core: usize,
        address: u64,
        bytes: &mut [u8],
    ) -> Result<(), String> {
        self.track_cpu_read(core, address, bytes.len())?;
        let physical = self.translated_span(core, address, bytes.len() as u64, Access::Read)?;
        self.cpu(core)?
            .read_memory(physical.unwrap_or(address), bytes)
    }
    /// Write guest memory through the shared translation seam.
    pub fn write_guest_memory(
        &self,
        core: usize,
        address: u64,
        bytes: &[u8],
    ) -> Result<(), String> {
        let physical = self.translated_span(core, address, bytes.len() as u64, Access::Write)?;
        self.cpu(core)?
            .write_memory(physical.unwrap_or(address), bytes)?;
        let mut state = self.state.borrow_mut();
        state.code_run = RunCode::Unknown;
        notify_memory(
            &self.cpus,
            &state.mprofile,
            &state.exclusive,
            core,
            address,
            bytes.len(),
        )
    }
    pub fn read_memory(&self, core: usize, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.track_cpu_read(core, address, bytes.len())?;
        self.cpu(core)?.read_memory(address, bytes)
    }
    pub fn read_physical(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.track_physical_read(address, bytes.len())?;
        self.physical_memory.read_host(address, bytes)
    }
    /// Compare a paused physical memory range against previously observed bytes.
    pub fn physical_bytes_equal(&self, address: u64, expected: &[u8]) -> Result<bool, String> {
        self.track_physical_read(address, expected.len())?;
        self.physical_memory.host_bytes_equal(address, expected)
    }
    /// Read physical memory without adding it to an active predicate's read
    /// set: the bytes are observed, but stores to them do not end a wait.
    pub fn inspect_physical(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.physical_memory.read_host(address, bytes)
    }
    /// Inspect a declared backing address independently of bus mappings.
    pub fn inspect_backing(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.physical_memory.read_backing(address, bytes)
    }
    /// Validate a complete backing range without reading or modifying it.
    pub fn validate_backing(&self, address: u64, size: usize) -> Result<(), String> {
        self.physical_memory
            .backing_chunks(address, size)
            .map(|_| ())
    }
    /// Restore backing bytes into an unexecuted epoch without changing bus mappings.
    pub fn restore_backing(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        if !self.epoch_is_unexecuted() {
            return Err("backing restore requires an unexecuted epoch".into());
        }
        let mut state = self.state.borrow_mut();
        state.code_run = RunCode::Unknown;
        self.physical_memory
            .write_backing(&self.cpus, &state.exclusive, address, bytes)
    }
    pub fn write_physical(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        state.code_run = RunCode::Unknown;
        self.physical_memory.watch_transfer(
            write_watch::WriteSource::Host,
            address,
            bytes,
            state.timeline.now(),
        );
        self.physical_memory
            .note_spin_transfer(address, bytes.len());
        self.physical_memory
            .write_host(&self.cpus, &state.exclusive, address, bytes)
    }
    /// Select, while every processor is stopped, the memory decoding in which
    /// `address` of `core` reaches `physical`. A decoding that already does is
    /// kept; a board that declares none refuses.
    /// Whether a declared memory decoding maps `address` on `core` to
    /// `physical`, or already does.
    pub fn can_decode_to(&self, core: usize, address: u64, physical: u64) -> bool {
        let state = self.state.borrow();
        state.decoders.observed_physical(core, address, 1) == Some(physical)
            || state
                .decoders
                .choice_mapping(core, address, physical)
                .is_some()
    }
    pub fn decode_to(&self, core: usize, address: u64, physical: u64) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        if state.decoders.observed_physical(core, address, 1) == Some(physical) {
            return Ok(());
        }
        let (decoder, choice) = state
            .decoders
            .choice_mapping(core, address, physical)
            .ok_or_else(|| {
                format!("no memory decoding maps core {core} address {address:#x} to {physical:#x}")
            })?;
        state.decoders.select(decoder, choice, true)?;
        state.apply_memory(&self.cpus)
    }
    pub fn write_memory(&self, core: usize, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.cpu(core)?.write_memory(address, bytes)?;
        let mut state = self.state.borrow_mut();
        state.code_run = RunCode::Unknown;
        notify_memory(
            &self.cpus,
            &state.mprofile,
            &state.exclusive,
            core,
            address,
            bytes.len(),
        )
    }
    pub fn inputs_changed(&mut self, source: usize) -> Result<(), String> {
        let slot = self.device_slot(source)?;
        let mut state = self.state.borrow_mut();
        match slot.domain {
            None => {
                state.bus.inputs_changed(slot.device)?;
                state.relay_domain_links(&self.cpus)?;
                state.refresh_deadlines()
            }
            Some(_) => {
                state.with_domain_host(&self.cpus, |host, domain| {
                    domain.inputs_changed(host, slot.device)
                })?;
                state.relay_domain_links(&self.cpus)
            }
        }
    }
    /// Change a stopped device's external inputs through its concrete
    /// model at the current device time (`f`'s second argument), then
    /// publish the change as `inputs_changed` does.
    pub fn with_device_inputs<T: fujimod_emulator_devices::Device, R>(
        &mut self,
        id: usize,
        f: impl FnOnce(&mut T, u64) -> Result<R, String>,
    ) -> Result<R, String> {
        let result = {
            let mut s = self.state.borrow_mut();
            let slot = self.device_slot(id)?;
            if slot.domain.is_some() {
                // The model records deadlines against the device clock, so it
                // must reach this host input's time before the edit.
                s.with_domain_host(&self.cpus, |host, domain| domain.fire_due(host))?;
            }
            let now = s.timeline.now();
            match slot.domain {
                None => f(s.bus.device_mut::<T>(slot.device)?, now)?,
                Some(_) => s
                    .domain
                    .as_mut()
                    .ok_or("device belongs to an absent domain")?
                    .with_device_inputs::<T, R>(slot.device, |device, _| f(device, now))?,
            }
        };
        self.inputs_changed(id)?;
        Ok(result)
    }
    /// Observe a device through its concrete model without changing it.
    pub fn with_device<T: fujimod_emulator_devices::Device, R>(
        &self,
        id: usize,
        f: impl FnOnce(&T) -> R,
    ) -> Result<R, String> {
        let slot = self.device_slot(id)?;
        let state = self.state.borrow();
        match slot.domain {
            None => Ok(f(state.bus.device::<T>(slot.device)?)),
            Some(_) => state
                .domain
                .as_ref()
                .ok_or("device belongs to an absent domain")?
                .with_device::<T, R>(slot.device, f),
        }
    }
    pub fn configure_core_interrupts(
        &mut self,
        core: usize,
        device: usize,
        inputs: Box<dyn fujimod_emulator_devices::bus::CoreInterrupts>,
    ) -> Result<(), String> {
        if self.cpu(core)?.model() != fujimod_emulator_cpu::Model::CortexR5F {
            return Err("per-core interrupt device requires an R-profile processor".into());
        }
        let unexecuted = self.epoch_is_unexecuted();
        let mut s = self.state.borrow_mut();
        if !unexecuted
            || s.core_interrupts[core].is_some()
            || s.core_interrupts
                .iter()
                .flatten()
                .any(|c| c.device == device)
            || s.interrupts.as_ref().is_some_and(|g| core < g.cores)
            || device >= s.bus.len()
        {
            return Err("invalid or already connected per-core interrupt device".into());
        }
        s.core_interrupts[core] = Some(CoreInterruptMap { device, inputs });
        s.bus.inputs_changed(device)?;
        s.refresh_deadlines()
    }
    /// Explicit external interrupt input. Applying its effect remains guest
    /// work at the controller's immediate deadline, rather than a host read.
    pub fn raise_irq(&mut self, core: usize, line: u32) -> Result<(), String> {
        let mut s = self.state.borrow_mut();
        s.with_host(&self.cpus, |_, host| host.raise_irq(core, line))?;
        s.refresh_deadlines()
    }
    pub fn set_core_irq(&mut self, core: usize, line: u32, high: bool) -> Result<(), String> {
        let mut s = self.state.borrow_mut();
        s.with_host(&self.cpus, |_, host| host.set_core_irq(core, line, high))?;
        s.refresh_deadlines()
    }
    /// Apply an explicit external reset input to a processor core.
    pub fn reset_core(&mut self, core: usize, asserted: bool) -> Result<(), String> {
        let mut s = self.state.borrow_mut();
        s.with_host(&self.cpus, |_, host| host.reset_core(core, asserted))?;
        s.refresh_deadlines()?;
        s.refresh_processors()
    }
    pub fn configure_mprofile(
        &mut self,
        core: usize,
        config: mprofile::Config,
        views: Vec<mprofile::MemoryView>,
    ) -> Result<(), String> {
        if self.cpu(core)?.model() != fujimod_emulator_cpu::Model::CortexM4 {
            return Err("M-profile controller requires a Cortex-M4 execution model".into());
        }
        if !self.epoch_is_unexecuted() {
            return Err("cannot install a processor controller after execution".into());
        }
        if self.state.borrow().mprofile[core].is_some() {
            return Err("processor controller is already installed".into());
        }
        let profile = mprofile::Profile::new(config, self.state.borrow().exclusive.clone(), views)?;
        self.map_mmio(core, 0xe0000000, 0x100000, 0xe0000000)?;
        let state = Rc::downgrade(&self.state);
        let cpu = Rc::downgrade(&self.cpus[core]);
        self.cpus[core].set_inline_device(fujimod_emulator_cpu::InlineDevice {
            base: 0xe000e000,
            bytes: 0x1000,
            access: Rc::new(move |offset, size, value| {
                let (state, cpu) = (state.upgrade()?, cpu.upgrade()?);
                let mut state = state.try_borrow_mut().ok()?;
                state.system_access_in_place(&*cpu, core, offset, size, value)
            }),
        })?;
        let mut state = self.state.borrow_mut();
        state.mprofile[core] = Some(mprofile::ProfileSlot::new(
            profile,
            self.parallel_window_ticks.is_some(),
        ));
        if !mprofile_batches(&*self.cpus[core]) {
            state.code_shadow[core] = Some(Default::default());
        }
        state.blocks[core] = Some(Default::default());
        Ok(())
    }
    /// Select explicit AArch64 cache/control semantics before the board executes.
    /// The backend retains this configuration and its mutable register state in
    /// checkpoints. Native Interactive execution cannot honor this model.
    pub fn configure_aarch64_model(
        &mut self,
        core: usize,
        config: arm64::cortex_a53::Config,
    ) -> Result<(), String> {
        let state = self
            .state
            .try_borrow()
            .map_err(|_| "AArch64 model requires a stopped board")?;
        if state.active_slice.is_some()
            || state.parallel.is_some()
            || state.memory_access
            || state.instructions.iter().any(|count| *count != 0)
        {
            return Err("AArch64 model must be selected before board execution".into());
        }
        if state.execution_policy != ExecutionPolicy::Exact {
            return Err("AArch64 cache/control model requires Exact execution".into());
        }
        let cpu = self.cpu(core)?;
        if cpu.model() != Model::ArmV8A {
            return Err("AArch64 cache/control model requires an AArch64 processor".into());
        }
        cpu.configure_aarch64_model(config)
    }

    pub fn configure_aprofile(
        &mut self,
        core: usize,
        config: aprofile::Config,
    ) -> Result<(), String> {
        if self.cpu(core)?.model() != fujimod_emulator_cpu::Model::ArmV8A {
            return Err("A-profile controller requires an AArch64 processor".into());
        }
        let mut state = self.state.borrow_mut();
        if state.instructions != state.epoch_instructions || state.aprofile[core].is_some() {
            return Err("A-profile controller must be installed once before execution".into());
        }
        if state.interrupts.as_ref().is_none_or(|g| core >= g.cores) {
            return Err("A-profile timers require this core's interrupt controller".into());
        }
        let profile = aprofile::Profile::new(config)?;
        if self.parallel_window_ticks.is_some() {
            self.cpus[core].set_fast_counters(Some(profile.fast_counters()))?;
        }
        state.aprofile[core] = Some(profile);
        state.refresh_processors()
    }
    pub fn map_mmio(
        &mut self,
        core: usize,
        address: u64,
        bytes: usize,
        physical: u64,
    ) -> Result<(), String> {
        let cpu = self.cpus.get(core).ok_or("absent processor")?;
        let is_m4 = cpu.model() == fujimod_emulator_cpu::Model::CortexM4;
        let FastPathPlan {
            all: all_reads,
            engine: engine_reads,
            published: mut published_reads,
        } = {
            let s = self.state.borrow();
            let reads = if self.parallel_window_ticks.is_some() {
                s.bus.fast_reads_for(physical, bytes, true)
            } else {
                bus_fast_reads(&s.bus, s.domain.as_ref(), physical, bytes)
            };
            fast_path_plan(reads, is_m4 && self.parallel_window_ticks.is_none())
        };
        self.state
            .borrow_mut()
            .mprofile_loops
            .add_reads(core, address, &all_reads);
        if is_m4 && !engine_reads.is_empty() {
            let enable = {
                let s = self.state.borrow();
                s.execution_policy == ExecutionPolicy::Interactive && board_loop_window(&s)
            };
            for read in &engine_reads {
                read.set_enabled(enable);
            }
            self.m4_engine_reads.extend(engine_reads.iter().cloned());
        }
        published_reads.sort_by_key(|read| read.register_offset);
        #[cfg(not(target_os = "emscripten"))]
        let shared: Option<std::sync::Arc<dyn fujimod_emulator_cpu::SharedMmio>> =
            self.parallel_window_ticks.and_then(|_| {
                let routes = self.state.borrow().bus.worker_routes(physical, bytes);
                let local = is_m4
                    && physical < mprofile::window::END
                    && physical.saturating_add(bytes as u64) > mprofile::window::BASE;
                let interrupts = matches!(
                    cpu.model(),
                    fujimod_emulator_cpu::Model::ArmV8A | fujimod_emulator_cpu::Model::CortexA7
                ) && self.window_services.maps_gic(core, physical, bytes);
                (local || interrupts || !routes.is_empty()).then(|| {
                    std::sync::Arc::new(parallel_bus::Port {
                        routes,
                        core,
                        base: physical,
                        interrupts,
                        services: self.window_services.clone(),
                    }) as std::sync::Arc<dyn fujimod_emulator_cpu::SharedMmio>
                })
            });
        #[cfg(target_os = "emscripten")]
        let shared: Option<std::sync::Arc<dyn fujimod_emulator_cpu::SharedMmio>> = None;
        let binding = Box::new(Binding {
            state: self.state.clone(),
            callback_service_time: self.state.borrow().callback_service_time.clone(),
            cpus: Rc::downgrade(&self.cpus),
            mmio_callback_counts: self.mmio_callback_counts.clone(),
            core,
            base: physical,
            published_reads,
            shared_mmio: shared.clone(),
            published_hits: Cell::new(0),
            stores_clear_reservations_only: Cell::new(false),
        });
        let data = (&*binding as *const Binding).cast_mut().cast();
        let callbacks = Mmio { read, write, data };
        unsafe {
            if let Some(shared) = shared {
                cpu.map_mmio_shared(address, bytes, callbacks, engine_reads, shared)?;
            } else {
                cpu.map_mmio_projected(
                    address,
                    bytes,
                    callbacks,
                    engine_reads,
                    project_device_read,
                )?;
            }
        }
        self.bindings.push(binding);
        self.mmio.push((core, address, bytes, physical));
        Ok(())
    }
    /// Register the identity-mapped MMIO windows of an installed interrupt
    /// controller so the board serves their accesses. Without this, the
    /// windows are never reachable because the board only maps RAM and
    /// peripheral pages. A window that a core's declared peripheral page
    /// already covers is served through that page and is not mapped twice.
    pub fn map_interrupts(&mut self) -> Result<(), String> {
        let (cores, windows) = {
            let state = self.state.borrow();
            match &state.interrupts {
                Some(map) => (map.cores, map.windows()),
                None => return Ok(()),
            }
        };
        for core in 0..cores {
            for (address, size) in &windows {
                let covered = self.mmio.iter().any(|&(owner, start, bytes, _)| {
                    owner == core && start <= *address && *address + *size <= start + bytes as u64
                });
                if !covered {
                    self.map_mmio(core, *address, *size as usize, *address)?;
                }
            }
        }
        Ok(())
    }
    /// Identity-mapped MMIO windows served by an installed interrupt controller.
    pub fn interrupt_windows(&self) -> Vec<(u64, u64)> {
        self.state
            .borrow()
            .interrupts
            .as_ref()
            .map(|map| {
                map.windows()
                    .into_iter()
                    .map(|(address, size)| (address, address + size))
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Observe guest ticks every 100,000 executed instructions, at existing scheduler
    /// boundaries. The listener receives no board access and does not change guest
    /// scheduling or stop criteria.
    pub fn set_progress_observer(&mut self, observer: Option<Box<dyn FnMut(u64)>>) {
        self.progress_observer = observer;
    }
    /// Execute to a guest tick. Exact uses deterministic round-robin slices;
    /// Interactive workers finish blocks and join at device/owner barriers.
    pub fn run_until(&mut self, until: u64, quantum: usize) -> Result<(), String> {
        if self.is_powered_off() {
            return Err("cannot run an unpowered board".into());
        }
        let result = self.run_inner(Some(until), None, None, quantum);
        self.state.borrow_mut().clock_limit = None;
        if let Err(error) = &result {
            self.state.borrow_mut().fail(error.clone());
        }
        result
    }
    pub fn run_for_instructions(&mut self, count: u64, quantum: usize) -> Result<(), String> {
        self.run_with_limits(count, quantum, None, None)
    }
    /// Exact thresholds preserve partial slices and stop at hard instruction
    /// limits. Interactive thresholds are block boundaries and may overshoot
    /// by an admitted block per runnable core; guest time stops at `until`.
    pub fn run_with_limits(
        &mut self,
        count: u64,
        quantum: usize,
        pause_after: Option<u64>,
        until: Option<u64>,
    ) -> Result<(), String> {
        if count == 0 {
            return Ok(());
        }
        let start = self.state.borrow().total_instructions()?;
        let end = start
            .checked_add(count)
            .ok_or("board instruction limit overflow")?;
        // Reusing a threshold still makes one quantum's progress, bounded
        // by the hard allowance. A positive request never becomes a no-op.
        let pause_after = pause_after.map(|pause| {
            if pause <= start {
                start.saturating_add((quantum as u64).min(count))
            } else {
                pause
            }
        });
        self.run_window(end, quantum, pause_after, until)
    }
    /// Continue one host instruction window after passive instruction stops.
    /// The caller normalizes its soft threshold once for the whole window.
    pub fn run_window(
        &mut self,
        end: u64,
        quantum: usize,
        pause_after: Option<u64>,
        until: Option<u64>,
    ) -> Result<(), String> {
        if self.is_powered_off() {
            return Err("cannot run an unpowered board".into());
        }
        let start = self.state.borrow().total_instructions()?;
        if end < start && self.execution_policy() == ExecutionPolicy::Exact {
            return Err("board instruction window moved backward".into());
        }
        if end <= start {
            return Ok(());
        }
        let result = self.run_inner(until, Some(end), pause_after, quantum);
        self.state.borrow_mut().clock_limit = None;
        if let Err(error) = &result {
            self.state.borrow_mut().fail(error.clone());
        }
        result
    }
    /// Run ordered slices or concurrent windows; no processor stays held in
    /// a spin past the run.
    fn run_inner(
        &mut self,
        until: Option<u64>,
        instruction_limit: Option<u64>,
        pause_after: Option<u64>,
        quantum: usize,
    ) -> Result<(), String> {
        {
            let State {
                run_timing,
                timeline,
                instructions,
                ..
            } = &mut *self.state.borrow_mut();
            run_timing.begin(timeline.now(), instructions);
        }
        let result = self.execute(until, instruction_limit, pause_after, quantum);
        let settled = self.state.borrow_mut().spin_settle(&self.cpus);
        let result = result.and(settled);
        {
            let State {
                run_timing,
                timeline,
                instructions,
                ..
            } = &mut *self.state.borrow_mut();
            run_timing.end(timeline.now(), instructions);
        }
        if result.is_ok()
            && self
                .shooting_screen_observer
                .as_ref()
                .is_some_and(|observe| observe(self))
        {
            self.note_shooting_screen();
            self.shooting_screen_observer = None;
        }
        result
    }
    fn execute(
        &mut self,
        until: Option<u64>,
        instruction_limit: Option<u64>,
        pause_after: Option<u64>,
        quantum: usize,
    ) -> Result<(), String> {
        if self.is_powered_off() {
            return Err("cannot run an unpowered board".into());
        }
        prepare_device_workers(self.execution_policy(), self.device_worker_preference())?;
        if quantum == 0 {
            return Err("zero processor quantum".into());
        }
        if self.quantum.get().is_some_and(|q| q != quantum) {
            return Err("processor quantum is fixed for a board run".into());
        }
        self.quantum.set(Some(quantum));
        if !self.state.borrow().bus.has_host_requests()
            && self
                .state
                .borrow()
                .domain
                .as_ref()
                .is_none_or(|domain| !domain.has_host_requests())
        {
            self.host_pause.set(false);
        }
        self.state.borrow_mut().code_run = RunCode::Unknown;
        self.state.borrow_mut().clock_limit = until;
        {
            let state = self.state.borrow();
            for (cpu, profile) in self.cpus.iter().zip(&state.armv7a) {
                if profile.is_some() {
                    cpu.select_armv7a_affinity_policy(state.execution_policy)?;
                    // Exact runs perform exclusives against the board monitor;
                    // concurrent windows keep the engine's atomic exclusives,
                    // and so does an isolated caller, whose store hook must
                    // see (and guard) every guest store, STREX included.
                    cpu.set_armv7a_owner_exclusives(
                        state.execution_policy == ExecutionPolicy::Exact
                            && !self.isolated_caller.get(),
                    )?;
                }
            }
        }
        if self.execution_policy() != ExecutionPolicy::Exact {
            // Concurrent windows do not pass the per-slice check.
            for core in 0..self.cpus.len() {
                self.sync_store_hook(core)?;
            }
        }
        self.idle_stopped.set(false);
        let mut idle_mark = None;
        let mut completed_slice = None;
        let mut next_progress = 0;
        loop {
            if self.watch_recorded.get() {
                // Watch hooks change only while no processor is inside a slice.
                let stopped = {
                    let s = self.state.borrow();
                    s.active_slice.is_none() && s.parallel.is_none()
                };
                if stopped {
                    self.prune_watch_hooks()?;
                }
            }
            if let Some(observer) = &mut self.progress_observer {
                let (instructions, now) = {
                    let s = self.state.borrow();
                    (s.total_instructions()?, s.timeline.now())
                };
                if instructions >= next_progress {
                    observer(now);
                    next_progress = instructions.saturating_add(100_000);
                }
            }
            self.refresh_execute_in_place()?;
            let mut s = self.state.borrow_mut();
            s.apply_memory(&self.cpus)?;
            s.relay_domain_links(&self.cpus)?;
            s.refresh_processors()?;
            s.park();
            s.due(&self.cpus)?;
            s.push_pins(&self.cpus)?;
            s.refresh_domain_proxy()?;
            if s.timeline
                .next_event()
                .is_some_and(|event| event.at <= s.timeline.now())
            {
                s.due(&self.cpus)?;
                s.push_pins(&self.cpus)?;
            }
            // Clock inputs advance with each processor's own execution and
            // idle time, including for parked peers. Host counter inspection
            // never drives an update.
            for (core, cpu) in self.cpus.iter().enumerate() {
                if cpu.features().guest_clock {
                    cpu.set_guest_clock(s.timeline.processor_clock(core)?)?;
                }
            }
            if let Some(error) = s.error.take() {
                return Err(error);
            }
            if continuation::lock(&s.continuation).fired
                || self.host_pause.get()
                || self.isolated_core.get().is_some_and(|core| s.waiting[core])
            {
                return Ok(());
            }
            let remaining = instruction_limit
                .map(|limit| {
                    s.total_instructions().and_then(|n| {
                        if s.execution_policy == ExecutionPolicy::Interactive {
                            Ok(limit.saturating_sub(n))
                        } else {
                            limit
                                .checked_sub(n)
                                .ok_or_else(|| "board instruction limit exceeded".into())
                        }
                    })
                })
                .transpose()?
                .unwrap_or(u64::MAX);
            // A run a loop window stopped continues to its counted end, as
            // ordinary execution would have, before the clock limit applies.
            let resume = s.mprofile_loops.take_resume().filter(|&(core, end)| {
                end > s.instructions[core] && s.released[core] && !s.waiting[core]
            });
            if (resume.is_none() && until.is_some_and(|until| s.timeline.now() >= until))
                || remaining == 0
            {
                return Ok(());
            }
            let n = self.cpus.len();
            if resume.is_none()
                && pause_after.is_some_and(|pause| s.total_instructions().is_ok_and(|n| n >= pause))
                && (s.execution_policy == ExecutionPolicy::Interactive
                    || completed_slice
                        .is_some_and(|core| (core + 1..n).all(|c| !s.released[c] || s.waiting[c])))
            {
                return Ok(());
            }
            // A read watch's hooks reach board state from the thread that runs the load, so its
            // board runs neither fixed windows nor concurrent cohorts: one processor at a time.
            let concurrent = self.read_watch.is_none();
            if s.execution_policy == ExecutionPolicy::Interactive
                && let Some(widths) = self.parallel_window_ticks
                && self.isolated_core.get().is_none()
                && concurrent
                && (until.is_some()
                    || s.timeline.next_event().is_some()
                    || (0..n).any(|core| s.released[core] && !s.waiting[core]))
            {
                let entered = s.total_instructions()?;
                let room = remaining.min(pause_after.unwrap_or(u64::MAX).saturating_sub(entered));
                let width = self.window_width(&s, widths);
                let mut end = s
                    .timeline
                    .now()
                    .saturating_add(width)
                    .min(until.unwrap_or(u64::MAX));
                // Windows end at the next device event, but no sooner than
                // WINDOW_EVENT_END_MIN ticks, so interrupts are not held to a
                // fixed window's end.
                if let Some(event) = s.timeline.next_event() {
                    end = end.min(
                        event
                            .at
                            .max(s.timeline.now().saturating_add(WINDOW_EVENT_END_MIN)),
                    );
                }
                let native_time_scale = if end.saturating_sub(s.timeline.now()) > widths.standard {
                    widths.parked_native_time_scale
                } else {
                    std::num::NonZeroU64::MIN
                };
                drop(s);
                #[cfg(not(target_os = "emscripten"))]
                let allow_overlap = widths.overlap_settlement
                    && instruction_limit.is_none_or(|limit| limit == u64::MAX)
                    && pause_after.is_none();
                self.run_fixed_window(
                    end,
                    room,
                    native_time_scale,
                    #[cfg(not(target_os = "emscripten"))]
                    allow_overlap,
                )?;
                continue;
            }
            if s.execution_policy == ExecutionPolicy::Interactive {
                let mut cores: Vec<_> = (0..n)
                    .map(|offset| (self.next_core.get() + offset) % n)
                    .filter(|&core| s.released[core] && !s.waiting[core])
                    .collect();
                let wait_domain = s
                    .domain
                    .as_ref()
                    .map(domain::Service::core)
                    .filter(|&core| {
                        !self.idle_stop.get()
                            && self.isolated_core.get().is_none()
                            && s.released[core]
                            && !s.waiting_event[core]
                            && s.domain_thread(core)
                            && self.cpus[core].features().asynchronous_runs
                            // The paced window can widen a sole peer's turn.
                            // Multiple peers retain their existing turn bound
                            // and WFI ends their cohort as before.
                            && cores.len() == 1 + usize::from(!s.waiting[core])
                            && cores
                                .iter()
                                .all(|&peer| self.cpus[peer].features().asynchronous_runs)
                            && (!s.waiting[core]
                                || s.timeline.next_event().is_some_and(|event| {
                                    event.target == Target::DomainEvent
                                        || event.target == Target::ProcessorDeadline(core)
                                }))
                    });
                if let Some(core) = wait_domain.filter(|&core| s.waiting[core]) {
                    cores.push(core);
                }
                // Every core runs on its own thread, except at most one
                // batched M-profile core that the owner executes itself.
                let inline = cores
                    .iter()
                    .filter(|&&core| !self.cpus[core].features().asynchronous_runs)
                    .collect::<Vec<_>>();
                if cores.len() > 1
                    && concurrent
                    && (inline.is_empty()
                        || inline.len() == 1 && mprofile_batches(&*self.cpus[*inline[0]]))
                {
                    let entered = s.total_instructions()?;
                    let pause_room =
                        pause_after.map_or(u64::MAX, |pause| pause.saturating_sub(entered).max(1));
                    let room = remaining
                        .min(pause_room)
                        .div_ceil(cores.len() as u64)
                        .max(1);
                    let cap = s.timeline.ratio().budget(
                        s.timeline.now(),
                        s.timeline.phase(),
                        until.unwrap_or(u64::MAX),
                    )?;
                    let instruction_limit = room.min(cap).min(usize::MAX as u64);
                    s.spin_settle(&self.cpus)?;
                    drop(s);
                    // Concurrent windows bound peers by their turns instead.
                    for &core in &cores {
                        self.cpus[core].set_exclusive_store_yield(false)?;
                    }
                    self.interactive_window(&cores, instruction_limit, quantum, wait_domain)?;
                    completed_slice = None;
                    continue;
                }
            }
            let start = self.next_core.get();
            let core = resume.map(|(core, _)| core).or_else(|| {
                (0..n)
                    .map(|i| (start + i) % n)
                    .find(|&c| s.released[c] && !s.waiting[c])
            });
            let Some(core) = core else {
                if until.is_none() && s.timeline.next_event().is_none() {
                    self.idle_stopped.set(true);
                    return Ok(());
                }
                // Opt-in: a device deadline already passed while every
                // released core stayed in its architectural wait. Return
                // instead of skipping guest time to further deadlines.
                if self.idle_stop.get() {
                    let executed = s.total_instructions()?;
                    if idle_mark == Some(executed) {
                        self.idle_stopped.set(true);
                        return Ok(());
                    }
                    idle_mark = Some(executed);
                }
                s.timeline.advance_waiting(true, until)?;
                continue;
            };
            if core != start || self.slice_left.get() == 0 {
                self.slice_left.set(quantum);
            }
            self.next_core.set(core);
            let slice =
                schedule::Slice::new(core, s.instructions[core], self.slice_left.get(), quantum)?;
            // Concurrent Interactive processors already took the window above.
            // A serialized backend still owes runnable peers a bounded turn.
            let peer = s.runnable_peer(core);
            let solo_pause = if peer {
                u64::MAX
            } else if let Some(pause) = pause_after {
                let distance = pause.saturating_sub(s.total_instructions()?).max(1);
                let room = self.slice_left.get() as u64;
                room.saturating_add(
                    distance
                        .saturating_sub(room)
                        .div_ceil(quantum as u64)
                        .saturating_mul(quantum as u64),
                )
            } else {
                u64::MAX
            };
            let instruction_limit = (if peer {
                self.slice_left.get() as u64
            } else {
                solo_pause
            })
            .min(remaining)
            .min(usize::MAX as u64);
            let lag = s
                .timeline
                .lags()
                .get(core)
                .copied()
                .ok_or_else(|| format!("timeline has no processor {core}"))?;
            let boundary = engine_run_boundary(&s.timeline, instruction_limit, until, lag)?;
            let budget = match resume {
                Some((_, end)) => (end - s.instructions[core]).min(remaining) as usize,
                None => s
                    .timeline
                    .processor_budget(core, instruction_limit, until)?
                    as usize,
            };
            if budget == 0 {
                return Err("scheduler made no progress at a device deadline".into());
            }
            // A processor held in a proven spin, or owing the entries of a
            // walk out of one, has them accounted instead of run.
            let budget = match s.spin_turn(&self.cpus, core, budget as u64)? {
                spin_wait::Turn::Run(budget) => budget as usize,
                spin_wait::Turn::Done => {
                    self.slice_left
                        .set(slice.room(s.instructions[core]) as usize);
                    completed_slice = None;
                    if s.execution_policy == ExecutionPolicy::Interactive
                        || self.slice_left.get() == 0
                        || s.waiting[core]
                        || !s.released[core]
                    {
                        completed_slice = Some(core);
                        self.next_core.set((core + 1) % n);
                        self.slice_left.set(0);
                    }
                    continue;
                }
            };
            let slice_started = std::time::Instant::now();
            s.accounted[core] = 0;
            if self.cpus[core].model() == fujimod_emulator_cpu::Model::CortexM4
                && s.mprofile[core].is_none()
            {
                return Err("M-profile processor requires its architectural controller".into());
            }
            if s.mprofile[core]
                .as_ref()
                .is_some_and(|p| p.lock().needs_reset)
            {
                s.settled.clear();
                s.code_run = RunCode::Unknown;
                if let Some(shadow) = s.code_shadow[core].as_mut() {
                    shadow.invalidate();
                }
                self.cpus[core].restore(
                    s.reset_contexts[core]
                        .as_deref()
                        .ok_or("M-profile reset context is missing")?,
                )?;
                s.mprofile[core]
                    .as_mut()
                    .unwrap()
                    .lock()
                    .reset(&*self.cpus[core])?;
            }
            if s.mprofile[core].is_some() {
                // Peer slices and untracked writes can change translated bytes.
                // This path runs alone under either policy. Engines with a
                // board shadow check code at their instruction/block observer.
                // The batch engine checks only when a writer cannot report.
                let cpu = &*self.cpus[core];
                let peer_ran = !s.code_run.is_running(core);
                let shadow = s.code_shadow[core].as_mut();
                if let Some(shadow) = shadow {
                    if shadow.changed() || peer_ran && shadow.unproven() {
                        cpu.invalidate_code(None)?;
                        shadow.discarded();
                    } else if peer_ran {
                        shadow.peer_ran();
                    }
                    shadow.begin_slice();
                } else if peer_ran && !s.memory.all_code_writers_report {
                    cpu.revalidate_code()?;
                }
            }
            s.code_run = RunCode::Running(core);
            s.code_write_deferred = false;
            let pins_settled =
                s.mprofile[core].is_some() && self.block_execution.get() && s.settled.pass;
            s.settled.clear();
            if pins_settled {
                // The scheduler just refreshed deadlines and pushed pins.
                // Start this ordered slice with that fixed point, but make
                // the first observer check the controller for an exception.
                s.settled.pass = true;
                s.arm_settled()?;
            }
            s.active_slice = Some(slice);
            let entered = s.instructions[core];
            s.mprofile_loops.begin_run(core, entered + budget as u64);
            drop(s);
            self.sync_store_hook(core)?;
            let (blocks, _thumb_slice) = self.sync_block_mode(core, budget as u64)?;
            self.sync_poll_loops(core, entered, budget as u64);
            let cpu = &self.cpus[core];
            // The exact budget ends at the first device/DMA/processor event
            // or runnable-peer turn; those boundaries end the stable window.
            let stable = {
                let state = self.state.borrow();
                state.loop_window()
                    && state.entry_points[core].is_empty()
                    && !state.memory.watching_writes()
            };
            cpu.set_loop_window(stable)?;
            // After a store-exclusive succeeds, a serialized slice would let the
            // core that took a lock run on for the rest of its quantum and change
            // shared state again before peers observe the state the lock guards.
            // Interactive runs hand the turn to the next runnable core when a run
            // ends early; exact runs keep their fixed slice boundaries.
            let interactive = self.state.borrow().execution_policy == ExecutionPolicy::Interactive;
            cpu.set_exclusive_store_yield(peer && interactive)?;
            if cpu.supports_projected_device_reads() {
                let anchor = self.state.borrow().device_read_anchor(core);
                cpu.set_device_read_anchor(anchor);
            }
            if cpu.model() == fujimod_emulator_cpu::Model::CortexM4
                && !self.m4_engine_reads.is_empty()
            {
                let s = self.state.borrow();
                let enable =
                    s.execution_policy == ExecutionPolicy::Interactive && board_loop_window(&s);
                for read in &self.m4_engine_reads {
                    read.set_enabled(enable);
                }
            }
            // The start address carries the Thumb bit on cores with both
            // instruction sets: read the PC and the status in one call.
            let (pc, thumb) = match cpu.model() {
                fujimod_emulator_cpu::Model::CortexM4 => (scalar(&**cpu, Register::Pc)?, true),
                fujimod_emulator_cpu::Model::CortexR5F | fujimod_emulator_cpu::Model::CortexA7 => {
                    let mut values = [0; 2];
                    cpu.read_scalars(&[Register::Pc, Register::Pstate], &mut values)?;
                    (values[0], values[1] & 0x20 != 0)
                }
                _ => (scalar(&**cpu, Register::Pc)?, false),
            };
            let mut engine_guard =
                fujimod_perf::engine_run(u8::try_from(core).unwrap_or(u8::MAX), false);
            // Block execution has no engine counter: the board debits entries.
            let mut limit = budget;
            self.state.borrow_mut().run_entries[core] = 0;
            let request = Run {
                begin: if thumb { pc | 1 } else { pc },
                until: None,
                watchdog_us: 0,
                instructions: (!blocks).then_some(limit),
            };
            let threaded_mprofile = self.state.borrow().domain_thread(core);
            if threaded_mprofile {
                let s = self.state.borrow();
                cpu.set_domain_anchor(Some(fujimod_emulator_cpu::domain::DomainAnchor {
                    clock: s.timeline.processor_clock(core)?,
                    entries: 0,
                    published: s.execution_policy == ExecutionPolicy::Interactive
                        && board_loop_window(&s),
                    wait: fujimod_emulator_cpu::domain::DomainWait::Yield,
                }));
            }
            let native_mprofile = mprofile_batches(&**cpu) && !threaded_mprofile;
            {
                let s = self.state.borrow();
                if let Some(events) = &s.send_events[core] {
                    events.allow(s.send_event_is_quiet());
                }
            }
            let mut result = if native_mprofile {
                self.run_mprofile_batches(core, budget as u64)
            } else {
                cpu.run(request)
            };
            // An observer stopped the run for host bookkeeping: it found code
            // changed behind the engine, or (block execution) it changed the
            // PC. Resume the same slice at once: the stop is not a scheduling
            // boundary, so nothing else may run in between.
            loop {
                while result.is_ok() {
                    let resync = self.code_resync(core)?;
                    let mut s = self.state.borrow_mut();
                    let resume = s.blocks[core]
                        .as_mut()
                        .is_some_and(|blocks| std::mem::take(&mut blocks.resume));
                    if !(resync || resume) || s.error.is_some() {
                        break;
                    }
                    if !blocks {
                        // The engine counted every entry that reached the
                        // observer, the stopped one too; that one runs again.
                        let consumed = s.run_entries[core].saturating_sub(1);
                        limit = limit.saturating_sub(consumed as usize);
                        s.run_entries[core] = 0;
                        if limit == 0 {
                            break;
                        }
                    }
                    drop(s);
                    result = cpu.run(Run {
                        begin: scalar(&**cpu, Register::Pc)? | 1,
                        until: None,
                        watchdog_us: 0,
                        instructions: (!blocks).then_some(limit),
                    });
                }
                // A fetch from a device page that offers execution: map its copy
                // and resume the same slice.
                let fetch = matches!(
                    &result,
                    Err(fujimod_emulator_cpu::ExecutionError::Memory {
                        fault: fujimod_emulator_cpu::Fault::FetchProtected
                            | fujimod_emulator_cpu::Fault::FetchUnmapped,
                        ..
                    })
                );
                if !fetch || !self.execute_in_place(core, scalar(&**cpu, Register::Pc)?)? {
                    break;
                }
                // The engine counts each run from zero: account the faulted run
                // before resuming, and resume with what is left of the budget.
                // Observers may have accounted part of the run already, so
                // what is left follows the slice's accounted entries, not the
                // part of the run accounted here.
                {
                    let mut s = self.state.borrow_mut();
                    s.sync(&**cpu, core)?;
                    s.accounted[core] = 0;
                    s.run_entries[core] = 0;
                    if !blocks {
                        limit = budget.saturating_sub((s.instructions[core] - entered) as usize);
                        if limit == 0 {
                            result = Ok(fujimod_emulator_cpu::Exit::Stopped);
                            break;
                        }
                    }
                }
                let resume = scalar(&**cpu, Register::Pc)?;
                result = if native_mprofile {
                    self.run_mprofile_batches(core, limit as u64)
                } else {
                    cpu.run(Run {
                        begin: if cpu.model() == fujimod_emulator_cpu::Model::CortexM4
                            || scalar(&**cpu, Register::Pstate)? & 0x20 != 0
                        {
                            resume | 1
                        } else {
                            resume
                        },
                        until: None,
                        watchdog_us: 0,
                        instructions: (!blocks).then_some(limit),
                    })
                };
            }
            engine_guard.stop();
            engine_guard.set_instructions(cpu.instruction_progress().unwrap_or(0));
            let mut s = self.state.borrow_mut();
            // SEVs the engine completed latched every event register; no
            // processor waited for one, so none wakes.
            if s.send_events[core]
                .as_ref()
                .is_some_and(|events| events.take())
            {
                s.hint(core, fujimod_emulator_cpu::Hint::SendEvent);
            }
            s.active_slice = None;
            s.mprofile_loops.end_run();
            use fujimod_emulator_cpu::{ExecutionError, Fault};
            if blocks
                && matches!(
                    &result,
                    Err(ExecutionError::Memory {
                        fault: Fault::ReadUnmapped
                            | Fault::WriteUnmapped
                            | Fault::ReadProtected
                            | Fault::WriteProtected,
                        ..
                    })
                )
            {
                s.settle_interrupted_block(&**cpu, core, scalar(&**cpu, Register::Pc)? & !1, true)?;
            } else {
                s.settle_block(core, None)?;
            }
            s.end_code_slice(&**cpu, core);
            if std::mem::take(&mut s.code_write_deferred) {
                s.code_run = RunCode::Unknown;
            }
            s.sync(&**cpu, core)?;
            s.sync_threaded_domain(&self.cpus, core)?;
            if let Some(error) = s.error.take() {
                return Err(error);
            }
            // Unicorn reports disabled VFP/Advanced SIMD as an invalid
            // instruction; the Cortex-A7 takes the undefined exception.
            let result = match result {
                Err(fujimod_emulator_cpu::ExecutionError::InvalidInstruction(_))
                    if cpu.model() == fujimod_emulator_cpu::Model::CortexA7
                        && fujimod_emulator_cpu::armv7a::enter_disabled_vfp(&**cpu)? =>
                {
                    s.armv7a_entries[core].undefined += 1;
                    Ok(fujimod_emulator_cpu::Exit::Stopped)
                }
                other => other,
            };
            let exit = result.map_err(|error| {
                if cpu.model() == fujimod_emulator_cpu::Model::ArmV8A {
                    let stop_pc = scalar(&**cpu, Register::Pc).unwrap_or(pc);
                    let mut bytes = [0; 4];
                    let word = cpu
                        .read_virtual(
                            stop_pc,
                            fujimod_emulator_cpu::Access::Fetch,
                            &mut bytes,
                        )
                        .map(|()| format!("{:#010x}", u32::from_le_bytes(bytes)))
                        .unwrap_or_else(|_| "unavailable".into());
                    let x0 = scalar(&**cpu, Register::X(0))
                        .map(|value| format!("{value:#x}"))
                        .unwrap_or_else(|_| "unavailable".into());
                    let lr = scalar(&**cpu, Register::X(30))
                        .map(|value| format!("{value:#x}"))
                        .unwrap_or_else(|_| "unavailable".into());
                    format!(
                        "CPU{core} {} at PC {stop_pc:#x}, LR {lr}, instruction {word}, X0 {x0}: {error}",
                        error.kind()
                    )
                } else {
                    format!("CPU{core}: {error}")
                }
            })?;
            s.apply_memory(&self.cpus)?;
            s.finish_exit(&**cpu, core, pc, exit)?;
            let entered = s.instructions[core]
                .checked_sub(entered)
                .ok_or("processor entry count moved backward")?;
            let reason = engine_end_reason(
                Some(exit),
                entered,
                budget as u64,
                boundary,
                continuation::lock(&s.continuation).fired || self.host_pause.get(),
                false,
                false,
            );
            engine_guard.set_instructions(entered);
            engine_guard.finish(reason);
            if entered > budget as u64 && s.execution_policy == ExecutionPolicy::Exact {
                return Err("CPU exceeded its requested instruction budget".into());
            }
            self.slice_left
                .set(slice.room(s.instructions[core]) as usize);
            if let Some(row) = self.ordered_slices.borrow_mut().get_mut(core) {
                row.0 += 1;
                row.1 += slice_started.elapsed().as_nanos();
            }
            completed_slice = None;
            if s.execution_policy == ExecutionPolicy::Interactive
                || self.slice_left.get() == 0
                || s.waiting[core]
                || !s.released[core]
            {
                completed_slice = Some(core);
                self.next_core.set((core + 1) % n);
                self.slice_left.set(0);
            }
            drop(s);
            self.spin_hold(core, entered >= budget as u64)?;
        }
    }
    /// Install or remove a processor's on-demand board store hook before it
    /// runs. The hook has work while a logical exclusive reservation is live
    /// (the processor's stores must reach the shared monitor), while a write
    /// watch is armed, and outside exact execution, where peers run without
    /// this check between their slices. Reservations change only while their
    /// owner runs, so the state found here holds for the processor's slice.
    /// Without the hook the monitor's write epoch does not count the
    /// processor's stores; no reservation is live to observe them.
    fn sync_store_hook(&mut self, core: usize) -> Result<(), String> {
        let Some(installed) = self.store_hooks_on_demand[core] else {
            return Ok(());
        };
        let wanted = {
            let s = self.state.borrow();
            // Concurrent windows keep ARMv7-A exclusives in the engine; an
            // A7 core's stores need the hook there only for a framework
            // monitor (M-profile) that reserves while peers run. A board
            // whose cores all run serialized slices has no concurrent window.
            let concurrent_windows = s.execution_policy != ExecutionPolicy::Exact
                && self.cpus.iter().any(|cpu| cpu.features().asynchronous_runs);
            let concurrent_monitor = self.cpus[core].model()
                != fujimod_emulator_cpu::Model::CortexA7
                || s.mprofile.iter().any(Option::is_some);
            let watching = s.memory.watching_writes();
            let reserved = !self.cpus[core].reports_exclusive_writes()
                && s.exclusive
                    .lock()
                    .map_err(|_| "exclusive monitors poisoned")?
                    .observes_writes();
            let need = StoreHookNeed {
                concurrent_reservations: self.parallel_window_ticks.is_none()
                    && concurrent_windows
                    && concurrent_monitor,
                watching,
                reserved,
                spinning: s.spins.any_held(),
            };
            let gated = need.clears_reservations_only();
            self.bindings[core]
                .stores_clear_reservations_only
                .set(gated);
            (need.installed(), gated.then(|| s.exclusive.clone()))
        };
        let (wanted, gate) = wanted;
        // A backend that accepts the gate runs stores natively while no
        // reservation is live; the hook still serves its other stores.
        self.cpus[core].gate_store_hooks(gate)?;
        match (wanted, installed) {
            (true, None) => {
                let data = (&*self.bindings[core] as *const Binding).cast_mut().cast();
                // The binding box stays at this address until Board drops its CPU hooks.
                let hook = unsafe {
                    self.cpus[core].install_hook(Hook::Memory {
                        callback: written,
                        data,
                        read: false,
                        write: true,
                        range: HookRange::All,
                    })?
                };
                self.hooks.push((core, hook));
                self.store_hooks_on_demand[core] = Some(Some(hook));
                self.store_hook_installs
                    .set(self.store_hook_installs.get() + 1);
            }
            (false, Some(hook)) => {
                self.cpus[core].remove_hook(hook)?;
                observe::forget_hooks(&mut self.hooks, &mut self.watch_hooks, |owner, other| {
                    owner == core && other == hook
                });
                self.store_hooks_on_demand[core] = Some(None);
            }
            _ => (),
        }
        Ok(())
    }
    /// The hook wiring a snapshot or keyframe binds to: the execution core's
    /// own hooks by owner, as constructed, then every hook another owner
    /// installed (PC witnesses, write watches, discovery stubs) in
    /// installation order, by identity. A PC witness hook is listed by owner,
    /// since it is removed once it has recorded everything it covers.
    /// It does not change when the execution core installs or removes its own
    /// hooks between runs.
    pub(super) fn hook_wiring(&self) -> Vec<(usize, Option<HookId>)> {
        let mut witnesses = self.watch_hooks.iter().peekable();
        let mut wiring: Vec<_> = self
            .execution_hooks
            .iter()
            .map(|&core| (core, None))
            .collect();
        for (index, &(core, hook)) in self.hooks.iter().enumerate() {
            while let Some(witness) = witnesses.next_if(|w| w.position <= index) {
                wiring.push((witness.core(&self.watches), None));
            }
            if !self.execution_core_owns(core, hook) {
                wiring.push((core, Some(hook)));
            }
        }
        wiring.extend(witnesses.map(|w| (w.core(&self.watches), None)));
        wiring
    }
    /// Whether an entry of `hooks` is one of the execution core's own hooks.
    fn execution_core_owns(&self, core: usize, hook: HookId) -> bool {
        self.barrier_hooks[core] == Some(hook)
            || self.observer_hooks[core] == Some(hook)
            || self.store_hooks[core] == Some(hook)
            || self.store_hooks_on_demand[core] == Some(Some(hook))
            || self.block_hooks[core].contains(&hook)
    }
    /// Allow or forbid block execution of M-profile processors. Both ways run
    /// the same guest instructions and reach the same state. Block execution
    /// replaces the instruction observer, and with it the M-profile loop
    /// windows, so a board chooses one: blocks pay off where the processors
    /// compute, loop windows where they wait in delay and poll loops.
    pub fn set_block_execution(&self, on: bool) {
        self.block_execution.set(on);
    }
    /// Before an AArch64 processor runs: whether this run may fast-forward a
    /// poll loop (`poll_loops`), and where its entry budget ends. It needs
    /// exact ordered execution, an engine whose entry count is exact inside
    /// a callback and whose limit a callback can lower, and nothing else
    /// that observes the processor's instructions or stores.
    fn sync_poll_loops(&self, core: usize, entered: u64, budget: u64) {
        let cpu = &self.cpus[core];
        let features = cpu.features();
        let mut s = self.state.borrow_mut();
        let active = self.poll_loops.get()
            && matches!(
                cpu.model(),
                fujimod_emulator_cpu::Model::ArmV8A | fujimod_emulator_cpu::Model::CortexA7
            )
            && features.instruction_progress
            && features.tighten_instruction_limit
            && s.parallel.is_none()
            && s.entry_points[core].is_empty()
            && !s.memory.watching_writes()
            && self.watches.is_empty()
            && self.discovery_stub_contexts.is_empty()
            && self.isolated_core.get().is_none()
            && self.read_set.try_borrow().is_ok_and(|r| r.is_none())
            && !self.continuation.as_ref().is_some_and(|watch| watch.active);
        s.polls.active[core] = active;
        s.polls.last[core] = None;
        s.polls.run_end[core] = entered.saturating_add(budget);
    }
    /// Allow or forbid the fast-forward of poll loops (`mprofile_blocks::Poll`,
    /// `poll_loops`).
    /// Both ways give the same guest results; this exists to compare them.
    pub fn set_poll_loops(&self, on: bool) -> Result<(), String> {
        for (index, cpu) in self.cpus.iter().enumerate() {
            if let Err(error) = cpu.set_poll_loops(on) {
                let mut rollback_errors = Vec::new();
                for changed in &self.cpus[..=index] {
                    if let Err(rollback) = changed.set_poll_loops(self.poll_loops.get()) {
                        rollback_errors.push(rollback);
                    }
                }
                if rollback_errors.is_empty() {
                    return Err(error);
                }
                let error = format!(
                    "polling option update failed: {error}; rollback failed: {}",
                    rollback_errors.join("; ")
                );
                // Restore already holds State and poisons it on any failure.
                // A direct caller must likewise never run a partially configured board.
                if let Ok(mut state) = self.state.try_borrow_mut() {
                    state.error = Some(error.clone());
                }
                return Err(error);
            }
        }
        self.poll_loops.set(on);
        Ok(())
    }
    /// The current caller-selected polling acceleration choice.
    pub fn poll_loops(&self) -> bool {
        self.poll_loops.get()
    }
    /// Choose, before a processor runs, between the per-instruction observer
    /// and block execution (`mprofile_blocks`), and set the engine up for the
    /// choice. Block execution needs an M-profile controller running in an
    /// ordered slice, and no observer the board's execution core did not install
    /// itself (PC witnesses, instruction points, discovery stubs, write
    /// watches): those read counters at their own instructions. Returns
    /// whether the processor runs in block execution, with `budget` entries.
    fn sync_block_mode(
        &mut self,
        core: usize,
        budget: u64,
    ) -> Result<(bool, Option<thumb_accounting::Slice>), String> {
        let (active, wanted) = {
            let s = self.state.borrow();
            let Some(blocks) = s.blocks[core].as_ref() else {
                return Ok((false, None));
            };
            // The hooks the execution core keeps on this processor: its store
            // hook, and the instruction observer or the block-mode hooks.
            let own = 1 + if blocks.active {
                self.block_hooks[core].len()
            } else {
                usize::from(self.observer_hooks[core].is_some())
            };
            let wanted = self.block_execution.get()
                && s.entry_points[core].is_empty()
                && !s.memory.watching_writes()
                && self.cpus[core].features().translation_filter
                && self.cpus[core].hook_count() == Some(own);
            (blocks.active, wanted)
        };
        // Whether this engine can report the stores that cover translated
        // bytes: those are the only stores that can rewrite code.
        let code_stores = self.cpus[core].features().code_store_observation;
        let was_code_stores = self.state.borrow().blocks[core]
            .as_ref()
            .unwrap()
            .code_stores_notified;
        if active != wanted {
            let cpu = &self.cpus[core];
            let data = (&*self.bindings[core] as *const Binding).cast_mut().cast();
            if wanted {
                if let Some(hook) = self.observer_hooks[core].take() {
                    cpu.remove_hook(hook)?;
                    observe::forget_hooks(
                        &mut self.hooks,
                        &mut self.watch_hooks,
                        |owner, other| owner == core && other == hook,
                    );
                }
                // The binding box stays at this address until Board drops its CPU hooks.
                unsafe {
                    // With a translation filter installed the engine restarts
                    // a hooked store or device access as a block of its own.
                    // In Thumb accounting mode it also classifies register-only blocks.
                    cpu.translation_hooks(Some(fujimod_emulator_cpu::TranslationHooks {
                        classify: if cpu.thumb_recovery_accounting().is_some() {
                            block_classify_transfers
                        } else {
                            block_classify
                        },
                        restart: block_restarted,
                        data,
                    }))?;
                    let hook = cpu.install_hook(Hook::Block {
                        callback: block_entered,
                        data,
                        range: HookRange::All,
                    })?;
                    self.block_hooks[core].push(hook);
                    // A device access must end its block. An unwatched hook
                    // over the device pages makes the engine restart it as a
                    // block of its own, for loads and (once the store hook
                    // sees only watched pages) for stores.
                    for &(owner, address, bytes, _) in &self.mmio {
                        if owner == core && bytes != 0 {
                            let hook =
                                cpu.install_memory_restart_boundary(HookRange::Inclusive {
                                    begin: address,
                                    end: address + bytes as u64 - 1,
                                })?;
                            self.block_hooks[core].push(hook);
                        }
                    }
                }
                unsafe {
                    // The engine reports each store that covers translated
                    // bytes, so the code watch no longer needs page watches.
                    if code_stores {
                        cpu.observe_code_stores(Some(code_stored), data)?;
                    }
                }
                self.hooks
                    .extend(self.block_hooks[core].iter().map(|&hook| (core, hook)));
            } else {
                for hook in std::mem::take(&mut self.block_hooks[core]) {
                    cpu.remove_hook(hook)?;
                    observe::forget_hooks(
                        &mut self.hooks,
                        &mut self.watch_hooks,
                        |owner, other| owner == core && other == hook,
                    );
                }
                unsafe {
                    // Restore the page watches the store hook filters on.
                    if self.state.borrow().blocks[core]
                        .as_ref()
                        .is_some_and(|blocks| blocks.code_stores_notified)
                    {
                        cpu.observe_code_stores(None, std::ptr::null_mut())?;
                    }
                    cpu.translation_hooks(None)?;
                    let hook = cpu.install_hook(Hook::Instruction {
                        callback: before,
                        data,
                        range: HookRange::All,
                    })?;
                    self.hooks.push((core, hook));
                    self.observer_hooks[core] = Some(hook);
                }
            }
            cpu.invalidate_code(None)?;
        }
        // In block execution, let the store hook see only watched pages when
        // nothing needs every store of this slice: no aliased view, no
        // reservation whose granule this engine does not watch, and an
        // engine with watched hooks. Otherwise, and outside block execution,
        // the hook sees every store.
        let fast = {
            let s = self.state.borrow();
            match s.mprofile[core].as_ref() {
                Some(profile) => {
                    let profile = profile.lock();
                    wanted
                        && self.store_hooks[core].is_some()
                        && self.cpus[core].features().watched_stores
                        && !profile.aliased()
                        && !profile.monitors_need_every_store()?
                }
                None => false,
            }
        };
        let was_fast = self.state.borrow().blocks[core]
            .as_ref()
            .unwrap()
            .fast_stores;
        let mut flushed = active != wanted || code_stores != was_code_stores;
        if fast != was_fast {
            let hook = self.store_hooks[core].ok_or("M-profile store hook is missing")?;
            self.cpus[core].hook_watched(hook, fast)?;
            let watching = self.state.borrow().blocks[core].as_ref().unwrap().watching;
            if fast && !watching {
                // The first store watches on this engine: every translation
                // must pass an observer again, so that the page it came from
                // is watched before it runs. Later, entered pages stay
                // watched in every mode.
                self.cpus[core].invalidate_code(None)?;
                flushed = true;
            }
        }
        let mut s = self.state.borrow_mut();
        if flushed && let Some(shadow) = s.code_shadow[core].as_mut() {
            shadow.discarded();
            shadow.begin_slice();
        }
        let inline =
            fast && s.execution_policy == ExecutionPolicy::Interactive && s.settled.verify == 0;
        let blocks = s.blocks[core].as_mut().unwrap();
        blocks.active = wanted;
        blocks.store_hook = self.store_hooks[core];
        blocks.fast_stores = fast;
        blocks.watching |= fast;
        if code_stores {
            // The engine now reports every store that covers translated bytes,
            // so no page watch is needed; drop the ones earlier slices made.
            blocks.watching = false;
            blocks.code_stores_notified = true;
            blocks.last_watched = None;
        }
        if flushed {
            blocks.last_watched = None;
        }
        blocks.room = budget;
        blocks.pending = None;
        blocks.resume = false;
        // Anything may have happened since the last run.
        blocks.poll = None;
        blocks.poll_enabled = wanted && self.poll_loops.get();
        let slice = blocks.inline.begin(&*self.cpus[core], inline);
        Ok((wanted, slice))
    }
    /// Discard a processor's translations when its instruction observer
    /// asked for it. Returns whether the stopped slice must resume.
    fn code_resync(&self, core: usize) -> Result<bool, String> {
        let mut s = self.state.borrow_mut();
        let Some(shadow) = s.code_shadow[core].as_mut() else {
            return Ok(false);
        };
        if !shadow.resync(&*self.cpus[core])? {
            return Ok(false);
        }
        if let Some(blocks) = s.blocks[core].as_mut() {
            blocks.inline.clear_pages();
        }
        s.settled.clear();
        Ok(true)
    }
    pub fn state(&self) -> Value {
        let bus = self.state.borrow().bus.state();
        self.state_with_bus(bus)
    }
    fn state_with_bus(&self, bus: Value) -> Value {
        let domain = self.state.borrow().domain.as_ref().map(|d| d.state());
        self.state_with_parts(bus, domain)
    }
    /// Lossless stopped-board diagnostics. Binary storage is supplied by the
    /// caller; device checkpoints and runtime observation APIs are unchanged.
    pub fn export_state(
        &self,
        sink: &mut dyn fujimod_emulator_devices::state::export::Sink,
    ) -> Result<Value, String> {
        let s = self.state.try_borrow().map_err(|_| "board is executing")?;
        let bus = s.bus.export_state(sink)?;
        let domain = s
            .domain
            .as_ref()
            .map(|d| d.export_state(sink))
            .transpose()?;
        let mut value = self.state_with_parts(bus, domain);
        // Entries a spin wake executed are charged at the processor's next
        // turn, so they are state even with no processor held.
        value["spin_debt"] = json!(s.spins.debt());
        fujimod_emulator_devices::state::export::compact(value, sink)
    }
    fn state_with_parts(&self, bus: Value, domain: Option<Value>) -> Value {
        let s = self.state.borrow();
        self.track_all_devices(&s.bus);
        let mut value = json!({"execution_mode":s.bus.mode().name(),"execution_policy":s.execution_policy.name(),"counts_as_boot":s.bus.mode()==bus::Mode::Strict,
            "timeline":s.timeline.save(),"instructions":s.instructions,"epoch_instructions":s.epoch_instructions,"power_off":s.power_off,"released":s.released,"waiting":s.waiting,"waiting_event":s.waiting_event,"events":s.events,"next_core":self.next_core.get(),"slice_left":self.slice_left.get(),"quantum":self.quantum.get(),"failure":s.error,
            "memory_decoders":s.decoders.state(),"dma_mappings":s.memory.state(),"gic":s.interrupts.as_ref().map(|g|g.gic.save()),"core_interrupt_devices":s.core_interrupts.iter().map(|c|c.as_ref().map(|c|c.device)).collect::<Vec<_>>(),"outputs":s.outputs,"implementation_cluster":s.implementation_cluster,"unmodeled_system":s.unmodeled_system.iter().map(|(&(core,register,pc),&(reads,writes))|json!({"core":core,"register":register,"pc":pc,"reads":reads,"writes":writes})).collect::<Vec<_>>(),"armv7a":s.armv7a,"aprofile":s.aprofile.iter().map(|p|p.as_ref().map(|p|p.state(s.timeline.now()).unwrap_or_else(|e|json!({"error":e})))).collect::<Vec<_>>(),"mprofile":s.mprofile.iter().map(|p|p.as_ref().map(|p|p.lock().state(s.timeline.now()))).collect::<Vec<_>>()});
        value["bus"] = bus;
        if let Some(domain) = domain {
            value["domain"] = domain;
        }
        value["discovery_callee_stubs"] = self.discovery_callee_stubs();
        value
    }
    /// Caller-supplied substitutions installed for explicit discovery runs.
    pub fn discovery_callee_stubs(&self) -> Value {
        json!(
            self.discovery_stub_contexts
                .iter()
                .map(|context| context.state())
                .collect::<Vec<_>>()
        )
    }
    /// Surface callback failures instead of treating a failed substitution as
    /// a successful discovery run.
    pub fn check_discovery_callee_stubs(&self) -> Result<(), String> {
        for context in &self.discovery_stub_contexts {
            if let Some(error) = context
                .failure
                .lock()
                .map_err(|_| "discovery callee stub status is poisoned")?
                .as_ref()
            {
                return Err(format!(
                    "discovery callee stub {} at {:#x}: {error}",
                    context.spec.name, context.spec.address
                ));
            }
        }
        Ok(())
    }
    /// Each scanning output's status, the `outputs` member of `state`, without
    /// saving the rest of the board. Like `state`, it counts as a read of every
    /// device for a run that ends when what was read changes.
    pub fn outputs_state(&self) -> Value {
        let s = self.state.borrow();
        self.track_all_devices(&s.bus);
        json!(s.outputs)
    }
    /// Observe the latest scanouts without draining the board's output queue.
    pub fn display_frames(&self) -> Vec<fujimod_emulator_devices::graphics::scanout::Frame> {
        self.state.borrow().frames.values().cloned().collect()
    }
    pub fn take_frames(&mut self) -> Vec<fujimod_emulator_devices::graphics::scanout::Frame> {
        std::mem::take(&mut self.state.borrow_mut().frames)
            .into_values()
            .collect()
    }
    pub fn take_console(&mut self) -> Vec<String> {
        std::mem::take(&mut self.state.borrow_mut().console)
    }
    pub fn finish(&mut self) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        state.bus.finish()?;
        if let Some(domain) = &mut state.domain {
            domain.finish()?;
        }
        Ok(())
    }
    pub fn set_scene(&mut self, scene: &Value) -> Result<(), String> {
        let mut s = self.state.borrow_mut();
        s.bus.set_scene(scene)?;
        if s.domain.is_some() {
            s.with_domain_host(&self.cpus, |host, domain| domain.set_scene(host, scene))?;
        }
        s.relay_domain_links(&self.cpus)?;
        s.refresh_deadlines()
    }
}
impl Drop for Board {
    fn drop(&mut self) {
        // Host-only execution counters, on request.
        if std::env::var_os("FUJIMOD_EXECUTION_COUNTERS").is_some()
            && let Ok(s) = self.state.try_borrow()
        {
            eprintln!(
                "FUJIMOD execution counters: observer entries settled={} full={} store-hook-installs={}",
                s.settled.skips,
                s.settled.full,
                self.store_hook_installs.get()
            );
            for b in &self.bindings {
                if b.published_hits.get() != 0 {
                    eprintln!(
                        "FUJIMOD execution counters: CPU{} MMIO {:#x} published-reads={}",
                        b.core,
                        b.base,
                        b.published_hits.get()
                    );
                }
            }
            for (core, shadow) in s.code_shadow.iter().enumerate() {
                if let Some(shadow) = shadow {
                    eprintln!(
                        "FUJIMOD execution counters: CPU{core} code {}",
                        shadow.counters()
                    );
                }
            }
            for (core, blocks) in s.blocks.iter().enumerate() {
                if let Some(blocks) = blocks {
                    eprintln!(
                        "FUJIMOD execution counters: CPU{core} callbacks instruction={} block={} restart={} store={} mmio={} instructions={}",
                        blocks.instruction_callbacks,
                        blocks.block_callbacks,
                        blocks.restart_callbacks,
                        blocks.store_callbacks,
                        blocks.mmio_callbacks,
                        s.instructions[core],
                    );
                    eprintln!(
                        "FUJIMOD execution counters: CPU{core} blocks observed={} admitted-entries={} shortened={} (unsettled, instruction, run, peer, deadline: {:?}) fast-stores={} watched-pages={} poll-fast-forwards={} poll-reads-left-out={} inline-entries={}",
                        blocks.observed,
                        blocks.admitted,
                        blocks.shortened,
                        blocks.shortened_by,
                        blocks.fast_stores,
                        blocks.watched.len(),
                        blocks.poll_skips,
                        blocks.poll_reads,
                        blocks.inline.entries
                    );
                }
            }
            for (core, skips) in s.polls.skips.iter().enumerate() {
                if *skips != 0 || s.polls.refused[core] != 0 {
                    eprintln!(
                        "FUJIMOD execution counters: CPU{core} poll-fast-forwards={skips} poll-reads-left-out={} rounds-refused={} last-refused(pc, entries, link)={:x?}",
                        s.polls.reads[core], s.polls.refused[core], s.polls.refused_at[core]
                    );
                }
            }
            for (core, cpu) in self.cpus.iter().enumerate() {
                if let Ok(counters) = cpu.exit_counters() {
                    let row = counters
                        .iter()
                        .filter(|(_, n)| **n != 0)
                        .map(|(name, n)| format!("{name}={n}"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    eprintln!("FUJIMOD execution counters: CPU{core} engine {row}");
                }
            }
        }
        if let Some(histogram) = &self.access_histogram {
            access_histogram::report(histogram);
        }
        fujimod_emulator_cpu_unicorn::aprofile::store_histogram::report();
        let _ = self.continuation_end();
        let _ = self.release_store_watch();
        // The board exclusively owns processors; bindings hold only Weak
        // handles. CPUs drop before their still-valid callback contexts.
        for witness in std::mem::take(&mut self.watch_hooks) {
            if let Some(hook) = witness.hook.take() {
                let _ = self.cpus[witness.core(&self.watches)].remove_hook(hook);
            }
        }
        for (core, hook) in self.hooks.drain(..) {
            let _ = self.cpus[core].remove_hook(hook);
        }
        for (core, base, bytes, _) in self.mmio.drain(..) {
            let _ = self.cpus[core].unmap(base, bytes);
        }
    }
}
/// Host-only diagnostic: with `FUJIMOD_ACCESS_HISTOGRAM` set, count device
/// accesses by processor, address, PC and direction, sample service time, and
/// print the most frequent accesses when a board is dropped.
mod access_histogram {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::time::Instant;
    type Counts = HashMap<(usize, u64, u64, bool), u64>;
    type RegisterKey = (usize, u64, bool);
    pub(super) const SERVICE_TIME_SAMPLE_DENOMINATOR: u64 = 1024;

    #[derive(Default)]
    struct RegisterMetrics {
        calls: u64,
        service_samples: u64,
        sampled_service_ns: u64,
        sample_sequence: u64,
    }

    #[derive(Default)]
    pub(super) struct Statistics {
        counts: Counts,
        registers: HashMap<RegisterKey, RegisterMetrics>,
    }

    pub(super) type SharedStatistics = Rc<RefCell<Statistics>>;

    pub(super) fn new() -> Option<SharedStatistics> {
        std::env::var_os("FUJIMOD_ACCESS_HISTOGRAM")
            .map(|_| Rc::new(RefCell::new(Statistics::default())))
    }

    #[cfg(test)]
    pub(super) fn new_for_test() -> SharedStatistics {
        Rc::new(RefCell::new(Statistics::default()))
    }

    pub(super) struct SampledAccess {
        statistics: SharedStatistics,
        key: RegisterKey,
        started: Instant,
    }

    fn sample_this_access(key: RegisterKey, sequence: u64) -> bool {
        // Hash each register's occurrence independently so hot addresses do not
        // align with a fixed global sampling stride.
        let (core, address, write) = key;
        let mut value = address
            ^ (core as u64).wrapping_mul(0x9e3779b97f4a7c15)
            ^ (write as u64).wrapping_mul(0xbf58476d1ce4e5b9)
            ^ sequence.wrapping_mul(0x94d049bb133111eb);
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^= value >> 31;
        value.is_multiple_of(SERVICE_TIME_SAMPLE_DENOMINATOR)
    }

    impl Drop for SampledAccess {
        fn drop(&mut self) {
            let elapsed_ns = u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX);
            let mut statistics = self.statistics.borrow_mut();
            let register = statistics.registers.entry(self.key).or_default();
            register.service_samples = register.service_samples.saturating_add(1);
            register.sampled_service_ns = register.sampled_service_ns.saturating_add(elapsed_ns);
        }
    }

    #[inline]
    pub(super) fn count(
        statistics: &SharedStatistics,
        core: usize,
        address: u64,
        pc: u64,
        write: bool,
    ) -> Option<SampledAccess> {
        let key = (core, address, write);
        let should_sample = {
            let mut statistics = statistics.borrow_mut();
            let calls = statistics
                .counts
                .entry((core, address, pc, write))
                .or_default();
            *calls = calls.saturating_add(1);
            let register = statistics.registers.entry(key).or_default();
            register.calls = register.calls.saturating_add(1);
            register.sample_sequence = register.sample_sequence.wrapping_add(1);
            sample_this_access(key, register.sample_sequence)
        };
        should_sample.then(|| SampledAccess {
            statistics: statistics.clone(),
            key,
            started: Instant::now(),
        })
    }

    pub(super) fn snapshot(
        statistics: &SharedStatistics,
    ) -> Vec<(usize, u64, bool, u64, u64, u64)> {
        statistics
            .borrow()
            .registers
            .iter()
            .map(|(&(core, address, write), metrics)| {
                (
                    core,
                    address,
                    write,
                    metrics.calls,
                    metrics.service_samples,
                    metrics.sampled_service_ns,
                )
            })
            .collect()
    }

    pub(super) fn report(statistics: &SharedStatistics) {
        let mut rows: Vec<_> = std::mem::take(&mut statistics.borrow_mut().counts)
            .into_iter()
            .collect();
        rows.sort_by_key(|&(key, n)| (std::cmp::Reverse(n), key));
        for ((core, address, pc, write), n) in rows.into_iter().take(32) {
            eprintln!(
                "FUJIMOD access histogram: CPU{core} {} {address:#x} pc={pc:#x} count={n}",
                if write { "write" } else { "read" }
            );
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn statistics_are_owned_by_each_board() {
            let first = new_for_test();
            let second = new_for_test();
            drop(count(&first, 0, 0x1000, 0x10, false));
            drop(count(&second, 1, 0x2000, 0x20, true));

            let first = snapshot(&first);
            let second = snapshot(&second);
            assert_eq!(
                first
                    .iter()
                    .map(|row| (row.0, row.1, row.2, row.3))
                    .collect::<Vec<_>>(),
                vec![(0, 0x1000, false, 1)]
            );
            assert_eq!(
                second
                    .iter()
                    .map(|row| (row.0, row.1, row.2, row.3))
                    .collect::<Vec<_>>(),
                vec![(1, 0x2000, true, 1)]
            );
        }
    }
}
fn scalar(cpu: &dyn Cpu, r: Register) -> Result<u64, String> {
    let mut bytes = [0; 8];
    let n = cpu.read_register(r, &mut bytes)?;
    if !matches!(n, 4 | 8) {
        return Err("invalid scalar register width".into());
    }
    Ok(u64::from_le_bytes(bytes))
}
fn set(cpu: &dyn Cpu, r: Register, v: u64) -> Result<(), String> {
    let mut bytes = [0; 8];
    let n = cpu.read_register(r, &mut bytes)?;
    if n == 4 && v > u32::MAX as u64 {
        return Err("value exceeds architectural register width".into());
    }
    cpu.write_register(r, &v.to_le_bytes()[..n])
}
impl State {
    fn observe_store_reason(&mut self, core: usize, reason: StoreObserverReason) {
        if let Some(counters) = self
            .store_observer
            .as_mut()
            .and_then(|counters| counters.get_mut(core))
        {
            counters.observe_reason(reason);
        }
    }

    fn finish_store_observation(&mut self, core: usize, reasons: u8, complete: bool) {
        if let Some(counters) = self
            .store_observer
            .as_mut()
            .and_then(|counters| counters.get_mut(core))
        {
            counters.finish_observation(reasons, complete);
        }
    }

    fn fail_store_observation_before_classification(&mut self, core: usize) {
        if let Some(counters) = self
            .store_observer
            .as_mut()
            .and_then(|counters| counters.get_mut(core))
        {
            counters.failed_before_classification =
                counters.failed_before_classification.saturating_add(1);
        }
    }

    fn finish_exit(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
        exit: Exit,
    ) -> Result<(), String> {
        self.polls.last[core] = None;
        match exit {
            Exit::BeforeInstruction(word) => {
                let pc = scalar(cpu, Register::Pc)?;
                match cpu.model() {
                    fujimod_emulator_cpu::Model::ArmV8A => {
                        self.aarch64_instruction(cpu, core, pc, word)?;
                    }
                    fujimod_emulator_cpu::Model::CortexA7 => {
                        // Architectural counters follow the core's own position.
                        let now = self.timeline.processor_clock(core)?.now;
                        let profile = self.armv7a[core]
                            .as_mut()
                            .ok_or("ARMv7-A framework instruction without a profile")?;
                        match profile.before_counted(cpu, pc, now, word, &self.exclusive)? {
                            // A failed condition retires the instruction unexecuted.
                            armv7a::Entry::Execute => set(cpu, Register::Pc, pc.wrapping_add(4))?,
                            armv7a::Entry::Completed => (),
                            armv7a::Entry::DataAbort => {
                                self.armv7a_entries[core].data_abort += 1;
                            }
                            armv7a::Entry::Hint(hint) => self.hint(core, hint),
                        }
                    }
                    _ => return Err("unsupported framework instruction exit".into()),
                }
                self.account(core, 1)?;
                self.instructions[core] = self.instructions[core]
                    .checked_add(1)
                    .ok_or("instruction counter overflow")?;
            }
            Exit::Stopped => (),
            Exit::Hint(hint) => self.hint(core, hint),
            Exit::Trap(t) if t.syndrome >> 26 == 1 => {
                set(
                    cpu,
                    Register::Pc,
                    scalar(cpu, Register::Pc)?.wrapping_add(4),
                )?;
                self.hint(
                    core,
                    if t.syndrome & 1 != 0 {
                        fujimod_emulator_cpu::Hint::WaitForEvent
                    } else {
                        fujimod_emulator_cpu::Hint::WaitForInterrupt
                    },
                );
            }
            Exit::Trap(t) if t.syndrome >> 26 == 0x18 => {
                self.system_register(cpu, core, t.syndrome)?
            }
            other => return Err(format!("unhandled CPU{core} exit at {pc:#x}: {other:?}")),
        }
        Ok(())
    }
    /// Account the admitted block of a processor in block execution: all of
    /// it, or the `entered` entries of it when the engine restarted an
    /// instruction. The unentered rest returns to the run's budget.
    fn settle_block(&mut self, core: usize, entered: Option<u64>) -> Result<(), String> {
        let Some(blocks) = self.blocks[core].as_mut() else {
            return Ok(());
        };
        let inline = blocks.inline.take()?;
        let admitted = blocks
            .pending
            .take()
            .map_or(0, |(_, _, entries, _)| entries);
        if inline != 0 && entered.is_some() {
            return Err("restarted observed block after translated Thumb entries".into());
        }
        let observed = entered.unwrap_or(admitted).min(admitted);
        blocks.room += admitted - observed;
        blocks.room = blocks
            .room
            .checked_sub(inline)
            .ok_or("Thumb block exceeded run budget")?;
        let entered = observed + inline;
        if entered == 0 {
            return Ok(());
        }
        blocks.admitted += entered;
        self.account(core, entered)?;
        self.instructions[core] = self.instructions[core]
            .checked_add(entered)
            .ok_or("instruction counter overflow")?;
        Ok(())
    }
    /// Stop inside either the last translated block or the observed block
    /// preceding the grant. A faulting data access has entered its instruction.
    /// An isolated retry will enter it again, so only its prefix counts here.
    fn settle_interrupted_block(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
        include_instruction: bool,
    ) -> Result<(), String> {
        let Some(blocks) = self.blocks[core].as_ref() else {
            return Ok(());
        };
        let charged = blocks.inline.charged_block();
        let pending = blocks
            .pending
            .map(|(address, bytes, entries, _)| (address, bytes, entries));
        let Some((address, bytes, entries)) = charged.or(pending) else {
            return Ok(());
        };
        let offset = pc
            .checked_sub(address)
            .filter(|offset| *offset < u64::from(bytes))
            .ok_or("interrupted Thumb instruction is outside its block")?;
        let prefix = if offset == 0 {
            0
        } else {
            let mut buffer = Vec::new();
            mprofile_blocks::count_entries(self.block_code(
                cpu,
                core,
                address,
                offset as usize,
                &mut buffer,
            )?)?
        };
        let entered = prefix + u64::from(include_instruction);
        if charged.is_some() {
            let tail = entries
                .checked_sub(entered)
                .ok_or("invalid interrupted Thumb instruction count")?;
            self.blocks[core]
                .as_mut()
                .unwrap()
                .inline
                .refund_tail(tail)?;
            self.settle_block(core, None)
        } else {
            self.settle_block(core, Some(entered))
        }
    }

    /// The Thumb code of a block, from host memory when the code shadow has
    /// the page, else through the engine.
    fn block_code<'a>(
        &'a self,
        cpu: &dyn Cpu,
        core: usize,
        address: u64,
        bytes: usize,
        buffer: &'a mut Vec<u8>,
    ) -> Result<&'a [u8], String> {
        if let Some(code) = self.code_shadow[core]
            .as_ref()
            .and_then(|shadow| shadow.code(address, bytes))
        {
            return Ok(code);
        }
        buffer.resize(bytes, 0);
        cpu.read_memory(address, buffer)?;
        Ok(buffer)
    }
    /// Whether a whole page at `address` is checked shared RAM of an
    /// M-profile processor.
    fn code_page_checked(profile: &Option<mprofile::ProfileSlot>, address: u64) -> bool {
        profile
            .as_ref()
            .is_some_and(|profile| profile.lock().physical(address, 4096).is_ok())
    }
    /// Toggle the M-profile store hook between watched-only (`fast_stores = true`)
    /// and all-stores (`fast_stores = false`) immediately after an exclusive
    /// reservation is taken or cleared mid-slice.
    fn sync_mprofile_fast_stores(&mut self, cpu: &dyn Cpu, core: usize) -> Result<(), String> {
        let Some(blocks) = self.blocks[core].as_ref().filter(|blocks| blocks.active) else {
            return Ok(());
        };
        let Some(hook) = blocks.store_hook else {
            return Ok(());
        };
        let Some(profile) = self.mprofile[core].as_ref() else {
            return Ok(());
        };
        let profile = profile.lock();
        let want_fast = cpu.features().watched_stores
            && !profile.aliased()
            && !profile.monitors_need_every_store()?;
        drop(profile);
        // First-time enabling requires invalidating existing translations while
        // stopped (`sync_block_mode`), so only enable mid-slice once `watching`
        // is already set.
        let fast = want_fast && (blocks.watching || blocks.code_stores_notified);
        if fast == blocks.fast_stores {
            return Ok(());
        }
        cpu.hook_watched(hook, fast)?;
        let blocks = self.blocks[core].as_mut().unwrap();
        blocks.fast_stores = fast;
        if !fast {
            let inline = blocks.inline.take()?;
            if inline != 0 {
                blocks.room = blocks
                    .room
                    .checked_sub(inline)
                    .ok_or("Thumb block exceeded run budget")?;
                blocks.admitted += inline;
                self.account(core, inline)?;
                self.instructions[core] = self.instructions[core]
                    .checked_add(inline)
                    .ok_or("instruction counter overflow")?;
            }
        }
        Ok(())
    }
    /// Once store watches exist on a processor's engine, the engine detects
    /// stores into translated code only on watched pages. Watch only the exact
    /// 1 KiB ARM page(s) covered by `[pc, pc + bytes)` before code runs so
    /// code pages do not bleed into adjacent data in the same 4 KiB page.
    #[inline]
    fn watch_code(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
        bytes: u32,
    ) -> Result<(), String> {
        let Some(blocks) = self.blocks[core].as_mut().filter(|blocks| blocks.watching) else {
            return Ok(());
        };
        // The engine reports each store that covers translated bytes
        // (observe_code_stores), so a page watch is no longer needed to see
        // code rewritten by a store. Watching the whole 1 KiB page here would
        // forward every data store that shares it.
        if blocks.code_stores_notified {
            return Ok(());
        }
        let first = pc & !0x3ff;
        let last = pc.saturating_add(u64::from(bytes.saturating_sub(1))) & !0x3ff;
        if first == last && blocks.last_watched == Some(first) {
            return Ok(());
        }
        let mut page = first;
        loop {
            if page <= u32::MAX as u64 - 0x3ff && blocks.watched.insert(page) {
                cpu.watch_stores(page, 0x400)?;
            }
            if page == last {
                break;
            }
            let Some(next) = page.checked_add(0x400) else {
                break;
            };
            page = next;
        }
        if first == last {
            blocks.last_watched = Some(first);
        }
        Ok(())
    }
    /// Close a slice of the code shadow at the processor's stop PC.
    fn end_code_slice(&mut self, cpu: &dyn Cpu, core: usize) {
        let watching = self.blocks[core]
            .as_ref()
            .is_some_and(|blocks| blocks.watching);
        // Only M-profile controllers watch code pages or keep a code shadow;
        // other processors have no use for the stop PC, so skip the engine read.
        if !watching && self.code_shadow[core].is_none() {
            return;
        }
        let pc = scalar(cpu, Register::Pc).ok().map(|pc| pc & !1);
        if let Some(pc) = pc
            && let Err(error) = self.watch_code(cpu, core, pc, 4)
        {
            self.fail(error);
        }
        let Self {
            code_shadow,
            code_run,
            mprofile,
            ..
        } = self;
        if let Some(shadow) = code_shadow[core].as_mut() {
            let profile = &mprofile[core];
            shadow.end_slice(cpu, pc, |address| Self::code_page_checked(profile, address));
            // DMA invalidated overlapping translated blocks before acknowledging
            // the write. Other unknown writes can leave stale blocks behind.
            if !code_run.keeps_shadow(core) {
                shadow.invalidate();
            }
        }
    }
    /// Prove the code about to be entered at `pc`, or stop the slice so the
    /// owner discards the translations first. Returns whether to stop.
    fn enter_code(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
        bytes: u32,
    ) -> Result<bool, String> {
        self.watch_code(cpu, core, pc, bytes)?;
        let Self {
            code_shadow,
            mprofile,
            ..
        } = self;
        let Some(shadow) = code_shadow[core].as_mut() else {
            return Ok(false);
        };
        if shadow.changed() {
            // A store of this processor found its page changed behind the
            // engine. Nothing stale may be entered.
            shadow.request_resync(None);
            cpu.stop()?;
            return Ok(true);
        }
        let profile = &mprofile[core];
        match shadow.touch(cpu, pc & !1, |address| {
            Self::code_page_checked(profile, address)
        }) {
            code_shadow::Touch::Proven => Ok(false),
            code_shadow::Touch::Unchecked => {
                shadow.entered_unchecked();
                Ok(false)
            }
            code_shadow::Touch::Changed(page) => {
                shadow.request_resync(Some(page));
                cpu.stop()?;
                Ok(true)
            }
        }
    }
    fn apply_memory(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        if self.decoders.pending() {
            self.code_run = RunCode::Unknown;
            for shadow in self.code_shadow.iter_mut().flatten() {
                shadow.invalidate();
            }
        }
        self.decoders.apply(cpus, &self.memory)
    }
    fn runnable_peer(&self, core: usize) -> bool {
        self.released
            .iter()
            .enumerate()
            .any(|(c, &released)| c != core && released && !self.waiting[c])
    }
    fn scheduler_room(&self, core: usize) -> u64 {
        if let Some(epoch) = self.parallel.as_ref() {
            return if epoch.fixed_end.is_some() {
                epoch.room(core)
            } else {
                u64::MAX
            };
        }
        if !self.runnable_peer(core) {
            return u64::MAX;
        }
        self.active_slice
            .filter(|slice| slice.core == core)
            .map_or(u64::MAX, |slice| slice.room(self.instructions[core]))
    }
    /// Entries the driver can admit before the next observation, and the
    /// scheduler's cap when the pins and processor deadlines are settled.
    fn admission_room(
        &self,
        core: usize,
        remaining: u64,
        settled: bool,
    ) -> Result<(u64, Option<u64>), String> {
        if !settled {
            // The next instruction needs another pin push and deadline refresh.
            return Ok((1, None));
        }
        let scheduler_room = self.scheduler_room(core);
        // Cap at the run window and next generic-timer output change.
        // The timeline also applies the next device deadline.
        let until = self.clock_limit.unwrap_or(u64::MAX).min(self.settled.until);
        let room = self
            .timeline
            .processor_budget(core, remaining, Some(until))?;
        Ok((room.min(scheduler_room), Some(scheduler_room)))
    }
    fn total_instructions(&self) -> Result<u64, String> {
        self.instructions.iter().try_fold(0u64, |sum, n| {
            sum.checked_add(*n)
                .ok_or_else(|| "board instruction count overflow".into())
        })
    }
    /// Whether an SEV now would only latch event registers: no processor
    /// waits in WFE and no window shares events, so a run's SEVs may complete
    /// in the engine and be latched when it returns.
    fn send_event_is_quiet(&self) -> bool {
        self.execution_policy == ExecutionPolicy::Exact
            && self.parallel.is_none()
            && self.window_events.is_none()
            && !self.waiting_event.contains(&true)
    }
    fn hint(&mut self, core: usize, hint: fujimod_emulator_cpu::Hint) {
        use fujimod_emulator_cpu::Hint;
        self.settled.clear();
        self.polls.last[core] = None;
        match hint {
            Hint::WaitForInterrupt => {
                self.waiting[core] = true;
                if self.waiting_event[core]
                    && let Some(events) = &self.window_events
                {
                    events.wake(core);
                }
                self.waiting_event[core] = false;
            }
            Hint::WaitForEvent => {
                let latched = self.events[core];
                self.waiting[core] = self
                    .window_events
                    .as_ref()
                    .filter(|events| events.active())
                    .map_or(!latched, |events| events.wait(core, latched));
                self.waiting_event[core] = self.waiting[core];
                self.events[core] = false;
                if self.aprofile[core]
                    .as_ref()
                    .is_some_and(|p| p.needs_event())
                    && let Err(error) = self.rearm_counter_event(core)
                {
                    self.fail(error);
                }
            }
            Hint::SendEvent | Hint::SendEventLocal => {
                for c in 0..self.events.len() {
                    if hint == Hint::SendEventLocal && c != core {
                        continue;
                    }
                    self.events[c] = true;
                    if self.waiting_event[c] {
                        self.waiting[c] = false;
                        self.waiting_event[c] = false;
                        // An event that completes a waiting WFE is consumed by it.
                        self.events[c] = false;
                        if let Some(events) = &self.window_events {
                            events.wake(c);
                        }
                    }
                }
            }
        }
    }
    fn fail(&mut self, reason: String) {
        if self.error.is_none() {
            self.error = Some(reason);
        }
    }
    fn sync(&mut self, cpu: &dyn Cpu, core: usize) -> Result<(), String> {
        if let Some(progress) = cpu.instruction_progress() {
            let delta = progress.checked_sub(self.accounted[core]).ok_or_else(|| {
                format!("CPU{core} entry count moved backward: {progress} < {} (policy {}, parallel {})",
                    self.accounted[core], self.execution_policy.name(), self.parallel.is_some())
            })?;
            match self.parallel.as_mut() {
                Some(_) => self.account_interactive(core, delta)?,
                None if self.execution_policy == ExecutionPolicy::Interactive => {
                    // Interactive runs may overshoot by a block; the frontier
                    // stops at the next deadline or run boundary.
                    let room = self
                        .timeline
                        .processor_budget(core, u64::MAX, self.clock_limit)?;
                    self.account(core, delta.min(room))?;
                }
                None => self.account(core, delta)?,
            }
            self.instructions[core] = self.instructions[core]
                .checked_add(delta)
                .ok_or("instruction counter overflow")?;
            self.accounted[core] = progress;
        } else if cpu.features().instruction_progress {
            return Err("processor entry count is unavailable".into());
        }
        Ok(())
    }
    /// Account one processor's entries on its own position; runnable peers
    /// fall behind the frontier it advances.
    fn account(&mut self, core: usize, entries: u64) -> Result<(), String> {
        if self.parallel.is_some() {
            return self.account_interactive(core, entries);
        }
        let (released, waiting) = (&self.released, &self.waiting);
        self.timeline
            .advance_processor(core, entries, |c| released[c] && !waiting[c])
    }
    /// Stopped and waiting processors idle at the frontier.
    fn park(&mut self) {
        let (released, waiting) = (&self.released, &self.waiting);
        self.timeline.park(|c| released[c] && !waiting[c]);
    }
    fn refresh_deadlines(&mut self) -> Result<(), String> {
        for (id, at) in self.bus.changed_deadlines(self.timeline.now()) {
            if at == self.deadlines[id] {
                continue;
            }
            self.generations[id] = self.generations[id]
                .checked_add(1)
                .ok_or("device deadline generation exhausted")?;
            // A deadline that just fired was removed by pop_due.
            if std::mem::replace(&mut self.deadlines[id], at).is_some() {
                self.timeline.cancel_target(Target::DeviceDeadline(id));
            }
            if let Some(at) = at {
                self.timeline
                    .schedule(Target::DeviceDeadline(id), at, self.generations[id])?;
            }
        }
        Ok(())
    }
    fn rearm_counter_event(&mut self, core: usize) -> Result<(), String> {
        let window = self.window_tick(core)?;
        let now = window.unwrap_or(self.timeline.now());
        if let Some(profile) = self.aprofile[core].as_mut() {
            profile.rearm_event(now)?;
        }
        if window.is_none() {
            self.refresh_processors()?;
        }
        Ok(())
    }

    fn refresh_processors(&mut self) -> Result<(), String> {
        for core in 0..self.mprofile.len() {
            let at = if self.released[core] {
                self.mprofile[core]
                    .as_ref()
                    .filter(|_| {
                        (self.waiting[core] && !self.window_services_wait(core))
                            || !self.domain_thread(core)
                    })
                    .map(|p| p.lock().next_deadline())
                    .transpose()?
                    .flatten()
                    .into_iter()
                    .chain(
                        self.aprofile[core]
                            .as_ref()
                            .map(|p| p.next_deadline(self.timeline.now()))
                            .transpose()?
                            .flatten(),
                    )
                    .min()
            } else {
                None
            };
            if at == self.processor_deadlines[core] {
                continue;
            }
            self.processor_generations[core] = self.processor_generations[core]
                .checked_add(1)
                .ok_or("processor deadline generation exhausted")?;
            self.processor_deadlines[core] = at;
            self.timeline.cancel_target(Target::ProcessorDeadline(core));
            if let Some(at) = at {
                self.timeline.schedule(
                    Target::ProcessorDeadline(core),
                    at.max(self.timeline.now()),
                    self.processor_generations[core],
                )?;
            }
        }
        self.release_state_changed = false;
        Ok(())
    }
    /// Models that skip no-op line drives re-check them against the
    /// controller's new state, after the events due before the access.
    fn interrupt_controller_accessed(&mut self) -> Result<(), String> {
        if let Some(g) = &self.interrupts
            && self
                .bus
                .interrupt_controller_accessed(self.timeline.now(), &|line| {
                    g.gic.spi_drive_is_quiet(line as usize)
                })
        {
            self.refresh_deadlines()?;
        }
        Ok(())
    }

    fn due(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        if self.decoders.pending() {
            return Ok(());
        }
        // Window workers reach the interrupt controller directly. Re-check
        // skipped line drives before any device event consults them.
        if self
            .gic_guest_accessed
            .as_ref()
            .is_some_and(|flag| flag.swap(false, std::sync::atomic::Ordering::AcqRel))
        {
            self.interrupt_controller_accessed()?;
        }
        // Retain a newly created earlier boundary even after its event is
        // consumed. Unfinished peers may catch up only to this cohort's cap.
        if let Some(epoch) = self.parallel.as_mut() {
            epoch.constrain(&self.timeline, self.clock_limit)?;
        }
        let mut count = 0;
        while let Some(event) = self.timeline.pop_due() {
            self.settled.clear();
            count += 1;
            if count > 1_000_000 {
                return Err("device events fail to advance time".into());
            }
            let (id, token) = match event.target {
                Target::DomainEvent => {
                    let Some(domain) = self.domain.as_mut() else {
                        continue;
                    };
                    if domain.proxy_token() != event.token {
                        continue;
                    }
                    domain.proxy_fired();
                    self.fire_domain(cpus)?;
                    self.relay_domain_links(cpus)?;
                    self.refresh_processors()?;
                    continue;
                }
                Target::DeviceEvent(id) => (id, Some(event.token)),
                Target::DeviceDeadline(id) => {
                    if self.generations.get(id) != Some(&event.token) {
                        continue;
                    }
                    self.deadlines[id] = None;
                    (id, None)
                }
                Target::ProcessorDeadline(core) => {
                    if self.processor_generations.get(core) != Some(&event.token) {
                        continue;
                    }
                    self.processor_deadlines[core] = None;
                    // An architectural timer output may change at its deadline.
                    self.pins_dirty = true;
                    if let Some(p) = self.mprofile[core].as_mut() {
                        p.lock().tick(self.timeline.now())?;
                    } else if let Some(p) = self.aprofile[core].as_mut() {
                        let now = self.timeline.now();
                        if p.take_event(now) {
                            // A waiting WFE consumes this event immediately.
                            // Otherwise leave one event latched until WFE.
                            if self.waiting_event[core] {
                                p.rearm_event(now)?;
                            }
                            self.hint(core, fujimod_emulator_cpu::Hint::SendEventLocal);
                        }
                    } else {
                        return Err("processor deadline has no architectural controller".into());
                    }
                    self.refresh_processors()?;
                    continue;
                }
            };
            self.with_host(cpus, |bus, host| bus.event(host, id, token))?;
            self.relay_domain_links(cpus)?;
            self.refresh_deadlines()?;
            if self.release_state_changed {
                self.refresh_processors()?;
            }
        }
        Ok(())
    }
    fn with_host<T>(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        f: impl FnOnce(&mut Bus, &mut Services<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_host_at(cpus, None, f)
    }
    fn with_host_at<T>(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        accessor: Option<(usize, u64)>,
        f: impl FnOnce(&mut Bus, &mut Services<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let Self {
            execution_policy,
            device_workers,
            host_scene,
            host_pause,
            power_off,
            bus,
            memory,
            timeline,
            interrupts,
            core_interrupts,
            interrupt_changed,
            released,
            release_state_changed,
            pins_dirty,
            waiting,
            error,
            records,
            irq_observations,
            console,
            frames,
            run_timing,
            outputs,
            mprofile,
            exclusive,
            code_run,
            code_write_deferred,
            decoders,
            active_slice,
            parallel,
            #[cfg(not(target_os = "emscripten"))]
            overlap,
            memory_access,
            settled,
            device_guard,
            ..
        } = self;
        settled.clear();
        #[cfg(not(target_os = "emscripten"))]
        let (overlap_dma, deferred_signals) = overlap.as_mut().map_or((None, None), |effects| {
            (Some(&mut effects.dma), Some(&mut effects.signals))
        });
        #[cfg(target_os = "emscripten")]
        let overlap_dma = None;
        let mut host = Services {
            execution_policy: *execution_policy,
            device_workers: *device_workers,
            host_scene,
            host_pause,
            power_off,
            memory,
            timeline,
            interrupts,
            core_interrupts,
            interrupt_changed,
            released,
            release_state_changed,
            pins_dirty,
            waiting,
            error,
            records,
            irq_observations,
            console,
            frames,
            run_timing,
            outputs,
            mprofile,
            exclusive,
            code_run,
            code_write_deferred,
            cpus,
            decoders,
            device_guard,
            active_core: accessor
                .map(|(core, _)| core)
                .or_else(|| active_slice.map(|s| s.core)),
            accessor_tick: accessor.map(|(_, tick)| tick),
            pending_dma: overlap_dma
                .or_else(|| accessor.and_then(|_| parallel.as_mut().map(|epoch| &mut epoch.dma))),
            #[cfg(not(target_os = "emscripten"))]
            deferred_signals,
            memory_access: *memory_access,
        };
        let result = f(bus, &mut host);
        if self::continuation::fired(&self.continuation)
            && let Some(core) = host.active_core
        {
            continuation::finish_instruction(&*cpus[core])?;
        }
        if accessor.is_none() && bus.needs_frontier_pcs() {
            let pcs = cpus
                .iter()
                .map(|cpu| scalar(&**cpu, Register::Pc))
                .collect::<Result<Vec<_>, _>>()?;
            bus.capture_frontier_pcs(&pcs);
        }
        let result = result?;
        if let Some(error) = host.error.take() {
            return Err(error);
        }
        for (core, changed) in host.interrupt_changed.iter_mut().enumerate() {
            if std::mem::take(changed) {
                bus.inputs_changed(host.core_interrupts[core].as_ref().unwrap().device)?;
            }
        }
        Ok(result)
    }
    fn with_domain_host<T>(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        f: impl FnOnce(&mut Services<'_>, &mut domain::Service) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut domain = self.domain.take().ok_or("board has no device domain")?;
        let result = self.with_host(cpus, |_bus, host| f(host, &mut domain));
        self.domain = Some(domain);
        result
    }
    fn fire_domain(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        self.with_domain_host(cpus, |host, domain| domain.fire_due(host))
    }
    fn domain_thread(&self, core: usize) -> bool {
        self.domain.as_ref().is_some_and(|service| {
            matches!(service, domain::Service::Thread(_)) && service.core() == core
        })
    }
    fn window_services_wait(&self, core: usize) -> bool {
        self.parallel
            .as_ref()
            .is_some_and(|epoch| epoch.wait_domain == Some(core))
    }

    fn refresh_domain_proxy(&mut self) -> Result<(), String> {
        if let Some(core) = self.domain.as_ref().map(domain::Service::core) {
            // The runnable worker services its own deadlines and publishes
            // effects at turn boundaries. Keep the proxy to wake a parked
            // domain when its processor cannot advance the local clock.
            let needs_proxy =
                !self.released[core] || (self.waiting[core] && !self.window_services_wait(core));
            let domain = self.domain.as_mut().unwrap();
            domain.refresh_proxy(&mut self.timeline, needs_proxy)?;
        }
        Ok(())
    }
    fn sync_threaded_domain(&mut self, cpus: &[Rc<dyn Cpu>], core: usize) -> Result<(), String> {
        if let Some(domain) = self.domain.as_mut()
            && domain.core() == core
            && let Some(has_effects) = domain.absorb_cpu(&*cpus[core])
        {
            if has_effects {
                self.relay_domain_links(cpus)?;
            } else {
                self.refresh_domain_proxy()?;
            }
        }
        Ok(())
    }
    fn apply_domain_effects(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        if let Some(domain) = self.domain.as_mut() {
            let owner = domain.core();
            for (physical, bytes) in domain.take_written() {
                #[cfg(not(target_os = "emscripten"))]
                if let Some(effects) = self.overlap.as_mut() {
                    effects.domain_writes.push((owner, physical, bytes));
                    continue;
                }
                self.memory
                    .note_domain_write(cpus, owner, physical, bytes)?;
            }
        }
        let effects = self
            .domain
            .as_mut()
            .map(|domain| domain.take_pending())
            .unwrap_or_default();
        if effects.is_empty() {
            return Ok(());
        }
        self.with_host(cpus, |_bus, host| {
            for effect in effects {
                match effect {
                    domain::PendingEffect::Irq { line, level } => host.set_irq(line, level),
                    domain::PendingEffect::Pulse { line } => host.pulse_irq(line),
                    domain::PendingEffect::Reset { core, asserted } => {
                        host.reset_core(core, asserted)?;
                    }
                    domain::PendingEffect::RaiseIrq { core, line } => {
                        host.raise_irq(core, line)?;
                    }
                    domain::PendingEffect::CoreIrq { core, line, level } => {
                        host.set_core_irq(core, line, level)?;
                    }
                    domain::PendingEffect::SelectMemory { decoder, choice } => {
                        host.select_memory(decoder, choice)?;
                    }
                    domain::PendingEffect::Pause => host.request_pause()?,
                    domain::PendingEffect::PowerOff => host.power_off()?,
                    domain::PendingEffect::Scanout(frame) => host.scanout(frame)?,
                    domain::PendingEffect::OutputStatus { output, state } => {
                        host.output_status(output, state)?;
                    }
                    domain::PendingEffect::Record(record) => host.record(record),
                    domain::PendingEffect::Log(line) => host.log(&line),
                }
            }
            Ok(())
        })
    }
    /// Relay explicit cross-domain native dependencies until neither bus wakes
    /// a device on the other.
    fn relay_domain_links(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        if self.domain.is_none() {
            return Ok(());
        }
        for _ in 0..10_000 {
            let shared = self.bus.take_external_wakes();
            let mut progressed = false;
            if !shared.is_empty() {
                let mut domain = self.domain.take().ok_or("board lost its device domain")?;
                let result = self.with_host(cpus, |_bus, host| {
                    for source in shared {
                        domain.wake_inbound(host, source)?;
                    }
                    Ok(())
                });
                self.domain = Some(domain);
                result?;
                progressed = true;
            }
            let domain_wakes = self
                .domain
                .as_mut()
                .map(|domain| domain.take_external_wakes())
                .unwrap_or_default();
            if !domain_wakes.is_empty() {
                let domain = self.domain.take().ok_or("board lost its device domain")?;
                let result = self.with_host(cpus, |bus, host| {
                    for source in domain_wakes {
                        for &dependent in domain.outbound_dependents(source) {
                            bus.wake_external_dependent(host, dependent)?;
                        }
                    }
                    Ok(())
                });
                self.domain = Some(domain);
                result?;
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        self.apply_domain_effects(cpus)?;
        self.refresh_domain_proxy()?;
        self.refresh_deadlines()?;
        Ok(())
    }
    fn push_pins(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<bool, String> {
        self.pins_dirty = false;
        let mut changed = false;
        // Whether this push left every value it touches as it found it. A
        // concurrent window changes these values from other threads, so only
        // an ordered slice, under either execution policy, can be a fixed
        // point, or the inline core of a window: its peers' changes reach
        // these values only through callbacks the owner serves between its
        // batches.
        let mut settled = self
            .parallel
            .as_ref()
            .is_none_or(|epoch| epoch.inline.is_some());
        self.settled.pass = false;
        for (core, controller) in self.core_interrupts.iter().enumerate() {
            if let Some(controller) = controller {
                // Device-owned controller inputs are not tracked here.
                settled = false;
                let high = self.interrupt_delivery[core] && controller.inputs.irq();
                if self.pins[core] != (high, false) {
                    if cpus[core].features().architectural_exits {
                        cpus[core].set_interrupt(Interrupt::Irq, high)?;
                    }
                    self.pins[core] = (high, false);
                    changed = true;
                }
                if high {
                    self.waiting[core] = false;
                }
            }
        }
        for (core, p) in self.aprofile.iter().enumerate() {
            if let Some(p) = p {
                for (line, level) in p.outputs(self.timeline.now())? {
                    self.interrupts
                        .as_mut()
                        .ok_or("architectural timer has no interrupt controller")?
                        .gic
                        .set_ppi(core, line as usize, level)?;
                }
            }
        }
        // The GIC CPU interface signals for each processor's current Security
        // state; batched processors stop when they enter or leave EL3.
        let tracked = self
            .interrupts
            .as_ref()
            .filter(|g| g.gic.tracks_processor_security())
            .map_or(0, |g| g.cores);
        for (core, cpu) in cpus.iter().enumerate().take(tracked) {
            self.deliver_processor_security(&**cpu, core)?;
        }
        if let Some(g) = &self.interrupts {
            for core in 0..g.cores {
                let pins = g.gic.pins(core)?;
                if pins != self.pins[core] {
                    if cpus[core].features().architectural_exits {
                        cpus[core].set_interrupt(Interrupt::Irq, pins.0)?;
                        cpus[core].set_interrupt(Interrupt::Fiq, pins.1)?;
                    }
                    self.pins[core] = pins;
                    changed = true;
                }
                if self.parked_until_sgi[core] && g.gic.sgi_pending(core)? {
                    self.parked_until_sgi[core] = false;
                    self.waiting[core] = false;
                    changed = true;
                }
                if pins.0 || pins.1 {
                    settled &=
                        !self.waiting[core] && !self.waiting_event[core] && self.events[core];
                    self.waiting[core] = false;
                    if self.waiting_event[core] {
                        self.waiting_event[core] = false;
                        self.events[core] = false;
                        if let Some(events) = &self.window_events {
                            events.wake(core);
                        }
                    } else {
                        self.events[core] = true;
                    }
                }
            }
        }
        settled &= !self.wake_pending_mprofile();
        self.settled.pass = settled && !changed;
        Ok(changed)
    }

    fn wake_pending_mprofile(&mut self) -> bool {
        let mut woke = false;
        for (core, p) in self.mprofile.iter().enumerate() {
            if let Some(p) = p
                && self.released[core]
                && p.lock().pending()
            {
                woke |= std::mem::replace(&mut self.waiting[core], false);
            }
        }
        woke
    }
    /// Whether the instruction observer may skip its pin push and deadline
    /// refresh: both are a fixed point and guest time is before the next
    /// timer output change.
    #[inline]
    fn settled(&mut self) -> bool {
        if self.settled.armed && self.timeline.now() >= self.settled.until {
            self.settled.clear();
        }
        self.settled.armed
    }
    /// After a full pin push that changed nothing and a full deadline
    /// refresh: record until when both stay a fixed point.
    fn arm_settled(&mut self) -> Result<(), String> {
        if !self.settled.pass {
            return Ok(());
        }
        let now = self.timeline.now();
        let mut until = u64::MAX;
        for p in self.aprofile.iter().flatten() {
            if let Some(at) = p.next_deadline(now)? {
                until = until.min(at);
            }
        }
        self.settled.until = until;
        self.settled.armed = until > now;
        Ok(())
    }
    /// Recompute the pending scan a settled observer skipped for an idle
    /// M-profile controller and refuse a ready exception.
    fn verify_idle(&mut self, core: usize, idle: bool) -> Result<(), String> {
        if idle
            && let Some(p) = self.mprofile[core].as_mut()
            && p.lock().pending()
        {
            return Err("settled M-profile controller has a ready exception".into());
        }
        Ok(())
    }
    /// Recompute what a settled observer skipped and refuse any difference.
    fn verify_settled(&mut self, cpus: &[Rc<dyn Cpu>], pins: bool) -> Result<(), String> {
        let saved = (self.settled.armed, self.settled.until);
        let observe = |s: &Self| {
            (
                s.pins.clone(),
                s.waiting.clone(),
                s.waiting_event.clone(),
                s.events.clone(),
                s.processor_deadlines.clone(),
                s.processor_generations.clone(),
                s.interrupts.as_ref().map(|g| g.gic.save()),
                s.mprofile
                    .iter()
                    .map(|p| p.as_ref().map(|p| p.lock().state(s.timeline.now())))
                    .collect::<Vec<_>>(),
                s.timeline.save(),
            )
        };
        let before = observe(self);
        let changed = if pins {
            self.push_pins(cpus)?
        } else {
            self.refresh_processors()?;
            false
        };
        if changed || before != observe(self) {
            return Err("settled interrupt bookkeeping changed state".into());
        }
        self.settled.pass = false;
        (self.settled.armed, self.settled.until) = saved;
        Ok(())
    }
    fn tighten(&self, cpu: &dyn Cpu, core: usize) -> Result<(), String> {
        if cpu.features().tighten_instruction_limit {
            let entered = cpu
                .instruction_progress()
                .ok_or("active entry count is unavailable")?;
            let remaining = match self.parallel.as_ref() {
                Some(epoch) => epoch.room(core),
                None => self.timeline.processor_budget(
                    core,
                    self.scheduler_room(core),
                    self.clock_limit,
                )?,
            };
            // Entries a poll loop fast-forward accounted are not in the
            // engine's count: the run's own budget ends that much earlier.
            let remaining = if self.polls.active[core] {
                remaining.min(self.polls.run_end[core].saturating_sub(self.instructions[core]))
            } else {
                remaining
            };
            cpu.tighten_instruction_limit(entered.saturating_add(remaining))?;
        }
        Ok(())
    }
    fn device_read_anchor(&self, core: usize) -> Option<fujimod_emulator_cpu::DeviceReadAnchor> {
        if self.execution_policy != ExecutionPolicy::Exact
            || self.parallel.is_some()
            || self.timeline.lags()[core] != 0
            || self.aprofile[core].is_some()
            || self.mprofile[core].is_some()
            || self.device_guard.is_some()
            || self.access_histogram.is_some()
            || self
                .clock_limit
                .is_some_and(|limit| limit <= self.timeline.now())
            || !board_loop_window(self)
        {
            return None;
        }
        Some(fujimod_emulator_cpu::DeviceReadAnchor {
            entries: self.accounted[core],
            clock: fujimod_emulator_cpu::Clock {
                now: self.timeline.now(),
                phase: self.timeline.phase(),
                ratio: self.timeline.ratio(),
            },
        })
    }

    fn access_domain_owner(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        binding: &Binding,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        let core = binding.core;
        self.settled.clear();
        self.settle_block(core, None)?;
        let poll = self.blocks[core]
            .as_mut()
            .and_then(|blocks| blocks.poll.take());
        let poll64 = self.polls.last[core].take();
        self.sync(&*cpus[core], core)?;
        self.timeline.synchronize(core)?;
        let pc = scalar(&*cpus[core], Register::Pc)?;
        let _access_sample = self.access_histogram.as_ref().and_then(|histogram| {
            access_histogram::count(histogram, core, address, pc, value.is_some())
        });
        self.memory_access = value.is_some();
        let published_enabled =
            self.execution_policy == ExecutionPolicy::Interactive && board_loop_window(self);
        let result = self.with_domain_host(cpus, |host, domain| {
            domain.access(
                host,
                core,
                pc,
                address,
                size,
                value,
                &binding.published_reads,
                binding.base,
                published_enabled,
            )
        });
        self.memory_access = false;
        let (result, published) = result?;
        if published {
            binding.published_hits.set(binding.published_hits.get() + 1);
        }
        if value.is_none() {
            self.poll_round(&*cpus[core], core, pc & !1, address, size, result, poll)?;
            self.poll_round_a64(&*cpus[core], core, pc, address, size, result, poll64)?;
        }
        self.tighten(&*cpus[core], core)?;
        self.stop_for_exception(&*cpus[core], core)?;
        if cpus[core].supports_projected_device_reads() {
            cpus[core].set_device_read_anchor(self.device_read_anchor(core));
        }
        Ok(result)
    }

    fn access_domain_from_peer(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        binding: &Binding,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        let _access_sample = self.access_histogram.as_ref().and_then(|histogram| {
            access_histogram::count(histogram, core, address, pc, value.is_some())
        });
        self.memory_access = value.is_some();
        let published_enabled =
            self.execution_policy == ExecutionPolicy::Interactive && board_loop_window(self);
        let result = self.with_domain_host(cpus, |host, domain| {
            domain.access(
                host,
                core,
                pc,
                address,
                size,
                value,
                &binding.published_reads,
                binding.base,
                published_enabled,
            )
        });
        self.memory_access = false;
        let (result, published) = result?;
        if published {
            binding.published_hits.set(binding.published_hits.get() + 1);
        }
        self.relay_domain_links(cpus)?;
        self.refresh_deadlines()?;
        self.refresh_processors()?;
        self.due(cpus)?;
        self.push_pins(cpus)?;
        self.settle_after_pin_push(core)?;
        self.tighten(&*cpus[core], core)?;
        Ok(result)
    }

    /// After an M-profile device access: an exception it made ready is taken
    /// before the next instruction, so the run ends after this one.
    fn stop_for_exception(&mut self, cpu: &dyn Cpu, core: usize) -> Result<(), String> {
        if let Some(p) = self.mprofile[core].as_mut()
            && p.lock().exception_ready(cpu)?
            && let Some(entered) = cpu.instruction_progress()
        {
            cpu.tighten_instruction_limit(entered)?;
        }
        Ok(())
    }
    /// An M-profile System Control Space access from translated code, when
    /// nothing observes device accesses one by one.
    fn system_access_in_place(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        offset: u64,
        size: u8,
        value: Option<u64>,
    ) -> Option<u64> {
        if self.access_histogram.is_some()
            || self.device_guard.is_some()
            || self.decoders.pending()
            || self.error.is_some()
        {
            return None;
        }
        let now = self.timeline.now();
        let (result, pending) = self.mprofile[core]
            .as_mut()?
            .lock()
            .access_in_place(cpu, offset, size, value, now)?;
        if pending {
            // A masked exception is pending: the next observer must scan.
            self.settled.clear();
        }
        Some(result)
    }
    /// Whether repeated reads of this register may be left out, on whichever
    /// bus owns it.
    fn poll_stable(&self, address: u64, size: u8) -> bool {
        match &self.domain {
            Some(domain) if domain.owns(address, size) => domain.poll_stable(address, size),
            _ => self.bus.poll_stable(address, size),
        }
    }
    /// Account reads a poll-loop fast-forward left out on the owning bus.
    fn left_out_reads(&mut self, address: u64, size: u8, count: u64) {
        let in_domain = self
            .domain
            .as_ref()
            .is_some_and(|domain| domain.owns(address, size));
        if in_domain {
            if let Some(domain) = self.domain.as_mut() {
                domain.left_out_reads(address, size, count);
            }
            return;
        }
        self.bus.left_out_reads(address, size, count);
    }
    fn access(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        binding: &Binding,
        address: u64,
        size: u8,
        value: Option<u64>,
    ) -> Result<u64, String> {
        let core = binding.core;
        if self.decoders.pending() {
            return Err("MMIO requires committed memory decoding".into());
        }
        if let Some(guard) = self.device_guard.as_mut() {
            guard.mmio(address, size, value.is_some())?;
        }
        if self
            .domain
            .as_ref()
            .is_some_and(|domain| domain.owns(address, size))
            && self.domain.as_ref().map(|domain| domain.core()) == Some(binding.core)
        {
            return self.access_domain_owner(cpus, binding, address, size, value);
        }
        let settled = self.settled.record();
        self.settled.clear();
        // Block execution: a device access is the last instruction of its
        // block, so the whole block has been entered.
        self.settle_block(core, None)?;
        // Any access ends a poll loop candidate, unless it is the loop's own
        // read coming round again (`poll_round`).
        let poll = self.blocks[core]
            .as_mut()
            .and_then(|blocks| blocks.poll.take());
        let poll64 = self.polls.last[core].take();
        self.sync(&*cpus[core], core)?;
        self.sync_threaded_domain(cpus, core)?;
        if let Some(tick) = self.window_tick(core)? {
            return self.window_access(cpus, binding, address, size, value, tick);
        }
        self.due(cpus)?;
        let pc = scalar(&*cpus[core], Register::Pc)?;
        if self
            .domain
            .as_ref()
            .is_some_and(|domain| domain.owns(address, size))
        {
            return self.access_domain_from_peer(cpus, binding, core, pc, address, size, value);
        }
        let _access_sample = self.access_histogram.as_ref().and_then(|histogram| {
            access_histogram::count(histogram, core, address, pc, value.is_some())
        });
        if let Some(p) = &mut self.mprofile[core]
            && (0xe0000000..0xe0100000).contains(&address)
        {
            let result =
                p.lock()
                    .access(&*cpus[core], address, size, value, self.timeline.now())?;
            self.refresh_processors()?;
            self.push_pins(cpus)?;
            self.settle_after_pin_push(core)?;
            self.tighten(&*cpus[core], core)?;
            self.stop_for_exception(&*cpus[core], core)?;
            return Ok(result);
        }
        if let Some(g) = &mut self.interrupts
            && let Some(result) = g.access(core, address, size, value)
        {
            let result = result?;
            self.interrupt_controller_accessed()?;
            self.push_pins(cpus)?;
            self.tighten(&*cpus[core], core)?;
            return Ok(result);
        }
        self.memory_access = value.is_some();
        self.timeline.synchronize(core)?;
        let use_publication = value.is_none()
            && !binding.published_reads.is_empty()
            && self.execution_policy == ExecutionPolicy::Interactive
            && board_loop_window(self);
        let result = self.with_host(cpus, |bus, host| {
            if use_publication {
                let tick = host.now();
                let offset = address - binding.base;
                let reads = &binding.published_reads;
                let first = reads.partition_point(|read| read.register_offset < offset);
                if let Some(word) = reads[first..]
                    .iter()
                    .take_while(|read| read.register_offset == offset)
                    .find_map(|read| read.published_at(offset, u32::from(size), Some(tick)))
                {
                    bus.finish_published_read(host, address, size)?;
                    binding.published_hits.set(binding.published_hits.get() + 1);
                    return Ok(word);
                }
            }
            bus.access(host, core, pc, address, size, value)
        });
        self.memory_access = false;
        let result = result?;
        self.relay_domain_links(cpus)?;
        self.refresh_deadlines()?;
        // An M-profile core's device access changes pins and processor
        // deadlines only through an interrupt input, a reset or a fired
        // processor deadline; otherwise both stay as the last push left
        // them, and a settled record from before the access still holds.
        let quiet = self.mprofile[core].is_some()
            && settled.1
            && !self.pins_dirty
            && !self.release_state_changed
            && self.core_interrupts.iter().all(Option::is_none);
        if !quiet {
            self.refresh_processors()?;
        }
        self.due(cpus)?;
        if !quiet || self.pins_dirty {
            if quiet {
                self.refresh_processors()?;
            }
            self.push_pins(cpus)?;
            self.settle_after_pin_push(core)?;
        } else {
            // Pins, processor deadlines and the pending scan are as the
            // record found them.
            self.settled.restore(settled);
            if self.settled.idle != Some(core)
                && !self.decoders.pending()
                && let Some(p) = self.mprofile[core].as_mut()
                && !p.lock().pending()
            {
                self.settled.idle = Some(core);
            }
        }
        if value.is_none() {
            self.poll_round(&*cpus[core], core, pc & !1, address, size, result, poll)?;
            self.poll_round_a64(&*cpus[core], core, pc, address, size, result, poll64)?;
        }
        self.tighten(&*cpus[core], core)?;
        self.stop_for_exception(&*cpus[core], core)?;
        if cpus[core].supports_projected_device_reads() {
            cpus[core].set_device_read_anchor(self.device_read_anchor(core));
        }
        Ok(result)
    }
    /// After a device read of an AArch64 processor: recognise a poll loop
    /// that came round unchanged (`poll_loops`) and account the rounds that
    /// must follow, up to one entry before the next device event, the peer's
    /// turn or the end of the run. Their reads are left out; the engine's
    /// own count does not hold these entries, so the caller's `tighten`
    /// lowers its limit by them.
    #[allow(clippy::too_many_arguments)]
    fn poll_round_a64(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: u64,
        last: Option<poll_loops::Poll>,
    ) -> Result<(), String> {
        if !self.polls.active[core] || self.error.is_some() {
            return Ok(());
        }
        let instructions = self.instructions[core];
        let last = last.filter(|p| p.pc == pc && p.address == address && p.size == size);
        let mut poll = poll_loops::Poll {
            pc,
            address,
            size,
            stable: match last {
                Some(last) => last.stable,
                None => self.poll_stable(address, size),
            },
            value,
            instructions,
            registers: None,
            proven: last.and_then(|p| p.proven),
        };
        let max_round = match cpu.model() {
            fujimod_emulator_cpu::Model::ArmV8A => fujimod_emulator_cpu::a64_round::LONGEST_ROUND,
            fujimod_emulator_cpu::Model::CortexA7 => fujimod_emulator_cpu::a32_round::LONGEST_ROUND,
            _ => 0,
        };
        if let Some(last) = last
            && poll.stable
            && last.value == value
            && self.pins[core] == (false, false)
            && let Some(steps) = instructions.checked_sub(last.instructions)
            && (2..=max_round).contains(&steps)
        {
            let (registers, link, is_a32) = match cpu.model() {
                fujimod_emulator_cpu::Model::ArmV8A => {
                    let mut regs = [0; 33];
                    for (index, slot) in regs.iter_mut().enumerate() {
                        *slot = scalar(
                            cpu,
                            match index {
                                0..=30 => Register::X(index as u8),
                                31 => Register::Sp,
                                _ => Register::Pstate,
                            },
                        )?;
                    }
                    (poll_loops::PollRegisters::A64(regs), regs[30], false)
                }
                fujimod_emulator_cpu::Model::CortexA7 => {
                    let cpsr = scalar(cpu, fujimod_emulator_cpu::arm::CPSR)?;
                    if cpsr & 0x20 != 0 {
                        // Thumb poll rounds are not proven here.
                        self.polls.last[core] = Some(poll);
                        return Ok(());
                    }
                    let mut regs = [0; 16];
                    for (index, slot) in regs.iter_mut().enumerate() {
                        *slot = if index < 15 {
                            scalar(cpu, fujimod_emulator_cpu::arm::CORE[index])?
                        } else {
                            cpsr
                        };
                    }
                    (poll_loops::PollRegisters::A32(regs), regs[14], true)
                }
                _ => unreachable!(),
            };
            poll.registers = Some(registers);
            if last.registers == Some(registers) {
                let pure = match poll.proven {
                    Some((length, at, pure)) if length == steps && at == link => pure,
                    _ => {
                        let mut read = |address: u64| {
                            let mut word = [0; 4];
                            // The prover follows guest PCs, including alternate
                            // branch paths. Physical bytes at those addresses
                            // may belong to unrelated code; readable data also
                            // does not imply permission to fetch an instruction.
                            cpu.read_virtual(address, Access::Fetch, &mut word)
                                .ok()
                                .map(|()| u32::from_le_bytes(word))
                        };
                        let pure = if is_a32 {
                            fujimod_emulator_cpu::a32_round::round_is_pure(
                                &mut read, pc, steps, link,
                            )
                        } else {
                            fujimod_emulator_cpu::a64_round::round_is_pure(
                                &mut read, pc, steps, link,
                            )
                        };
                        poll.proven = Some((steps, link, pure));
                        if !pure {
                            self.polls.refused[core] += 1;
                            self.polls.refused_at[core] = Some((pc, steps, link));
                        }
                        pure
                    }
                };
                // One entry less than the run may still begin: a read left
                // out must end before the next deadline (see `poll_round`).
                let rounds = if pure {
                    self.timeline
                        .processor_budget(core, self.scheduler_room(core), self.clock_limit)?
                        .min(self.polls.run_end[core].saturating_sub(instructions))
                        .saturating_sub(1)
                        / steps
                } else {
                    0
                };
                if rounds != 0 {
                    let entries = rounds * steps;
                    self.account(core, entries)?;
                    self.instructions[core] = instructions
                        .checked_add(entries)
                        .ok_or("instruction counter overflow")?;
                    poll.instructions = self.instructions[core];
                    self.left_out_reads(address, size, rounds);
                    self.polls.skipped_reads += rounds;
                    self.polls.skips[core] += 1;
                    self.polls.reads[core] += rounds;
                }
            }
        }
        self.polls.last[core] = Some(poll);
        Ok(())
    }
    /// After a device read of an M-profile processor in block execution:
    /// recognise a poll loop that came round unchanged and account the rounds
    /// that must follow, up to the next device event, the peer's turn or the
    /// end of the run (`mprofile_blocks::Poll`). Their reads are left out;
    /// the processor then executes the rest of the last round itself.
    #[allow(clippy::too_many_arguments)]
    fn poll_round(
        &mut self,
        cpu: &dyn Cpu,
        core: usize,
        pc: u64,
        address: u64,
        size: u8,
        value: u64,
        last: Option<mprofile_blocks::Poll>,
    ) -> Result<(), String> {
        if !self.blocks[core]
            .as_ref()
            .is_some_and(|blocks| blocks.active && blocks.poll_enabled)
            || self.error.is_some()
        {
            return Ok(());
        }
        let instructions = self.instructions[core];
        let last = last.filter(|p| p.pc == pc && p.address == address && p.size == size);
        let period = match last {
            Some(last) => last.period,
            None if self.poll_stable(address, size) => {
                let mut buffer = Vec::new();
                self.block_code(cpu, core, pc, 34, &mut buffer)
                    .ok()
                    .and_then(mprofile_blocks::poll_period)
            }
            None => None,
        };
        let mut poll = mprofile_blocks::Poll {
            pc,
            address,
            size,
            period,
            value,
            instructions,
            registers: None,
        };
        // One whole round since the last read, the same value, and nothing
        // ready that the next block entry would take.
        let round = match (last, period) {
            (Some(last), Some(period))
                if last.value == value
                    && last.instructions.checked_add(period) == Some(instructions)
                    && self.settled.armed
                    && self.settled.idle == Some(core) =>
            {
                Some((last.registers, period))
            }
            _ => None,
        };
        if let Some((before, period)) = round {
            let mut registers = [0; 16];
            for (index, slot) in registers.iter_mut().enumerate() {
                *slot = scalar(
                    cpu,
                    Register::Arm32(if index < 15 {
                        fujimod_emulator_cpu::arm::Register::R(index as u8)
                    } else {
                        fujimod_emulator_cpu::arm::Register::Cpsr
                    }),
                )?;
            }
            poll.registers = Some(registers);
            if before == Some(registers) {
                // The bound of a block admission, less one entry. An admitted
                // entry begins before the next deadline. A read happens after
                // its entry is accounted, so a read left out must also end
                // before that deadline: at the deadline itself the device
                // event comes first and the read could return a new value.
                let until = self.clock_limit.unwrap_or(u64::MAX).min(self.settled.until);
                let room = self.blocks[core].as_ref().map_or(0, |blocks| blocks.room);
                let rounds = room
                    .min(
                        self.timeline
                            .processor_budget(core, u64::MAX, Some(until))?,
                    )
                    .min(self.scheduler_room(core))
                    .saturating_sub(1)
                    / period;
                if rounds != 0 {
                    let entries = rounds * period;
                    self.account(core, entries)?;
                    self.instructions[core] = self.instructions[core]
                        .checked_add(entries)
                        .ok_or("instruction counter overflow")?;
                    poll.instructions = self.instructions[core];
                    self.left_out_reads(address, size, rounds);
                    let blocks = self.blocks[core].as_mut().unwrap();
                    blocks.room -= entries;
                    blocks.admitted += entries;
                    blocks.skipped_reads += rounds;
                    blocks.poll_skips += 1;
                    blocks.poll_reads += rounds;
                }
            }
        }
        self.blocks[core].as_mut().unwrap().poll = Some(poll);
        Ok(())
    }
    /// Called after processor deadlines have been refreshed and pins pushed.
    /// A fixed-point pin push leaves the timer inputs and clock unchanged,
    /// so the next instruction can reuse the refreshed deadlines.
    fn settle_after_pin_push(&mut self, core: usize) -> Result<(), String> {
        if !self.settled.pass || self.mprofile[core].is_none() || self.decoders.pending() {
            return Ok(());
        }
        self.arm_settled()?;
        if self.settled.armed
            && let Some(p) = self.mprofile[core].as_mut()
            && !p.lock().pending()
        {
            // The push above already ran this pending scan; no exception is
            // ready, as the next observer would find.
            self.settled.idle = Some(core);
        }
        Ok(())
    }
    fn system_register(&mut self, cpu: &dyn Cpu, core: usize, syndrome: u64) -> Result<(), String> {
        self.settled.clear();
        self.polls.last[core] = None;
        let r = fujimod_emulator_cpu::arm::SystemRegister {
            op0: ((syndrome >> 20) & 3) as u8,
            op1: ((syndrome >> 14) & 7) as u8,
            crn: ((syndrome >> 10) & 15) as u8,
            crm: ((syndrome >> 1) & 15) as u8,
            op2: ((syndrome >> 17) & 7) as u8,
        }
        .encoding()?;
        let rt = ((syndrome >> 5) & 31) as u8;
        let read = syndrome & 1 != 0;
        let value = if read || rt == 31 {
            None
        } else {
            Some(scalar(cpu, Register::X(rt))?)
        };
        let write = if read { None } else { Some(value.unwrap_or(0)) };
        let window_tick = self.window_tick(core)?;
        let tick = window_tick.unwrap_or(self.timeline.now());
        let value = if fujimod_emulator_cpu::arm64::interrupt_controller_register(r) {
            let source = Self::processor_security(cpu)?;
            Some(
                self.interrupts
                    .as_mut()
                    .ok_or("ICC access without interrupt controller")?
                    .gic
                    .system_from(core, r, write, source)?,
            )
        } else if let Some(p) = self.aprofile[core].as_mut() {
            let result = p.access(r, tick, write)?.or(p.implementation_access(
                &mut self.implementation_cluster,
                r,
                write,
            )?);
            if window_tick.is_some() && write.is_some() {
                match r {
                    0xdce0..=0xdce8 | 0xdcf0 => cpu.set_fast_counters(Some(p.fast_counters()))?,
                    0xdf10..=0xdf12 | 0xdf18..=0xdf1a => {
                        let interrupts = self
                            .interrupts
                            .as_mut()
                            .ok_or("architectural timer has no interrupt controller")?;
                        for (line, level) in p.outputs(tick)? {
                            interrupts.gic.set_ppi(core, line as usize, level)?;
                        }
                    }
                    _ => (),
                }
            }
            result
        } else {
            None
        };
        let value = match value {
            Some(v) => v,
            None => {
                let pc = scalar(cpu, Register::Pc)?;
                let entry = self.unmodeled_system.entry((core, r, pc)).or_default();
                if read {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
                if !self.bus.cpu_discovery {
                    return Err(format!("unmodeled architectural register {r:#x}"));
                }
                0
            }
        };
        if window_tick.is_some() {
            if read && rt != 31 {
                cpu.write_register(Register::X(rt), &value.to_le_bytes())?;
            }
            let next = scalar(cpu, Register::Pc)?.wrapping_add(4);
            return cpu.write_register(Register::Pc, &next.to_le_bytes());
        }
        self.refresh_processors()?;
        if read && rt != 31 {
            set(cpu, Register::X(rt), value)?;
        }
        set(
            cpu,
            Register::Pc,
            scalar(cpu, Register::Pc)?.wrapping_add(4),
        )
    }
}
struct Services<'a> {
    execution_policy: ExecutionPolicy,
    device_workers: usize,
    host_scene: &'a Option<fujimod_emulator_devices::HostSceneSlot>,
    host_pause: &'a Cell<bool>,
    power_off: &'a mut bool,
    memory: &'a memory::Memory,
    timeline: &'a mut Timeline,
    interrupts: &'a mut Option<InterruptMap>,
    core_interrupts: &'a [Option<CoreInterruptMap>],
    interrupt_changed: &'a mut [bool],
    released: &'a mut [bool],
    release_state_changed: &'a mut bool,
    pins_dirty: &'a mut bool,
    waiting: &'a mut [bool],
    error: &'a mut Option<String>,
    records: &'a mut Vec<Record>,
    irq_observations: &'a mut Option<(usize, Vec<Value>)>,
    console: &'a mut Vec<String>,
    frames: &'a mut std::collections::BTreeMap<
        usize,
        fujimod_emulator_devices::graphics::scanout::Frame,
    >,
    run_timing: &'a mut run_report::Timing,
    outputs: &'a mut std::collections::BTreeMap<usize, Value>,
    mprofile: &'a mut [Option<mprofile::ProfileSlot>],
    cpus: &'a [Rc<dyn Cpu>],
    exclusive: &'a fujimod_emulator_cpu::exclusive::Shared,
    code_run: &'a mut RunCode,
    code_write_deferred: &'a mut bool,
    decoders: &'a mut decoder::Decoders,
    device_guard: &'a mut Option<harness::DeviceGuard>,
    active_core: Option<usize>,
    accessor_tick: Option<u64>,
    pending_dma: Option<&'a mut Vec<(u64, u64, Vec<u8>)>>,
    #[cfg(not(target_os = "emscripten"))]
    deferred_signals: Option<&'a mut Vec<parallel_bus::Effect>>,
    memory_access: bool,
}
impl Services<'_> {
    fn remember(&mut self, result: Result<(), String>) {
        if let Err(e) = result
            && self.error.is_none()
        {
            *self.error = Some(e);
        }
    }

    #[cfg(not(target_os = "emscripten"))]
    fn defer_core_signal(&mut self, cpu: usize, effect: parallel_bus::Effect) -> bool {
        if let Some(signals) = self.deferred_signals.as_mut()
            && (self.mprofile.get(cpu).is_none_or(Option::is_none)
                || self
                    .pending_dma
                    .as_ref()
                    .is_some_and(|writes| !writes.is_empty()))
        {
            signals.push(effect);
            true
        } else {
            false
        }
    }

    fn check_dma_read(&self, address: u64, len: usize) -> Result<(), String> {
        if self.decoders.pending() {
            return Err("DMA requires committed memory decoding".into());
        }
        if let Some(guard) = self.device_guard.as_ref() {
            guard.model_read(address, len as u64)?;
        }
        Ok(())
    }
}
impl Host for Services<'_> {
    fn compute_workers(&self) -> usize {
        device_workers(self.execution_policy, self.device_workers)
    }
    fn host_scene(&self) -> Option<fujimod_emulator_devices::HostSceneSlot> {
        self.host_scene.clone()
    }
    fn select_memory(&mut self, decoder: usize, choice: usize) -> Result<(), String> {
        #[cfg(not(target_os = "emscripten"))]
        if self.deferred_signals.is_some() {
            return self.decoders.select(decoder, choice, false);
        }
        self.decoders.select(
            decoder,
            choice,
            self.active_core.is_none() || self.memory_access,
        )?;
        if !self.decoders.pending() {
            return Ok(());
        }
        *self.code_run = RunCode::Unknown;
        if let Some(core) = self.active_core {
            // An MMIO callback is inside the selecting instruction. A raw
            // stop can leave its PC unchanged and replay it on resume.
            let cpu = &self.cpus[core];
            if let Some(progress) = cpu.instruction_progress() {
                cpu.tighten_instruction_limit(progress)
            } else {
                // The all-instruction hook stops before the next instruction,
                // after this MMIO instruction has retired and advanced its PC.
                Ok(())
            }
        } else {
            self.decoders.apply(self.cpus, self.memory)
        }
    }
    fn now(&self) -> u64 {
        self.accessor_tick.unwrap_or_else(|| self.timeline.now())
    }
    fn request_pause(&mut self) -> Result<(), String> {
        let core = self
            .active_core
            .ok_or("host request pause requires an active guest instruction")?;
        let cpu = self.cpus.get(core).ok_or("host pause targets absent CPU")?;
        let progress = cpu
            .instruction_progress()
            .ok_or("CPU cannot pause at the current instruction boundary")?;
        cpu.tighten_instruction_limit(progress)?;
        self.host_pause.set(true);
        Ok(())
    }
    fn power_off(&mut self) -> Result<(), String> {
        if self.active_core.is_some() {
            self.request_pause()?;
        }
        self.host_pause.set(true);
        *self.power_off = true;
        Ok(())
    }
    fn schedule(&mut self, device: usize, at: u64, token: u64) {
        let r = self
            .timeline
            .schedule(Target::DeviceEvent(device), at, token);
        self.remember(r);
    }
    fn set_irq(&mut self, line: u32, level: bool) {
        #[cfg(not(target_os = "emscripten"))]
        if let Some(signals) = self.deferred_signals.as_mut() {
            signals.push(parallel_bus::Effect::SpiLevel(line, level));
            return;
        }
        *self.pins_dirty = true;
        let r = self
            .interrupts
            .as_mut()
            .ok_or_else(|| "SPI without interrupt controller".into())
            .and_then(|g| g.gic.set_spi(line as usize, level));
        self.remember(r);
    }
    fn pulse_irq(&mut self, line: u32) {
        #[cfg(not(target_os = "emscripten"))]
        if let Some(signals) = self.deferred_signals.as_mut() {
            signals.push(parallel_bus::Effect::SpiPulse(line));
            return;
        }
        *self.pins_dirty = true;
        let r = self
            .interrupts
            .as_mut()
            .ok_or_else(|| "SPI without interrupt controller".into())
            .and_then(|g| g.gic.pulse_spi(line as usize));
        self.remember(r);
    }
    fn irq_drive_is_quiet(&self, line: u32) -> bool {
        // Deferred signals reach the controller later, in another state.
        #[cfg(not(target_os = "emscripten"))]
        if self.deferred_signals.is_some() {
            return false;
        }
        self.interrupts
            .as_ref()
            .is_some_and(|g| g.gic.spi_drive_is_quiet(line as usize))
    }
    fn raise_irq(&mut self, cpu: usize, line: u32) -> Result<(), String> {
        #[cfg(not(target_os = "emscripten"))]
        if self.defer_core_signal(cpu, parallel_bus::Effect::CorePulse(cpu, line)) {
            return Ok(());
        }
        *self.pins_dirty = true;
        if let Some(Some(controller)) = self.core_interrupts.get(cpu) {
            controller.inputs.pulse(line)?;
            if let Some((limit, rows)) = self.irq_observations.as_mut()
                && rows.len() < *limit
            {
                rows.push(json!({"name":"Peripheral IRQ request","cpu":cpu,"line":line,"tick":self.timeline.now()}));
            }
            self.interrupt_changed[cpu] = true;
            return Ok(());
        }
        if let Some(Some(p)) = self.mprofile.get_mut(cpu) {
            return p.lock().pulse(line);
        }
        // On a GIC board, an edge on a shared line latches the line in the
        // distributor, which routes it by its own targets.
        if line >= 32
            && let Some(interrupts) = self.interrupts.as_mut()
        {
            return interrupts.gic.pulse_spi(line as usize);
        }
        self.set_core_irq(cpu, line, true)
    }
    fn set_core_irq(&mut self, cpu: usize, line: u32, level: bool) -> Result<(), String> {
        #[cfg(not(target_os = "emscripten"))]
        if self.defer_core_signal(cpu, parallel_bus::Effect::CoreLevel(cpu, line, level)) {
            return Ok(());
        }
        *self.pins_dirty = true;
        if let Some(Some(controller)) = self.core_interrupts.get(cpu) {
            controller.inputs.level(line, level)?;
            if let Some((limit, rows)) = self.irq_observations.as_mut()
                && rows.len() < *limit
            {
                rows.push(json!({"name":"Peripheral IRQ level","cpu":cpu,"line":line,"high":level,"tick":self.timeline.now()}));
            }
            self.interrupt_changed[cpu] = true;
            return Ok(());
        }
        if let Some(Some(p)) = self.mprofile.get_mut(cpu) {
            return p.lock().level(line, level);
        }
        self.interrupts
            .as_mut()
            .ok_or("PPI without interrupt controller")?
            .gic
            .set_ppi(cpu, line as usize, level)
    }
    fn reset_core(&mut self, cpu: usize, asserted: bool) -> Result<(), String> {
        #[cfg(not(target_os = "emscripten"))]
        if self.defer_core_signal(cpu, parallel_bus::Effect::Reset(cpu, asserted)) {
            return Ok(());
        }
        *self.pins_dirty = true;
        let r = self
            .released
            .get_mut(cpu)
            .ok_or("reset targets absent CPU")?;
        if let Some(Some(p)) = self.mprofile.get_mut(cpu) {
            if asserted || !*r {
                let mut p = p.lock();
                p.clear_exclusive()?;
                p.needs_reset = true;
            }
            let next_released = !asserted;
            *self.release_state_changed |= *r != next_released;
            *r = next_released;
            self.waiting[cpu] = false;
            return Ok(());
        }
        if asserted && *r {
            return Err("live CPU reset requires a declared reset context".into());
        }
        let next_released = !asserted;
        *self.release_state_changed |= *r != next_released;
        *r = next_released;
        self.waiting[cpu] = false;
        Ok(())
    }
    fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        self.check_dma_read(address, out.len())?;
        if let Some(dma) = self.pending_dma.as_ref() {
            self.memory.read_dma_concurrent(address, out)?;
            let end = address.saturating_add(out.len() as u64);
            for (_, target, bytes) in dma.iter() {
                let start = address.max(*target);
                let stop = end.min(target.saturating_add(bytes.len() as u64));
                if start < stop {
                    let offset = (start - address) as usize;
                    let source = (start - target) as usize;
                    let count = (stop - start) as usize;
                    out[offset..offset + count].copy_from_slice(&bytes[source..source + count]);
                }
            }
            Ok(())
        } else {
            self.memory.read_dma(address, out)
        }
    }
    fn ram_bytes_if_changed(
        &self,
        address: u64,
        previous: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        self.check_dma_read(address, previous.len())?;
        let equal = if self.execution_policy == ExecutionPolicy::Exact && self.pending_dma.is_none()
        {
            self.memory.dma_bytes_equal(address, previous)?
        } else {
            None
        };
        if equal == Some(true) {
            return Ok(None);
        }
        let mut bytes = vec![0; previous.len()];
        self.ram_read(address, &mut bytes)?;
        Ok((equal == Some(false) || bytes != previous).then_some(bytes))
    }
    fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
        if self.decoders.pending() {
            return Err("DMA requires committed memory decoding".into());
        }
        if let Some(guard) = self.device_guard.as_mut() {
            guard.model_write(address, bytes.len() as u64)?;
        }
        let tick = self.now();
        if let Some(dma) = self.pending_dma.as_mut() {
            #[cfg(not(target_os = "emscripten"))]
            if self.deferred_signals.is_some() {
                self.memory.check_dma_write(address, bytes.len())?;
            }
            dma.push((tick, address, bytes.to_vec()));
            return Ok(());
        }
        self.memory
            .watch_transfer(write_watch::WriteSource::Dma, address, bytes, tick);
        self.memory.note_spin_transfer(address, bytes.len());
        let owner = self
            .active_core
            .filter(|&core| self.code_run.keeps_shadow(core) && self.mprofile[core].is_some());
        // Exact execution can complete its existing slice for a foreign write.
        // Classify the decoded physical chunks under the same mapping as the copy.
        let profile = owner
            .filter(|&core| {
                self.execution_policy == ExecutionPolicy::Exact && self.code_run.is_running(core)
            })
            .and_then(|core| self.mprofile[core].as_ref());
        let mut can_finish_slice = profile.is_some();
        let notify = if self.execution_policy == ExecutionPolicy::Interactive
            && self.memory.window_dma_tracking
        {
            &[]
        } else {
            self.cpus
        };
        let result =
            self.memory
                .write_dma(notify, self.exclusive, address, bytes, |physical, size| {
                    if can_finish_slice {
                        can_finish_slice =
                            profile.is_some_and(|p| !p.lock().maps_physical(physical, size));
                    }
                });
        if let Err(error) = result {
            *self.code_run = RunCode::Unknown;
            return Err(error);
        }
        if can_finish_slice {
            *self.code_write_deferred = true;
        } else {
            // Every CPU has acknowledged every changed backing range. Stop before
            // the next instruction and recheck shadow pages in the next epoch.
            *self.code_run = owner.map_or(RunCode::Unknown, RunCode::DmaStopped);
        }
        Ok(())
    }
    fn scanout(
        &mut self,
        frame: fujimod_emulator_devices::graphics::scanout::Frame,
    ) -> Result<(), String> {
        self.run_timing.first_frame(self.now());
        self.frames.insert(frame.output, frame);
        Ok(())
    }
    fn output_status(&mut self, output: usize, state: Value) -> Result<(), String> {
        // An output that stops scanning no longer shows its last frame.
        if state.get("active") == Some(&Value::Bool(false)) {
            self.frames.remove(&output);
        }
        self.outputs.insert(output, state);
        Ok(())
    }
    fn record(&mut self, record: Record) {
        self.records.push(record);
    }
    fn log(&mut self, line: &str) {
        self.console.push(line.into());
    }
    fn console(&mut self, line: &str) {
        self.console.push(line.into());
    }
}
unsafe fn before(pc: u64, _: u32, data: *mut c_void) {
    let b = unsafe { &*data.cast::<Binding>() };
    let Some(cpus) = b.cpus.upgrade() else {
        return;
    };
    let result = (|| {
        let cpu = &*cpus[b.core];
        let mut s = b.state.borrow_mut();
        if let Some(blocks) = s.blocks[b.core].as_mut() {
            blocks.instruction_callbacks += 1;
        }
        s.run_entries[b.core] += 1;
        s.sync(cpu, b.core)?;
        s.due(&cpus)?;
        if s.decoders.pending() {
            cpu.stop()?;
            return Ok(());
        }
        // Before anything below that is not repeatable: when this stops for
        // a translation resync, the observer runs again for this entry, and
        // repeating the catch-up above at an unchanged time does nothing.
        if s.enter_code(cpu, b.core, pc, 4)? {
            return Ok(());
        }
        let settled = s.settled();
        // One decision covers the pin push here and the deadline refresh below.
        let verify = settled && s.settled.verifies();
        if settled {
            s.settled.skips += 1;
        } else {
            s.settled.full += 1;
        }
        if settled {
            if verify {
                s.verify_settled(&cpus, true)?;
            }
        } else if s.push_pins(&cpus)? {
            cpu.stop()?;
            return Ok(());
        }
        if s.error.is_some() {
            cpu.stop()?;
            return Ok(());
        }
        if s.scheduler_room(b.core) == 0 {
            cpu.stop()?;
            return Ok(());
        }
        if s.core_interrupts[b.core].is_some()
            && s.pins[b.core].0
            && fujimod_emulator_cpu_unicorn::rprofile::enter_irq(cpu)?.is_some()
        {
            cpu.stop()?;
            return Ok(());
        }
        if s.mprofile[b.core].is_some() && !s.code_run.is_running(b.core) {
            // A due DMA write may have replaced the instruction in this TB.
            // Restart before counting or executing its stale translation.
            cpu.stop()?;
            return Ok(());
        }
        if let Some(p) = &s.armv7a[b.core]
            && s.pins[b.core].0
            && p.enter_irq(cpu)?
        {
            s.armv7a_entries[b.core].irq += 1;
            return Ok(());
        }
        if s.observe_entry(b.core, pc, cpu)? {
            return Ok(());
        }
        // Architectural counters follow the core's own position.
        let now = s.timeline.processor_clock(b.core)?.now;
        if s.aarch64_before(cpu, b.core, pc)? {
            return Ok(());
        }
        let st = &mut *s;
        if let Some(p) = &mut st.armv7a[b.core] {
            let entry = p.before(cpu, pc, now, &st.exclusive)?;
            match entry {
                armv7a::Entry::Hint(hint) => st.hint(b.core, hint),
                armv7a::Entry::DataAbort => {
                    st.armv7a_entries[b.core].data_abort += 1;
                    return Ok(());
                }
                armv7a::Entry::Execute | armv7a::Entry::Completed => (),
            }
        }
        // The page just proven is mapped host memory: read the instruction
        // there instead of through the engine.
        let fetched = s.code_shadow[b.core]
            .as_ref()
            .and_then(|shadow| shadow.fetch(pc));
        let idle = settled && s.settled.idle == Some(b.core);
        if let Some(p) = &mut s.mprofile[b.core] {
            let mut p = p.lock();
            let entry = p.before(cpu, pc, fetched, idle)?;
            let ready = p.ready();
            p.take_stopped();
            let alias = p.take_alias_write();
            drop(p);
            if alias {
                s.code_run = RunCode::Unknown;
            }
            let execute = matches!(entry, mprofile::Entry::Execute);
            if !execute {
                // The controller entered, returned from or emulated something.
                s.settled.clear();
            }
            match entry {
                mprofile::Entry::Redirect => return Ok(()),
                mprofile::Entry::Emulated => (),
                mprofile::Entry::Wait => s.waiting[b.core] = true,
                mprofile::Entry::Execute => (),
            }
            if settled && execute {
                if verify {
                    s.verify_settled(&cpus, false)?;
                    s.verify_idle(b.core, idle)?;
                }
            } else {
                s.refresh_processors()?;
                if execute {
                    s.arm_settled()?;
                    if s.settled.armed && !ready {
                        s.settled.idle = Some(b.core);
                    }
                }
            }
            if execute && s.mprofile_loop(cpu, b.core, pc)? {
                // The window moved the processor and its clock.
                s.settled.clear();
                return Ok(());
            }
        }
        if !cpu.features().instruction_progress {
            s.account(b.core, 1)?;
            s.instructions[b.core] = s.instructions[b.core]
                .checked_add(1)
                .ok_or("instruction counter overflow")?;
        }
        Ok::<(), String>(())
    })();
    if let Err(e) = result {
        b.state.borrow_mut().fail(e);
        let _ = cpus[b.core].stop();
    }
}
/// Classify Thumb instructions from their encoding when the accelerator opts in.
unsafe fn block_classify(_: *mut c_void, _: u64, word: u32) -> fujimod_emulator_cpu::Translation {
    fujimod_emulator_cpu::Translation {
        instruction: fujimod_emulator_cpu::InstructionDisposition::Execute,
        observe_block: !mprofile_blocks::can_run_inline(word),
    }
}
/// Recoverable blocks can also execute ordinary memory transfers. Device and
/// watched accesses still enter the board at the instruction that made them.
unsafe fn block_classify_transfers(
    data: *mut c_void,
    pc: u64,
    word: u32,
) -> fujimod_emulator_cpu::Translation {
    let mut classification = unsafe { block_classify(data, pc, word) };
    if mprofile_blocks::can_run_in_it(word) {
        classification.instruction = fujimod_emulator_cpu::InstructionDisposition::ExecuteItSafe;
        classification.observe_block = false;
    }
    // A mask or CONTROL write and CPS change which exceptions are ready. The
    // engine performs the write itself; ending the block here lets the next
    // entry rescan them, exactly as `unmasks` does for the observer it is
    // already applied to.
    if mprofile_blocks::is_mask_msr(word) || mprofile_blocks::is_cps(word) {
        classification.instruction =
            fujimod_emulator_cpu::InstructionDisposition::ExecuteAndEndBlock;
        classification.observe_block = false;
    }
    // PUSH, STRD and STM can make several independent writes. Keeping them
    // last lets each MMIO or watched store complete without restarting an
    // earlier write.
    if mprofile_blocks::is_terminal_push(word)
        || mprofile_blocks::dual_transfer(word)
        || mprofile_blocks::multiple_store(word)
    {
        classification.instruction =
            fujimod_emulator_cpu::InstructionDisposition::ExecuteAndEndBlock;
        classification.observe_block = false;
    } else {
        classification.observe_block &= !(mprofile_blocks::is_single_transfer(word)
            || mprofile_blocks::is_non_pc_pop(word)
            || mprofile_blocks::is_pc_pop(word)
            || mprofile_blocks::is_bx_lr(word));
    }
    classification
}
/// A guest store covered bytes a translation was made from, and the engine has
/// retired that translation. This is the only store that can have rewritten
/// code, so it is the one the code watch reacts to: the copy of each stored
/// page is refreshed here, and everything the shadow cannot prove from these
/// bytes is discarded at the next entry. A store on a code page that covers no
/// translated byte never reaches this callback, so it cannot cause a
/// retranslation.
unsafe fn code_stored(data: *mut c_void, address: u64, size: usize) {
    let b = unsafe { &*data.cast::<Binding>() };
    let Some(cpus) = b.cpus.upgrade() else {
        return;
    };
    let core = b.core;
    let result = {
        let mut state = b.state.borrow_mut();
        if let Some(blocks) = state.blocks[core].as_mut() {
            blocks.code_store_notifications += 1;
        }
        if let Some(shadow) = state.code_shadow[core].as_mut() {
            shadow.code_stored(&*cpus[core], address, size);
        }
        // The engine restarts this store as a block of its own, so the
        // instructions after it, translated from the old bytes, do not run.
        Ok(())
    };
    if let Err(e) = result {
        b.state.borrow_mut().fail(e);
        let _ = cpus[core].stop();
    }
}
/// The engine is about to redo the instruction at `pc` as a block of its own:
/// of the admitted block, only the instructions before it were entered.
unsafe fn block_restarted(data: *mut c_void, pc: u64) {
    let b = unsafe { &*data.cast::<Binding>() };
    let Some(cpus) = b.cpus.upgrade() else {
        return;
    };
    let result = {
        let mut state = b.state.borrow_mut();
        if let Some(blocks) = state.blocks[b.core].as_mut() {
            blocks.restart_callbacks += 1;
        }
        state.settle_interrupted_block(&*cpus[b.core], b.core, pc, false)
    };
    if let Err(e) = result {
        b.state.borrow_mut().fail(e);
        let _ = cpus[b.core].stop();
    }
}
/// Block execution's observer: the instruction observer's work for the first
/// instruction of a block, then the admission of the instructions that may
/// follow it unobserved (`mprofile_blocks`).
unsafe fn block_entered(block: fujimod_emulator_cpu::Block, data: *mut c_void) {
    let b = unsafe { &*data.cast::<Binding>() };
    let Some(cpus) = b.cpus.upgrade() else {
        return;
    };
    let _callback_sample = callback_service_sample(b, &cpus, callback_timing::CallbackKind::Block);
    let core = b.core;
    let mut phases = callback_timing::PhaseCapture::new(b.callback_service_time.as_ref(), core);
    let result = (|| {
        let cpu = &*cpus[core];
        let mut s = b.state.borrow_mut();
        if let Some(blocks) = s.blocks[core].as_mut() {
            blocks.block_callbacks += 1;
        }
        let pc = block.address;
        let bytes = block.bytes & 0x3fff_ffff;
        // The block before this one ran whole.
        phases.span(callback_timing::BlockPhase::Settle, || {
            s.settle_block(core, None)
        })?;
        let room = s.blocks[core].as_ref().map_or(0, |blocks| blocks.room);
        if room == 0 {
            // The engine's counter stops before the observer of the first
            // entry beyond the budget.
            cpu.stop()?;
            return Ok(());
        }
        phases.span(callback_timing::BlockPhase::Due, || s.due(&cpus))?;
        if s.decoders.pending() {
            cpu.stop()?;
            return Ok(());
        }
        let entered = phases.span(callback_timing::BlockPhase::EnterCode, || {
            s.enter_code(cpu, core, pc, bytes)
        })?;
        if entered {
            return Ok(());
        }
        let was_settled = s.settled();
        if !was_settled {
            s.settled.full += 1;
            let pushed = phases.span(callback_timing::BlockPhase::SettlePins, || {
                s.push_pins(&cpus)
            })?;
            if pushed {
                return cpu.stop();
            }
            if s.settled.pass {
                // A fixed-point push can establish the window before the
                // first instruction, avoiding a one-entry translation.
                s.refresh_processors()?;
                s.settle_after_pin_push(core)?;
            }
        }
        // A shortened translation can return here before any instruction
        // executes. Reuse the fixed point established above if it still holds.
        let settled = was_settled || s.settled();
        let scan = phases.span(callback_timing::BlockPhase::Scan, || {
            let mut buffer = Vec::new();
            let code = s.block_code(cpu, core, pc, bytes as usize, &mut buffer)?;
            Ok::<_, String>(
                match s.blocks[core]
                    .as_ref()
                    .and_then(|blocks| blocks.scans.get(pc, code))
                {
                    Some(scan) => scan,
                    None => {
                        let scan = mprofile_blocks::scan(code)?;
                        let kept = mprofile_blocks::ScanCache::key(code);
                        if let (Some(kept), Some(blocks)) = (kept, s.blocks[core].as_mut()) {
                            blocks.scans.put(pc, kept, scan);
                        }
                        scan
                    }
                },
            )
        })?;
        let (entries, last) = (scan.entries, scan.last);
        // A `bx lr` that ends the admission is an ordinary branch when LR is
        // not an exception return value now and the block leaves LR alone:
        // the controller would let it execute. BX ends its block.
        let unit = if scan.returns_through_lr
            && scan.unit + 1 == entries
            && scalar(
                cpu,
                Register::Arm32(fujimod_emulator_cpu::arm::Register::R(14)),
            )? < 0xffff_ffe0
        {
            entries
        } else {
            scan.unit
        };
        let (window_room, scheduler_room) = phases
            .span(callback_timing::BlockPhase::WindowRoom, || {
                s.admission_room(core, room, settled)
            })?;
        let limit = unit.min(window_room);
        if limit == 0 {
            // No entry fits before the run window ends or the peer's turn.
            cpu.stop()?;
            return Ok(());
        }
        if limit < entries {
            let reason = if !settled {
                0
            } else if limit == unit {
                1
            } else if limit == room {
                2
            } else if scheduler_room == Some(limit) {
                3
            } else {
                4
            };
            if let Some(blocks) = s.blocks[core].as_mut() {
                blocks.shortened += 1;
                blocks.shortened_by[reason] += 1;
            }
            return cpu.retry_block(limit as u32);
        }
        // From here on, once per entry, in the instruction observer's order.
        let verify = settled && s.settled.verifies();
        if was_settled {
            s.settled.skips += 1;
            if verify {
                s.verify_settled(&cpus, true)?;
            }
        }
        if s.error.is_some()
            || (!settled && s.scheduler_room(core) == 0)
            || !s.code_run.is_running(core)
        {
            cpu.stop()?;
            return Ok(());
        }
        // This entry reaches the controller: the engine's counter would have
        // counted it.
        let blocks = s.blocks[core]
            .as_mut()
            .ok_or("block execution without its state")?;
        blocks.room -= 1;
        blocks.observed += 1;
        let fetched = s.code_shadow[core]
            .as_ref()
            .and_then(|shadow| shadow.fetch(pc));
        let idle = settled && s.settled.idle == Some(core);
        let p = s.mprofile[core]
            .as_mut()
            .ok_or("block execution without an M-profile controller")?;
        let (entry, ready, in_thread_mode, stopped, alias_write) =
            phases.span(callback_timing::BlockPhase::Controller, || {
                let mut p = p.lock();
                let entry = p.before(cpu, pc, fetched, idle)?;
                let ready = p.ready();
                let in_thread_mode = p.in_thread_mode();
                let stopped = p.take_stopped();
                let alias_write = p.take_alias_write();
                Ok::<_, String>((entry, ready, in_thread_mode, stopped, alias_write))
            })?;
        // An exclusive instruction stops the engine as a scheduling boundary;
        // other emulated instructions only move the PC.
        if alias_write {
            s.code_run = RunCode::Unknown;
        }
        phases.span(callback_timing::BlockPhase::SyncStores, || {
            s.sync_mprofile_fast_stores(cpu, core)
        })?;
        let execute = matches!(entry, mprofile::Entry::Execute);
        if !execute {
            s.settled.clear();
            s.blocks[core].as_mut().unwrap().poll = None;
        }
        match entry {
            mprofile::Entry::Redirect => {
                // The controller entered an exception: resume at its PC.
                s.blocks[core].as_mut().unwrap().resume = true;
                return cpu.stop();
            }
            mprofile::Entry::Emulated => (),
            mprofile::Entry::Wait => s.waiting[core] = true,
            mprofile::Entry::Execute => (),
        }
        phases.span(callback_timing::BlockPhase::Arms, || {
            if settled && execute {
                if verify {
                    s.verify_settled(&cpus, false)?;
                    s.verify_idle(core, idle)?;
                }
            } else {
                s.refresh_processors()?;
                if execute {
                    s.arm_settled()?;
                    if s.settled.armed && !ready {
                        s.settled.idle = Some(core);
                    }
                }
            }
            Ok::<_, String>(())
        })?;
        if !execute {
            // The controller performed the instruction (or waits after it):
            // one entry, and the engine continues at the PC it left.
            s.account(core, 1)?;
            s.instructions[core] = s.instructions[core]
                .checked_add(1)
                .ok_or("instruction counter overflow")?;
            if matches!(entry, mprofile::Entry::Emulated) && !stopped {
                s.blocks[core].as_mut().unwrap().resume = true;
            }
            return cpu.stop();
        }
        // The translated guard admits subsequent eligible blocks on this
        // checked page in Thread Mode. Handler Mode keeps inline disarmed so
        // EXC_RETURN reaches the controller via `block_entered`.
        let inline = in_thread_mode
            && s.blocks[core]
                .as_ref()
                .is_some_and(|blocks| blocks.fast_stores)
            && settled
            && s.settled.armed
            && !ready
            && fetched.is_some()
            && s.code_run.is_running(core);
        // Admit the block: its first entry is already debited. A block with a
        // multi-access load cannot be admitted at all: a later access that
        // restarts the translation would replay the earlier one, and a
        // replayed device read is not idempotent (`io_readx` serviced it
        // already). The classifier refuses those encodings; this keeps the
        // guarantee if one is reached through a different path.
        let blocks = s.blocks[core].as_mut().unwrap();
        blocks.room -= entries - 1;
        blocks.pending = Some((pc, bytes, entries, pc + last));
        if inline {
            // The first entry on a page in this slice passes through
            // enter_code above. The guard can now admit later blocks there
            // within this window, never past an unserviced device deadline.
            blocks.inline.arm(pc, window_room - entries);
        }
        Ok::<(), String>(())
    })();
    if let Err(e) = result {
        b.state.borrow_mut().fail(e);
        let _ = cpus[core].stop();
    }
}
fn notify_memory(
    cpus: &[Rc<dyn Cpu>],
    profiles: &[Option<mprofile::ProfileSlot>],
    domain: &fujimod_emulator_cpu::exclusive::Shared,
    writer: usize,
    address: u64,
    size: usize,
) -> Result<(), String> {
    if size == 0 || cpus[writer].reports_exclusive_writes() {
        return Ok(());
    }
    let physical = if let Some(p) = &profiles[writer] {
        // Peripheral writes are not writes to the shared RAM reservation domain.
        let Ok(address) = p.lock().physical(address, size) else {
            return Ok(());
        };
        address
    } else {
        address
    };
    domain
        .lock()
        .map_err(|_| "exclusive monitors poisoned")?
        .written(Some((physical, size)))
}
unsafe fn written(
    _: fujimod_emulator_cpu::Access,
    address: u64,
    size: i32,
    value: i64,
    data: *mut c_void,
) {
    let b = unsafe { &*data.cast::<Binding>() };
    let Some(cpus) = b.cpus.upgrade() else {
        return;
    };
    if b.stores_clear_reservations_only.get()
        && !b
            .state
            .borrow()
            .exclusive
            .lock()
            .is_ok_and(|monitors| monitors.active())
    {
        return;
    }
    let _callback_sample = callback_service_sample(b, &cpus, callback_timing::CallbackKind::Store);
    let diagnostic_m4;
    let mut observed_reasons = 0u8;
    let mut classification_finished = false;
    let result = {
        let mut state = b.state.borrow_mut();
        diagnostic_m4 = cpus[b.core].model() == fujimod_emulator_cpu::Model::CortexM4
            && state
                .store_observer
                .as_ref()
                .is_some_and(|counters| counters.get(b.core).is_some());
        if diagnostic_m4 {
            if let Some(counters) = state
                .store_observer
                .as_mut()
                .and_then(|counters| counters.get_mut(b.core))
            {
                counters.callbacks_total = counters.callbacks_total.saturating_add(1);
            }
            let reservation_live = state
                .exclusive
                .lock()
                .is_ok_and(|monitors| monitors.active());
            if reservation_live {
                state.observe_store_reason(b.core, StoreObserverReason::LiveExclusiveReservation);
                observed_reasons = observed_reasons.saturating_add(1);
            }
        }
        if let Some(blocks) = state.blocks[b.core].as_mut() {
            blocks.store_callbacks += 1;
        }
        usize::try_from(size)
            .map_err(|_| "invalid memory-store width".into())
            .and_then(|size| {
                // Block execution. While the hook sees every store, a hooked
                // store is the last instruction of its block. Once it sees
                // only watched pages, a hooked store may be inside a block:
                // have the engine redo it as a block of its own, and do this
                // hook's work then. The restart accounts the entered prefix.
                if let Some(blocks) = state.blocks[b.core].as_ref().filter(|b| b.fast_stores) {
                    let cpu = &*cpus[b.core];
                    if let Some((start, bytes, _)) = blocks.inline.charged_block() {
                        let pc = scalar(cpu, Register::Pc)? & !1;
                        let remaining = (start + u64::from(bytes))
                            .checked_sub(pc)
                            .ok_or("watched store outside its charged Thumb block")?;
                        let terminal = match remaining {
                            2 => true,
                            4 => {
                                let mut buffer = Vec::new();
                                let code = state.block_code(cpu, b.core, pc, 4, &mut buffer)?;
                                mprofile_blocks::count_entries(code)? == 1
                            }
                            _ => false,
                        };
                        if !terminal {
                            if diagnostic_m4 {
                                state.observe_store_reason(
                                    b.core,
                                    StoreObserverReason::RestartAttempt,
                                );
                                observed_reasons = observed_reasons.saturating_add(1);
                                state.finish_store_observation(b.core, observed_reasons, false);
                                classification_finished = true;
                            }
                            return cpu.request_restart();
                        }
                    } else if let Some((_, _, _, last)) = blocks.pending
                        && scalar(cpu, Register::Pc)? & !1 != last
                    {
                        if diagnostic_m4 {
                            state.observe_store_reason(b.core, StoreObserverReason::RestartAttempt);
                            observed_reasons = observed_reasons.saturating_add(1);
                            state.finish_store_observation(b.core, observed_reasons, false);
                            classification_finished = true;
                        }
                        return cpu.request_restart();
                    }
                }
                state.settle_block(b.core, None)?;
                // A store this hook sees ends a poll loop candidate.
                if let Some(blocks) = state.blocks[b.core].as_mut() {
                    blocks.poll = None;
                }
                state.polls.last[b.core] = None;
                let address = cpus[b.core].store_hook_address(address)?;
                // A store to RAM a held peer spins on walks that peer again.
                let ram = match &state.mprofile[b.core] {
                    Some(profile) => profile.lock().physical(address, size).ok(),
                    None => Some(address),
                };
                if let Some(ram) = ram {
                    state.spin_store(&cpus, b.core, ram, size)?;
                }
                let explicit_write_watch_overlap = state.memory.watching_writes()
                    && write_watch::observe_store(
                        &state,
                        &*cpus[b.core],
                        b.core,
                        address,
                        size,
                        value,
                    );
                if diagnostic_m4 && explicit_write_watch_overlap {
                    state.observe_store_reason(
                        b.core,
                        StoreObserverReason::ExplicitWriteWatchOverlap,
                    );
                    observed_reasons = observed_reasons.saturating_add(1);
                }
                let mprofile_alias_write = state.mprofile[b.core]
                    .as_ref()
                    .is_some_and(|p| p.lock().writes_an_alias(address, size));
                if mprofile_alias_write {
                    if diagnostic_m4 {
                        state.observe_store_reason(b.core, StoreObserverReason::MProfileAliasWrite);
                        observed_reasons = observed_reasons.saturating_add(1);
                    }
                    state.code_run = RunCode::Unknown;
                }
                let code_shadow_active = state.code_shadow[b.core].is_some();
                if diagnostic_m4
                    && code_shadow_active
                    && let Some(counters) = state
                        .store_observer
                        .as_mut()
                        .and_then(|counters| counters.get_mut(b.core))
                {
                    counters.code_shadow_store_checks =
                        counters.code_shadow_store_checks.saturating_add(1);
                }
                if let Some(shadow) = state.code_shadow[b.core].as_mut() {
                    shadow.stored(&*cpus[b.core], address, size);
                }
                let mut result = notify_memory(
                    &cpus,
                    &state.mprofile,
                    &state.exclusive,
                    b.core,
                    address,
                    size,
                );
                if result.is_ok()
                    && state.blocks[b.core]
                        .as_ref()
                        .is_some_and(|blocks| blocks.active && !blocks.fast_stores)
                {
                    result = state.sync_mprofile_fast_stores(&*cpus[b.core], b.core);
                }
                if diagnostic_m4 {
                    state.finish_store_observation(b.core, observed_reasons, true);
                    classification_finished = true;
                }
                result
            })
    };
    if let Err(e) = result {
        if diagnostic_m4 && !classification_finished {
            let mut state = b.state.borrow_mut();
            state.fail_store_observation_before_classification(b.core);
            state.finish_store_observation(b.core, observed_reasons, false);
        }
        b.state.borrow_mut().fail(e);
        let _ = cpus[b.core].stop();
    }
}
unsafe fn access(data: *mut c_void, offset: u64, size: u32, value: Option<u64>) -> u64 {
    let b = unsafe { &*data.cast::<Binding>() };
    let Some(cpus) = b.cpus.upgrade() else {
        return 0;
    };
    let _callback_sample = callback_service_sample(b, &cpus, callback_timing::CallbackKind::Mmio);
    let result = (|| {
        let address = b.base.checked_add(offset).ok_or("MMIO address overflow")?;
        let size = u8::try_from(size).map_err(|_| "MMIO width overflow")?;
        if let Some(count) = b.mmio_callback_counts.borrow_mut().get_mut(b.core) {
            *count = count.saturating_add(1);
        }
        let mut state = b.state.borrow_mut();
        if let Some(blocks) = state.blocks[b.core].as_mut() {
            blocks.mmio_callbacks += 1;
        }
        let result = state.access(&cpus, b, address, size, value);
        // Reads a poll loop fast-forward left out count as serviced.
        let skipped = std::mem::take(&mut state.polls.skipped_reads)
            + state.blocks[b.core]
                .as_mut()
                .map_or(0, |blocks| std::mem::take(&mut blocks.skipped_reads));
        if skipped != 0
            && let Some(count) = b.mmio_callback_counts.borrow_mut().get_mut(b.core)
        {
            *count = count.saturating_add(skipped);
        }
        result
    })();
    match result {
        Ok(v) => v,
        Err(e) => {
            b.state.borrow_mut().fail(e);
            let _ = cpus[b.core].stop();
            0
        }
    }
}
unsafe fn project_device_read(
    offset: u64,
    size: u32,
    at: u64,
    data: *mut c_void,
) -> Option<fujimod_emulator_cpu::ProjectedDeviceRead> {
    let binding = unsafe { &*data.cast::<Binding>() };
    let address = binding.base.checked_add(offset)?;
    let mut state = binding.state.try_borrow_mut().ok()?;
    let event = state.timeline.next_event().map(|event| event.at);
    if at < state.timeline.now()
        || event.is_some_and(|event| event <= at)
        || state
            .interrupts
            .as_ref()
            .is_some_and(|gic| gic.owns_address(address))
        || state.host_pause.get()
        || state.error.is_some()
    {
        return None;
    }
    if !board_loop_window(&state) {
        return None;
    }
    let size = u8::try_from(size).ok()?;
    let in_domain = state
        .domain
        .as_ref()
        .is_some_and(|domain| domain.owns(address, size));
    let (read, domain) = if in_domain {
        let domain = state.domain.as_mut()?;
        (domain.project_read(address, size, at)?, true)
    } else {
        let State { bus, deadlines, .. } = &mut *state;
        (bus.project_read(address, size, at, deadlines)?, false)
    };
    let before = read.valid_before.min(event.unwrap_or(u64::MAX));
    count_projected_reads(binding, 1);
    Some(fujimod_emulator_cpu::ProjectedDeviceRead {
        value: read.value,
        window: (before > at).then_some(fujimod_emulator_cpu::ProjectedDeviceWindow {
            before,
            countdown_expiry: read
                .model_validity
                .and_then(|validity| validity.countdown_expiry),
            source: read.device | if domain { DOMAIN_SOURCE } else { 0 },
            account: account_projected_reads,
            generation: None,
        }),
    })
}
fn count_projected_reads(binding: &Binding, reads: u64) {
    if let Some(count) = binding
        .mmio_callback_counts
        .borrow_mut()
        .get_mut(binding.core)
    {
        *count = count.saturating_add(reads);
    }
}
unsafe fn account_projected_reads(source: usize, reads: u64, data: *mut c_void) {
    let binding = unsafe { &*data.cast::<Binding>() };
    let mut state = binding.state.borrow_mut();
    if source & DOMAIN_SOURCE != 0 {
        if let Some(domain) = state.domain.as_mut() {
            domain.remember_quiet_reads(source & !DOMAIN_SOURCE, reads);
        }
    } else {
        state.bus.remember_quiet_reads(source, reads);
    }
    drop(state);
    count_projected_reads(binding, reads);
}
unsafe fn read(offset: u64, size: u32, data: *mut c_void) -> u64 {
    unsafe { access(data, offset, size, None) }
}
// The async owner pump parks every peer before dispatching this callback.
// Sensitive CPU memory operations retire only after it returns.
unsafe fn synchronization_barrier(_: *mut c_void) {}
unsafe fn write(offset: u64, size: u32, value: u64, data: *mut c_void) {
    unsafe {
        access(data, offset, size, Some(value));
    }
}

/// The fewest ticks a parallel window runs before it ends at the next device
/// event.
const WINDOW_EVENT_END_MIN: u64 = 20_000;
