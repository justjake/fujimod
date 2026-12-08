//! Native owner-thread proxy for one Unicorn processor.
//!
//! Unicorn and its `Rc` callback graph are created
//! and destroyed on the dedicated processor thread. The proxy stays on its
//! board thread and services guest callbacks there through synchronous RPC.
#![cfg(not(target_os = "emscripten"))]

use crate::Library;
use crate::memory::SharedMemory;
use crate::{aprofile, rprofile::core};
use fujimod_emulator_cpu::domain::{
    DomainAnchor, DomainReport, DomainService, DomainWait, DomainWake, DomainWindow,
};
use fujimod_emulator_cpu::*;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};
#[path = "rprofile/worker/durable.rs"]
mod durable;

const SCR_EL3: Register = Register::Arm64System(arm::SystemRegister::from_encoding(0xf088));

/// Inputs needed to construct one native R-profile processor on its owner
/// thread.
pub struct Config {
    pub translation_cache_size_bytes: u32,
    pub options: core::Options,
    pub memory: SharedMemory,
}

/// Owner-thread CPU proxy. This value is intentionally thread-affine because
/// it holds callback pointers into the board and pumps them on its creator.
pub struct CpuWorker {
    #[cfg(test)]
    rpc_calls: Cell<usize>,
    // Host diagnostics stay outside the emulated CPU and its snapshots.
    rpc_counts: [Cell<u64>; WorkerRpcCounter::COUNT],
    callback_events: Cell<u64>,
    callback_counts: [Cell<u64>; WorkerCallbackCounter::COUNT],
    commands: Sender<Message>,
    events: RefCell<Receiver<Event>>,
    worker: RefCell<Option<JoinHandle<()>>>,
    identity: Identity,
    model: Model,
    owner_accounting: bool,
    mprofile_batch: Cell<Option<MProfileBatchCallback>>,
    external_mprofile: bool,
    external_aprofile: bool,
    counted_aprofile: bool,
    external_store_gate: RefCell<Option<(Option<exclusive::Shared>, bool)>>,
    /// A device domain adopted onto this worker's thread.
    domain_adopted: Cell<bool>,
    domain_response: Receiver<DomainResponse>,
    /// Effects and position the adopted domain reported, until the owner takes
    /// them.
    domain_report: RefCell<Option<DomainReport>>,
    /// Where the adopted domain should place its clock at the next callback.
    domain_anchor: Cell<Option<DomainAnchor>>,
    reports_worker_writes: bool,
    external_instruction_grants: bool,
    supports_projected_device_reads: bool,
    instruction_grant_hint: Option<NonZeroU64>,
    run_exit: Option<Arc<RunExitSignal>>,
    board_exclusives: bool,
    pending_interrupts: Option<Arc<InterruptPins>>,
    execution_policy: Cell<ExecutionPolicy>,
    features: Features,
    thumb_accounting: Option<NonNull<ThumbBlockAccounting>>,
    thumb_recovery: Option<NonNull<ThumbBlockRecoveryAccounting>>,
    translation_callback: Cell<Option<usize>>,
    /// Context of the installed code-store observer, kept while it is
    /// installed: the engine holds its address until the observer is removed.
    memory: SharedMemory,
    pause_requested: Arc<AtomicU32>,
    callbacks: RefCell<BTreeMap<usize, CallbackEntry>>,
    hooks: RefCell<BTreeMap<usize, RemoteHook>>,
    next_callback: Cell<usize>,
    next_run: Cell<u64>,
    running: Cell<bool>,
    ordered_run: Cell<bool>,
    retried_block: Cell<bool>,
    active_run: Cell<Option<RunToken>>,
    stopped_progress: Cell<Option<u64>>,
    stopped_idle: Cell<u64>,
    stopped_pc: Cell<Option<u64>>,
    stopped_pstate: Cell<Option<u64>>,
    stopped_scr_el3: Cell<Option<u64>>,
    loop_window: Cell<Option<bool>>,
    exclusive_store_yield: Cell<bool>,
    sole_window_processor: Cell<Option<bool>>,
    device_read_anchor: Cell<Option<Option<DeviceReadAnchor>>>,
    next_clock: Cell<Option<Clock>>,
    pending_callback: RefCell<
        Option<(
            u64,
            usize,
            CallbackCall,
            Option<u64>,
            Option<u64>,
            Option<u64>,
        )>,
    >,
    run_result: RefCell<Option<Result<Exit, ExecutionError>>>,
    callback_depth: Cell<u32>,
    deferred_instruction_limit: Cell<Option<u64>>,
    _owner: PhantomData<Rc<()>>,
}

struct RemoteHook {
    remote: HookId,
    callback: usize,
}

/// The code-store observer as the engine thread needs it: the callback and the
/// owner's user pointer, which is all `crate::code_store` reads.
#[derive(Clone, Copy)]
struct CodeStoreContext {
    callback: unsafe fn(*mut c_void, u64, usize),
    data: *mut c_void,
}
unsafe impl Send for CodeStoreContext {}

enum CallbackEntry {
    Mmio(Mmio),
    Hook(Hook),
    Translation(TranslationHooks),
}

struct RemoteSnapshot {
    owner: Identity,
    token: u64,
    commands: Sender<Message>,
}
impl Snapshot for RemoteSnapshot {
    fn owner(&self) -> Identity {
        self.owner
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn export(&self) -> Result<Vec<u8>, String> {
        self.export_bytes()
    }
}
impl Drop for RemoteSnapshot {
    fn drop(&mut self) {
        let _ = self.commands.send(Message::ReleaseSnapshot(self.token));
    }
}

/// Start a dedicated owner thread and construct the Unicorn-backed Core there.
pub fn spawn(core_index: usize, config: Config) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::Rprofile(config.options),
        config.translation_cache_size_bytes,
        config.memory,
    )
}

#[cfg(test)]
pub fn spawn_armv7a(
    core_index: usize,
    translation_cache_size_bytes: u32,
    memory: SharedMemory,
) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::Armv7a,
        translation_cache_size_bytes,
        memory,
    )
}

pub fn spawn_aprofile(
    core_index: usize,
    translation_cache_size_bytes: u32,
    memory: SharedMemory,
) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::Aprofile {
            board_exclusives: false,
            window: None,
        },
        translation_cache_size_bytes,
        memory,
    )
}

pub fn spawn_board_aprofile(
    core_index: usize,
    translation_cache_size_bytes: u32,
    memory: SharedMemory,
) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::Aprofile {
            board_exclusives: true,
            window: None,
        },
        translation_cache_size_bytes,
        memory,
    )
}

pub fn spawn_window_aprofile(
    core_index: usize,
    cache_bytes: u32,
    memory: SharedMemory,
    tracker: fujimod_emulator_cpu::code::CodeTracker,
) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::Aprofile {
            board_exclusives: true,
            window: Some((tracker, Arc::default())),
        },
        cache_bytes,
        memory,
    )
}

/// A board that provides its own mixed-width instruction accounting can
/// retain that accounting while moving the native M-profile CPU to a worker.
pub fn spawn_mprofile(
    core_index: usize,
    translation_cache_size_bytes: u32,
    owner_accounting: bool,
) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::Mprofile { owner_accounting },
        translation_cache_size_bytes,
        SharedMemory::default(),
    )
}

/// Start an M-profile backend that must be constructed and run on a single
/// host thread. Its architectural observations use the same owner protocol.
pub fn spawn_mprofile_backend(
    core_index: usize,
    create: impl FnOnce() -> Result<Box<dyn Cpu>, String> + Send + 'static,
) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::MprofileBackend(Box::new(create)),
        0,
        SharedMemory::default(),
    )
}

/// Start a windowed A-profile backend on a dedicated worker thread.
pub fn spawn_external_window_aprofile(
    core_index: usize,
    memory: SharedMemory,
    create: impl FnOnce(Arc<InterruptPins>, Arc<AtomicU32>) -> Result<Box<dyn Cpu>, String>
    + Send
    + 'static,
) -> Result<CpuWorker, String> {
    spawn_external_window_aprofile_for_model(core_index, Model::ArmV8A, memory, create)
}

/// Start a windowed A-profile backend for a specific model on a dedicated worker thread.
pub fn spawn_external_window_aprofile_for_model(
    core_index: usize,
    model: Model,
    memory: SharedMemory,
    create: impl FnOnce(Arc<InterruptPins>, Arc<AtomicU32>) -> Result<Box<dyn Cpu>, String>
    + Send
    + 'static,
) -> Result<CpuWorker, String> {
    spawn_engine(
        core_index,
        EngineConfig::ExternalAprofile {
            model,
            create: Box::new(create),
            pins: Arc::default(),
        },
        0,
        memory,
    )
}

type AprofileBackend =
    dyn FnOnce(Arc<InterruptPins>, Arc<AtomicU32>) -> Result<Box<dyn Cpu>, String> + Send;

enum EngineConfig {
    ExternalAprofile {
        model: Model,
        create: Box<AprofileBackend>,
        pins: Arc<InterruptPins>,
    },
    MprofileBackend(Box<dyn FnOnce() -> Result<Box<dyn Cpu>, String> + Send>),
    Rprofile(core::Options),
    /// An A32 core without block accounting, for tests that need a 32-bit
    /// worker with only the code-store observer installed.
    #[cfg(test)]
    Armv7a,
    Aprofile {
        board_exclusives: bool,
        window: Option<(fujimod_emulator_cpu::code::CodeTracker, Arc<InterruptPins>)>,
    },
    Mprofile {
        owner_accounting: bool,
    },
}

enum Engine {
    External(Box<dyn Cpu>),
    #[cfg(test)]
    Raw(Box<crate::Core>),
    Rprofile(core::Core),
    Aprofile(aprofile::Core),
    Mprofile {
        raw: Box<crate::Core>,
        owner_accounting: bool,
    },
}

impl Engine {
    fn cpu(&self) -> &dyn Cpu {
        match self {
            Self::External(cpu) => &**cpu,
            #[cfg(test)]
            Self::Raw(cpu) => cpu.as_ref(),
            Self::Rprofile(cpu) => cpu,
            Self::Aprofile(cpu) => cpu,
            Self::Mprofile { raw, .. } => raw.as_ref(),
        }
    }

    fn callback_parked(&self, parked: bool) -> Result<(), String> {
        match self {
            #[cfg(test)]
            Self::Raw(_) => Ok(()),
            Self::Rprofile(cpu) => cpu.owner_callback_parked(parked),
            Self::Aprofile(cpu) => cpu.owner_callback_parked(parked),
            Self::Mprofile { .. } | Self::External(_) => Ok(()),
        }
    }

    fn progress(&self) -> Option<u64> {
        match self {
            Self::Mprofile {
                raw,
                owner_accounting: false,
            } => raw.instruction_counter().ok(),
            Self::Mprofile { .. } => None,
            _ => self.cpu().instruction_progress(),
        }
    }

    fn run(&self, request: Run) -> Result<Exit, ExecutionError> {
        if let Self::Mprofile {
            raw,
            owner_accounting: false,
        } = self
        {
            raw.reset_instruction_counter()?;
        }
        self.cpu().run(request)
    }
}

struct Ready {
    domain_response: Receiver<DomainResponse>,
    reports_worker_writes: bool,
    instruction_grants: bool,
    supports_projected_device_reads: bool,
    instruction_grant_hint: Option<NonZeroU64>,
    run_exit: Option<Arc<RunExitSignal>>,
    identity: Identity,
    features: Features,
    pause_requested: Arc<AtomicU32>,
    thumb_accounting: Option<usize>,
    thumb_recovery: Option<usize>,
}

fn spawn_engine(
    core_index: usize,
    config: EngineConfig,
    cache_bytes: u32,
    memory: SharedMemory,
) -> Result<CpuWorker, String> {
    let model = match &config {
        EngineConfig::Rprofile(_) => Model::CortexR5F,
        #[cfg(test)]
        EngineConfig::Armv7a => Model::CortexA7,
        EngineConfig::Aprofile { .. } => Model::ArmV8A,
        EngineConfig::ExternalAprofile { model, .. } => *model,
        EngineConfig::Mprofile { .. } | EngineConfig::MprofileBackend(_) => Model::CortexM4,
    };
    let owner_accounting = matches!(
        config,
        EngineConfig::Mprofile {
            owner_accounting: true
        }
    );
    let external_aprofile = matches!(config, EngineConfig::ExternalAprofile { .. });
    let counted_aprofile = matches!(config, EngineConfig::Aprofile { .. });
    let board_exclusives = external_aprofile
        || matches!(
            config,
            EngineConfig::Aprofile {
                board_exclusives: true,
                ..
            }
        );
    let external_mprofile = matches!(config, EngineConfig::MprofileBackend(_));
    let pending_interrupts = match &config {
        EngineConfig::Aprofile {
            window: Some((_, pins)),
            ..
        }
        | EngineConfig::ExternalAprofile { pins, .. } => Some(pins.clone()),
        _ => None,
    };
    let worker_memory = memory.clone();
    let (commands, command_rx) = mpsc::channel();
    let (event_tx, events) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let worker = thread::Builder::new()
        // Linux keeps 15 bytes of a thread name; this fits every model.
        .name(format!("cpu{core_index}-{model:?}"))
        .spawn(move || {
            serve(
                config,
                model,
                cache_bytes,
                worker_memory,
                command_rx,
                event_tx,
                ready_tx,
            )
        })
        .map_err(|error| format!("start Unicorn CPU worker: {error}"))?;
    let ready = match ready_rx.recv() {
        Ok(ready) => ready,
        Err(_) => {
            let _ = worker.join();
            return Err("Unicorn CPU worker disconnected during construction".into());
        }
    };
    match ready {
        Ok(ready) => {
            let mut features = ready.features;
            features.asynchronous_runs = true;
            if model == Model::CortexM4 && !external_mprofile {
                features.instruction_progress = !owner_accounting;
            }
            Ok(CpuWorker {
                #[cfg(test)]
                rpc_calls: Cell::new(0),
                rpc_counts: std::array::from_fn(|_| Cell::new(0)),
                callback_events: Cell::new(0),
                callback_counts: std::array::from_fn(|_| Cell::new(0)),
                commands,
                events: RefCell::new(events),
                worker: RefCell::new(Some(worker)),
                identity: ready.identity,
                model,
                owner_accounting,
                mprofile_batch: Cell::new(None),
                external_mprofile,
                external_aprofile,
                counted_aprofile,
                external_store_gate: RefCell::new(None),
                domain_adopted: Cell::new(false),
                domain_response: ready.domain_response,
                domain_report: RefCell::new(None),
                domain_anchor: Cell::new(None),
                reports_worker_writes: ready.reports_worker_writes,
                external_instruction_grants: ready.instruction_grants,
                supports_projected_device_reads: ready.supports_projected_device_reads,
                instruction_grant_hint: ready.instruction_grant_hint,
                run_exit: ready.run_exit,
                board_exclusives,
                pending_interrupts,
                execution_policy: Cell::new(ExecutionPolicy::Exact),
                features,
                memory,
                pause_requested: ready.pause_requested,
                thumb_accounting: ready
                    .thumb_accounting
                    .and_then(|p| NonNull::new(p as *mut _)),
                thumb_recovery: ready.thumb_recovery.and_then(|p| NonNull::new(p as *mut _)),
                translation_callback: Cell::new(None),
                callbacks: RefCell::new(BTreeMap::new()),
                hooks: RefCell::new(BTreeMap::new()),
                next_callback: Cell::new(1),
                next_run: Cell::new(1),
                running: Cell::new(false),
                ordered_run: Cell::new(false),
                retried_block: Cell::new(false),
                active_run: Cell::new(None),
                stopped_progress: Cell::new(None),
                stopped_idle: Cell::new(0),
                stopped_pc: Cell::new(None),
                stopped_pstate: Cell::new(None),
                stopped_scr_el3: Cell::new(None),
                loop_window: Cell::new(Some(false)),
                exclusive_store_yield: Cell::new(false),
                sole_window_processor: Cell::new(None),
                device_read_anchor: Cell::new(None),
                next_clock: Cell::new(None),
                pending_callback: RefCell::new(None),
                run_result: RefCell::new(None),
                callback_depth: Cell::new(0),
                deferred_instruction_limit: Cell::new(None),
                _owner: PhantomData,
            })
        }
        Err(error) => {
            let _ = worker.join();
            Err(error)
        }
    }
}

type DomainResponse = (Result<Box<dyn Any + Send>, String>, DomainReport);

enum Message {
    Request {
        operation: Operation,
        reply: Sender<Result<Value, String>>,
    },
    Run {
        id: u64,
        request: Run,
        mode: RunMode,
        clock: Option<Clock>,
        domain_anchor: Option<DomainAnchor>,
    },
    CallbackResponse {
        id: u64,
        result: CallbackResult,
        tighten: Option<u64>,
        domain: Option<DomainAnchor>,
        applied: Option<Sender<Result<(), String>>>,
    },
    AdoptDomain {
        service: Box<dyn DomainService>,
        windows: Vec<DomainWindow>,
        core: usize,
        anchor: Option<DomainAnchor>,
        reply: Sender<Result<(), String>>,
    },
    Domain(Box<dyn Any + Send>),
    DomainNotice(Box<dyn Any + Send>),
    ReleaseSnapshot(u64),
    SetRunWakeup(RunWakeup),
    Shutdown,
}

enum RunMode {
    Plain,
    Bounded(RunTurn),
    Coordinated(Arc<RunStart>),
    MProfileOwner,
    MProfileLocal(Arc<dyn LocalMProfile>),
}

enum Event {
    Callback {
        id: u64,
        callback: usize,
        call: CallbackCall,
        progress: Option<u64>,
        idle: u64,
        pc: Option<u64>,
        pstate: Option<u64>,
        domain: DomainReport,
    },
    RunComplete {
        id: u64,
        result: Result<Exit, ExecutionError>,
        progress: Option<u64>,
        idle: u64,
        pc: Option<u64>,
        pstate: Option<u64>,
        domain: DomainReport,
        scr_el3: Option<u64>,
    },
}

enum CallbackCall {
    MProfile(MProfileObservation),
    MmioRead {
        offset: u64,
        size: u32,
    },
    MmioWrite {
        offset: u64,
        size: u32,
        value: u64,
    },
    Instruction {
        address: u64,
        size: u32,
    },
    Block(Block),
    Exception(arm::Exception),
    Synchronization,
    Classify {
        address: u64,
        word: u32,
    },
    Restart(u64),
    Memory {
        access: Access,
        address: u64,
        size: i32,
        value: i64,
    },
    Fault {
        fault: Fault,
        address: u64,
        size: i32,
        value: i64,
    },
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum WorkerCallbackCounter {
    MmioRead,
    MmioWrite,
    Instruction,
    Block,
    Exception,
    Synchronization,
    Memory,
    Fault,
    Classify,
    Restart,
    MProfile,
}

impl WorkerCallbackCounter {
    const COUNT: usize = Self::MProfile as usize + 1;
    const ALL: [Self; Self::COUNT] = [
        Self::MmioRead,
        Self::MmioWrite,
        Self::Instruction,
        Self::Block,
        Self::Exception,
        Self::Synchronization,
        Self::Memory,
        Self::Fault,
        Self::Classify,
        Self::Restart,
        Self::MProfile,
    ];

    fn for_call(call: &CallbackCall) -> Self {
        match call {
            CallbackCall::MProfile(_) => Self::MProfile,
            CallbackCall::MmioRead { .. } => Self::MmioRead,
            CallbackCall::MmioWrite { .. } => Self::MmioWrite,
            CallbackCall::Instruction { .. } => Self::Instruction,
            CallbackCall::Block(_) => Self::Block,
            CallbackCall::Exception(_) => Self::Exception,
            CallbackCall::Synchronization => Self::Synchronization,
            CallbackCall::Classify { .. } => Self::Classify,
            CallbackCall::Restart(_) => Self::Restart,
            CallbackCall::Memory { .. } => Self::Memory,
            CallbackCall::Fault { .. } => Self::Fault,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::MmioRead => "worker_callback_mmio_read",
            Self::MmioWrite => "worker_callback_mmio_write",
            Self::Instruction => "worker_callback_instruction",
            Self::Block => "worker_callback_block",
            Self::Exception => "worker_callback_exception",
            Self::Synchronization => "worker_callback_synchronization",
            Self::Memory => "worker_callback_memory",
            Self::Fault => "worker_callback_fault",
            Self::Classify => "worker_callback_classify",
            Self::Restart => "worker_callback_restart",
            Self::MProfile => "worker_callback_mprofile",
        }
    }
}

enum CallbackResult {
    MProfile(Result<MProfileAction, ExecutionError>),
    Unit,
    U64(u64),
    Bool(bool),
    Translation(Translation),
    Error,
}

enum Operation {
    SetPollLoops(bool),
    SetLoopMode(loops::LoopMode),
    SetLoopWindow(bool),
    SetExclusiveStoreYield(bool),
    SetExecutionPolicy(ExecutionPolicy),
    CheckpointBackings,
    SetGuestClock(Clock),
    SetFastCounters(Option<FastCounters>),
    SetInterruptRegisterPort(Arc<dyn InterruptRegisterPort>),
    SetWindowEvents(Arc<events::WindowEvents>, usize),
    ReadRegister(Register, usize),
    WriteRegister(Register, Vec<u8>),
    Coprocessor(arm::Coprocessor, Option<u64>),
    ReadMemory(u64, usize),
    Translate(u64, Access),
    ReadVirtual(u64, Access, usize),
    WriteMemory(u64, Vec<u8>),
    MemoryWritten(u64, usize),
    BackingWritten(u64, usize, usize),
    MemoryRegions,
    MapBacking(u64, usize, u32, usize),
    MapPhysical(u64, u64, usize, u32, usize),
    ReplacePhysical(u64, u64, usize, u32, usize),
    MapZeroed(u64, usize, u32),
    MapMmio(
        u64,
        usize,
        usize,
        Vec<FastMmioRead>,
        Option<Arc<dyn SharedMmio>>,
    ),
    Unmap(u64, usize),
    Protect(u64, usize, u32),
    InvalidateCode(Option<(u64, u64)>),
    RevalidateCode,
    TightenInstructionLimit(u64),
    Progress,
    Stop,
    StopBeforeInstruction,
    RprofileIdentity(Option<u32>),
    SetInterrupt(Interrupt, bool),
    Snapshot(Option<u64>),
    Restore(u64),
    ExportSnapshot(u64),
    ImportSnapshot(Vec<u8>),
    InstallHooks(Vec<(usize, HookKind)>),
    RemoveHooks(Vec<(HookId, usize)>),
    ObserveBackings(Vec<BackingRange>),
    WatchStores(u64, u64),
    HookWatched(HookId, bool),
    PreciseStorePc(bool),
    BackingPointer(u64, usize),
    MemoryRestartBoundary(HookRange),
    TranslationHooks(Option<usize>),
    CodeStore(Option<CodeStoreContext>),
    RetryBlock(u32),
    Restart,
    StopOnEl3Transitions,
    ExitCounters,
    GateStoreHooks(Option<exclusive::Shared>),
    SetArmv7aAffinity(u32),
    SetArmv7aConfigurationBase(u32, u64),
    SetArmv7aOwnerExclusives(bool),
    SetArmv7aExclusiveContext(exclusive::Shared, exclusive::Owner),
    SelectArmv7aAffinityPolicy(ExecutionPolicy),
    SetWindowSoleProcessor(bool),
    SetDeviceReadAnchor(Option<DeviceReadAnchor>),
    ExceptionEntries,
    StartGuestProfile,
    GuestProfilePhase(GuestProfilePhase),
    WatchGuestEntries(Vec<u64>),
    TakeGuestEntrySamples,
    FinishGuestProfile,
    #[cfg(test)]
    CallbackContexts,
}

#[derive(Clone, Copy)]
#[repr(usize)]
enum WorkerRpcCounter {
    SetPollLoops,
    SetLoopMode,
    SetLoopWindow,
    SetExclusiveStoreYield,
    SetExecutionPolicy,
    CheckpointBackings,
    SetGuestClock,
    SetFastCounters,
    SetInterruptRegisterPort,
    ReadRegister,
    WriteRegister,
    Coprocessor,
    ReadMemory,
    Translate,
    ReadVirtual,
    WriteMemory,
    MemoryWritten,
    BackingWritten,
    MemoryRegions,
    MapBacking,
    MapPhysical,
    ReplacePhysical,
    MapZeroed,
    MapMmio,
    Unmap,
    Protect,
    InvalidateCode,
    TightenInstructionLimit,
    Progress,
    Stop,
    StopBeforeInstruction,
    RprofileIdentity,
    SetInterrupt,
    Snapshot,
    Restore,
    InstallHooks,
    RemoveHooks,
    ObserveBackings,
    WatchStores,
    HookWatched,
    PreciseStorePc,
}

impl WorkerRpcCounter {
    const COUNT: usize = Self::PreciseStorePc as usize + 1;
    const ALL: [Self; Self::COUNT] = [
        Self::SetPollLoops,
        Self::SetLoopMode,
        Self::SetLoopWindow,
        Self::SetExclusiveStoreYield,
        Self::SetExecutionPolicy,
        Self::CheckpointBackings,
        Self::SetGuestClock,
        Self::SetFastCounters,
        Self::SetInterruptRegisterPort,
        Self::ReadRegister,
        Self::WriteRegister,
        Self::Coprocessor,
        Self::ReadMemory,
        Self::Translate,
        Self::ReadVirtual,
        Self::WriteMemory,
        Self::MemoryWritten,
        Self::BackingWritten,
        Self::MemoryRegions,
        Self::MapBacking,
        Self::MapPhysical,
        Self::ReplacePhysical,
        Self::MapZeroed,
        Self::MapMmio,
        Self::Unmap,
        Self::Protect,
        Self::InvalidateCode,
        Self::TightenInstructionLimit,
        Self::Progress,
        Self::Stop,
        Self::StopBeforeInstruction,
        Self::RprofileIdentity,
        Self::SetInterrupt,
        Self::Snapshot,
        Self::Restore,
        Self::InstallHooks,
        Self::RemoveHooks,
        Self::ObserveBackings,
        Self::WatchStores,
        Self::HookWatched,
        Self::PreciseStorePc,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::SetPollLoops => "worker_rpc_set_poll_loops",
            Self::SetLoopMode => "worker_rpc_set_loop_mode",
            Self::SetLoopWindow => "worker_rpc_set_loop_window",
            Self::SetExclusiveStoreYield => "worker_rpc_set_exclusive_store_yield",
            Self::SetExecutionPolicy => "worker_rpc_set_execution_policy",
            Self::CheckpointBackings => "worker_rpc_checkpoint_backings",
            Self::SetGuestClock => "worker_rpc_set_guest_clock",
            Self::SetFastCounters => "worker_rpc_set_fast_counters",
            Self::SetInterruptRegisterPort => "worker_rpc_set_interrupt_register_port",
            Self::ReadRegister => "worker_rpc_read_register",
            Self::WriteRegister => "worker_rpc_write_register",
            Self::Coprocessor => "worker_rpc_coprocessor",
            Self::ReadMemory => "worker_rpc_read_memory",
            Self::Translate => "worker_rpc_translate",
            Self::ReadVirtual => "worker_rpc_read_virtual",
            Self::WriteMemory => "worker_rpc_write_memory",
            Self::MemoryWritten => "worker_rpc_memory_written",
            Self::BackingWritten => "worker_rpc_backing_written",
            Self::MemoryRegions => "worker_rpc_memory_regions",
            Self::MapBacking => "worker_rpc_map_backing",
            Self::MapPhysical => "worker_rpc_map_physical",
            Self::ReplacePhysical => "worker_rpc_replace_physical",
            Self::MapZeroed => "worker_rpc_map_zeroed",
            Self::MapMmio => "worker_rpc_map_mmio",
            Self::Unmap => "worker_rpc_unmap",
            Self::Protect => "worker_rpc_protect",
            Self::InvalidateCode => "worker_rpc_invalidate_code",
            Self::TightenInstructionLimit => "worker_rpc_tighten_instruction_limit",
            Self::Progress => "worker_rpc_progress",
            Self::Stop => "worker_rpc_stop",
            Self::StopBeforeInstruction => "worker_rpc_stop_before_instruction",
            Self::RprofileIdentity => "worker_rpc_rprofile_identity",
            Self::SetInterrupt => "worker_rpc_set_interrupt",
            Self::Snapshot => "worker_rpc_snapshot",
            Self::Restore => "worker_rpc_restore",
            Self::InstallHooks => "worker_rpc_install_hooks",
            Self::RemoveHooks => "worker_rpc_remove_hooks",
            Self::ObserveBackings => "worker_rpc_observe_backings",
            Self::WatchStores => "worker_rpc_watch_stores",
            Self::HookWatched => "worker_rpc_hook_watched",
            Self::PreciseStorePc => "worker_rpc_precise_store_pc",
        }
    }
}

impl Operation {
    fn counter(&self) -> Option<WorkerRpcCounter> {
        Some(match self {
            Self::SetPollLoops(_) => WorkerRpcCounter::SetPollLoops,
            Self::SetLoopMode(_) => WorkerRpcCounter::SetLoopMode,
            Self::SetLoopWindow(_) => WorkerRpcCounter::SetLoopWindow,
            Self::SetExclusiveStoreYield(_) => WorkerRpcCounter::SetExclusiveStoreYield,
            Self::SetExecutionPolicy(_) => WorkerRpcCounter::SetExecutionPolicy,
            Self::CheckpointBackings => WorkerRpcCounter::CheckpointBackings,
            Self::SetGuestClock(_) => WorkerRpcCounter::SetGuestClock,
            Self::SetFastCounters(_) => WorkerRpcCounter::SetFastCounters,
            Self::SetInterruptRegisterPort(_) => WorkerRpcCounter::SetInterruptRegisterPort,
            Self::ReadRegister(_, _) => WorkerRpcCounter::ReadRegister,
            Self::WriteRegister(_, _) => WorkerRpcCounter::WriteRegister,
            Self::Coprocessor(_, _) => WorkerRpcCounter::Coprocessor,
            Self::ReadMemory(_, _) => WorkerRpcCounter::ReadMemory,
            Self::Translate(_, _) => WorkerRpcCounter::Translate,
            Self::ReadVirtual(_, _, _) => WorkerRpcCounter::ReadVirtual,
            Self::WriteMemory(_, _) => WorkerRpcCounter::WriteMemory,
            Self::MemoryWritten(_, _) => WorkerRpcCounter::MemoryWritten,
            Self::BackingWritten(_, _, _) => WorkerRpcCounter::BackingWritten,
            Self::MemoryRegions => WorkerRpcCounter::MemoryRegions,
            Self::MapBacking(_, _, _, _) => WorkerRpcCounter::MapBacking,
            Self::MapPhysical(_, _, _, _, _) => WorkerRpcCounter::MapPhysical,
            Self::ReplacePhysical(_, _, _, _, _) => WorkerRpcCounter::ReplacePhysical,
            Self::MapZeroed(_, _, _) => WorkerRpcCounter::MapZeroed,
            Self::MapMmio(..) => WorkerRpcCounter::MapMmio,
            Self::Unmap(_, _) => WorkerRpcCounter::Unmap,
            Self::Protect(_, _, _) => WorkerRpcCounter::Protect,
            Self::InvalidateCode(_) => WorkerRpcCounter::InvalidateCode,
            Self::TightenInstructionLimit(_) => WorkerRpcCounter::TightenInstructionLimit,
            Self::Progress => WorkerRpcCounter::Progress,
            Self::Stop => WorkerRpcCounter::Stop,
            Self::StopBeforeInstruction => WorkerRpcCounter::StopBeforeInstruction,
            Self::RprofileIdentity(_) => WorkerRpcCounter::RprofileIdentity,
            Self::SetInterrupt(_, _) => WorkerRpcCounter::SetInterrupt,
            Self::Snapshot(_) => WorkerRpcCounter::Snapshot,
            Self::Restore(_) => WorkerRpcCounter::Restore,
            Self::ExportSnapshot(_) | Self::ImportSnapshot(_) => return None,
            Self::InstallHooks(_) => WorkerRpcCounter::InstallHooks,
            Self::RemoveHooks(_) => WorkerRpcCounter::RemoveHooks,
            Self::ObserveBackings(_) => WorkerRpcCounter::ObserveBackings,
            Self::WatchStores(_, _) => WorkerRpcCounter::WatchStores,
            Self::HookWatched(_, _) => WorkerRpcCounter::HookWatched,
            Self::PreciseStorePc(_) => WorkerRpcCounter::PreciseStorePc,
            Self::BackingPointer(_, _)
            | Self::SetWindowEvents(_, _)
            | Self::RevalidateCode
            | Self::MemoryRestartBoundary(_)
            | Self::TranslationHooks(_)
            | Self::CodeStore(_)
            | Self::RetryBlock(_)
            | Self::Restart
            | Self::StopOnEl3Transitions
            | Self::ExitCounters
            | Self::GateStoreHooks(_)
            | Self::SetArmv7aAffinity(_)
            | Self::SetArmv7aConfigurationBase(_, _)
            | Self::SetArmv7aOwnerExclusives(_)
            | Self::SetArmv7aExclusiveContext(_, _)
            | Self::SelectArmv7aAffinityPolicy(_)
            | Self::SetWindowSoleProcessor(_)
            | Self::SetDeviceReadAnchor(_)
            | Self::ExceptionEntries
            | Self::StartGuestProfile
            | Self::GuestProfilePhase(_)
            | Self::WatchGuestEntries(_)
            | Self::TakeGuestEntrySamples
            | Self::FinishGuestProfile => return None,
            #[cfg(test)]
            Self::CallbackContexts => return None,
        })
    }
}

#[derive(Clone, Copy)]
enum HookKind {
    Instruction(HookRange),
    Block(HookRange),
    Exception,
    Synchronization,
    CompletedStore(HookRange),
    Memory {
        read: bool,
        write: bool,
        range: HookRange,
    },
    Fault,
}

#[derive(Clone, Copy)]
struct BackingRange {
    backing: usize,
    bytes: usize,
    bitmap: usize,
    page_shift: u32,
    summary: Option<usize>,
}

enum Value {
    Unit,
    U64(u64),
    OptionalU64(Option<u64>),
    Bytes(Vec<u8>),
    Backings(Vec<(usize, usize)>),
    MemoryRegions(Vec<MemoryRegion>),
    Hooks(Vec<HookId>),
    Snapshot(u64),
    Identity(u32),
    Counters(Vec<(&'static str, u64)>),
    ExceptionEntries(Option<armv7a::Entries>),
    GuestBlocks(Option<Vec<GuestBlockCount>>),
    GuestSamples(Vec<GuestEntrySample>),
}

struct CallbackContext {
    loop_state: *const WorkerLoop,
    callback: usize,
    shared_mmio: Option<Arc<dyn SharedMmio>>,
}
struct WorkerLoop {
    commands: RefCell<Receiver<Message>>,
    events: Sender<Event>,
    core: Cell<*const Engine>,
    clock: Cell<Option<Clock>>,
    pause_requested: Arc<AtomicU32>,
    translation_callback: Cell<Option<usize>>,
    /// Context of the installed code-store observer, kept while it is
    /// installed: the engine holds its address until the observer is removed.
    code_store: RefCell<Option<Box<CodeStoreContext>>>,
    virtual_hooks: RefCell<std::collections::BTreeSet<usize>>,
    snapshots: RefCell<HashMap<u64, Box<dyn Snapshot>>>,
    callback_contexts: RefCell<BTreeMap<usize, Box<CallbackContext>>>,
    next_snapshot: Cell<u64>,
    next_event: Cell<u64>,
    callback_error: RefCell<Option<String>>,
    wakeup: RefCell<Option<RunWakeup>>,
    shutdown: Cell<bool>,
    /// The device domain adopted onto this thread.
    domain: RefCell<Option<Box<dyn DomainService>>>,
    domain_responses: SyncSender<DomainResponse>,
    /// Callback identity to the processor's mapping base and size.
    callback_addresses: RefCell<BTreeMap<usize, (u64, u64)>>,
    /// Callback identity to the physical base of a domain mapping.
    domain_pages: RefCell<BTreeMap<usize, u64>>,
    domain_core: Cell<usize>,
    domain_anchor: Cell<Option<DomainAnchor>>,
    domain_entries: Cell<u64>,
    domain_idle: Cell<u64>,
    local_store_observer: Cell<bool>,
}

fn receive_command(commands: &Receiver<Message>, _after_window: bool) -> Option<Message> {
    handoff_recv(commands).ok()
}
fn read_scalar(cpu: &dyn Cpu, register: Register) -> Option<u64> {
    let mut bytes = [0; 8];
    match cpu.read_register(register, &mut bytes).ok()? {
        4 | 8 => Some(u64::from_le_bytes(bytes)),
        _ => None,
    }
}
impl WorkerLoop {
    fn reply_domain(&self, request: Box<dyn Any + Send>) {
        let result = match self.domain.borrow_mut().as_mut() {
            Some(service) => service.request(request),
            None => Err("this processor thread owns no device domain".into()),
        };
        let _ = self.domain_responses.send((result, self.domain_report()));
    }

    /// Take what the adopted device domain accumulated.
    fn domain_report(&self) -> DomainReport {
        match self.domain.borrow_mut().as_mut() {
            Some(service) => service.report(),
            None => DomainReport::default(),
        }
    }

    /// Attach a domain and the mappings it serves from this thread.
    fn adopt_domain(
        &self,
        service: Box<dyn DomainService>,
        windows: Vec<DomainWindow>,
        core: usize,
        anchor: Option<DomainAnchor>,
    ) -> Result<(), String> {
        let mut pages = BTreeMap::new();
        for (&callback, &(address, bytes)) in self.callback_addresses.borrow().iter() {
            if let Some(window) = windows
                .iter()
                .find(|window| window.address == address && window.bytes == bytes)
            {
                pages.insert(callback, window.physical);
            }
        }
        *self.domain.borrow_mut() = Some(service);
        *self.domain_pages.borrow_mut() = pages;
        self.domain_core.set(core);
        self.domain_anchor.set(anchor);
        Ok(())
    }

    /// The processor's guest clock at its current position.
    fn domain_time(&self, entries: u64) -> Clock {
        let Some(anchor) = self.domain_anchor.get() else {
            return Clock {
                now: 0,
                phase: 0,
                ratio: fujimod_emulator_cpu::timeline::Ratio::new(1, 1)
                    .expect("one instruction per tick"),
            };
        };
        anchor
            .clock
            .after(entries.saturating_sub(anchor.entries) + self.domain_idle.get())
            .unwrap_or(anchor.clock)
    }

    fn progress(&self, engine: &Engine) -> Option<u64> {
        engine
            .progress()
            .map(|entries| self.domain_entries.get() + entries)
    }

    /// Accept board requests at a boundary between native batches, including
    /// while a longer processor turn is still active.
    fn service_between_domain_batches(&self, engine: &Engine) -> Result<(), String> {
        while let Ok(message) = self.commands.borrow().try_recv() {
            match message {
                Message::Request { operation, reply } => {
                    let _ = reply.send(dispatch(self, engine, operation));
                }
                Message::Domain(request) => self.reply_domain(request),
                Message::DomainNotice(notice) => {
                    self.domain
                        .borrow_mut()
                        .as_mut()
                        .ok_or("device domain is missing")?
                        .notice(notice)?;
                }
                Message::SetRunWakeup(wakeup) => *self.wakeup.borrow_mut() = Some(wakeup),
                Message::ReleaseSnapshot(token) => {
                    self.snapshots.borrow_mut().remove(&token);
                }
                Message::Shutdown => {
                    self.shutdown.set(true);
                    self.pause_requested.store(1, Ordering::Release);
                    break;
                }
                _ => return Err("unexpected command during a device-domain turn".into()),
            }
        }
        Ok(())
    }

    fn run_domain_batch(
        &self,
        engine: &Engine,
        request: Run,
    ) -> Result<(Exit, u64), ExecutionError> {
        let cpu = engine.cpu();
        let limit = request
            .instructions
            .ok_or("device-domain run requires an instruction limit")? as u64;
        let mut entered = 0;
        let mut redirects = 0;
        let mut result = Exit::Stopped;
        let wait = self
            .domain_anchor
            .get()
            .map_or(DomainWait::Yield, |anchor| anchor.wait);
        let mut asleep = matches!(wait, DomainWait::Advance { asleep: true });
        while entered + self.domain_idle.get() < limit
            && self.pause_requested.load(Ordering::Acquire) == 0
        {
            let remaining = limit - entered - self.domain_idle.get();
            let at = self.domain_time(entered);
            if asleep {
                self.service_between_domain_batches(engine)?;
                let wake = self.domain.borrow_mut().as_mut().unwrap().check_wait(at)?;
                match wake {
                    DomainWake::Ready => asleep = false,
                    DomainWake::Deadline(Some(deadline)) => {
                        let idle = at.ratio.budget(at.now, at.phase, deadline)?;
                        if idle > remaining {
                            break;
                        }
                        if idle == 0 {
                            return Err(
                                "waiting device domain reported a deadline that did not advance"
                                    .into(),
                            );
                        }
                        self.domain_idle.set(self.domain_idle.get() + idle);
                        continue;
                    }
                    DomainWake::Deadline(None) | DomainWake::Publish => break,
                }
            }
            let (begin, budget) = self
                .domain
                .borrow_mut()
                .as_mut()
                .unwrap()
                .prepare_batch(cpu, at, remaining)?;
            if budget == 0 {
                break;
            }
            self.domain_entries.set(entered);
            let exit = cpu.run_mprofile_batch(
                Run {
                    begin,
                    instructions: Some(budget as usize),
                    ..request
                },
                &mut |observation| {
                    if self.pause_requested.load(Ordering::Acquire) != 0 {
                        return Ok(MProfileAction::Stop);
                    }
                    let at = self.domain_time(self.progress(engine).unwrap_or(entered));
                    self.domain
                        .borrow_mut()
                        .as_mut()
                        .unwrap()
                        .observe(cpu, at, observation)
                        .map_err(Into::into)
                },
            )?;
            let progress = engine
                .progress()
                .ok_or("device-domain run did not report entries")?;
            entered += progress;
            let exit = self
                .domain
                .borrow_mut()
                .as_mut()
                .unwrap()
                .finish_batch(cpu, exit)?;
            self.service_between_domain_batches(engine)?;
            if self.callback_error.borrow().is_some() {
                result = exit;
                break;
            }
            if matches!(wait, DomainWait::Advance { .. })
                && matches!(exit, Exit::Hint(Hint::WaitForInterrupt))
            {
                asleep = true;
                redirects = 0;
                continue;
            }
            if !matches!(exit, Exit::Stopped) {
                result = exit;
                break;
            }
            redirects = if progress == 0 { redirects + 1 } else { 0 };
            if redirects == 16 {
                break;
            }
        }
        if entered + self.domain_idle.get() != 0 && self.callback_error.borrow().is_none() {
            self.domain
                .borrow_mut()
                .as_mut()
                .unwrap()
                .advance(self.domain_time(entered))?;
        }
        if asleep {
            result = Exit::Hint(Hint::WaitForInterrupt);
        }
        Ok((result, entered))
    }

    /// Serve one access that the domain owns on this thread.
    ///
    /// Returns None for every access another bus owns, which keeps crossing to
    /// the owner.
    fn serve_domain(&self, callback: usize, call: &CallbackCall) -> Option<CallbackResult> {
        let (offset, size, value) = match *call {
            CallbackCall::MmioRead { offset, size } => (offset, size, None),
            CallbackCall::MmioWrite {
                offset,
                size,
                value,
            } => (offset, size, Some(value)),
            _ => return None,
        };
        let physical = *self.domain_pages.borrow().get(&callback)?;
        let size = u8::try_from(size).ok()?;
        let address = physical.checked_add(offset)?;
        let engine = unsafe { self.core.get().as_ref() }?;
        let mut domain = self.domain.borrow_mut();
        let service = domain.as_mut()?;
        if !service.owns(address, size) {
            return None;
        }
        let at = self.domain_time(self.progress(engine).unwrap_or(0));
        let published = self.domain_anchor.get().is_some_and(|a| a.published);
        let result = service.access(
            engine.cpu(),
            fujimod_emulator_cpu::domain::DomainAccess {
                at,
                core: self.domain_core.get(),
                pc: read_scalar(engine.cpu(), Register::Pc).unwrap_or(0),
                address,
                size,
                value,
                published,
            },
        );
        Some(match result {
            Ok(word) => {
                if value.is_some() {
                    CallbackResult::Unit
                } else {
                    CallbackResult::U64(word)
                }
            }
            Err(error) => {
                *self.callback_error.borrow_mut() = Some(error);
                engine.cpu().stop().ok();
                CallbackResult::Error
            }
        })
    }

    fn notify_wakeup(&self) {
        if let Some(wakeup) = self.wakeup.borrow().as_ref() {
            wakeup.notify();
        }
    }

    fn receive_command(&self) -> Result<Message, mpsc::RecvError> {
        let commands = self.commands.borrow();
        handoff_recv(&commands)
    }
    fn callback_context(&self, callback: usize) -> *mut std::ffi::c_void {
        let mut contexts = self.callback_contexts.borrow_mut();
        contexts
            .entry(callback)
            .or_insert_with(|| {
                Box::new(CallbackContext {
                    loop_state: self,
                    callback,
                    shared_mmio: None,
                })
            })
            .as_mut() as *mut CallbackContext as *mut std::ffi::c_void
    }
    fn shared_mmio_access(
        &self,
        shared: &dyn SharedMmio,
        offset: u64,
        size: u32,
        value: Option<u64>,
    ) -> Option<u64> {
        let engine = unsafe { self.core.get().as_ref()? };
        let clock = self.clock.get()?;
        let access = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let tick = clock.after(engine.progress().unwrap_or(0))?.now;
            Ok::<_, String>(shared.access_on(engine.cpu(), tick, offset, size, value))
        }));
        let error = match access {
            Ok(Ok(Some(Ok(result)))) => return Some(result),
            Ok(Ok(None)) => return None,
            Ok(Ok(Some(Err(error)))) | Ok(Err(error)) => error,
            Err(_) => "worker-side MMIO panicked".into(),
        };
        *self.callback_error.borrow_mut() = Some(error);
        engine.cpu().stop().ok();
        Some(0)
    }

    fn wait_callback(&self, callback: usize, call: CallbackCall) -> CallbackResult {
        if self.local_store_observer.get()
            && let CallbackCall::Memory {
                access: Access::Write,
                address,
                size,
                ..
            } = call
            && let Some(service) = self.domain.borrow_mut().as_mut()
        {
            if let Err(error) = usize::try_from(size)
                .map_err(|_| "invalid memory-store width".into())
                .and_then(|size| service.note_store(address, size))
            {
                *self.callback_error.borrow_mut() = Some(error);
                if let Some(engine) = unsafe { self.core.get().as_ref() } {
                    let _ = engine.cpu().stop();
                }
                return CallbackResult::Error;
            }
            return CallbackResult::Unit;
        }
        // A device domain on this thread owns its windows here; its accesses
        // never cross to the owner.
        if let Some(result) = self.serve_domain(callback, &call) {
            return result;
        }
        let Some(engine) = (unsafe { self.core.get().as_ref() }) else {
            return CallbackResult::Error;
        };
        let cpu = engine.cpu();
        if let Err(error) = engine.callback_parked(true) {
            *self.callback_error.borrow_mut() = Some(error);
            cpu.stop().ok();
            return CallbackResult::Error;
        }
        let progress = self.progress(engine);
        let pc = read_scalar(cpu, Register::Pc);
        let pstate = read_scalar(cpu, Register::Pstate);
        let is_synchronization = matches!(call, CallbackCall::Synchronization);
        let result = self.wait_callback_parked(engine, callback, call, progress, pc, pstate);
        if is_synchronization
            && !matches!(result, CallbackResult::Error)
            && let Engine::Rprofile(cpu) = engine
        {
            cpu.acknowledge_owner_barrier();
        }
        if let Err(error) = engine.callback_parked(false) {
            *self.callback_error.borrow_mut() = Some(error);
            cpu.stop().ok();
            return CallbackResult::Error;
        }
        result
    }

    fn wait_callback_parked(
        &self,
        engine: &Engine,
        callback: usize,
        call: CallbackCall,
        progress: Option<u64>,
        pc: Option<u64>,
        pstate: Option<u64>,
    ) -> CallbackResult {
        let cpu = engine.cpu();
        let id = self.next_event.get();
        self.next_event.set(id.wrapping_add(1).max(1));
        if self
            .events
            .send(Event::Callback {
                id,
                callback,
                call,
                progress,
                idle: self.domain_idle.get(),
                pc,
                pstate,
                domain: self.domain_report(),
            })
            .is_err()
        {
            return CallbackResult::Error;
        }
        self.notify_wakeup();
        loop {
            let message = match self.receive_command() {
                Ok(message) => message,
                Err(_) => return CallbackResult::Error,
            };
            match message {
                Message::CallbackResponse {
                    id: response_id,
                    result,
                    tighten,
                    domain,
                    applied,
                } if response_id == id => {
                    if domain.is_some() {
                        self.domain_anchor.set(domain);
                    }
                    let apply = if !matches!(result, CallbackResult::Error) {
                        tighten.map_or(Ok(()), |total| {
                            cpu.tighten_instruction_limit(
                                total.saturating_sub(self.domain_entries.get()),
                            )
                        })
                    } else {
                        Ok(())
                    };
                    if let Some(applied) = applied {
                        let _ = applied.send(apply.clone());
                    }
                    if let Err(error) = apply {
                        *self.callback_error.borrow_mut() = Some(error);
                        cpu.stop().ok();
                        return CallbackResult::Error;
                    }
                    if matches!(result, CallbackResult::Error) {
                        *self.callback_error.borrow_mut() =
                            Some("owner callback failed while servicing Unicorn CPU".into());
                        cpu.stop().ok();
                    }
                    return result;
                }
                Message::Request { operation, reply } => {
                    let result = dispatch(self, engine, operation);
                    let _ = reply.send(result);
                }
                Message::Domain(request) => self.reply_domain(request),
                Message::DomainNotice(notice) => {
                    if let Some(service) = self.domain.borrow_mut().as_mut() {
                        let _ = service.notice(notice);
                    }
                }
                Message::AdoptDomain {
                    service,
                    windows,
                    core,
                    anchor,
                    reply,
                } => {
                    let result = self.adopt_domain(service, windows, core, anchor);
                    let _ = reply.send(result);
                }
                Message::ReleaseSnapshot(token) => {
                    self.snapshots.borrow_mut().remove(&token);
                }
                Message::SetRunWakeup(wakeup) => {
                    *self.wakeup.borrow_mut() = Some(wakeup);
                }
                Message::Run { id, .. } => {
                    let _ = self.events.send(Event::RunComplete {
                        id,
                        result: Err(ExecutionError::Backend(
                            "nested Unicorn worker execution is refused".into(),
                        )),
                        progress: engine.progress(),
                        idle: 0,
                        pc: read_scalar(cpu, Register::Pc),
                        pstate: read_scalar(cpu, Register::Pstate),
                        domain: self.domain_report(),
                        scr_el3: None,
                    });
                    self.notify_wakeup();
                }
                Message::Shutdown => {
                    self.shutdown.set(true);
                    cpu.stop().ok();
                    return CallbackResult::Error;
                }
                Message::CallbackResponse { .. } => {
                    return CallbackResult::Error;
                }
            }
        }
    }
}

unsafe fn callback_context(data: *mut std::ffi::c_void) -> &'static CallbackContext {
    unsafe { &*data.cast::<CallbackContext>() }
}
unsafe fn callback_loop(data: *mut std::ffi::c_void) -> &'static WorkerLoop {
    unsafe { &*callback_context(data).loop_state }
}
unsafe fn project_shared_read(
    offset: u64,
    size: u32,
    at: u64,
    data: *mut std::ffi::c_void,
) -> Option<fujimod_emulator_cpu::ProjectedDeviceRead> {
    let context = unsafe { callback_context(data) };
    let shared = context.shared_mmio.as_ref()?;
    shared.project_read(at, offset, size)
}
unsafe fn mmio_read(offset: u64, size: u32, data: *mut std::ffi::c_void) -> u64 {
    let context = unsafe { callback_context(data) };
    let worker = unsafe { callback_loop(data) };
    if let Some(shared) = &context.shared_mmio
        && let Some(value) = worker.shared_mmio_access(&**shared, offset, size, None)
    {
        return value;
    }
    match unsafe {
        callback_loop(data).wait_callback(context.callback, CallbackCall::MmioRead { offset, size })
    } {
        CallbackResult::U64(value) => value,
        _ => 0,
    }
}
unsafe fn mmio_write(offset: u64, size: u32, value: u64, data: *mut std::ffi::c_void) {
    let context = unsafe { callback_context(data) };
    let worker = unsafe { callback_loop(data) };
    if let Some(shared) = &context.shared_mmio
        && worker
            .shared_mmio_access(&**shared, offset, size, Some(value))
            .is_some()
    {
        return;
    }
    unsafe {
        callback_loop(data).wait_callback(
            context.callback,
            CallbackCall::MmioWrite {
                offset,
                size,
                value,
            },
        );
    }
}
unsafe fn instruction(address: u64, size: u32, data: *mut std::ffi::c_void) {
    let context = unsafe { callback_context(data) };
    unsafe {
        callback_loop(data).wait_callback(
            context.callback,
            CallbackCall::Instruction { address, size },
        );
    }
}
unsafe fn block(block: Block, data: *mut std::ffi::c_void) {
    let context = unsafe { callback_context(data) };
    unsafe {
        callback_loop(data).wait_callback(context.callback, CallbackCall::Block(block));
    }
}
unsafe fn exception(exception: arm::Exception, data: *mut std::ffi::c_void) {
    let context = unsafe { callback_context(data) };
    unsafe {
        callback_loop(data).wait_callback(context.callback, CallbackCall::Exception(exception));
    }
}
unsafe fn synchronization(data: *mut std::ffi::c_void) {
    let context = unsafe { callback_context(data) };
    unsafe {
        callback_loop(data).wait_callback(context.callback, CallbackCall::Synchronization);
    }
}
unsafe fn memory(access: Access, address: u64, size: i32, value: i64, data: *mut std::ffi::c_void) {
    let context = unsafe { callback_context(data) };
    unsafe {
        callback_loop(data).wait_callback(
            context.callback,
            CallbackCall::Memory {
                access,
                address,
                size,
                value,
            },
        );
    }
}
unsafe fn fault(
    fault: Fault,
    address: u64,
    size: i32,
    value: i64,
    data: *mut std::ffi::c_void,
) -> bool {
    let context = unsafe { callback_context(data) };
    match unsafe {
        callback_loop(data).wait_callback(
            context.callback,
            CallbackCall::Fault {
                fault,
                address,
                size,
                value,
            },
        )
    } {
        CallbackResult::Bool(value) => value,
        _ => false,
    }
}

unsafe fn classify(data: *mut std::ffi::c_void, address: u64, word: u32) -> Translation {
    let context = unsafe { callback_context(data) };
    match unsafe {
        callback_loop(data)
            .wait_callback(context.callback, CallbackCall::Classify { address, word })
    } {
        CallbackResult::Translation(translation) => translation,
        _ => Translation {
            instruction: InstructionDisposition::ObserveAndEndBlock,
            observe_block: true,
        },
    }
}

unsafe fn restart(data: *mut std::ffi::c_void, pc: u64) {
    let context = unsafe { callback_context(data) };
    unsafe {
        callback_loop(data).wait_callback(context.callback, CallbackCall::Restart(pc));
    }
}

unsafe fn pause_at_block(_: Block, data: *mut std::ffi::c_void) {
    let context = unsafe { &*data.cast::<WorkerLoop>() };
    if context.pause_requested.load(Ordering::Acquire) != 0
        && let Some(engine) = unsafe { context.core.get().as_ref() }
    {
        engine.cpu().stop().ok();
    }
}

fn serve(
    config: EngineConfig,
    model: Model,
    cache_bytes: u32,
    memory: SharedMemory,
    commands: Receiver<Message>,
    events: Sender<Event>,
    ready: Sender<Result<Ready, String>>,
) {
    let (domain_responses, domain_response) = mpsc::sync_channel(1);
    let windowed_aprofile = matches!(
        &config,
        EngineConfig::Aprofile {
            window: Some(_),
            ..
        } | EngineConfig::ExternalAprofile { .. }
    );
    let mut context = Box::new(WorkerLoop {
        commands: RefCell::new(commands),
        events: events.clone(),
        core: Cell::new(std::ptr::null()),
        clock: Cell::new(None),
        pause_requested: Arc::new(AtomicU32::new(0)),
        translation_callback: Cell::new(None),
        virtual_hooks: RefCell::default(),
        snapshots: RefCell::new(HashMap::new()),
        callback_contexts: RefCell::new(BTreeMap::new()),
        next_snapshot: Cell::new(1),
        next_event: Cell::new(1),
        callback_error: RefCell::new(None),
        wakeup: RefCell::new(None),
        shutdown: Cell::new(false),
        code_store: RefCell::new(None),
        domain: RefCell::new(None),
        domain_responses,
        callback_addresses: RefCell::new(BTreeMap::new()),
        domain_pages: RefCell::new(BTreeMap::new()),
        domain_core: Cell::new(usize::MAX),
        domain_anchor: Cell::new(None),
        domain_entries: Cell::new(0),
        domain_idle: Cell::new(0),
        local_store_observer: Cell::new(false),
    });
    let engine = (|| -> Result<Engine, String> {
        let config = match config {
            EngineConfig::ExternalAprofile {
                model: expected_model,
                create,
                pins,
            } => {
                let cpu = create(pins, context.pause_requested.clone())?;
                if cpu.model() != expected_model
                    || !matches!(expected_model, Model::ArmV8A | Model::CortexA7)
                {
                    return Err("A-profile worker model mismatch".into());
                }
                return Ok(Engine::External(cpu));
            }
            EngineConfig::MprofileBackend(create) => {
                let cpu = create()?;
                if cpu.model() != Model::CortexM4 {
                    return Err("M-profile worker requires a Cortex-M4 backend".into());
                }
                return Ok(Engine::External(cpu));
            }
            other => other,
        };
        let raw = Library::linked()?.open(model, cache_bytes)?;
        Ok(match config {
            EngineConfig::MprofileBackend(_) | EngineConfig::ExternalAprofile { .. } => {
                unreachable!()
            }
            #[cfg(test)]
            EngineConfig::Armv7a => Engine::Raw(Box::new(raw)),
            EngineConfig::Rprofile(options) => Engine::Rprofile(core::Core::new_parallel_worker(
                raw,
                options,
                core::Wiring {
                    memory: memory.processor(),
                },
            )?),
            EngineConfig::Aprofile {
                board_exclusives,
                window,
            } => {
                let (raw, pins) = if let Some((tracker, pins)) = window {
                    (raw.with_parallel_code_tracker(tracker)?, Some(pins))
                } else {
                    (raw, None)
                };
                let cpu = aprofile::Core::new_parallel_worker(
                    raw,
                    memory.processor(),
                    context.pause_requested.clone(),
                    pins,
                )?;
                Engine::Aprofile(if board_exclusives {
                    // Serialized peers can also write between LDXR and STXR.
                    // Value comparison alone misses same-value and ABA stores.
                    cpu.with_board_exclusives(true)?
                } else {
                    cpu
                })
            }
            EngineConfig::Mprofile { owner_accounting } => {
                let mut record = raw
                    .accounting()
                    .ok_or("M-profile worker requires native block accounting")?;
                unsafe {
                    record.as_mut().pause_requested = Arc::as_ptr(&context.pause_requested);
                    raw.install_hook(Hook::Block {
                        range: HookRange::All,
                        callback: pause_at_block,
                        data: (&raw const *context).cast_mut().cast(),
                    })?;
                }
                if !owner_accounting {
                    raw.set_instruction_counter(true)?;
                }
                Engine::Mprofile {
                    raw: Box::new(raw),
                    owner_accounting,
                }
            }
        })
    })();
    let engine = match engine {
        Ok(engine) => engine,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if let Engine::Rprofile(cpu) = &engine {
        context.pause_requested = cpu.pause_handle();
    }
    context.core.set(&engine);
    let cpu = engine.cpu();
    if ready
        .send(Ok(Ready {
            domain_response,
            reports_worker_writes: cpu.reports_exclusive_writes(),
            instruction_grants: cpu.supports_instruction_grants(),
            supports_projected_device_reads: cpu.supports_projected_device_reads(),
            instruction_grant_hint: cpu.instruction_grant_hint(),
            run_exit: cpu.run_exit_signal(),
            identity: cpu.identity(),
            features: cpu.features(),
            pause_requested: context.pause_requested.clone(),
            thumb_accounting: cpu.thumb_accounting().map(|p| p.as_ptr() as usize),
            thumb_recovery: cpu.thumb_recovery_accounting().map(|p| p.as_ptr() as usize),
        }))
        .is_err()
    {
        return;
    }
    let mut after_window = false;
    loop {
        let Some(message) = (if context.domain.borrow().is_some() {
            context.receive_command().ok()
        } else {
            receive_command(
                &context.commands.borrow(),
                std::mem::take(&mut after_window),
            )
        }) else {
            break;
        };
        match message {
            Message::Request { operation, reply } => {
                let _ = reply.send(dispatch(&context, &engine, operation));
            }
            Message::Run {
                id,
                request,
                mode,
                clock,
                domain_anchor,
            } => {
                after_window = clock.is_some()
                    && (windowed_aprofile || matches!(mode, RunMode::MProfileLocal(_)));
                context.domain_anchor.set(domain_anchor);
                context.domain_entries.set(0);
                context.domain_idle.set(0);
                context.clock.set(None);
                context.callback_error.borrow_mut().take();
                let mut local_progress = None;
                let prepare_clock = clock.map_or(Ok(()), |clock| {
                    cpu.set_guest_clock(clock)?;
                    context.clock.set(Some(clock));
                    Ok(())
                });
                let mut result = prepare_clock
                    .map_err(ExecutionError::Backend)
                    .and_then(|()| match mode {
                        RunMode::MProfileOwner => {
                            cpu.run_mprofile_batch(request, &mut |observation| {
                                if context.pause_requested.load(Ordering::Acquire) != 0 {
                                    return Ok(MProfileAction::Stop);
                                }
                                match context.wait_callback(0, CallbackCall::MProfile(observation))
                                {
                                    CallbackResult::MProfile(action) => action,
                                    _ => Err("M-profile worker observer disconnected".into()),
                                }
                            })
                        }
                        RunMode::MProfileLocal(controller) => controller.run(cpu, request, &|| {
                            context.pause_requested.load(Ordering::Acquire) != 0
                        }),
                        RunMode::Bounded(turn) => match &engine {
                            Engine::Aprofile(cpu) => cpu.run_turn(request, turn),
                            Engine::External(cpu) => cpu.run_with_turn(request, turn),
                            _ => Err("bounded execution requires A-profile".into()),
                        },
                        RunMode::Plain if context.domain.borrow().is_some() => context
                            .run_domain_batch(&engine, request)
                            .map(|(exit, progress)| {
                                local_progress = Some(progress);
                                exit
                            }),
                        RunMode::Coordinated(start) => {
                            start.arrive();
                            if start.closed()
                                || context.pause_requested.load(Ordering::Acquire) != 0
                            {
                                local_progress = Some(0);
                                Ok(Exit::Stopped)
                            } else {
                                engine.run(request)
                            }
                        }
                        RunMode::Plain => engine.run(request),
                    });
                if let Some(error) = context.callback_error.borrow_mut().take() {
                    result = Err(ExecutionError::Backend(error));
                }
                let progress = local_progress.or_else(|| context.progress(&engine));
                let pc = read_scalar(cpu, Register::Pc);
                let pstate = read_scalar(cpu, Register::Pstate);
                let scr_el3 = (windowed_aprofile && model == Model::ArmV8A)
                    .then(|| read_scalar(cpu, SCR_EL3))
                    .flatten();
                let _ = events.send(Event::RunComplete {
                    id,
                    result,
                    progress,
                    idle: context.domain_idle.get(),
                    pc,
                    pstate,
                    domain: context.domain_report(),
                    scr_el3,
                });
                context.notify_wakeup();
                if context.shutdown.get() {
                    break;
                }
            }
            Message::ReleaseSnapshot(token) => {
                context.snapshots.borrow_mut().remove(&token);
            }
            Message::AdoptDomain {
                service,
                windows,
                core,
                anchor,
                reply,
            } => {
                let result = context.adopt_domain(service, windows, core, anchor);
                let _ = reply.send(result);
            }
            Message::Domain(request) => context.reply_domain(request),
            Message::DomainNotice(notice) => {
                if let Some(service) = context.domain.borrow_mut().as_mut() {
                    let _ = service.notice(notice);
                }
            }
            Message::SetRunWakeup(wakeup) => {
                *context.wakeup.borrow_mut() = Some(wakeup);
            }
            Message::Shutdown => break,
            Message::CallbackResponse { .. } => break,
        }
    }
    context.core.set(std::ptr::null());
}

fn dispatch(context: &WorkerLoop, engine: &Engine, operation: Operation) -> Result<Value, String> {
    let cpu = engine.cpu();
    let result = match operation {
        #[cfg(test)]
        Operation::CallbackContexts => Value::U64(context.callback_contexts.borrow().len() as u64),
        Operation::SetPollLoops(enabled) => {
            cpu.set_poll_loops(enabled)?;
            Value::Unit
        }
        Operation::SetLoopMode(mode) => {
            cpu.set_loop_mode(mode)?;
            Value::Unit
        }
        Operation::SetLoopWindow(stable) => {
            cpu.set_loop_window(stable)?;
            Value::Unit
        }
        Operation::SetExclusiveStoreYield(on) => {
            cpu.set_exclusive_store_yield(on)?;
            Value::Unit
        }
        Operation::SetExecutionPolicy(policy) => {
            if let Engine::Mprofile { raw, .. } = engine {
                raw.set_parallel_cpus(policy == ExecutionPolicy::Interactive)?;
            }
            cpu.set_execution_policy(policy)?;
            Value::Unit
        }
        Operation::CheckpointBackings => Value::Backings(
            cpu.checkpoint_backings()?
                .into_iter()
                .map(|(pointer, bytes)| (pointer.as_ptr() as usize, bytes))
                .collect(),
        ),
        Operation::SetGuestClock(clock) => {
            cpu.set_guest_clock(clock)?;
            context.clock.set(Some(clock));
            Value::Unit
        }
        Operation::SetFastCounters(counters) => {
            cpu.set_fast_counters(counters)?;
            Value::Unit
        }
        Operation::SetInterruptRegisterPort(port) => {
            cpu.set_interrupt_register_port(port)?;
            Value::Unit
        }
        Operation::SetWindowEvents(events, core) => {
            cpu.set_window_events(events, core)?;
            Value::Unit
        }
        Operation::ReadRegister(register, bytes) => {
            let mut out = vec![0; bytes];
            let read = cpu.read_register(register, &mut out)?;
            out.truncate(read);
            Value::Bytes(out)
        }
        Operation::WriteRegister(register, bytes) => {
            cpu.write_register(register, &bytes)?;
            Value::Unit
        }
        Operation::Coprocessor(register, value) => Value::U64(cpu.coprocessor(register, value)?),
        Operation::ReadMemory(address, bytes) => {
            let mut out = vec![0; bytes];
            cpu.read_memory(address, &mut out)?;
            Value::Bytes(out)
        }
        Operation::Translate(address, access) => Value::U64(cpu.translate(address, access)?),
        Operation::ReadVirtual(address, access, bytes) => {
            let mut out = vec![0; bytes];
            cpu.read_virtual(address, access, &mut out)?;
            Value::Bytes(out)
        }
        Operation::WriteMemory(address, bytes) => {
            cpu.write_memory(address, &bytes)?;
            Value::Unit
        }
        Operation::MemoryWritten(address, bytes) => {
            cpu.memory_written(address, bytes)?;
            Value::Unit
        }
        Operation::BackingWritten(physical, pointer, bytes) => {
            unsafe {
                cpu.backing_written(
                    physical,
                    NonNull::new(pointer as *mut u8).ok_or("null backing pointer")?,
                    bytes,
                )?;
            }
            Value::Unit
        }
        Operation::MemoryRegions => Value::MemoryRegions(cpu.memory_regions()?),
        Operation::MapBacking(address, bytes, permissions, pointer) => {
            unsafe {
                cpu.map_backing(
                    address,
                    bytes,
                    permissions,
                    NonNull::new(pointer as *mut u8).ok_or("null backing pointer")?,
                )?;
            }
            Value::Unit
        }
        Operation::MapPhysical(address, physical, bytes, permissions, pointer) => {
            unsafe {
                cpu.map_physical(
                    address,
                    physical,
                    bytes,
                    permissions,
                    NonNull::new(pointer as *mut u8).ok_or("null backing pointer")?,
                )?;
            }
            Value::Unit
        }
        Operation::ReplacePhysical(address, physical, bytes, permissions, pointer) => {
            unsafe {
                cpu.replace_physical(
                    address,
                    physical,
                    bytes,
                    permissions,
                    NonNull::new(pointer as *mut u8).ok_or("null backing pointer")?,
                )?;
            }
            Value::Unit
        }
        Operation::MapZeroed(address, bytes, permissions) => {
            cpu.map_zeroed(address, bytes, permissions)?;
            Value::Unit
        }
        Operation::MapMmio(address, bytes, callback, fast_reads, shared_mmio) => {
            context
                .callback_addresses
                .borrow_mut()
                .insert(callback, (address, bytes as u64));
            let data = context.callback_context(callback);
            // The mapping owns this distinct callback context until unmap.
            unsafe { (*data.cast::<CallbackContext>()).shared_mmio = shared_mmio.clone() };
            let callbacks = Mmio {
                read: mmio_read,
                write: mmio_write,
                data,
            };
            unsafe {
                if !fast_reads.is_empty() {
                    match (engine, shared_mmio) {
                        (Engine::Aprofile(cpu), Some(shared)) => {
                            cpu.map_window_mmio(address, bytes, callbacks, fast_reads, shared)?;
                        }
                        (Engine::External(cpu), Some(shared))
                            if cpu.supports_isolated_clocked_polls() =>
                        {
                            cpu.map_mmio_shared(address, bytes, callbacks, fast_reads, shared)?;
                        }
                        (Engine::External(cpu), Some(_))
                            if cpu.supports_projected_device_reads() =>
                        {
                            cpu.map_mmio_projected(
                                address,
                                bytes,
                                callbacks,
                                fast_reads,
                                project_shared_read,
                            )?;
                        }
                        _ => cpu.map_mmio_fast(address, bytes, callbacks, fast_reads)?,
                    }
                } else if matches!(engine, Engine::External(cpu) if cpu.supports_projected_device_reads())
                    && shared_mmio.is_some()
                {
                    cpu.map_mmio_projected(
                        address,
                        bytes,
                        callbacks,
                        Vec::new(),
                        project_shared_read,
                    )?;
                } else {
                    cpu.map_mmio(address, bytes, callbacks)?;
                }
            }
            Value::Unit
        }
        Operation::Unmap(address, bytes) => {
            cpu.unmap(address, bytes)?;
            Value::Unit
        }
        Operation::Protect(address, bytes, permissions) => {
            cpu.protect(address, bytes, permissions)?;
            Value::Unit
        }
        Operation::InvalidateCode(range) => {
            cpu.invalidate_code(range)?;
            Value::Unit
        }
        Operation::RevalidateCode => {
            cpu.revalidate_code()?;
            Value::Unit
        }
        Operation::TightenInstructionLimit(total) => {
            cpu.tighten_instruction_limit(total)?;
            Value::Unit
        }
        Operation::Progress => Value::OptionalU64(context.progress(engine)),
        Operation::Stop => {
            if context.domain.borrow().is_some() {
                context.pause_requested.store(1, Ordering::Release);
            }
            cpu.stop()?;
            Value::Unit
        }
        Operation::StopBeforeInstruction => {
            cpu.stop_before_instruction()?;
            Value::Unit
        }
        Operation::RprofileIdentity(value) => Value::Identity(cpu.rprofile_identity(value)?),
        Operation::SetInterrupt(line, asserted) => {
            cpu.set_interrupt(line, asserted)?;
            Value::Unit
        }
        Operation::Snapshot(previous) => {
            let snapshots = context.snapshots.borrow();
            let previous = previous.and_then(|token| snapshots.get(&token).map(Box::as_ref));
            let snapshot = cpu.snapshot(previous)?;
            drop(snapshots);
            context.retain_snapshot(snapshot)?
        }
        Operation::ImportSnapshot(bytes) => {
            context.retain_snapshot(cpu.import_snapshot(&bytes)?)?
        }
        Operation::ExportSnapshot(token) => Value::Bytes(
            context
                .snapshots
                .borrow()
                .get(&token)
                .ok_or("unknown worker snapshot token")?
                .export()?,
        ),
        Operation::Restore(token) => {
            let snapshots = context.snapshots.borrow();
            let snapshot = snapshots
                .get(&token)
                .ok_or("unknown worker snapshot token")?;
            cpu.restore(snapshot.as_ref())?;
            Value::Unit
        }
        Operation::InstallHooks(hooks) => {
            let mut installed = Vec::with_capacity(hooks.len());
            for (callback, kind) in hooks {
                if matches!(kind, HookKind::Synchronization) && cpu.model() == Model::CortexM4 {
                    // Raw M-profile has no separate barrier event. The proxy
                    // serves these observers with its owner-serviced writes.
                    let key = usize::MAX - callback;
                    context.virtual_hooks.borrow_mut().insert(key);
                    installed.push((
                        HookId {
                            owner: cpu.identity(),
                            key,
                        },
                        callback,
                    ));
                    continue;
                }
                let data = context.callback_context(callback);
                let hook = match kind {
                    HookKind::Instruction(range) => Hook::Instruction {
                        callback: instruction,
                        data,
                        range,
                    },
                    HookKind::Block(range) => Hook::Block {
                        callback: block,
                        data,
                        range,
                    },
                    HookKind::Exception => Hook::Exception {
                        callback: exception,
                        data,
                    },
                    HookKind::Synchronization => Hook::Synchronization {
                        callback: synchronization,
                        data,
                    },
                    HookKind::Memory { read, write, range } => Hook::Memory {
                        callback: memory,
                        data,
                        read,
                        write,
                        range,
                    },
                    HookKind::CompletedStore(range) => Hook::CompletedStore {
                        callback: memory,
                        data,
                        range,
                    },
                    HookKind::Fault => Hook::Fault {
                        callback: fault,
                        data,
                    },
                };
                match unsafe { cpu.install_hook(hook) } {
                    Ok(hook) => installed.push((hook, callback)),
                    Err(error) => {
                        context.callback_contexts.borrow_mut().remove(&callback);
                        for (hook, callback) in installed {
                            if !context.virtual_hooks.borrow_mut().remove(&hook.key) {
                                cpu.remove_hook(hook)?;
                            }
                            context.callback_contexts.borrow_mut().remove(&callback);
                        }
                        return Err(error);
                    }
                }
            }
            Value::Hooks(installed.into_iter().map(|(hook, _)| hook).collect())
        }
        Operation::RemoveHooks(hooks) => {
            for (hook, callback) in hooks {
                if !context.virtual_hooks.borrow_mut().remove(&hook.key) {
                    cpu.remove_hook(hook)?;
                }
                context.callback_contexts.borrow_mut().remove(&callback);
            }
            Value::Unit
        }
        Operation::ObserveBackings(ranges) => {
            let ranges = ranges
                .into_iter()
                .map(|range| BackingObserver {
                    backing: NonNull::new(range.backing as *mut u8).expect("checked backing"),
                    bytes: range.bytes,
                    bitmap: NonNull::new(range.bitmap as *mut std::sync::atomic::AtomicU64)
                        .expect("checked bitmap"),
                    page_shift: range.page_shift,
                    summary: range
                        .summary
                        .and_then(|address| NonNull::new(address as *mut _)),
                })
                .collect::<Vec<_>>();
            unsafe { cpu.observe_backings(&ranges)? };
            Value::Unit
        }
        Operation::WatchStores(address, bytes) => {
            cpu.watch_stores(address, bytes)?;
            Value::Unit
        }
        Operation::HookWatched(hook, watched) => {
            cpu.hook_watched(hook, watched)?;
            Value::Unit
        }
        Operation::PreciseStorePc(on) => {
            cpu.precise_store_pc(on)?;
            Value::Unit
        }
        Operation::BackingPointer(address, bytes) => Value::OptionalU64(
            cpu.backing_pointer(address, bytes)
                .map(|p| p.as_ptr() as usize as u64),
        ),
        Operation::MemoryRestartBoundary(range) => {
            Value::Hooks(vec![cpu.install_memory_restart_boundary(range)?])
        }
        Operation::TranslationHooks(callback) => {
            let hooks = callback.map(|id| TranslationHooks {
                classify,
                restart,
                data: context.callback_context(id),
            });
            if let Err(error) = unsafe { cpu.translation_hooks(hooks) } {
                if let Some(id) = callback {
                    context.callback_contexts.borrow_mut().remove(&id);
                }
                return Err(error);
            }
            if let Some(old) = context.translation_callback.replace(callback) {
                context.callback_contexts.borrow_mut().remove(&old);
            }
            Value::Unit
        }
        Operation::CodeStore(installed) => {
            // The engine keeps the user pointer until the observer is removed,
            // so the boxed context lives in the loop for exactly that long.
            let mut held = context.code_store.borrow_mut();
            // Box first so the pointer handed to the engine is the boxed
            // context, not a stack copy that dies with this call.
            *held = installed.map(|context| {
                Box::new(CodeStoreContext {
                    callback: context.callback,
                    data: context.data,
                })
            });
            let (trampoline, user) = match held.as_mut() {
                Some(context) => (
                    Some(crate::code_store_trampoline as unsafe fn(*mut c_void, u64, usize)),
                    (&mut **context as *mut CodeStoreContext).cast::<c_void>(),
                ),
                None => (None, std::ptr::null_mut()),
            };
            unsafe { cpu.observe_code_stores(trampoline, user)? };
            drop(held);
            Value::Unit
        }
        Operation::RetryBlock(instructions) => {
            cpu.retry_block(instructions)?;
            Value::Unit
        }
        Operation::Restart => {
            cpu.request_restart()?;
            Value::Unit
        }
        Operation::StopOnEl3Transitions => {
            cpu.stop_on_el3_transitions()?;
            Value::Unit
        }
        Operation::ExitCounters => Value::Counters(cpu.exit_counters()?.into_iter().collect()),
        Operation::GateStoreHooks(domain) => {
            let local = domain.is_some() && context.domain.borrow().is_some();
            let gated = cpu.gate_store_hooks(domain)?;
            context.local_store_observer.set(local && gated);
            Value::U64(gated.into())
        }
        Operation::SetArmv7aAffinity(mpidr) => {
            cpu.set_armv7a_affinity(mpidr)?;
            Value::Unit
        }
        Operation::SetArmv7aConfigurationBase(cbar, cycles_per_tick) => {
            cpu.set_armv7a_native_cbar(cbar, cycles_per_tick)?;
            Value::Unit
        }
        Operation::SetArmv7aOwnerExclusives(on) => {
            cpu.set_armv7a_owner_exclusives(on)?;
            Value::Unit
        }
        Operation::SetArmv7aExclusiveContext(monitors, owner) => {
            cpu.set_armv7a_exclusive_context(monitors, owner);
            Value::Unit
        }
        Operation::SelectArmv7aAffinityPolicy(policy) => {
            cpu.select_armv7a_affinity_policy(policy)?;
            Value::Unit
        }
        Operation::SetWindowSoleProcessor(sole) => {
            cpu.set_window_sole_processor(sole);
            Value::Unit
        }
        Operation::SetDeviceReadAnchor(anchor) => {
            cpu.set_device_read_anchor(anchor);
            Value::Unit
        }
        Operation::ExceptionEntries => Value::ExceptionEntries(cpu.exception_entries()),
        Operation::StartGuestProfile => {
            cpu.start_guest_profile()?;
            Value::Unit
        }
        Operation::GuestProfilePhase(phase) => {
            cpu.guest_profile_phase(phase)?;
            Value::Unit
        }
        Operation::WatchGuestEntries(addresses) => {
            cpu.watch_guest_entries(&addresses)?;
            Value::Unit
        }
        Operation::TakeGuestEntrySamples => Value::GuestSamples(cpu.take_guest_entry_samples()?),
        Operation::FinishGuestProfile => Value::GuestBlocks(cpu.finish_guest_profile()?),
    };
    Ok(result)
}

impl CpuWorker {
    fn receive_reply<T>(&self, response: &Receiver<T>) -> Result<T, mpsc::RecvError> {
        handoff_recv(response)
    }

    fn accounting_accessible(&self) -> bool {
        !self.running.get()
            || self.callback_depth.get() != 0
            || self.pending_callback.borrow().is_some()
    }
    fn rpc(&self, operation: Operation) -> Result<Value, String> {
        #[cfg(test)]
        self.rpc_calls.set(self.rpc_calls.get() + 1);
        let counter = operation.counter();
        let (reply, response) = mpsc::channel();
        self.commands
            .send(Message::Request { operation, reply })
            .map_err(|_| "Unicorn CPU worker disconnected")?;
        if let Some(counter) = counter {
            let count = &self.rpc_counts[counter as usize];
            count.set(count.get().saturating_add(1));
        }
        self.receive_reply(&response)
            .map_err(|_| "Unicorn CPU worker reply disconnected")?
    }
    fn unit(&self, operation: Operation) -> Result<(), String> {
        match self.rpc(operation)? {
            Value::Unit => Ok(()),
            _ => Err("Unicorn CPU worker returned an unexpected reply".into()),
        }
    }
    fn next_callback(&self) -> Result<usize, String> {
        let id = self.next_callback.get();
        self.next_callback
            .set(id.checked_add(1).ok_or("callback identity overflow")?);
        Ok(id)
    }

    /// Merge a domain report the worker sent with a run event.
    fn record_domain(&self, report: DomainReport) {
        if !self.domain_adopted.get() {
            return;
        }
        let mut slot = self.domain_report.borrow_mut();
        match slot.as_mut() {
            Some(accumulated) => {
                accumulated.effects.extend(report.effects);
                accumulated.wakes.extend(report.wakes);
                accumulated.written.extend(report.written);
                accumulated.next_event = report.next_event;
                accumulated.now = report.now;
            }
            None => *slot = Some(report),
        }
    }
    fn service_callback(&self, callback: usize, call: CallbackCall) -> CallbackResult {
        if let CallbackCall::MProfile(observation) = call {
            let Some(callback) = self.mprofile_batch.get() else {
                return CallbackResult::Error;
            };
            self.callback_depth.set(self.callback_depth.get() + 1);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                (callback.observe)(callback.data, observation)
            }));
            self.callback_depth.set(self.callback_depth.get() - 1);
            return result.map_or(CallbackResult::Error, CallbackResult::MProfile);
        }
        let entry = self
            .callbacks
            .borrow()
            .get(&callback)
            .map(|entry| match entry {
                CallbackEntry::Mmio(mmio) => CallbackEntry::Mmio(*mmio),
                CallbackEntry::Hook(hook) => CallbackEntry::Hook(*hook),
                CallbackEntry::Translation(hooks) => CallbackEntry::Translation(*hooks),
            });
        let Some(entry) = entry else {
            return CallbackResult::Error;
        };
        self.callback_depth
            .set(self.callback_depth.get().saturating_add(1));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            if self.model == Model::CortexM4
                && self.execution_policy.get() == ExecutionPolicy::Interactive
                && matches!(
                    call,
                    CallbackCall::Memory {
                        access: Access::Write,
                        ..
                    } | CallbackCall::MmioWrite { .. }
                )
            {
                let barriers: Vec<_> = self
                    .callbacks
                    .borrow()
                    .values()
                    .filter_map(|entry| match entry {
                        CallbackEntry::Hook(Hook::Synchronization { callback, data }) => {
                            Some((*callback, *data))
                        }
                        _ => None,
                    })
                    .collect();
                for (barrier, data) in barriers {
                    barrier(data);
                }
            }
            match (entry, call) {
                (CallbackEntry::Mmio(mmio), CallbackCall::MmioRead { offset, size }) => {
                    CallbackResult::U64((mmio.read)(offset, size, mmio.data))
                }
                (
                    CallbackEntry::Mmio(mmio),
                    CallbackCall::MmioWrite {
                        offset,
                        size,
                        value,
                    },
                ) => {
                    (mmio.write)(offset, size, value, mmio.data);
                    CallbackResult::Unit
                }
                (
                    CallbackEntry::Hook(Hook::Instruction { callback, data, .. }),
                    CallbackCall::Instruction { address, size },
                ) => {
                    callback(address, size, data);
                    CallbackResult::Unit
                }
                (
                    CallbackEntry::Hook(Hook::Block { callback, data, .. }),
                    CallbackCall::Block(block),
                ) => {
                    callback(block, data);
                    CallbackResult::Unit
                }
                (
                    CallbackEntry::Hook(Hook::Exception { callback, data }),
                    CallbackCall::Exception(exception),
                ) => {
                    callback(exception, data);
                    CallbackResult::Unit
                }
                (
                    CallbackEntry::Hook(Hook::Synchronization { callback, data }),
                    CallbackCall::Synchronization,
                ) => {
                    callback(data);
                    CallbackResult::Unit
                }
                (
                    CallbackEntry::Hook(
                        Hook::Memory { callback, data, .. }
                        | Hook::CompletedStore { callback, data, .. },
                    ),
                    CallbackCall::Memory {
                        access,
                        address,
                        size,
                        value,
                    },
                ) => {
                    callback(access, address, size, value, data);
                    CallbackResult::Unit
                }
                (
                    CallbackEntry::Hook(Hook::Fault { callback, data }),
                    CallbackCall::Fault {
                        fault,
                        address,
                        size,
                        value,
                    },
                ) => CallbackResult::Bool(callback(fault, address, size, value, data)),
                (CallbackEntry::Translation(hooks), CallbackCall::Classify { address, word }) => {
                    CallbackResult::Translation((hooks.classify)(hooks.data, address, word))
                }
                (CallbackEntry::Translation(hooks), CallbackCall::Restart(pc)) => {
                    (hooks.restart)(hooks.data, pc);
                    CallbackResult::Unit
                }
                _ => CallbackResult::Error,
            }
        }));
        self.callback_depth
            .set(self.callback_depth.get().saturating_sub(1));
        result.unwrap_or(CallbackResult::Error)
    }

    fn request_worker_pause(&self) {
        self.pause_requested.store(1, Ordering::Release);
        if let Some(exit) = &self.run_exit {
            exit.request();
        }
    }

    fn start(
        &self,
        request: Run,
        mode: RunMode,
        observer: Option<MProfileBatchCallback>,
    ) -> Result<RunToken, ExecutionError> {
        if self.running.get() {
            return Err(ExecutionError::Backend(
                "nested Unicorn worker execution is refused".into(),
            ));
        }
        let id = self.next_run.get();
        self.next_run.set(id.wrapping_add(1).max(1));
        let run = RunToken::new(self.identity, id);
        self.pause_requested.store(0, Ordering::Release);
        self.stopped_progress.set(None);
        self.stopped_idle.set(0);
        self.stopped_pc.set(None);
        self.stopped_pstate.set(None);
        self.stopped_scr_el3.set(None);
        if !self.external_mprofile && !self.external_aprofile {
            self.loop_window.set(None);
        }
        self.pending_callback.borrow_mut().take();
        self.run_result.borrow_mut().take();
        self.mprofile_batch.set(observer);
        if self
            .commands
            .send(Message::Run {
                id,
                request,
                mode,
                clock: self.next_clock.take(),
                domain_anchor: self.domain_anchor.get().map(|anchor| DomainAnchor {
                    entries: 0,
                    ..anchor
                }),
            })
            .is_err()
        {
            self.mprofile_batch.set(None);
            return Err(ExecutionError::Backend(
                "Unicorn CPU worker disconnected".into(),
            ));
        }
        self.active_run.set(Some(run));
        self.running.set(true);
        Ok(run)
    }

    fn wait_for_run(&self, run: RunToken) -> Result<Exit, ExecutionError> {
        let previous = self.ordered_run.replace(true);
        let result = (|| {
            loop {
                match self.receive_run_event(run, true)? {
                    RunStatus::Running => continue,
                    RunStatus::CallbackPending => self.service_pending_callback(run)?,
                    RunStatus::Complete(result) => return result,
                }
            }
        })();
        self.ordered_run.set(previous);
        self.mprofile_batch.set(None);
        result
    }

    fn validate_run(&self, run: RunToken) -> Result<(), ExecutionError> {
        if run.owner() != self.identity || self.active_run.get() != Some(run) {
            return Err(ExecutionError::Backend(
                "run token belongs to a different or inactive Unicorn run".into(),
            ));
        }
        Ok(())
    }

    fn record_event(&self, run: RunToken, event: Event) -> Result<RunStatus, ExecutionError> {
        match event {
            Event::Callback {
                id,
                callback,
                call,
                progress,
                idle,
                pc,
                pstate,
                domain,
            } => {
                self.record_domain(domain);
                if self.pending_callback.borrow().is_some() {
                    return Err(ExecutionError::Backend(
                        "Unicorn worker sent a second callback before the first was serviced"
                            .into(),
                    ));
                }
                self.callback_events
                    .set(self.callback_events.get().saturating_add(1));
                let callback_counter = WorkerCallbackCounter::for_call(&call);
                let count = &self.callback_counts[callback_counter as usize];
                count.set(count.get().saturating_add(1));
                self.stopped_progress.set(progress);
                self.stopped_idle.set(idle);
                self.stopped_pc.set(pc);
                self.stopped_pstate.set(pstate);
                *self.pending_callback.borrow_mut() =
                    Some((id, callback, call, progress, pc, pstate));
                Ok(RunStatus::CallbackPending)
            }
            Event::RunComplete {
                id,
                result,
                progress,
                idle,
                pc,
                pstate,
                domain,
                scr_el3,
            } if id == run.sequence() => {
                self.record_domain(domain);
                self.running.set(false);
                self.mprofile_batch.set(None);
                self.stopped_progress.set(progress);
                self.stopped_idle.set(idle);
                self.stopped_pc.set(pc);
                self.stopped_pstate.set(pstate);
                self.stopped_scr_el3.set(scr_el3);
                if !self.external_mprofile && !self.external_aprofile {
                    self.loop_window.set(Some(false));
                }
                *self.run_result.borrow_mut() = Some(result.clone());
                Ok(RunStatus::Complete(result))
            }
            Event::RunComplete { .. } => Ok(RunStatus::Running),
        }
    }

    fn receive_run_event(&self, run: RunToken, wait: bool) -> Result<RunStatus, ExecutionError> {
        self.validate_run(run)?;
        if self.pending_callback.borrow().is_some() {
            return Ok(RunStatus::CallbackPending);
        }
        if let Some(result) = self.run_result.borrow().as_ref() {
            return Ok(RunStatus::Complete(result.clone()));
        }
        if !self.running.get() {
            return Err(ExecutionError::Backend(
                "Unicorn worker lost an active run without a completion event".into(),
            ));
        }
        loop {
            let event = if wait {
                self.receive_reply(&self.events.borrow()).map_err(|_| {
                    ExecutionError::Backend("Unicorn CPU worker disconnected".into())
                })?
            } else {
                match self.events.borrow_mut().try_recv() {
                    Ok(event) => event,
                    Err(mpsc::TryRecvError::Empty) => return Ok(RunStatus::Running),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let error =
                            ExecutionError::Backend("Unicorn CPU worker disconnected".into());
                        self.running.set(false);
                        *self.run_result.borrow_mut() = Some(Err(error.clone()));
                        return Ok(RunStatus::Complete(Err(error)));
                    }
                }
            };
            match self.record_event(run, event)? {
                RunStatus::Running => continue,
                status => return Ok(status),
            }
        }
    }
}

impl CpuWorker {
    fn map_worker_mmio(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
        shared: Option<Arc<dyn SharedMmio>>,
    ) -> Result<(), String> {
        let id = self.next_callback()?;
        self.callbacks
            .borrow_mut()
            .insert(id, CallbackEntry::Mmio(callbacks));
        if let Err(error) = self.unit(Operation::MapMmio(address, bytes, id, fast_reads, shared)) {
            self.callbacks.borrow_mut().remove(&id);
            return Err(error);
        }
        Ok(())
    }
}

impl Cpu for CpuWorker {
    fn set_poll_loops(&self, enabled: bool) -> Result<(), String> {
        self.unit(Operation::SetPollLoops(enabled))
    }
    fn set_loop_mode(&self, mode: loops::LoopMode) -> Result<(), String> {
        self.unit(Operation::SetLoopMode(mode))
    }
    fn set_loop_window(&self, stable: bool) -> Result<(), String> {
        if self.loop_window.get() == Some(stable) {
            return Ok(());
        }
        self.unit(Operation::SetLoopWindow(stable))?;
        self.loop_window.set(Some(stable));
        Ok(())
    }
    fn set_exclusive_store_yield(&self, on: bool) -> Result<(), String> {
        if self.exclusive_store_yield.get() == on {
            return Ok(());
        }
        self.unit(Operation::SetExclusiveStoreYield(on))?;
        self.exclusive_store_yield.set(on);
        Ok(())
    }
    fn hook_count(&self) -> Option<usize> {
        (self.model == Model::CortexM4).then(|| {
            self.hooks
                .borrow()
                .values()
                .filter(|hook| {
                    !matches!(
                        self.callbacks.borrow().get(&hook.callback),
                        Some(CallbackEntry::Hook(Hook::Synchronization { .. }))
                    )
                })
                .count()
        })
    }
    fn backing_pointer(&self, address: u64, bytes: usize) -> Option<NonNull<u8>> {
        match self.rpc(Operation::BackingPointer(address, bytes)).ok()? {
            Value::OptionalU64(address) => NonNull::new(address? as usize as *mut u8),
            _ => None,
        }
    }
    fn stop_on_el3_transitions(&self) -> Result<(), String> {
        self.unit(Operation::StopOnEl3Transitions)
    }
    fn identity(&self) -> Identity {
        self.identity
    }
    fn set_execution_policy(&self, policy: ExecutionPolicy) -> Result<(), String> {
        if self.running.get() {
            return Err("execution policy requires a stopped processor".into());
        }
        self.unit(Operation::SetExecutionPolicy(policy))?;
        self.execution_policy.set(policy);
        Ok(())
    }
    fn checkpoint_backings(&self) -> Result<Vec<(NonNull<u8>, usize)>, String> {
        match self.rpc(Operation::CheckpointBackings)? {
            Value::Backings(backings) => backings
                .into_iter()
                .map(|(pointer, bytes)| {
                    Ok((
                        NonNull::new(pointer as *mut u8).ok_or("null backing pointer")?,
                        bytes,
                    ))
                })
                .collect(),
            _ => Err("Unicorn CPU worker returned an unexpected backing list".into()),
        }
    }
    fn exclusive_domain(&self) -> Option<exclusive::Shared> {
        (self.model == Model::CortexR5F || self.board_exclusives)
            .then(|| self.memory.exclusive_domain())
    }
    fn reports_exclusive_writes(&self) -> bool {
        self.model == Model::CortexR5F
            || self.pending_interrupts.is_some()
            || self.reports_worker_writes
    }
    fn gate_store_hooks(&self, domain: Option<exclusive::Shared>) -> Result<bool, String> {
        if let Some((known, active)) = self.external_store_gate.borrow().as_ref() {
            let same = match (known, &domain) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if same {
                return Ok(*active);
            }
        }
        let Value::U64(gated) = self.rpc(Operation::GateStoreHooks(domain.clone()))? else {
            return Err("Unicorn CPU worker returned an unexpected store-hook gate".into());
        };
        let active = gated != 0;
        if self.external_mprofile || self.external_aprofile {
            *self.external_store_gate.borrow_mut() = Some((domain, active));
        }
        Ok(active)
    }
    fn start_guest_profile(&self) -> Result<(), String> {
        self.unit(Operation::StartGuestProfile)
    }
    fn guest_profile_phase(&self, phase: GuestProfilePhase) -> Result<(), String> {
        self.unit(Operation::GuestProfilePhase(phase))
    }
    fn watch_guest_entries(&self, addresses: &[u64]) -> Result<(), String> {
        self.unit(Operation::WatchGuestEntries(addresses.to_vec()))
    }
    fn take_guest_entry_samples(&self) -> Result<Vec<GuestEntrySample>, String> {
        match self.rpc(Operation::TakeGuestEntrySamples)? {
            Value::GuestSamples(samples) => Ok(samples),
            _ => Err("Unicorn CPU worker returned an unexpected reply".into()),
        }
    }
    fn finish_guest_profile(&self) -> Result<Option<Vec<GuestBlockCount>>, String> {
        match self.rpc(Operation::FinishGuestProfile)? {
            Value::GuestBlocks(blocks) => Ok(blocks),
            _ => Err("Unicorn CPU worker returned an unexpected reply".into()),
        }
    }
    fn exception_entries(&self) -> Option<armv7a::Entries> {
        match self.rpc(Operation::ExceptionEntries).ok()? {
            Value::ExceptionEntries(entries) => entries,
            _ => None,
        }
    }
    fn set_armv7a_affinity(&self, mpidr: u32) -> Result<(), String> {
        self.unit(Operation::SetArmv7aAffinity(mpidr))
    }
    fn set_armv7a_native_cbar(&self, cbar: u32, cycles_per_tick: u64) -> Result<(), String> {
        self.unit(Operation::SetArmv7aConfigurationBase(cbar, cycles_per_tick))
    }
    fn set_armv7a_owner_exclusives(&self, on: bool) -> Result<(), String> {
        self.unit(Operation::SetArmv7aOwnerExclusives(on))
    }
    fn set_armv7a_exclusive_context(&self, monitors: exclusive::Shared, owner: exclusive::Owner) {
        let _ = self.unit(Operation::SetArmv7aExclusiveContext(monitors, owner));
    }
    fn select_armv7a_affinity_policy(&self, policy: ExecutionPolicy) -> Result<(), String> {
        self.unit(Operation::SelectArmv7aAffinityPolicy(policy))
    }
    fn set_window_sole_processor(&self, sole: bool) {
        if self.sole_window_processor.get() == Some(sole) {
            return;
        }
        let _ = self.unit(Operation::SetWindowSoleProcessor(sole));
        self.sole_window_processor.set(Some(sole));
    }
    fn supports_projected_device_reads(&self) -> bool {
        self.supports_projected_device_reads
    }
    fn set_device_read_anchor(&self, anchor: Option<DeviceReadAnchor>) {
        if matches!(self.device_read_anchor.get(), Some(None)) && anchor.is_none() {
            return;
        }
        let _ = self.unit(Operation::SetDeviceReadAnchor(anchor));
        self.device_read_anchor.set(Some(anchor));
    }
    fn model(&self) -> Model {
        self.model
    }
    fn features(&self) -> Features {
        self.features
    }
    fn set_guest_clock(&self, clock: Clock) -> Result<(), String> {
        if (self.pending_interrupts.is_some()
            || self.external_mprofile && self.features.guest_clock)
            && !self.running.get()
        {
            clock.after(0)?;
            self.next_clock.set(Some(clock));
            return Ok(());
        }
        self.unit(Operation::SetGuestClock(clock))
    }
    fn set_domain_anchor(&self, anchor: Option<DomainAnchor>) {
        self.domain_anchor.set(anchor);
    }
    fn owns_domain_thread(&self) -> bool {
        self.external_mprofile
    }
    fn adopt_domain(
        &self,
        service: Box<dyn DomainService>,
        windows: Vec<DomainWindow>,
        core: usize,
    ) -> Result<(), String> {
        if self.running.get() {
            return Err("device domain requires a stopped processor".into());
        }
        let (reply, response) = mpsc::channel();
        self.commands
            .send(Message::AdoptDomain {
                service,
                windows,
                core,
                anchor: self.domain_anchor.get(),
                reply,
            })
            .map_err(|_| "Unicorn CPU worker disconnected")?;
        response
            .recv()
            .map_err(|_| "Unicorn CPU worker reply disconnected")??;
        self.domain_adopted.set(true);
        Ok(())
    }
    fn take_domain_report(&self) -> Option<DomainReport> {
        self.domain_report.borrow_mut().take()
    }
    fn domain_request(&self, request: Box<dyn Any + Send>) -> Result<Box<dyn Any + Send>, String> {
        // The board owns the proxy and waits for this reply before issuing
        // another request. Reuse the same slot for every domain exchange.
        self.commands
            .send(Message::Domain(request))
            .map_err(|_| "Unicorn CPU worker disconnected")?;
        let (result, report) = self
            .receive_reply(&self.domain_response)
            .map_err(|_| "Unicorn CPU worker reply disconnected")?;
        self.record_domain(report);
        result
    }
    fn domain_notice(&self, notice: Box<dyn Any + Send>) -> Result<(), String> {
        self.commands
            .send(Message::DomainNotice(notice))
            .map_err(|_| "Unicorn CPU worker disconnected".into())
    }
    fn set_fast_counters(&self, counters: Option<FastCounters>) -> Result<(), String> {
        if self.pending_interrupts.is_some() {
            self.unit(Operation::SetFastCounters(counters))?;
        }
        Ok(())
    }
    fn set_interrupt_register_port(
        &self,
        port: Arc<dyn InterruptRegisterPort>,
    ) -> Result<(), String> {
        self.unit(Operation::SetInterruptRegisterPort(port))
    }
    fn set_window_events(
        &self,
        events: Arc<events::WindowEvents>,
        core: usize,
    ) -> Result<(), String> {
        self.unit(Operation::SetWindowEvents(events, core))
    }
    fn read_register(&self, register: Register, out: &mut [u8]) -> Result<usize, String> {
        let cache_scr =
            register == SCR_EL3 && self.pending_interrupts.is_some() && !self.running.get();
        if cache_scr
            && out.len() >= 8
            && let Some(scr) = self.stopped_scr_el3.get()
        {
            out[..8].copy_from_slice(&scr.to_le_bytes());
            return Ok(8);
        }
        let pc_width = if self.model == Model::ArmV8A { 8 } else { 4 };
        if matches!(register, Register::Pc | arm::PC)
            && out.len() >= pc_width
            && (!self.running.get()
                || self.callback_depth.get() != 0
                || self.pending_callback.borrow().is_some()
                || self.run_result.borrow().is_some())
            && let Some(pc) = self.stopped_pc.get()
        {
            out[..pc_width].copy_from_slice(&pc.to_le_bytes()[..pc_width]);
            return Ok(pc_width);
        }
        if matches!(register, Register::Pstate | arm::CPSR)
            && out.len() >= 4
            && (!self.running.get()
                || self.callback_depth.get() != 0
                || self.pending_callback.borrow().is_some()
                || self.run_result.borrow().is_some())
            && let Some(pstate) = self.stopped_pstate.get()
        {
            out[..4].copy_from_slice(&pstate.to_le_bytes()[..4]);
            return Ok(4);
        }
        match self.rpc(Operation::ReadRegister(register, out.len()))? {
            Value::Bytes(bytes) => {
                if bytes.len() > out.len() {
                    return Err("worker register width exceeds output buffer".into());
                }
                if cache_scr && let Ok(bytes) = bytes.as_slice().try_into() {
                    self.stopped_scr_el3.set(Some(u64::from_le_bytes(bytes)));
                }
                out[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            _ => Err("Unicorn CPU worker returned unexpected register bytes".into()),
        }
    }
    fn write_register(&self, register: Register, bytes: &[u8]) -> Result<(), String> {
        if register == SCR_EL3 {
            self.stopped_scr_el3.set(None);
        }
        if matches!(register, Register::Pc | arm::PC) {
            self.stopped_pc.set(None);
            self.stopped_pstate.set(None);
        }
        if matches!(register, Register::Pstate | arm::CPSR) {
            self.stopped_pstate.set(None);
        }
        self.unit(Operation::WriteRegister(register, bytes.to_vec()))
    }
    fn coprocessor(&self, register: arm::Coprocessor, value: Option<u64>) -> Result<u64, String> {
        match self.rpc(Operation::Coprocessor(register, value))? {
            Value::U64(value) => Ok(value),
            _ => Err("Unicorn CPU worker returned an unexpected coprocessor value".into()),
        }
    }
    fn read_memory(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        match self.rpc(Operation::ReadMemory(address, out.len()))? {
            Value::Bytes(bytes) if bytes.len() == out.len() => {
                out.copy_from_slice(&bytes);
                Ok(())
            }
            Value::Bytes(_) => Err("worker memory read returned an unexpected length".into()),
            _ => Err("Unicorn CPU worker returned unexpected memory bytes".into()),
        }
    }
    fn translate(&self, address: u64, access: Access) -> Result<u64, String> {
        match self.rpc(Operation::Translate(address, access))? {
            Value::U64(address) => Ok(address),
            _ => Err("Unicorn CPU worker returned an unexpected translation".into()),
        }
    }
    fn read_virtual(&self, address: u64, access: Access, out: &mut [u8]) -> Result<(), String> {
        match self.rpc(Operation::ReadVirtual(address, access, out.len()))? {
            Value::Bytes(bytes) if bytes.len() == out.len() => {
                out.copy_from_slice(&bytes);
                Ok(())
            }
            Value::Bytes(_) => Err("worker virtual read returned an unexpected length".into()),
            _ => Err("Unicorn CPU worker returned unexpected virtual bytes".into()),
        }
    }
    fn write_memory(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.unit(Operation::WriteMemory(address, bytes.to_vec()))
    }
    fn memory_written(&self, address: u64, bytes: usize) -> Result<(), String> {
        self.unit(Operation::MemoryWritten(address, bytes))
    }
    unsafe fn backing_written(
        &self,
        physical: u64,
        backing: NonNull<u8>,
        bytes: usize,
    ) -> Result<(), String> {
        self.unit(Operation::BackingWritten(
            physical,
            backing.as_ptr() as usize,
            bytes,
        ))
    }
    fn memory_regions(&self) -> Result<Vec<MemoryRegion>, String> {
        match self.rpc(Operation::MemoryRegions)? {
            Value::MemoryRegions(regions) => Ok(regions),
            _ => Err("Unicorn CPU worker returned unexpected memory regions".into()),
        }
    }
    unsafe fn map_backing(
        &self,
        address: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        self.unit(Operation::MapBacking(
            address,
            bytes,
            permissions,
            backing.as_ptr() as usize,
        ))
    }
    unsafe fn map_physical(
        &self,
        address: u64,
        physical: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        self.unit(Operation::MapPhysical(
            address,
            physical,
            bytes,
            permissions,
            backing.as_ptr() as usize,
        ))
    }
    unsafe fn replace_physical(
        &self,
        address: u64,
        physical: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        self.unit(Operation::ReplacePhysical(
            address,
            physical,
            bytes,
            permissions,
            backing.as_ptr() as usize,
        ))
    }
    fn map_zeroed(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        self.unit(Operation::MapZeroed(address, bytes, permissions))
    }
    unsafe fn map_mmio(&self, address: u64, bytes: usize, callbacks: Mmio) -> Result<(), String> {
        self.map_worker_mmio(address, bytes, callbacks, Vec::new(), None)
    }
    unsafe fn map_mmio_fast(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
    ) -> Result<(), String> {
        self.map_worker_mmio(address, bytes, callbacks, fast_reads, None)
    }
    unsafe fn map_mmio_shared(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
        shared: Arc<dyn SharedMmio>,
    ) -> Result<(), String> {
        self.map_worker_mmio(address, bytes, callbacks, fast_reads, Some(shared))
    }
    fn unmap(&self, address: u64, bytes: usize) -> Result<(), String> {
        self.unit(Operation::Unmap(address, bytes))
    }
    fn protect(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        self.unit(Operation::Protect(address, bytes, permissions))
    }
    fn invalidate_code(&self, range: Option<(u64, u64)>) -> Result<(), String> {
        self.unit(Operation::InvalidateCode(range))
    }
    fn revalidate_code(&self) -> Result<(), String> {
        self.unit(Operation::RevalidateCode)
    }
    fn start_run(&self, request: Run) -> Result<RunToken, ExecutionError> {
        self.start(request, RunMode::Plain, None)
    }
    fn try_start_window_run(
        &self,
        request: Run,
        start: Option<Arc<RunStart>>,
    ) -> Result<Option<RunToken>, ExecutionError> {
        let mode = if self.external_aprofile {
            start.map_or(RunMode::Plain, RunMode::Coordinated)
        } else {
            RunMode::Plain
        };
        self.start(request, mode, None).map(Some)
    }
    fn supports_instruction_grants(&self) -> bool {
        if self.external_aprofile {
            self.external_instruction_grants
        } else {
            self.pending_interrupts.is_some()
        }
    }
    fn instruction_grant_hint(&self) -> Option<NonZeroU64> {
        self.instruction_grant_hint
    }
    fn start_turn(&self, request: Run, turn: RunTurn) -> Result<RunToken, ExecutionError> {
        if !self.supports_instruction_grants() {
            return Err("instruction credit requires a counted AArch64 worker".into());
        }
        self.start(request, RunMode::Bounded(turn), None)
    }
    fn start_local_mprofile(
        &self,
        request: Run,
        controller: Arc<dyn LocalMProfile>,
    ) -> Result<RunToken, ExecutionError> {
        if !self.external_mprofile {
            return Err("worker does not support M-profile batches".into());
        }
        self.start(request, RunMode::MProfileLocal(controller), None)
    }
    unsafe fn start_mprofile_batch(
        &self,
        request: Run,
        callback: MProfileBatchCallback,
    ) -> Result<RunToken, ExecutionError> {
        if !self.external_mprofile {
            return Err("worker does not support M-profile batches".into());
        }
        self.start(request, RunMode::MProfileOwner, Some(callback))
    }
    fn run_mprofile_batch(
        &self,
        request: Run,
        observe: &mut MProfileObserver<'_>,
    ) -> Result<Exit, ExecutionError> {
        unsafe fn observe_local(
            data: *mut c_void,
            event: MProfileObservation,
        ) -> Result<MProfileAction, ExecutionError> {
            let observe = unsafe { &mut *data.cast::<&mut MProfileObserver<'_>>() };
            observe(event)
        }
        let mut observe = observe;
        let callback = MProfileBatchCallback {
            observe: observe_local,
            data: (&mut observe as *mut &mut MProfileObserver<'_>).cast(),
        };
        // The local observer stays on this stack until the worker exits.
        let run = unsafe { self.start_mprofile_batch(request, callback) }?;
        self.wait_for_run(run)
    }

    fn poll_run(&self, run: RunToken) -> Result<RunStatus, ExecutionError> {
        self.receive_run_event(run, false)
    }

    fn request_pause(&self, run: RunToken) -> Result<(), ExecutionError> {
        self.validate_run(run)?;
        if self.running.get() {
            self.request_worker_pause();
            // Counted A-profile blocks sample the shared pause flag before
            // debiting their instructions. A second native wakeup could arrive
            // after that debit and skip the block's body, charging unexecuted
            // instructions. Other native engines still need their own wakeup.
            if !self.external_mprofile && !self.external_aprofile && !self.counted_aprofile {
                Library::request_pause(self.identity).map_err(ExecutionError::Backend)?;
            }
        }
        Ok(())
    }

    fn service_pending_callback(&self, run: RunToken) -> Result<(), ExecutionError> {
        self.validate_run(run)?;
        let Some((id, callback, call, progress, pc, pstate)) =
            self.pending_callback.borrow_mut().take()
        else {
            return Err(ExecutionError::Backend(
                "Unicorn worker has no parked callback to service".into(),
            ));
        };
        self.stopped_progress.set(progress);
        self.stopped_pc.set(pc);
        self.stopped_pstate.set(pstate);
        self.deferred_instruction_limit.set(None);
        self.retried_block.set(false);
        let yields_after_entry = self.owner_accounting
            && !self.ordered_run.get()
            && matches!(
                call,
                CallbackCall::Block(_)
                    | CallbackCall::Instruction { .. }
                    | CallbackCall::MmioRead { .. }
                    | CallbackCall::MmioWrite { .. }
            );
        let result = self.service_callback(callback, call);
        // A concurrent M-profile run can park during translation or while
        // its owner shortens a block. It must be able to reach the next
        // admitted entry. After that entry, return the processor to the
        // cohort before it runs ahead of a peer waiting at a callback.
        if yields_after_entry && !self.retried_block.get() {
            self.request_worker_pause();
        }
        let deferred = self.deferred_instruction_limit.take();
        let tighten = (!matches!(result, CallbackResult::Error))
            .then_some(deferred)
            .flatten();
        let (applied, applied_rx) = if tighten.is_some() {
            let (tx, rx) = mpsc::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        if self
            .commands
            .send(Message::CallbackResponse {
                id,
                result,
                tighten,
                domain: self.domain_anchor.get(),
                applied,
            })
            .is_err()
        {
            let error =
                ExecutionError::Backend("Unicorn CPU worker disconnected during callback".into());
            self.stopped_progress.set(None);
            self.stopped_pc.set(None);
            self.stopped_pstate.set(None);
            self.running.set(false);
            *self.run_result.borrow_mut() = Some(Err(error.clone()));
            return Err(error);
        }
        let applied_result = if let Some(applied) = applied_rx {
            match applied.recv() {
                Ok(result) => result.map_err(ExecutionError::Backend),
                Err(_) => Err(ExecutionError::Backend(
                    "Unicorn CPU worker disconnected while applying callback limit".into(),
                )),
            }
        } else {
            Ok(())
        };
        self.stopped_progress.set(None);
        self.stopped_pc.set(None);
        self.stopped_pstate.set(None);
        applied_result
    }

    fn cancel_pending_callback(&self, run: RunToken) -> Result<(), ExecutionError> {
        self.validate_run(run)?;
        self.request_worker_pause();
        let Some((id, _, _, _, _, _)) = self.pending_callback.borrow_mut().take() else {
            return Ok(());
        };
        if self
            .commands
            .send(Message::CallbackResponse {
                id,
                result: CallbackResult::Error,
                tighten: None,
                domain: None,
                applied: None,
            })
            .is_err()
        {
            let error = ExecutionError::Backend(
                "Unicorn CPU worker disconnected while canceling callback".into(),
            );
            self.stopped_progress.set(None);
            self.stopped_pc.set(None);
            self.stopped_pstate.set(None);
            self.running.set(false);
            *self.run_result.borrow_mut() = Some(Err(error.clone()));
            return Err(error);
        }
        self.stopped_progress.set(None);
        self.stopped_pc.set(None);
        self.stopped_pstate.set(None);
        Ok(())
    }

    fn set_run_wakeup(&self, wakeup: RunWakeup) -> Result<(), String> {
        if self.running.get() {
            return Err("cannot replace Unicorn run wakeup during an active run".into());
        }
        self.commands
            .send(Message::SetRunWakeup(wakeup))
            .map_err(|_| "Unicorn CPU worker disconnected".into())
    }

    fn run(&self, request: Run) -> Result<Exit, ExecutionError> {
        let run = self.start_run(request)?;
        self.wait_for_run(run)
    }
    fn tighten_instruction_limit(&self, total: u64) -> Result<(), String> {
        if self.callback_depth.get() != 0 {
            let total = self
                .deferred_instruction_limit
                .get()
                .map_or(total, |current| current.min(total));
            self.deferred_instruction_limit.set(Some(total));
            return Ok(());
        }
        self.unit(Operation::TightenInstructionLimit(total))
    }
    fn instruction_progress(&self) -> Option<u64> {
        if self.owner_accounting {
            return None;
        }
        if (self.callback_depth.get() != 0
            || self.pending_callback.borrow().is_some()
            || self.run_result.borrow().is_some())
            && let Some(progress) = self.stopped_progress.get()
        {
            return Some(progress);
        }
        match self.rpc(Operation::Progress).ok()? {
            Value::OptionalU64(progress) => progress,
            _ => None,
        }
    }
    fn idle_progress(&self) -> u64 {
        self.stopped_idle.get()
    }
    fn stop(&self) -> Result<(), String> {
        if !self.running.get() && self.callback_depth.get() == 0 {
            return Ok(());
        }
        self.unit(Operation::Stop)
    }
    fn stop_before_instruction(&self) -> Result<(), String> {
        self.unit(Operation::StopBeforeInstruction)
    }
    fn rprofile_identity(&self, value: Option<u32>) -> Result<u32, String> {
        match self.rpc(Operation::RprofileIdentity(value))? {
            Value::Identity(value) => Ok(value),
            _ => Err("Unicorn CPU worker returned unexpected identity".into()),
        }
    }
    fn interrupt_pins(&self) -> Option<Arc<InterruptPins>> {
        self.pending_interrupts.clone()
    }
    fn set_interrupt(&self, line: Interrupt, asserted: bool) -> Result<(), String> {
        if let Some(pending) = &self.pending_interrupts {
            pending.set(line, asserted);
            Ok(())
        } else {
            self.unit(Operation::SetInterrupt(line, asserted))
        }
    }
    fn snapshot(&self, previous: Option<&dyn Snapshot>) -> Result<Box<dyn Snapshot>, String> {
        let previous = previous
            .map(|snapshot| -> Result<u64, String> {
                if snapshot.owner() != self.identity {
                    return Err("CPU snapshot belongs to a different processor".into());
                }
                snapshot
                    .as_any()
                    .downcast_ref::<RemoteSnapshot>()
                    .map(|snapshot| snapshot.token)
                    .ok_or_else(|| "CPU snapshot belongs to a different backend".into())
            })
            .transpose()?;
        let token = match self.rpc(Operation::Snapshot(previous))? {
            Value::Snapshot(token) => token,
            _ => return Err("Unicorn CPU worker returned unexpected snapshot".into()),
        };
        Ok(Box::new(RemoteSnapshot {
            owner: self.identity,
            token,
            commands: self.commands.clone(),
        }))
    }
    fn restore(&self, snapshot: &dyn Snapshot) -> Result<(), String> {
        if snapshot.owner() != self.identity {
            return Err("CPU snapshot belongs to a different processor".into());
        }
        let snapshot = snapshot
            .as_any()
            .downcast_ref::<RemoteSnapshot>()
            .ok_or("CPU snapshot belongs to a different backend")?;
        self.unit(Operation::Restore(snapshot.token))?;
        self.stopped_progress.set(None);
        self.stopped_pc.set(None);
        self.stopped_pstate.set(None);
        self.stopped_scr_el3.set(None);
        self.loop_window.set(None);
        Ok(())
    }
    fn import_snapshot(&self, bytes: &[u8]) -> Result<Box<dyn Snapshot>, String> {
        self.import_bytes(bytes)
    }
    unsafe fn install_hook(&self, hook: Hook) -> Result<HookId, String> {
        Ok(unsafe { self.install_hooks(&[hook]) }?.remove(0))
    }
    fn remove_hook(&self, hook: HookId) -> Result<(), String> {
        self.remove_hooks(&[hook])
    }
    unsafe fn install_hooks(&self, hooks: &[Hook]) -> Result<Vec<HookId>, String> {
        if hooks.is_empty() {
            return Ok(vec![]);
        }
        if hooks
            .iter()
            .any(|hook| matches!(hook, Hook::HostWrite { .. }))
        {
            return Err("host-write hooks require the R-profile backend boundary".into());
        }
        let mut pending = Vec::with_capacity(hooks.len());
        for &hook in hooks {
            let callback = self.next_callback()?;
            let kind = match hook {
                Hook::Instruction { range, .. } => HookKind::Instruction(range),
                Hook::Block { range, .. } => HookKind::Block(range),
                Hook::Exception { .. } => HookKind::Exception,
                Hook::Synchronization { .. } => HookKind::Synchronization,
                Hook::Memory {
                    read, write, range, ..
                } => HookKind::Memory { read, write, range },
                Hook::CompletedStore { range, .. } => HookKind::CompletedStore(range),
                Hook::HostWrite { .. } => {
                    return Err("host-write hooks require the R-profile backend boundary".into());
                }
                Hook::Fault { .. } => HookKind::Fault,
            };
            pending.push((callback, kind, hook));
        }
        let remote = match self.rpc(Operation::InstallHooks(
            pending
                .iter()
                .map(|&(callback, kind, _)| (callback, kind))
                .collect(),
        ))? {
            Value::Hooks(hooks) if hooks.len() == pending.len() => hooks,
            _ => return Err("Unicorn CPU worker returned unexpected hooks".into()),
        };
        for (&remote, (callback, _, hook)) in remote.iter().zip(pending) {
            self.callbacks
                .borrow_mut()
                .insert(callback, CallbackEntry::Hook(hook));
            self.hooks
                .borrow_mut()
                .insert(remote.key, RemoteHook { remote, callback });
        }
        Ok(remote)
    }
    fn remove_hooks(&self, hooks: &[HookId]) -> Result<(), String> {
        if hooks.is_empty() {
            return Ok(());
        }
        let mut seen = std::collections::BTreeSet::new();
        let remote = hooks
            .iter()
            .map(|hook| {
                self.hooks
                    .borrow()
                    .get(&hook.key)
                    .filter(|remote| {
                        hook.owner == self.identity
                            && remote.remote == *hook
                            && seen.insert(hook.key)
                    })
                    .map(|remote| (remote.remote, remote.callback))
                    .ok_or_else(|| "hook belongs to a different CPU or was removed".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.unit(Operation::RemoveHooks(remote.clone()))?;
        for (hook, callback) in remote {
            self.hooks.borrow_mut().remove(&hook.key);
            self.callbacks.borrow_mut().remove(&callback);
        }
        Ok(())
    }
    fn install_memory_restart_boundary(&self, range: HookRange) -> Result<HookId, String> {
        let callback = self.next_callback()?;
        let Value::Hooks(mut hooks) = self.rpc(Operation::MemoryRestartBoundary(range))? else {
            return Err("worker did not return a restart boundary".into());
        };
        let remote = hooks
            .pop()
            .ok_or("worker did not install a restart boundary")?;
        self.hooks
            .borrow_mut()
            .insert(remote.key, RemoteHook { remote, callback });
        Ok(remote)
    }
    unsafe fn translation_hooks(&self, hooks: Option<TranslationHooks>) -> Result<(), String> {
        let callback = hooks
            .map(|hooks| {
                self.next_callback().inspect(|&id| {
                    self.callbacks
                        .borrow_mut()
                        .insert(id, CallbackEntry::Translation(hooks));
                })
            })
            .transpose()?;
        if let Err(error) = self.unit(Operation::TranslationHooks(callback)) {
            if let Some(id) = callback {
                self.callbacks.borrow_mut().remove(&id);
            }
            return Err(error);
        }
        if let Some(old) = self.translation_callback.replace(callback) {
            self.callbacks.borrow_mut().remove(&old);
        }
        Ok(())
    }
    unsafe fn observe_code_stores(
        &self,
        callback: Option<unsafe fn(*mut c_void, u64, usize)>,
        data: *mut c_void,
    ) -> Result<(), String> {
        // The engine calls back through `crate::code_store`, which reads the
        // callback and its user pointer from `InstalledCodeStore` on the engine
        // thread and then calls that callback. Only those two fields cross the
        // boundary, so the worker sends them directly instead of holding a box
        // of this crate's own type; that box would be a different type on the
        // engine side and `crate::code_store` would read it wrongly.
        self.unit(Operation::CodeStore(
            callback.map(|callback| CodeStoreContext { callback, data }),
        ))
    }
    fn retry_block(&self, instructions: u32) -> Result<(), String> {
        self.unit(Operation::RetryBlock(instructions))?;
        self.retried_block.set(true);
        Ok(())
    }
    fn request_restart(&self) -> Result<(), String> {
        self.unit(Operation::Restart)
    }
    fn thumb_accounting(&self) -> Option<NonNull<ThumbBlockAccounting>> {
        self.accounting_accessible()
            .then_some(self.thumb_accounting)
            .flatten()
    }
    fn thumb_recovery_accounting(&self) -> Option<NonNull<ThumbBlockRecoveryAccounting>> {
        self.accounting_accessible()
            .then_some(self.thumb_recovery)
            .flatten()
    }
    fn accounting(&self) -> Option<NonNull<BlockAccounting>> {
        None
    }
    unsafe fn observe_backings(&self, ranges: &[BackingObserver]) -> Result<(), String> {
        let ranges = ranges
            .iter()
            .map(|range| BackingRange {
                backing: range.backing.as_ptr() as usize,
                bytes: range.bytes,
                bitmap: range.bitmap.as_ptr() as usize,
                page_shift: range.page_shift,
                summary: range.summary.map(|ptr| ptr.as_ptr() as usize),
            })
            .collect();
        self.unit(Operation::ObserveBackings(ranges))
    }
    fn watch_stores(&self, address: u64, bytes: u64) -> Result<(), String> {
        self.unit(Operation::WatchStores(address, bytes))
    }
    fn hook_watched(&self, hook: HookId, watched: bool) -> Result<(), String> {
        if hook.owner != self.identity || !self.hooks.borrow().contains_key(&hook.key) {
            return Err("hook belongs to a different CPU or was removed".into());
        }
        self.unit(Operation::HookWatched(hook, watched))
    }
    fn precise_store_pc(&self, on: bool) -> Result<(), String> {
        self.unit(Operation::PreciseStorePc(on))
    }
    fn exit_counters(&self) -> Result<BTreeMap<&'static str, u64>, String> {
        match self.rpc(Operation::ExitCounters)? {
            Value::Counters(counters) => {
                let mut counters = counters.into_iter().collect::<BTreeMap<_, _>>();
                for counter in WorkerRpcCounter::ALL {
                    counters.insert(counter.name(), self.rpc_counts[counter as usize].get());
                }
                counters.insert("worker_callback_events", self.callback_events.get());
                for counter in WorkerCallbackCounter::ALL {
                    counters.insert(counter.name(), self.callback_counts[counter as usize].get());
                }
                Ok(counters)
            }
            _ => Err("Unicorn CPU worker returned unexpected exit counters".into()),
        }
    }
}

impl Drop for CpuWorker {
    fn drop(&mut self) {
        self.request_worker_pause();
        let _ = self.commands.send(Message::Shutdown);
        if let Some(worker) = self.worker.get_mut().take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod architecture_tests {
    use super::*;
    use std::time::{Duration, Instant};

    unsafe fn unexpected_read(_: u64, _: u32, _: *mut std::ffi::c_void) -> u64 {
        0xdead
    }

    unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

    // Wait for the native guest read to publish its value before pausing.
    // The read bypasses callbacks, so the request interrupts guest execution.
    fn pause_after_read(cpu: &CpuWorker, begin: u64, seen: &AtomicU32) {
        let run = cpu
            .start_run(Run {
                begin,
                until: None,
                watchdog_us: 0,
                instructions: Some(100_000_000),
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen.load(Ordering::Acquire) == 0 {
            assert!(
                Instant::now() < deadline,
                "worker did not enter its guest read"
            );
            assert!(matches!(cpu.poll_run(run).unwrap(), RunStatus::Running));
            std::thread::yield_now();
        }
        cpu.request_pause(run).unwrap();
        assert!(matches!(
            cpu.receive_run_event(run, true).unwrap(),
            RunStatus::Complete(Ok(Exit::Stopped))
        ));
        assert!((1..100_000_000).contains(&cpu.instruction_progress().unwrap()));
    }

    #[test]
    fn worker_forwards_the_code_store_observer() {
        // A worker advertises `code_store_observation` only because it forwards
        // the observer; the board installs it whenever block execution starts.
        // Without the forwarding the backend reports a capability it refuses,
        // and block mode fails with "no code-store observer".
        let cpu = spawn_mprofile(0, 1 << 20, false).unwrap();
        assert_eq!(cpu.model(), Model::CortexM4);
        assert!(cpu.features().code_store_observation);

        let seen = Arc::new(AtomicU32::new(0));
        let counter = seen.clone();
        unsafe fn record(_: *mut c_void, _: u64, _: usize) {}
        unsafe {
            cpu.observe_code_stores(Some(record), std::ptr::null_mut())
                .unwrap();
            cpu.observe_code_stores(None, std::ptr::null_mut()).unwrap();
        }
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_code_store_through_a_worker_reaches_the_installed_observer() {
        // The board installs this observer so a store covering translated bytes
        // is reported on its own. On a worker the engine calls back on the
        // engine thread, so the callback and its user pointer must both cross
        // the boundary; a pointer to the wrong struct there would deliver a
        // wrong callback with a wrong context.
        //
        // The guest rewrites its own code page: `str r1,[r2]` writes the two
        // bytes at 0x2004, which are translated instructions.
        let cpu = spawn_armv7a(0, 1 << 20, SharedMemory::default()).unwrap();
        assert_eq!(cpu.model(), Model::CortexA7);
        cpu.map_zeroed(0, 0x8000, 7).unwrap();
        cpu.write_register(arm::CPSR, &0xd3u32.to_le_bytes())
            .unwrap();
        // 0x2000: ldr r1,[pc,#8]; ldr r2,[pc,#8]; str r1,[r2]; b .
        let code: [u32; 6] = [
            0xe59f_1008,
            0xe59f_2008,
            0xe582_1000,
            0xeaff_fffe,
            0,
            0x2004,
        ];
        let bytes: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
        cpu.write_memory(0x2000, &bytes).unwrap();

        struct Counters {
            seen: AtomicU32,
            address: std::sync::atomic::AtomicU64,
        }
        unsafe fn record(data: *mut c_void, address: u64, _: usize) {
            // SAFETY: the test installs a pointer to the `Counters` below and
            // keeps it alive while the observer is installed.
            let counters = unsafe { &*data.cast::<Counters>() };
            counters.address.store(address, Ordering::Release);
            counters.seen.store(1, Ordering::Release);
        }
        let counters = Box::new(Counters {
            seen: AtomicU32::new(0),
            address: std::sync::atomic::AtomicU64::new(0),
        });
        let data = (&*counters as *const Counters).cast_mut().cast();
        unsafe { cpu.observe_code_stores(Some(record), data).unwrap() };

        let run = cpu
            .start_run(Run {
                begin: 0x2000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1_000_000),
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if counters.seen.load(Ordering::Acquire) != 0 {
                break;
            }
            assert!(Instant::now() < deadline, "no code-store notification");
            match cpu.poll_run(run).unwrap() {
                RunStatus::Running => std::thread::yield_now(),
                RunStatus::CallbackPending => cpu.service_pending_callback(run).unwrap(),
                RunStatus::Complete(result) => {
                    panic!("worker run ended before any code store: {result:?}")
                }
            }
        }
        // The store writes 0x2004, so the report names that address and the
        // owner passed its own user pointer through to the callback.
        assert_eq!(counters.address.load(Ordering::Acquire), 0x2004);
        // Remove the observer and stop the engine before the counters go out of
        // scope: the worker may deliver one more notification as it shuts down.
        unsafe { cpu.observe_code_stores(None, std::ptr::null_mut()).unwrap() };
        let _ = cpu.request_pause(run);
        drop(cpu);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn worker_threads_carry_their_core_index() {
        let cpu = spawn_mprofile(13, 1 << 20, false).unwrap();
        let names: Vec<_> = std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
            .collect();
        assert!(
            names.iter().any(|name| name.trim_end() == "cpu13-CortexM4"),
            "{names:?}"
        );
        drop(cpu);
    }

    #[test]
    fn mprofile_worker_pauses_at_a_thumb_block() {
        let cpu = spawn_mprofile(0, 1 << 20, false).unwrap();
        assert_eq!(cpu.model(), Model::CortexM4);
        assert!(cpu.features().asynchronous_runs);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        cpu.write_memory(0x1000, &[0x08, 0x68, 0xfe, 0xe7]).unwrap(); // ldr r0,[r1]; b .
        cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let seen = Arc::new(AtomicU32::new(0));
        let read_seen = seen.clone();
        let read = FastMmioRead::consuming_u32(
            0,
            Arc::new(move || {
                read_seen.store(1, Ordering::Release);
                Some(77)
            }),
        );
        read.set_enabled(true);
        unsafe {
            cpu.map_mmio_fast(
                0x8000,
                0x1000,
                Mmio {
                    read: unexpected_read,
                    write,
                    data: std::ptr::null_mut(),
                },
                vec![read],
            )
            .unwrap();
        }
        pause_after_read(&cpu, 0x1001, &seen);
        assert_eq!(read_scalar(&cpu, Register::Pc), Some(0x1002));
        assert_eq!(read_scalar(&cpu, arm::CORE[0]), Some(77));
    }

    #[test]
    fn aprofile_worker_uses_the_clock_and_keeps_the_full_pc_at_pause() {
        let cpu = spawn_aprofile(0, 1 << 20, SharedMemory::default()).unwrap();
        assert_eq!(cpu.model(), Model::ArmV8A);
        assert!(cpu.features().asynchronous_runs);
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        let address = 0x1_0000_0000;
        cpu.map_zeroed(address, 0x4000, 7).unwrap();
        let code = [0xb940_0020_u32, 0x1400_0000]; // ldr w0,[x1]; b .
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(address, &bytes).unwrap();
        cpu.write_register(Register::X(1), &0x8000u64.to_le_bytes())
            .unwrap();
        let tick = Arc::new(AtomicU32::new(0));
        let observed_tick = tick.clone();
        unsafe {
            cpu.map_mmio_fast(
                0x8000,
                0x1000,
                Mmio {
                    read: unexpected_read,
                    write,
                    data: std::ptr::null_mut(),
                },
                vec![FastMmioRead::clocked_u32(
                    0,
                    Arc::new(move |now| {
                        let now = u32::try_from(now).ok()?;
                        observed_tick.store(now, Ordering::Release);
                        Some((now, u64::from(now) + 1))
                    }),
                )],
            )
            .unwrap();
        }
        cpu.set_guest_clock(Clock {
            now: 555,
            phase: 0,
            ratio: timeline::Ratio::new(1, 1).unwrap(),
        })
        .unwrap();
        pause_after_read(&cpu, address, &tick);
        assert_eq!(read_scalar(&cpu, Register::Pc), Some(address + 4));
        assert_eq!(read_scalar(&cpu, Register::X(0)), Some(555));
        assert_eq!(tick.load(Ordering::Acquire), 555);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_cpu::memory::Backing;

    fn worker(memory: SharedMemory) -> CpuWorker {
        spawn(
            0,
            Config {
                translation_cache_size_bytes: 1024 * 1024,
                options: core::Options::default(),
                memory,
            },
        )
        .expect("start Unicorn worker")
    }

    fn read_u32(cpu: &CpuWorker, register: Register) -> u32 {
        let mut bytes = [0; 4];
        assert_eq!(cpu.read_register(register, &mut bytes).unwrap(), 4);
        u32::from_le_bytes(bytes)
    }

    fn write_words(cpu: &CpuWorker, address: u64, words: &[u32]) {
        let bytes = words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>();
        cpu.write_memory(address, &bytes).unwrap();
    }

    #[test]
    fn mapped_device_runs_on_the_worker_at_its_guest_clock() {
        struct Device {
            board_thread: thread::ThreadId,
            writes: std::sync::Mutex<Vec<(u64, u64)>>,
        }
        impl SharedMmio for Device {
            fn access(
                &self,
                tick: u64,
                offset: u64,
                size: u32,
                value: Option<u64>,
            ) -> Option<Result<u64, String>> {
                assert_ne!(thread::current().id(), self.board_thread);
                assert_eq!(size, 4);
                if offset == 8 {
                    return None;
                }
                if let Some(value) = value {
                    self.writes.lock().unwrap().push((tick, value));
                }
                Some(Ok(0x1234))
            }
        }
        unsafe fn fallback(offset: u64, _: u32, _: *mut c_void) -> u64 {
            if offset == 8 { 0x5678 } else { 0 }
        }
        unsafe fn ignore_write(_: u64, _: u32, _: u64, _: *mut c_void) {}

        let cpu = spawn_window_aprofile(
            0,
            1 << 20,
            SharedMemory::default(),
            code::CodeTracker::default(),
        )
        .unwrap();
        let device = Arc::new(Device {
            board_thread: thread::current().id(),
            writes: std::sync::Mutex::new(Vec::new()),
        });
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        unsafe {
            cpu.map_mmio_shared(
                0x8000,
                4096,
                Mmio {
                    read: fallback,
                    write: ignore_write,
                    data: std::ptr::null_mut(),
                },
                vec![],
                device.clone(),
            )
            .unwrap();
        }
        for (register, value) in [(Register::X(1), 0x8000u64), (Register::X(2), 0x42)] {
            cpu.write_register(register, &value.to_le_bytes()).unwrap();
        }
        // str w2,[x1]; ldr w3,[x1,#4]; ldr w4,[x1,#8]
        write_words(&cpu, 0x1000, &[0xb900_0022, 0xb940_0423, 0xb940_0824]);
        cpu.set_guest_clock(Clock {
            now: 120,
            phase: 0,
            ratio: timeline::Ratio::new(1, 1).unwrap(),
        })
        .unwrap();
        let token = cpu
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(3),
            })
            .unwrap();
        poll_to_completion(&cpu, token).unwrap();
        let writes = device.writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        assert!((120..=123).contains(&writes[0].0));
        assert_eq!(writes[0].1, 0x42);
        assert_eq!(read_scalar(&cpu, Register::X(3)), Some(0x1234));
        assert_eq!(read_scalar(&cpu, Register::X(4)), Some(0x5678));
        assert_eq!(cpu.callback_events.get(), 1);
    }

    #[test]
    fn window_counter_reads_use_the_retired_guest_clock_without_owner_exits() {
        let cpu = spawn_window_aprofile(
            0,
            1 << 20,
            SharedMemory::default(),
            code::CodeTracker::default(),
        )
        .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_fast_counters(Some(FastCounters {
            counter_hz: 10,
            ticks_per_second: 10,
            pmu_hz: 100,
            pmu_control: 0,
            pmu_enabled: false,
            pmu_offset: 0,
            pmu_anchor: 0,
        }))
        .unwrap();
        cpu.set_guest_clock(Clock {
            now: 120,
            phase: 0,
            ratio: timeline::Ratio::new(1, 1).unwrap(),
        })
        .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        cpu.write_register(Register::Pstate, &0x3c5u64.to_le_bytes())
            .unwrap();
        let mrs = |register: u32, target: u32| 0xd520_0000u32 | register << 5 | target;
        write_words(
            &cpu,
            0x1000,
            &[mrs(0xdf00, 0), mrs(0xdf01, 1), mrs(0xdf02, 2)],
        );
        let exit = cpu
            .run(Run {
                begin: 0x1000,
                until: None,
                instructions: Some(3),
                watchdog_us: 0,
            })
            .unwrap();
        assert!(matches!(exit, Exit::Stopped));
        assert_eq!(cpu.instruction_progress(), Some(3));
        assert_eq!(read_scalar(&cpu, Register::Pc), Some(0x100c));
        assert_eq!(read_scalar(&cpu, Register::X(0)), Some(10));
        assert_eq!(read_scalar(&cpu, Register::X(1)), Some(121));
        assert_eq!(read_scalar(&cpu, Register::X(2)), Some(122));
    }

    #[test]
    fn window_worker_publishes_security_register_at_the_boundary() {
        let cpu = spawn_window_aprofile(
            0,
            1 << 20,
            SharedMemory::default(),
            code::CodeTracker::default(),
        )
        .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        cpu.write_register(Register::Pstate, &0x3cdu64.to_le_bytes())
            .unwrap();
        let initial = read_scalar(&cpu, SCR_EL3).unwrap();
        let snapshot = cpu.snapshot(None).unwrap();
        cpu.write_register(Register::X(0), &(initial ^ 1).to_le_bytes())
            .unwrap();
        write_words(&cpu, 0x1000, &[0xd51e_1100]); // msr SCR_EL3, x0
        one_step(&cpu, 0x1000).unwrap();
        let calls = cpu.rpc_calls.get();
        assert_eq!(read_scalar(&cpu, SCR_EL3).unwrap() & 1, (initial ^ 1) & 1);
        assert_eq!(cpu.rpc_calls.get(), calls);

        cpu.write_register(SCR_EL3, &initial.to_le_bytes()).unwrap();
        assert_eq!(read_scalar(&cpu, SCR_EL3), Some(initial));
        cpu.write_register(SCR_EL3, &(initial ^ 1).to_le_bytes())
            .unwrap();
        assert_ne!(read_scalar(&cpu, SCR_EL3), Some(initial));
        cpu.restore(&*snapshot).unwrap();
        assert_eq!(read_scalar(&cpu, SCR_EL3), Some(initial));
    }

    #[test]
    fn window_worker_retires_a53_hints_before_reporting_them() {
        let cpu = spawn_window_aprofile(
            0,
            1 << 20,
            SharedMemory::default(),
            code::CodeTracker::default(),
        )
        .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        let hints = [
            (0xd503205f, Hint::WaitForEvent),
            (0xd503207f, Hint::WaitForInterrupt),
            (0xd503209f, Hint::SendEvent),
            (0xd50320bf, Hint::SendEventLocal),
        ];
        for (i, (word, _)) in hints.iter().enumerate() {
            write_words(&cpu, 0x1000 + 8 * i as u64, &[0xd503201f, *word]);
        }
        let run = |begin| {
            cpu.run(Run {
                begin,
                until: None,
                watchdog_us: 0,
                instructions: Some(8),
            })
            .unwrap()
        };
        cpu.set_execution_policy(ExecutionPolicy::Exact).unwrap();
        assert!(matches!(run(0x1000), Exit::BeforeInstruction(0xd503205f)));
        assert_eq!(cpu.instruction_progress(), Some(1));
        assert_eq!(read_scalar(&cpu, Register::Pc), Some(0x1004));

        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        for (i, (_, hint)) in hints.into_iter().enumerate() {
            let begin = 0x1000 + 8 * i as u64;
            assert!(matches!(run(begin), Exit::Hint(actual) if actual == hint));
            assert_eq!(cpu.instruction_progress(), Some(2));
            assert_eq!(read_scalar(&cpu, Register::Pc), Some(begin + 8));
        }
    }

    #[test]
    fn window_worker_commits_gic_register_accesses_before_yielding() {
        struct Port(thread::ThreadId, std::sync::atomic::AtomicBool);
        impl InterruptRegisterPort for Port {
            fn access(
                &self,
                register: u16,
                value: Option<u64>,
                el3: bool,
                non_secure: bool,
            ) -> Result<Option<(u64, bool)>, String> {
                assert_ne!(thread::current().id(), self.0);
                assert!(!el3 && non_secure);
                match register {
                    0xc230 => {
                        assert_eq!(value, None);
                        Ok((!self.1.swap(false, Ordering::Relaxed)).then_some((0x1234, false)))
                    }
                    0xc661 => {
                        assert_eq!(value, Some(0x1234));
                        Ok(Some((0, true)))
                    }
                    0xc65d => {
                        assert_eq!(value, Some(0x1234));
                        self.1.store(true, Ordering::Relaxed);
                        Ok(Some((0, true)))
                    }
                    _ => panic!("register unexpectedly reached the worker"),
                }
            }
        }
        let cpu = spawn_window_aprofile(
            0,
            1 << 20,
            SharedMemory::default(),
            code::CodeTracker::default(),
        )
        .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_interrupt_register_port(Arc::new(Port(thread::current().id(), Default::default())))
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        cpu.write_register(Register::Pstate, &0x3c5u64.to_le_bytes())
            .unwrap();
        cpu.write_register(SCR_EL3, &1u64.to_le_bytes()).unwrap();
        let sgi = 0xd500_0000 | 0xc65d << 5;
        let pmr = 0xd520_0000 | 0xc230 << 5;
        let eoi = 0xd500_0000 | 0xc661 << 5;
        write_words(&cpu, 0x1000, &[pmr, eoi, sgi, pmr]);
        let run = |begin| {
            cpu.run(Run {
                begin,
                until: None,
                watchdog_us: 0,
                instructions: Some(8),
            })
            .unwrap()
        };
        assert!(matches!(run(0x1000), Exit::Stopped));
        assert_eq!(read_scalar(&cpu, Register::X(0)), Some(0x1234));
        assert_eq!(cpu.instruction_progress(), Some(2));
        assert_eq!(read_scalar(&cpu, Register::Pc), Some(0x1008));
        assert!(matches!(run(0x1008), Exit::Stopped));
        assert_eq!(cpu.instruction_progress(), Some(1));
        assert_eq!(read_scalar(&cpu, Register::Pc), Some(0x100c));
        assert!(matches!(run(0x100c), Exit::Stopped));
        assert_eq!(cpu.instruction_progress(), Some(0));
        assert_eq!(read_scalar(&cpu, Register::Pc), Some(0x100c));
    }

    #[test]
    fn window_fast_mmio_uses_clock_progress_in_native_blocks() {
        unsafe fn unmodeled_read(_: u64, _: u32, _: *mut c_void) -> u64 {
            u64::MAX
        }
        unsafe fn ignore_write(_: u64, _: u32, _: u64, _: *mut c_void) {}

        let cpu = spawn_window_aprofile(
            0,
            1 << 20,
            SharedMemory::default(),
            code::CodeTracker::default(),
        )
        .unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        unsafe {
            cpu.map_mmio_fast(
                0x8000,
                4096,
                Mmio {
                    read: unmodeled_read,
                    write: ignore_write,
                    data: std::ptr::null_mut(),
                },
                vec![FastMmioRead::clocked_u32(
                    0,
                    Arc::new(|tick| Some((tick as u32, tick.saturating_add(1)))),
                )],
            )
            .unwrap();
        }
        cpu.write_register(Register::X(1), &0x8000u64.to_le_bytes())
            .unwrap();
        // ldr w2,[x1]; b back
        write_words(&cpu, 0x1000, &[0xb940_0022, 0x17ff_ffff]);
        cpu.set_guest_clock(Clock {
            now: 120,
            phase: 0,
            ratio: timeline::Ratio::new(1, 1).unwrap(),
        })
        .unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(1000),
        })
        .unwrap();
        let tick = read_scalar(&cpu, Register::X(2)).unwrap();
        assert!((1118..=1120).contains(&tick), "last MMIO tick was {tick}");
        assert_eq!(cpu.callback_events.get(), 0);
    }

    #[test]
    fn window_clocked_poll_keeps_the_registers_store_and_guest_boundary() {
        use std::sync::atomic::AtomicU64;

        const DEADLINE: u64 = 811;
        struct Ready {
            isolated: bool,
            first_ready: AtomicU64,
        }
        impl SharedMmio for Ready {
            fn access(
                &self,
                tick: u64,
                _: u64,
                _: u32,
                _: Option<u64>,
            ) -> Option<Result<u64, String>> {
                let ready = tick >= DEADLINE;
                if ready {
                    self.first_ready.fetch_min(tick, Ordering::Relaxed);
                }
                Some(Ok(u64::from(ready)))
            }
            fn clocked_polls_are_isolated(&self) -> bool {
                self.isolated
            }
        }
        unsafe fn unexpected_read(_: u64, _: u32, _: *mut c_void) -> u64 {
            u64::MAX
        }
        unsafe fn unexpected_write(_: u64, _: u32, _: u64, _: *mut c_void) {}

        let run = |isolated, enabled: Option<bool>, ratio| {
            let cpu = spawn_window_aprofile(
                0,
                1 << 20,
                SharedMemory::default(),
                code::CodeTracker::default(),
            )
            .unwrap();
            if let Some(enabled) = enabled {
                cpu.set_poll_loops(enabled).unwrap();
            }
            cpu.set_execution_policy(ExecutionPolicy::Interactive)
                .unwrap();
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            let device = Arc::new(Ready {
                isolated,
                first_ready: AtomicU64::new(u64::MAX),
            });
            unsafe {
                cpu.map_mmio_shared(
                    0x8000,
                    4096,
                    Mmio {
                        read: unexpected_read,
                        write: unexpected_write,
                        data: std::ptr::null_mut(),
                    },
                    vec![FastMmioRead::clocked_u32(
                        0,
                        Arc::new(|tick| (tick < DEADLINE).then_some((0, DEADLINE))),
                    )],
                    device.clone(),
                )
            }
            .unwrap();
            cpu.write_register(Register::X(19), &0x8000u64.to_le_bytes())
                .unwrap();
            cpu.write_register(Register::X(20), &0x1800u64.to_le_bytes())
                .unwrap();
            // mov x0,x19; bl read; tbz w0,#0,loop; nop; nop; str w0,[x20]; wfi
            write_words(
                &cpu,
                0x1000,
                &[
                    0xaa13_03e0,
                    0x9400_0007,
                    0x3607_ffc0,
                    0xd503_201f,
                    0xd503_201f,
                    0xb900_0280,
                    0xd503_207f,
                ],
            );
            // read: ldr w0,[x0]; ret
            write_words(&cpu, 0x1020, &[0xb940_0000, 0xd65f_03c0]);
            cpu.set_guest_clock(Clock {
                now: 120,
                phase: 0,
                ratio,
            })
            .unwrap();
            cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1000),
            })
            .unwrap();
            let state = [
                Register::Pc,
                Register::X(0),
                Register::X(30),
                Register::Pstate,
            ]
            .map(|register| read_scalar(&cpu, register).unwrap());
            let mut word = [0; 4];
            cpu.read_memory(0x1800, &mut word).unwrap();
            let skipped = cpu
                .exit_counters()
                .unwrap()
                .get("window_clocked_poll_instructions")
                .copied()
                .unwrap_or(0);
            let first_ready = device.first_ready.load(Ordering::Relaxed);
            (
                (state, word, cpu.instruction_progress(), first_ready),
                skipped,
            )
        };

        for (denominator, minimum_skipped) in [(1, 500), (3, 100)] {
            let ratio = timeline::Ratio::new(1, denominator).unwrap();
            let (ordinary, unproved) = run(false, None, ratio);
            let (accelerated, proved) = run(true, None, ratio);
            let (disabled, disabled_skips) = run(true, Some(false), ratio);
            let (enabled, enabled_skips) = run(true, Some(true), ratio);
            assert_eq!(ordinary, accelerated);
            assert_eq!(ordinary, disabled);
            assert_eq!(ordinary, enabled);
            assert_eq!(ordinary.1, 1u32.to_le_bytes());
            assert!((DEADLINE..DEADLINE + 5 * denominator).contains(&ordinary.3));
            assert_eq!(unproved, 0);
            assert_eq!(disabled_skips, 0);
            assert!(proved > minimum_skipped, "skipped {proved} entries");
            assert!(
                enabled_skips > minimum_skipped,
                "skipped {enabled_skips} entries"
            );
        }
    }

    #[test]
    fn four_a53_threads_keep_their_own_flags_in_shared_ram() {
        flag_rendezvous(false);
    }

    #[test]
    fn serialized_a53_grants_keep_all_plain_read_modify_write_updates() {
        let memory = SharedMemory::default();
        let tracker = code::CodeTracker::default();
        let data = Backing::aligned_zeros(4096, 4096).unwrap();
        let instructions = Backing::aligned_zeros(4096, 4096).unwrap();
        let group = Arc::new(RunCohort::default());
        let cpus = (0..4)
            .map(|core| {
                let cpu =
                    spawn_window_aprofile(0, 1 << 20, memory.clone(), tracker.clone()).unwrap();
                cpu.set_execution_policy(ExecutionPolicy::Interactive)
                    .unwrap();
                let alias = 0x8000 + core * 4096;
                unsafe {
                    cpu.map_physical(alias, 0x8000, 4096, 3, NonNull::new(data.as_ptr()).unwrap())
                        .unwrap();
                    cpu.map_physical(
                        0x1000,
                        0x1000,
                        4096,
                        7,
                        NonNull::new(instructions.as_ptr()).unwrap(),
                    )
                    .unwrap();
                }
                cpu.write_register(Register::X(1), &alias.to_le_bytes())
                    .unwrap();
                cpu.write_register(Register::X(3), &(1u64 << core).to_le_bytes())
                    .unwrap();
                // ldr w2,[x1]; orr w2,w2,w3; str w2,[x1]; b .
                if core == 0 {
                    write_words(
                        &cpu,
                        0x1000,
                        &[0xb940_0022, 0x2a03_0042, 0xb900_0022, 0x1400_0000],
                    );
                }
                cpu
            })
            .collect::<Vec<_>>();

        let gate = group.turn(4, 1);
        gate.join();
        assert_eq!(gate.credit(0, 1), 1);
        let tokens = cpus
            .iter()
            .enumerate()
            .map(|(core, cpu)| {
                cpu.start_turn(
                    Run {
                        begin: 0x1000,
                        until: None,
                        watchdog_us: 0,
                        instructions: Some(4),
                    },
                    group.turn(core, 2),
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        drop(gate);
        for (cpu, token) in cpus.iter().zip(tokens) {
            poll_to_completion(cpu, token).unwrap();
            assert_eq!(cpu.instruction_progress(), Some(4));
        }
        let mut word = [0; 4];
        cpus[0].read_memory(0x8000, &mut word).unwrap();
        assert_eq!(u32::from_le_bytes(word), 15);
    }

    #[test]
    fn four_a53_threads_can_store_exclusive_flags_on_watched_ram() {
        flag_rendezvous(true);
    }

    #[test]
    fn window_watches_arm_before_guest_execution_and_follow_ram_aliases() {
        const CODE: u64 = 0x1000;
        const PHYSICAL: u64 = 0x4000;
        const ALIAS: u64 = 0x8000;
        let memory = SharedMemory::default();
        let tracker = code::CodeTracker::default();
        let data = Backing::aligned_zeros(8192, 4096).unwrap();
        let instructions = Backing::aligned_zeros(4096, 4096).unwrap();
        let cpu = |address| {
            let cpu = spawn_window_aprofile(0, 1 << 20, memory.clone(), tracker.clone()).unwrap();
            cpu.set_execution_policy(ExecutionPolicy::Interactive)
                .unwrap();
            unsafe {
                cpu.map_physical(
                    CODE,
                    CODE,
                    4096,
                    7,
                    NonNull::new(instructions.as_ptr()).unwrap(),
                )
                .unwrap();
                cpu.map_physical(
                    address,
                    PHYSICAL,
                    8192,
                    3,
                    NonNull::new(data.as_ptr()).unwrap(),
                )
                .unwrap();
            }
            cpu.write_register(Register::X(1), &address.to_le_bytes())
                .unwrap();
            cpu
        };
        let reader = cpu(PHYSICAL);
        let writer = cpu(ALIAS);
        // ldxr w0,[x1]; stxr w2,w3,[x1]; str w3,[x1]
        write_words(&reader, CODE, &[0x885f_7c20, 0x8802_7c23, 0xb900_0023]);
        let domain = memory.exclusive_domain();
        let companion = domain.lock().unwrap().register(16).unwrap();

        {
            let _window = memory.begin_exclusive_window().unwrap();
            one_step(&writer, CODE + 8).unwrap(); // Fill the unwatched TLB.
            one_step(&reader, CODE).unwrap();
            one_step(&reader, CODE + 4).unwrap();
            assert_eq!(read_scalar(&reader, Register::X(2)), Some(1));
            let mut monitors = domain.lock().unwrap();
            monitors.load(companion, PHYSICAL + 4096, 4);
            assert_eq!(monitors.reservation(companion), None);
        }

        let _window = memory.begin_exclusive_window().unwrap();
        one_step(&reader, CODE).unwrap();
        one_step(&writer, CODE + 8).unwrap(); // Same-valued write through an alias.
        one_step(&reader, CODE + 4).unwrap();
        assert_eq!(read_scalar(&reader, Register::X(2)), Some(1));
        one_step(&reader, CODE).unwrap();
        one_step(&reader, CODE + 4).unwrap();
        assert_eq!(read_scalar(&reader, Register::X(2)), Some(0));

        // A later alias of an armed page must install the same watch.
        let remap = ALIAS + 8192;
        unsafe {
            writer
                .map_physical(
                    remap,
                    PHYSICAL + 4096,
                    4096,
                    3,
                    NonNull::new(data.as_ptr().add(4096)).unwrap(),
                )
                .unwrap();
        }
        writer
            .write_register(Register::X(1), &remap.to_le_bytes())
            .unwrap();
        domain.lock().unwrap().load(companion, PHYSICAL + 4096, 4);
        assert!(domain.lock().unwrap().reservation(companion).is_some());
        one_step(&writer, CODE + 8).unwrap();
        assert_eq!(domain.lock().unwrap().reservation(companion), None);
    }

    fn flag_rendezvous(exclusive: bool) {
        const CODE: u64 = 0x1000;
        const PHYSICAL: u64 = 0x8000;
        const DONE: u64 = CODE + 0x50;
        let mut instructions = [
            0xb900_0022, // str w2, [x1] (this core's flag)
            0xd50b_7e21, // dc civac, x1
            0xd503_3b9f, // dsb ish
            0xb940_0023,
            0x6b02_007f,
            0x54ff_ffc1, // wait for own flag to equal w2
            0x2940_1404,
            0x6b02_009f,
            0x54ff_ffc3, // wait for peer flags >= w2
            0x6b02_00bf,
            0x54ff_ff83,
            0x2941_1404,
            0x6b02_009f,
            0x54ff_ff23,
            0x6b02_00bf,
            0x54ff_fee3,
            0x7103_205f,
            0x5400_0060, // finish after 200 rounds
            0x1100_0442,
            0x17ff_ffed, // increment w2 and repeat
            0x1400_0000,
        ];
        if exclusive {
            // ldaxr w6, [x1]; stxr w7, w2, [x1]; cbnz w7, start.
            instructions[..3].copy_from_slice(&[0x885f_fc26, 0x8807_7c22, 0x35ff_ffc7]);
        }
        let ram = Backing::aligned_zeros(4096, 4096).unwrap();
        let code = Backing::aligned_zeros(4096, 4096).unwrap();
        let tracker = fujimod_emulator_cpu::code::CodeTracker::default();
        // Force stores on this backing through the native code-tracking path.
        tracker.watch_bytes(unsafe { ram.as_ptr().add(64) }, &[0; 4]);
        let memory = SharedMemory::default();
        let cpus: Vec<_> = (0..4)
            .map(|core| {
                let cpu =
                    spawn_window_aprofile(0, 1 << 20, memory.clone(), tracker.clone()).unwrap();
                let alias = PHYSICAL + core * 4096;
                unsafe {
                    cpu.map_physical(
                        alias,
                        PHYSICAL,
                        4096,
                        7,
                        NonNull::new(ram.as_ptr()).unwrap(),
                    )
                    .unwrap();
                }
                unsafe {
                    cpu.map_physical(CODE, CODE, 4096, 7, NonNull::new(code.as_ptr()).unwrap())
                        .unwrap();
                }
                if core == 0 {
                    write_words(&cpu, CODE, &instructions);
                }
                cpu.write_register(Register::X(0), &alias.to_le_bytes())
                    .unwrap();
                cpu.write_register(Register::X(1), &(alias + core * 4).to_le_bytes())
                    .unwrap();
                cpu.write_register(Register::X(2), &1u64.to_le_bytes())
                    .unwrap();
                cpu.set_execution_policy(ExecutionPolicy::Interactive)
                    .unwrap();
                cpu
            })
            .collect();
        let mut pcs = [CODE; 4];
        // Short runs keep a host thread that starts early from spending most
        // of the test's instruction budget polling for peers. Give all 200
        // rendezvous rounds time to finish even with little host concurrency.
        for _ in 0..400 {
            let runs: Vec<_> = cpus
                .iter()
                .zip(pcs)
                .map(|(cpu, begin)| {
                    (begin != DONE).then(|| {
                        cpu.start_run(Run {
                            begin,
                            until: Some(DONE),
                            watchdog_us: 0,
                            instructions: Some(1_000),
                        })
                        .unwrap()
                    })
                })
                .collect();
            for ((cpu, token), pc) in cpus.iter().zip(runs).zip(&mut pcs) {
                if let Some(token) = token {
                    poll_to_completion(cpu, token).unwrap();
                    *pc = read_scalar(cpu, Register::Pc).unwrap();
                }
            }
            if pcs == [DONE; 4] {
                break;
            }
        }
        assert_eq!(pcs, [DONE; 4], "a core did not finish the rendezvous");
        let mut flags = [0; 16];
        cpus[0].read_memory(PHYSICAL, &mut flags).unwrap();
        assert_eq!(flags, [200u32.to_le_bytes(); 4].concat().as_slice());
    }

    fn one_step(cpu: &CpuWorker, begin: u64) -> Result<Exit, ExecutionError> {
        cpu.run(Run {
            begin,
            until: None,
            watchdog_us: 0,
            instructions: Some(1),
        })
    }

    fn poll_to_completion(cpu: &CpuWorker, run: RunToken) -> Result<Exit, ExecutionError> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match cpu.poll_run(run)? {
                RunStatus::Running => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "worker run did not finish"
                    );
                    std::thread::yield_now();
                }
                RunStatus::CallbackPending => cpu.service_pending_callback(run)?,
                RunStatus::Complete(result) => return result,
            }
        }
    }

    #[test]
    fn worker_rpc_counters_are_observational_and_survive_restore() {
        for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
            let cpu = worker(SharedMemory::default());
            cpu.set_execution_policy(policy).unwrap();
            let before = cpu.exit_counters().unwrap();

            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            cpu.write_register(arm::CORE[0], &0x1122_3344u32.to_le_bytes())
                .unwrap();
            let snapshot = cpu.snapshot(None).unwrap();
            cpu.write_register(arm::CORE[0], &0x5566_7788u32.to_le_bytes())
                .unwrap();
            cpu.restore(snapshot.as_ref()).unwrap();
            assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x1122_3344, "{policy:?}");

            let after = cpu.exit_counters().unwrap();
            assert_eq!(
                after["worker_rpc_map_zeroed"] - before["worker_rpc_map_zeroed"],
                1,
                "{policy:?}"
            );
            assert_eq!(
                after["worker_rpc_write_register"] - before["worker_rpc_write_register"],
                2,
                "{policy:?}"
            );
            assert_eq!(
                after["worker_rpc_snapshot"] - before["worker_rpc_snapshot"],
                1,
                "{policy:?}"
            );
            assert_eq!(
                after["worker_rpc_restore"] - before["worker_rpc_restore"],
                1,
                "{policy:?}"
            );
            assert_eq!(
                after["worker_rpc_read_register"] - before["worker_rpc_read_register"],
                1,
                "{policy:?}"
            );
            assert_eq!(after["worker_callback_events"], 0, "{policy:?}");
            for counter in WorkerCallbackCounter::ALL {
                assert_eq!(after[counter.name()], 0, "{policy:?}: {}", counter.name());
            }
            assert!(!after.contains_key("worker_rpc_exit_counters"));
            assert_eq!(after, cpu.exit_counters().unwrap(), "{policy:?}");
        }
    }

    #[test]
    fn observer_groups_use_one_rpc_and_retire_callback_contexts() {
        unsafe fn stored(_: Access, _: u64, _: i32, _: i64, data: *mut std::ffi::c_void) {
            let calls = unsafe { &*data.cast::<Cell<usize>>() };
            calls.set(calls.get() + 1);
        }
        let cpu = worker(SharedMemory::default());
        cpu.map_zeroed(0x1000, 8192, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xe5810000, 0xe5810000]);
        cpu.write_register(arm::CORE[1], &0x2000u32.to_le_bytes())
            .unwrap();
        let calls = Cell::new(0usize);
        let hook = |address| Hook::CompletedStore {
            callback: stored,
            data: (&calls as *const Cell<usize>).cast_mut().cast(),
            range: HookRange::Inclusive {
                begin: address,
                end: address + 3,
            },
        };
        let observers = (0..64).map(|i| hook(0x2000 + i * 4)).collect::<Vec<_>>();
        let before = cpu.rpc_calls.get();
        let installed = unsafe { cpu.install_hooks(&observers) }.unwrap();
        assert_eq!(cpu.rpc_calls.get() - before, 1);
        one_step(&cpu, 0x1000).unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(read_u32(&cpu, arm::PC), 0x1004);
        // Repeated or foreign tokens refuse before retiring any member.
        assert!(cpu.remove_hooks(&[installed[0], installed[0]]).is_err());
        let before = cpu.rpc_calls.get();
        cpu.remove_hooks(&installed).unwrap();
        assert_eq!(cpu.rpc_calls.get() - before, 1);
        assert!(cpu.callbacks.borrow().is_empty());
        assert!(cpu.hooks.borrow().is_empty());
        assert!(matches!(
            cpu.rpc(Operation::CallbackContexts).unwrap(),
            Value::U64(0)
        ));
        one_step(&cpu, 0x1004).unwrap();
        assert_eq!(calls.get(), 1);

        // A failed group rolls back its earlier installations on both threads.
        let invalid = Hook::CompletedStore {
            callback: stored,
            data: (&calls as *const Cell<usize>).cast_mut().cast(),
            range: HookRange::Inclusive { begin: 2, end: 1 },
        };
        assert!(unsafe { cpu.install_hooks(&[hook(0x2000), invalid]) }.is_err());
        assert!(cpu.callbacks.borrow().is_empty());
        assert!(cpu.hooks.borrow().is_empty());
        assert!(matches!(
            cpu.rpc(Operation::CallbackContexts).unwrap(),
            Value::U64(0)
        ));
    }

    #[test]
    fn two_worker_cores_share_backing_and_keep_snapshots_worker_local() {
        let memory = SharedMemory::default();
        let backing = Backing::aligned_zeros(4096, 4096).unwrap();
        let pointer = NonNull::new(backing.as_ptr()).unwrap();
        let first = worker(memory.clone());
        let second = worker(memory);
        unsafe {
            first
                .map_physical(0x1000, 0x2000, 4096, 7, pointer)
                .unwrap();
            second
                .map_physical(0x1000, 0x2000, 4096, 7, pointer)
                .unwrap();
        }
        write_words(&first, 0x1000, &[0xe3a00007, 0xe2800001, 0xe320f003]);

        one_step(&first, 0x1000).unwrap();
        assert_eq!(read_u32(&first, arm::CORE[0]), 7);
        let snapshot = first.snapshot(None).unwrap();
        first
            .run(Run {
                begin: 0x1004,
                until: None,
                watchdog_us: 0,
                instructions: Some(2),
            })
            .unwrap();
        assert_eq!(read_u32(&first, arm::CORE[0]), 8);
        assert_eq!(first.instruction_progress(), Some(2));
        first.restore(snapshot.as_ref()).unwrap();
        assert_eq!(read_u32(&first, arm::CORE[0]), 7);
        assert_eq!(read_u32(&first, arm::PC), 0x1004);
        assert_eq!(first.instruction_progress(), Some(1));
        assert!(second.restore(snapshot.as_ref()).is_err());

        one_step(&second, 0x1000).unwrap();
        assert_eq!(read_u32(&second, arm::CORE[0]), 7);
    }

    #[test]
    fn owner_mmio_callback_can_make_a_nested_worker_request() {
        struct Probe {
            cpu: *const CpuWorker,
            calls: u32,
            progress: Option<u64>,
            pc: Option<u64>,
        }
        unsafe fn read(_: u64, size: u32, data: *mut std::ffi::c_void) -> u64 {
            assert_eq!(size, 4);
            let probe = unsafe { &mut *data.cast::<Probe>() };
            let cpu = unsafe { &*probe.cpu };
            probe.calls += 1;
            probe.progress = Some(cpu.instruction_progress().unwrap());
            let mut pc = [0; 4];
            assert_eq!(cpu.read_register(arm::PC, &mut pc).unwrap(), 4);
            probe.pc = Some(u64::from(u32::from_le_bytes(pc)));
            0x1234_5678
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        let cpu = worker(SharedMemory::default());
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xe5910000, 0xe320f003]); // ldr r0,[r1]; wfi
        cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let mut probe = Probe {
            cpu: &cpu,
            calls: 0,
            progress: None,
            pc: None,
        };
        unsafe {
            cpu.map_mmio(
                0x8000,
                4096,
                Mmio {
                    read,
                    write,
                    data: (&mut probe as *mut Probe).cast(),
                },
            )
            .unwrap();
        }
        one_step(&cpu, 0x1000).unwrap();
        assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x1234_5678);
        assert_eq!(probe.calls, 1);
        assert!(probe.progress.is_some());
        assert!(probe.pc.is_some());
        assert_eq!(cpu.exit_counters().unwrap()["worker_callback_events"], 1);
    }

    #[test]
    fn callback_progress_and_limit_updates_are_batched_for_both_policies() {
        struct Probe {
            cpu: *const CpuWorker,
            progress: Cell<Option<u64>>,
            rpc_deltas: Cell<Option<(usize, usize)>>,
        }
        unsafe fn read(_: u64, size: u32, data: *mut std::ffi::c_void) -> u64 {
            assert_eq!(size, 4);
            let probe = unsafe { &*data.cast::<Probe>() };
            let cpu = unsafe { &*probe.cpu };
            let before = cpu.rpc_calls.get();
            let progress = cpu.instruction_progress().unwrap();
            let after_progress = cpu.rpc_calls.get();
            cpu.tighten_instruction_limit(progress).unwrap();
            let after_tighten = cpu.rpc_calls.get();
            probe.progress.set(Some(progress));
            probe.rpc_deltas.set(Some((
                after_progress - before,
                after_tighten - after_progress,
            )));
            0x7654_3210
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
            let cpu = worker(SharedMemory::default());
            cpu.set_execution_policy(policy).unwrap();
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            let mut code = vec![0xe2822001; 8];
            code.extend([0xe5910000]); // ldr r0,[r1]
            code.extend([0xe2833001; 8]);
            code.push(0xe320f003); // wfi
            write_words(&cpu, 0x1000, &code);
            cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
                .unwrap();
            let mut probe = Probe {
                cpu: &cpu,
                progress: Cell::new(None),
                rpc_deltas: Cell::new(None),
            };
            unsafe {
                cpu.map_mmio(
                    0x8000,
                    4096,
                    Mmio {
                        read,
                        write,
                        data: (&mut probe as *mut Probe).cast(),
                    },
                )
                .unwrap();
            }

            let exit = cpu
                .run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(100),
                })
                .unwrap();
            let progress = probe.progress.get().expect("callback progress snapshot");
            assert!(progress >= 8, "{policy:?}: {progress}");
            assert_eq!(probe.rpc_deltas.get(), Some((0, 0)), "{policy:?}");
            assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x7654_3210, "{policy:?}");
            assert_eq!(read_u32(&cpu, arm::CORE[2]), 8, "{policy:?}");
            assert_eq!(read_u32(&cpu, arm::CORE[3]), 0, "{policy:?}");
            assert_eq!(read_u32(&cpu, arm::PC), 0x1024, "{policy:?}");
            assert!(matches!(exit, Exit::Stopped), "{policy:?}: {exit:?}");
            let after = cpu.rpc_calls.get();
            assert_eq!(cpu.instruction_progress(), Some(progress), "{policy:?}");
            assert_eq!(cpu.rpc_calls.get(), after, "{policy:?}");
            let counters = cpu.exit_counters().unwrap();
            assert_eq!(counters["worker_callback_events"], 1, "{policy:?}");
            assert_eq!(counters["worker_callback_mmio_read"], 1, "{policy:?}");
            assert_eq!(counters["worker_callback_mmio_write"], 0, "{policy:?}");
            assert_eq!(counters["worker_callback_synchronization"], 0, "{policy:?}");
        }
    }

    #[test]
    fn callback_kind_counters_distinguish_exact_and_interactive_barriers() {
        unsafe fn barrier(data: *mut std::ffi::c_void) {
            let calls = unsafe { &*data.cast::<Cell<u32>>() };
            calls.set(calls.get() + 1);
        }

        for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
            let memory = SharedMemory::default();
            let cpu = worker(memory);
            cpu.set_execution_policy(policy).unwrap();
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            let data = Backing::aligned_zeros(4096, 4096).unwrap();
            unsafe {
                cpu.map_physical(
                    0x8000,
                    0x8000,
                    4096,
                    7,
                    NonNull::new(data.as_ptr()).unwrap(),
                )
                .unwrap();
            }
            write_words(&cpu, 0x1000, &[0xe1910f9f]); // ldrex r0,[r1]
            cpu.write_memory(0x8000, &0x7654_3210u32.to_le_bytes())
                .unwrap();
            cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
                .unwrap();
            let calls = Cell::new(0u32);
            unsafe {
                cpu.install_hook(Hook::Synchronization {
                    callback: barrier,
                    data: (&calls as *const Cell<u32>).cast_mut().cast(),
                })
                .unwrap();
            }

            let snapshot = cpu.snapshot(None).unwrap();
            let before = cpu.exit_counters().unwrap();
            assert!(matches!(
                cpu.run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(1),
                })
                .unwrap(),
                Exit::Stopped
            ));
            let after = cpu.exit_counters().unwrap();
            let expected = u64::from(policy == ExecutionPolicy::Interactive);
            assert_eq!(calls.get() as u64, expected, "{policy:?}");
            assert_eq!(
                after["worker_callback_synchronization"]
                    - before["worker_callback_synchronization"],
                expected,
                "{policy:?}"
            );
            assert_eq!(
                after["worker_callback_events"] - before["worker_callback_events"],
                expected,
                "{policy:?}"
            );
            assert_eq!(
                after["worker_callback_mmio_read"] - before["worker_callback_mmio_read"],
                0,
                "{policy:?}"
            );
            cpu.restore(snapshot.as_ref()).unwrap();
            let restored = cpu.exit_counters().unwrap();
            for counter in WorkerCallbackCounter::ALL {
                assert_eq!(
                    restored[counter.name()],
                    after[counter.name()],
                    "{policy:?}"
                );
            }
            assert_eq!(
                restored["worker_callback_events"], after["worker_callback_events"],
                "{policy:?}"
            );
        }
    }

    #[test]
    fn stopped_pc_snapshots_match_mmio_state_and_invalidate_for_writes_and_restore() {
        struct Probe {
            cpu: *const CpuWorker,
            cached_pc: Cell<Option<u64>>,
            cached_read_rpcs: Cell<Option<usize>>,
            cached_pstate: Cell<Option<u64>>,
            cached_pstate_rpcs: Cell<Option<usize>>,
        }
        unsafe fn read(_: u64, size: u32, data: *mut std::ffi::c_void) -> u64 {
            assert_eq!(size, 4);
            let probe = unsafe { &*data.cast::<Probe>() };
            let cpu = unsafe { &*probe.cpu };
            let before = cpu.rpc_calls.get();
            let mut cached = [0; 4];
            assert_eq!(cpu.read_register(Register::Pc, &mut cached).unwrap(), 4);
            let after_cached = cpu.rpc_calls.get();
            probe
                .cached_pc
                .set(Some(u64::from(u32::from_le_bytes(cached))));
            probe.cached_read_rpcs.set(Some(after_cached - before));
            let mut pstate = [0; 4];
            let mut cpsr = [0; 4];
            assert_eq!(cpu.read_register(Register::Pstate, &mut pstate).unwrap(), 4);
            assert_eq!(cpu.read_register(arm::CPSR, &mut cpsr).unwrap(), 4);
            assert_eq!(pstate, cpsr);
            probe
                .cached_pstate
                .set(Some(u64::from(u32::from_le_bytes(pstate))));
            probe
                .cached_pstate_rpcs
                .set(Some(cpu.rpc_calls.get() - after_cached));
            0x7654_3210
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
            let cpu = worker(SharedMemory::default());
            cpu.set_execution_policy(policy).unwrap();
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            write_words(&cpu, 0x1000, &[0xe5910000, 0xe320f003]);
            cpu.write_register(Register::Pc, &0x1000u32.to_le_bytes())
                .unwrap();
            cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
                .unwrap();
            cpu.write_register(arm::CPSR, &0xd3u32.to_le_bytes())
                .unwrap();
            let mut probe = Probe {
                cpu: &cpu,
                cached_pc: Cell::new(None),
                cached_read_rpcs: Cell::new(None),
                cached_pstate: Cell::new(None),
                cached_pstate_rpcs: Cell::new(None),
            };
            unsafe {
                cpu.map_mmio(
                    0x8000,
                    4096,
                    Mmio {
                        read,
                        write,
                        data: (&mut probe as *mut Probe).cast(),
                    },
                )
                .unwrap();
            }
            let snapshot = cpu.snapshot(None).unwrap();

            let run = cpu
                .start_run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(8),
                })
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                match cpu.poll_run(run).unwrap() {
                    RunStatus::CallbackPending => break,
                    RunStatus::Running => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "MMIO callback did not park"
                        );
                        std::thread::yield_now();
                    }
                    RunStatus::Complete(result) => {
                        panic!("run completed before MMIO: {result:?}")
                    }
                }
            }
            let pending_pc_rpcs = cpu.rpc_calls.get();
            let mut pending_pc = [0; 4];
            assert_eq!(cpu.read_register(Register::Pc, &mut pending_pc).unwrap(), 4);
            assert_eq!(cpu.rpc_calls.get(), pending_pc_rpcs, "{policy:?}");

            cpu.service_pending_callback(run).unwrap();
            assert_eq!(cpu.stopped_pc.get(), None, "{policy:?}");
            assert!(matches!(
                poll_to_completion(&cpu, run).unwrap(),
                Exit::Hint(_) | Exit::Stopped
            ));
            assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x7654_3210, "{policy:?}");
            let cached_pc = probe.cached_pc.get().expect("callback PC snapshot");
            assert_eq!(cached_pc, 0x1000, "{policy:?}");
            assert_eq!(probe.cached_read_rpcs.get(), Some(0), "{policy:?}");
            assert_eq!(probe.cached_pstate.get(), Some(0xd3), "{policy:?}");
            assert_eq!(probe.cached_pstate_rpcs.get(), Some(0), "{policy:?}");

            let completed_pc_rpcs = cpu.rpc_calls.get();
            let mut completed_pc = [0; 4];
            assert_eq!(
                cpu.read_register(Register::Pc, &mut completed_pc).unwrap(),
                4
            );
            assert_ne!(u32::from_le_bytes(completed_pc), 0x1000, "{policy:?}");
            assert_eq!(cpu.rpc_calls.get(), completed_pc_rpcs, "{policy:?}");

            let completed_pstate_rpcs = cpu.rpc_calls.get();
            let mut completed_pstate = [0; 4];
            assert_eq!(
                cpu.read_register(Register::Pstate, &mut completed_pstate)
                    .unwrap(),
                4
            );
            assert_eq!(u32::from_le_bytes(completed_pstate), 0xd3, "{policy:?}");
            let mut completed_cpsr = [0; 4];
            assert_eq!(
                cpu.read_register(arm::CPSR, &mut completed_cpsr).unwrap(),
                4
            );
            assert_eq!(completed_pstate, completed_cpsr, "{policy:?}");
            assert_eq!(cpu.rpc_calls.get(), completed_pstate_rpcs, "{policy:?}");

            let changed_pstate = 0x8000_00d3u32;
            cpu.write_register(arm::CPSR, &changed_pstate.to_le_bytes())
                .unwrap();
            assert_eq!(cpu.stopped_pstate.get(), None, "{policy:?}");
            let after_cpsr_write = cpu.rpc_calls.get();
            let mut changed_pstate_bytes = [0; 4];
            assert_eq!(
                cpu.read_register(Register::Pstate, &mut changed_pstate_bytes)
                    .unwrap(),
                4
            );
            assert_eq!(
                u32::from_le_bytes(changed_pstate_bytes),
                changed_pstate,
                "{policy:?}"
            );
            assert_eq!(cpu.rpc_calls.get(), after_cpsr_write + 1, "{policy:?}");
            let after_cpsr_alias_read = cpu.rpc_calls.get();
            let mut changed_cpsr = [0; 4];
            assert_eq!(cpu.read_register(arm::CPSR, &mut changed_cpsr).unwrap(), 4);
            assert_eq!(changed_cpsr, changed_pstate.to_le_bytes(), "{policy:?}");
            assert_eq!(cpu.rpc_calls.get(), after_cpsr_alias_read + 1, "{policy:?}");

            let pstate_alias_value = 0x4000_00d3u32;
            cpu.write_register(Register::Pstate, &pstate_alias_value.to_le_bytes())
                .unwrap();
            let after_pstate_alias_write = cpu.rpc_calls.get();
            let mut pstate_alias_read = [0; 4];
            assert_eq!(
                cpu.read_register(arm::CPSR, &mut pstate_alias_read)
                    .unwrap(),
                4
            );
            assert_eq!(
                pstate_alias_read,
                pstate_alias_value.to_le_bytes(),
                "{policy:?}"
            );
            assert_eq!(
                cpu.rpc_calls.get(),
                after_pstate_alias_write + 1,
                "{policy:?}"
            );

            let pc_before_write = cpu.rpc_calls.get();
            cpu.write_register(Register::Pc, &completed_pc).unwrap();
            assert_eq!(cpu.rpc_calls.get(), pc_before_write + 1, "{policy:?}");
            let pc_after_write = cpu.rpc_calls.get();
            let mut actual_pc = [0; 4];
            assert_eq!(cpu.read_register(arm::PC, &mut actual_pc).unwrap(), 4);
            assert_eq!(cpu.rpc_calls.get(), pc_after_write + 1, "{policy:?}");
            assert_eq!(actual_pc, completed_pc, "{policy:?}");
            assert_eq!(cpu.stopped_pstate.get(), None, "{policy:?}");
            let after_pc_write = cpu.rpc_calls.get();
            let mut pstate_after_pc_write = [0; 4];
            assert_eq!(
                cpu.read_register(Register::Pstate, &mut pstate_after_pc_write)
                    .unwrap(),
                4
            );
            assert_eq!(
                u32::from_le_bytes(pstate_after_pc_write),
                pstate_alias_value,
                "{policy:?}"
            );
            assert_eq!(cpu.rpc_calls.get(), after_pc_write + 1, "{policy:?}");

            let before_restore = cpu.rpc_calls.get();
            cpu.restore(snapshot.as_ref()).unwrap();
            let after_restore = cpu.rpc_calls.get();
            assert_eq!(after_restore, before_restore + 1, "{policy:?}");
            assert_eq!(cpu.stopped_pc.get(), None, "{policy:?}");
            assert_eq!(cpu.stopped_pstate.get(), None, "{policy:?}");
            let mut restored_pc = [0; 4];
            assert_eq!(
                cpu.read_register(Register::Pc, &mut restored_pc).unwrap(),
                4
            );
            assert_eq!(cpu.rpc_calls.get(), after_restore + 1, "{policy:?}");
            assert_eq!(u32::from_le_bytes(restored_pc), 0x1000, "{policy:?}");
            let mut restored_pstate = [0; 4];
            assert_eq!(
                cpu.read_register(Register::Pstate, &mut restored_pstate)
                    .unwrap(),
                4
            );
            assert_eq!(u32::from_le_bytes(restored_pstate), 0xd3, "{policy:?}");
            assert_eq!(cpu.rpc_calls.get(), after_restore + 2, "{policy:?}");

            let restarted = cpu
                .start_run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(0),
                })
                .unwrap();
            assert_eq!(cpu.stopped_pstate.get(), None, "{policy:?}");
            let before_restart_read = cpu.rpc_calls.get();
            let mut restarted_pstate = [0; 4];
            assert_eq!(
                cpu.read_register(arm::CPSR, &mut restarted_pstate).unwrap(),
                4
            );
            assert_eq!(cpu.rpc_calls.get(), before_restart_read + 1, "{policy:?}");
            assert_eq!(u32::from_le_bytes(restarted_pstate), 0xd3, "{policy:?}");
            assert!(matches!(
                poll_to_completion(&cpu, restarted).unwrap(),
                Exit::Stopped
            ));
            let after_restart_completion = cpu.rpc_calls.get();
            assert_eq!(read_u32(&cpu, Register::Pstate), 0xd3, "{policy:?}");
            assert_eq!(cpu.rpc_calls.get(), after_restart_completion, "{policy:?}");
        }
    }

    #[test]
    fn loop_window_cache_tracks_core_run_reset_without_extra_rpcs() {
        for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
            let cpu = worker(SharedMemory::default());
            cpu.set_execution_policy(policy).unwrap();

            let initial = cpu.rpc_calls.get();
            cpu.set_loop_window(false).unwrap();
            assert_eq!(cpu.rpc_calls.get(), initial, "{policy:?}");

            cpu.set_loop_window(true).unwrap();
            let after_enable = cpu.rpc_calls.get();
            assert_eq!(after_enable, initial + 1, "{policy:?}");
            cpu.set_loop_window(true).unwrap();
            assert_eq!(cpu.rpc_calls.get(), after_enable, "{policy:?}");

            let run = cpu
                .start_run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(0),
                })
                .unwrap();
            assert_eq!(cpu.loop_window.get(), None, "{policy:?}");
            assert!(matches!(
                poll_to_completion(&cpu, run).unwrap(),
                Exit::Stopped
            ));
            assert_eq!(cpu.loop_window.get(), Some(false), "{policy:?}");
            let after_run = cpu.rpc_calls.get();
            cpu.set_loop_window(false).unwrap();
            cpu.set_loop_window(false).unwrap();
            assert_eq!(cpu.rpc_calls.get(), after_run, "{policy:?}");
        }
    }

    #[test]
    fn stopped_progress_snapshots_cover_pending_and_completed_cluster_peers() {
        struct ReadCount(Cell<u32>);
        unsafe fn read(_: u64, size: u32, data: *mut std::ffi::c_void) -> u64 {
            assert_eq!(size, 4);
            unsafe { &*data.cast::<ReadCount>() }.0.set(1);
            0x1234
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        let memory = SharedMemory::default();
        let backing = Backing::aligned_zeros(4096, 4096).unwrap();
        let pointer = NonNull::new(backing.as_ptr()).unwrap();
        let first = worker(memory.clone());
        let second = worker(memory);
        first
            .set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        second
            .set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        unsafe {
            first
                .map_physical(0x1000, 0x1000, 4096, 7, pointer)
                .unwrap();
            second
                .map_physical(0x1000, 0x1000, 4096, 7, pointer)
                .unwrap();
        }
        write_words(&first, 0x1000, &[0xe5910000, 0xe320f003]);
        write_words(&first, 0x1100, &[0xeafffffe]); // b .
        first
            .write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let mut read_count = ReadCount(Cell::new(0));
        unsafe {
            first
                .map_mmio(
                    0x8000,
                    4096,
                    Mmio {
                        read,
                        write,
                        data: (&mut read_count as *mut ReadCount).cast(),
                    },
                )
                .unwrap();
        }

        let first_run = first
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let second_run = second
            .start_run(Run {
                begin: 0x1100,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match first.poll_run(first_run).unwrap() {
                RunStatus::CallbackPending => break,
                RunStatus::Running => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "MMIO callback did not park"
                    );
                    std::thread::yield_now();
                }
                RunStatus::Complete(result) => {
                    panic!("first worker completed before callback: {result:?}")
                }
            }
        }
        assert!(matches!(
            poll_to_completion(&second, second_run).unwrap(),
            Exit::Stopped
        ));
        let first_rpcs = first.rpc_calls.get();
        let second_rpcs = second.rpc_calls.get();
        let first_progress = first
            .instruction_progress()
            .expect("parked callback progress");
        let second_progress = second
            .instruction_progress()
            .expect("completed peer progress");
        assert!(first_progress >= 1);
        assert_eq!(second_progress, 1);
        assert_eq!(first.rpc_calls.get(), first_rpcs);
        assert_eq!(second.rpc_calls.get(), second_rpcs);

        first.service_pending_callback(first_run).unwrap();
        assert!(matches!(
            poll_to_completion(&first, first_run).unwrap(),
            Exit::Stopped
        ));
        assert_eq!(read_count.0.get(), 1);
    }

    #[test]
    fn interactive_fast_mmio_reads_use_declared_atomic_snapshots() {
        struct ReadCount(Cell<u32>);
        unsafe fn read(_: u64, size: u32, data: *mut std::ffi::c_void) -> u64 {
            assert_eq!(size, 4);
            let count = unsafe { &*data.cast::<ReadCount>() };
            count.0.set(count.0.get() + 1);
            0x1111
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        let cpu = worker(SharedMemory::default());
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xe5910000, 0xe320f003]);
        cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let mut count = ReadCount(Cell::new(0));
        let callbacks = Mmio {
            read,
            write,
            data: (&mut count as *mut ReadCount).cast(),
        };
        let value = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0x2222));
        let fast_read = FastMmioRead::atomic_u32(0, value.clone());
        unsafe {
            cpu.map_mmio_fast(0x8000, 4096, callbacks, vec![fast_read.clone()])
                .unwrap();
        }

        value.store(0x3333, std::sync::atomic::Ordering::Release);
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(1),
        })
        .unwrap();
        assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x3333);
        assert_eq!(read_u32(&cpu, arm::PC), 0x1004);
        assert!(cpu.instruction_progress().unwrap() >= 1);
        assert_eq!(count.0.get(), 0);

        cpu.set_execution_policy(ExecutionPolicy::Exact).unwrap();
        cpu.write_register(arm::PC, &0x1000u32.to_le_bytes())
            .unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(3),
        })
        .unwrap();
        assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x1111);
        assert_eq!(count.0.get(), 1);
    }

    #[test]
    fn consuming_mmio_preserves_read_observers_and_reserves_the_owner_boundary() {
        unsafe fn read(_: u64, _: u32, data: *mut std::ffi::c_void) -> u64 {
            let calls = unsafe { &*data.cast::<Cell<u32>>() };
            calls.set(calls.get() + 1);
            0x44
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}
        unsafe fn observe(
            access: Access,
            address: u64,
            size: i32,
            _: i64,
            data: *mut std::ffi::c_void,
        ) {
            assert_eq!((access, address, size), (Access::Read, 0x8000, 4));
            let calls = unsafe { &*data.cast::<Cell<u32>>() };
            calls.set(calls.get() + 1);
        }
        let cpu = worker(SharedMemory::default());
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xe5910000, 0xe5912000, 0xe320f003]);
        cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let consumed = Arc::new(AtomicU32::new(0));
        let cursor = consumed.clone();
        let fast = FastMmioRead::consuming_u32(
            0,
            Arc::new(move || {
                cursor
                    .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                    .ok()
                    .map(|_| 0x33)
            }),
        );
        let mut owner_calls = Cell::new(0u32);
        let mut observer_calls = Cell::new(0u32);
        unsafe {
            cpu.map_mmio_fast(
                0x8000,
                4096,
                Mmio {
                    read,
                    write,
                    data: (&mut owner_calls as *mut Cell<u32>).cast(),
                },
                vec![fast],
            )
            .unwrap();
            cpu.install_hook(Hook::Memory {
                callback: observe,
                data: (&mut observer_calls as *mut Cell<u32>).cast(),
                read: true,
                write: false,
                range: HookRange::Inclusive {
                    begin: 0x8000,
                    end: 0x8003,
                },
            })
            .unwrap();
        }
        assert!(cpu.read_memory(0x8000, &mut [0; 4]).is_err());
        assert_eq!(consumed.load(Ordering::Acquire), 0);
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(24),
        })
        .unwrap();
        assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x33);
        assert_eq!(read_u32(&cpu, arm::CORE[2]), 0x44);
        assert_eq!(owner_calls.get(), 1);
        assert_eq!(observer_calls.get(), 2);
        assert_eq!(consumed.load(Ordering::Acquire), 1);
    }

    #[test]
    fn asynchronous_completion_is_repeatable_until_the_next_run() {
        let cpu = worker(SharedMemory::default());
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xe3a00007, 0xe2800001]);

        let run = cpu
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(2),
            })
            .unwrap();
        assert!(matches!(
            poll_to_completion(&cpu, run).unwrap(),
            Exit::Stopped
        ));
        assert!(matches!(
            cpu.poll_run(run).unwrap(),
            RunStatus::Complete(Ok(Exit::Stopped))
        ));

        let next = cpu
            .start_run(Run {
                begin: 0x1008,
                until: None,
                watchdog_us: 0,
                instructions: Some(0),
            })
            .unwrap();
        assert_ne!(run, next);
        assert!(cpu.poll_run(run).is_err());
        assert!(matches!(
            poll_to_completion(&cpu, next).unwrap(),
            Exit::Stopped
        ));
        assert!(matches!(
            cpu.poll_run(next).unwrap(),
            RunStatus::Complete(Ok(Exit::Stopped))
        ));
    }

    #[test]
    fn asynchronous_callbacks_park_until_explicit_owner_service() {
        struct ReadProbe {
            calls: Cell<u32>,
        }
        unsafe fn read(_: u64, size: u32, data: *mut std::ffi::c_void) -> u64 {
            assert_eq!(size, 4);
            let probe = unsafe { &*data.cast::<ReadProbe>() };
            probe.calls.set(probe.calls.get() + 1);
            0x7654_3210
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        let memory = SharedMemory::default();
        let cpu = worker(memory.clone());
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xe5910000]);
        cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let mut probe = ReadProbe {
            calls: Cell::new(0),
        };
        unsafe {
            cpu.map_mmio(
                0x8000,
                4096,
                Mmio {
                    read,
                    write,
                    data: (&mut probe as *mut ReadProbe).cast(),
                },
            )
            .unwrap();
        }

        let wakeup = RunWakeup::default();
        cpu.set_run_wakeup(wakeup.clone()).unwrap();
        let observed = wakeup.generation();
        let run = cpu
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let parked = loop {
            match cpu.poll_run(run).unwrap() {
                RunStatus::CallbackPending => break true,
                RunStatus::Running => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "MMIO callback was not parked"
                    );
                    std::thread::yield_now();
                }
                RunStatus::Complete(result) => {
                    panic!("run completed before callback service: {result:?}")
                }
            }
        };
        assert!(parked);
        assert!(memory.processor().require_stopped().is_ok());
        assert_eq!(probe.calls.get(), 0);
        assert!(wakeup.generation() > observed);
        assert!(matches!(
            cpu.poll_run(run).unwrap(),
            RunStatus::CallbackPending
        ));

        cpu.service_pending_callback(run).unwrap();
        assert!(matches!(
            poll_to_completion(&cpu, run).unwrap(),
            Exit::Stopped
        ));
        assert_eq!(probe.calls.get(), 1);
        assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x7654_3210);
    }

    #[test]
    fn canceling_a_parked_callback_stops_without_invoking_the_owner() {
        struct ReadProbe(Cell<u32>);
        unsafe fn read(_: u64, _: u32, data: *mut std::ffi::c_void) -> u64 {
            unsafe { &*data.cast::<ReadProbe>() }.0.set(1);
            0x7654_3210
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        let cpu = worker(SharedMemory::default());
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xe5910000]); // ldr r0,[r1]
        cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let mut probe = ReadProbe(Cell::new(0));
        unsafe {
            cpu.map_mmio(
                0x8000,
                4096,
                Mmio {
                    read,
                    write,
                    data: (&mut probe as *mut ReadProbe).cast(),
                },
            )
            .unwrap();
        }

        let run = cpu
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match cpu.poll_run(run).unwrap() {
                RunStatus::CallbackPending => break,
                RunStatus::Running => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "MMIO callback was not parked"
                    );
                    std::thread::yield_now();
                }
                RunStatus::Complete(result) => {
                    panic!("run completed before cancellation: {result:?}")
                }
            }
        }
        cpu.cancel_pending_callback(run).unwrap();
        assert_eq!(cpu.stopped_pc.get(), None);
        assert!(matches!(
            poll_to_completion(&cpu, run),
            Err(ExecutionError::Backend(_))
        ));
        assert_eq!(probe.0.get(), 0);
    }

    #[test]
    fn dropping_worker_with_pending_mmio_callback_exits() {
        const CHILD: &str = "FUJIMOD_RPROFILE_PENDING_CALLBACK_DROP_CHILD";
        if std::env::var_os(CHILD).is_some() {
            struct ReadProbe(Cell<u32>);
            unsafe fn read(_: u64, _: u32, data: *mut std::ffi::c_void) -> u64 {
                unsafe { &*data.cast::<ReadProbe>() }.0.set(1);
                0x7654_3210
            }
            unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

            let cpu = worker(SharedMemory::default());
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            write_words(&cpu, 0x1000, &[0xe5910000]); // ldr r0,[r1]
            cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
                .unwrap();
            let mut probe = ReadProbe(Cell::new(0));
            unsafe {
                cpu.map_mmio(
                    0x8000,
                    4096,
                    Mmio {
                        read,
                        write,
                        data: (&mut probe as *mut ReadProbe).cast(),
                    },
                )
                .unwrap();
            }
            let run = cpu
                .start_run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(1),
                })
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                match cpu.poll_run(run).unwrap() {
                    RunStatus::CallbackPending => break,
                    RunStatus::Running => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "MMIO callback was not parked before worker drop"
                        );
                        std::thread::yield_now();
                    }
                    RunStatus::Complete(result) => {
                        panic!("run completed before callback park: {result:?}")
                    }
                }
            }
            assert_eq!(probe.0.get(), 0, "owner callback ran before drop");
            drop(cpu);
            assert_eq!(probe.0.get(), 0, "worker serviced MMIO while shutting down");
            return;
        }

        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("worker::tests::dropping_worker_with_pending_mmio_callback_exits")
            .arg("--nocapture")
            .env(CHILD, "1")
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "worker shutdown child failed: {status}");
                break;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                let _ = child.wait();
                panic!("worker drop hung while an MMIO callback was pending");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn exact_worker_runs_refuse_concurrent_peers_before_guest_entry() {
        struct ReadProbe(Cell<u32>);
        unsafe fn read(_: u64, _: u32, data: *mut std::ffi::c_void) -> u64 {
            unsafe { &*data.cast::<ReadProbe>() }.0.set(1);
            0x1234
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut std::ffi::c_void) {}

        let memory = SharedMemory::default();
        let first = worker(memory.clone());
        let second = worker(memory);
        first.map_zeroed(0x1000, 4096, 7).unwrap();
        second.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&first, 0x1000, &[0xe5910000]); // ldr r0,[r1]
        write_words(&second, 0x1000, &[0xe3a00007]); // mov r0,#7
        first
            .write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let mut probe = ReadProbe(Cell::new(0));
        unsafe {
            first
                .map_mmio(
                    0x8000,
                    4096,
                    Mmio {
                        read,
                        write,
                        data: (&mut probe as *mut ReadProbe).cast(),
                    },
                )
                .unwrap();
        }

        let first_run = first
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match first.poll_run(first_run).unwrap() {
                RunStatus::CallbackPending => break,
                RunStatus::Running => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "first exact run did not park"
                    );
                    std::thread::yield_now();
                }
                RunStatus::Complete(result) => {
                    panic!("first exact run completed before its MMIO callback: {result:?}")
                }
            }
        }
        assert!(
            first
                .set_execution_policy(ExecutionPolicy::Interactive)
                .unwrap_err()
                .contains("requires a stopped processor")
        );

        let second_run = second
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let error = poll_to_completion(&second, second_run).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("require interactive execution policy")
        );

        first.cancel_pending_callback(first_run).unwrap();
        assert!(poll_to_completion(&first, first_run).is_err());
        assert_eq!(probe.0.get(), 0);
        assert_eq!(read_u32(&second, arm::CORE[0]), 0);
    }

    #[test]
    fn synchronization_hook_parks_before_ldrex_and_resumes_the_instruction() {
        struct Probe(Cell<u32>);
        unsafe fn barrier(data: *mut std::ffi::c_void) {
            unsafe { &*data.cast::<Probe>() }.0.set(1);
        }

        let memory = SharedMemory::default();
        let cpu = worker(memory.clone());
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        let data = Backing::aligned_zeros(4096, 4096).unwrap();
        unsafe {
            cpu.map_physical(
                0x8000,
                0x8000,
                4096,
                7,
                NonNull::new(data.as_ptr()).unwrap(),
            )
            .unwrap();
        }
        write_words(&cpu, 0x1000, &[0xe1910f9f]); // ldrex r0,[r1]
        cpu.write_memory(0x8000, &0x7654_3210u32.to_le_bytes())
            .unwrap();
        cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        let mut probe = Probe(Cell::new(0));
        unsafe {
            cpu.install_hook(Hook::Synchronization {
                callback: barrier,
                data: (&mut probe as *mut Probe).cast(),
            })
            .unwrap();
        }

        let run = cpu
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match cpu.poll_run(run).unwrap() {
                RunStatus::CallbackPending => break,
                RunStatus::Running => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "sync hook was not parked"
                    );
                    std::thread::yield_now();
                }
                RunStatus::Complete(result) => panic!("run completed before barrier: {result:?}"),
            }
        }
        assert_eq!(probe.0.get(), 0);
        assert!(memory.processor().require_stopped().is_ok());
        cpu.service_pending_callback(run).unwrap();
        assert!(matches!(
            poll_to_completion(&cpu, run).unwrap(),
            Exit::Stopped
        ));
        assert_eq!(probe.0.get(), 1);
        assert_eq!(read_u32(&cpu, arm::CORE[0]), 0x7654_3210);
        assert_eq!(read_u32(&cpu, arm::PC), 0x1004);
    }

    #[test]
    fn interactive_store_barrier_coalescing_requires_and_resets_a_parked_cohort() {
        struct Probe(Cell<u32>);
        unsafe fn barrier(data: *mut std::ffi::c_void) {
            let probe = unsafe { &*data.cast::<Probe>() };
            probe.0.set(probe.0.get() + 1);
        }
        fn wait_for_callback(cpu: &CpuWorker, run: RunToken) -> bool {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                match cpu.poll_run(run).unwrap() {
                    RunStatus::CallbackPending => return true,
                    RunStatus::Running => {
                        if std::time::Instant::now() >= deadline {
                            return false;
                        }
                        std::thread::yield_now();
                    }
                    RunStatus::Complete(_) => return false,
                }
            }
        }
        fn finish_run(cpu: &CpuWorker, run: RunToken) -> (Result<Exit, ExecutionError>, u32) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            let mut callbacks = 0;
            loop {
                match cpu.poll_run(run).unwrap() {
                    RunStatus::Running => {
                        if std::time::Instant::now() >= deadline {
                            let _ = cpu.request_pause(run);
                            return (
                                Err(ExecutionError::Backend("worker run timed out".into())),
                                callbacks,
                            );
                        }
                        std::thread::yield_now();
                    }
                    RunStatus::CallbackPending => {
                        callbacks += 1;
                        if cpu.service_pending_callback(run).is_err() {
                            let _ = cpu.cancel_pending_callback(run);
                        }
                    }
                    RunStatus::Complete(result) => return (result, callbacks),
                }
            }
        }

        let code = Backing::aligned_zeros(4096, 4096).unwrap();
        let data = Backing::aligned_zeros(4096, 4096).unwrap();
        let memory = SharedMemory::default();
        let first = worker(memory.clone());
        let second = worker(memory.clone());
        unsafe {
            first
                .map_physical(
                    0x1000,
                    0x1000,
                    4096,
                    7,
                    NonNull::new(code.as_ptr()).unwrap(),
                )
                .unwrap();
            first
                .map_physical(
                    0x5000,
                    0x1000,
                    4096,
                    7,
                    NonNull::new(code.as_ptr()).unwrap(),
                )
                .unwrap();
            first
                .map_physical(
                    0x8000,
                    0x8000,
                    4096,
                    7,
                    NonNull::new(data.as_ptr()).unwrap(),
                )
                .unwrap();
            second
                .map_physical(
                    0x8000,
                    0x8000,
                    4096,
                    7,
                    NonNull::new(data.as_ptr()).unwrap(),
                )
                .unwrap();
        }
        first.map_zeroed(0x11000, 4096, 7).unwrap();
        first.map_zeroed(0x12000, 4096, 7).unwrap();
        second.map_zeroed(0x9000, 4096, 7).unwrap();
        write_words(
            &first,
            0x1000,
            &[
                0xe5812000, // str r2, [r1]
                0xe5814000, // str r4, [r1]
                0xe5832000, // str r2, [r3] through a code alias
                0xe320f003, // wfi
            ],
        );
        write_words(&first, 0x11000, &[0xe5812000, 0xe5814000, 0xe320f003]);
        write_words(&first, 0x12000, &[0xe1910f9f]); // ldrex r0, [r1]
        write_words(&second, 0x9000, &[0xe1910f9f]); // ldrex r0, [r1]
        first
            .write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();
        first
            .write_register(arm::CORE[2], &0xe320f003u32.to_le_bytes())
            .unwrap();
        first
            .write_register(arm::CORE[3], &0x5000u32.to_le_bytes())
            .unwrap();
        first
            .write_register(arm::CORE[4], &0x1357_9bdfu32.to_le_bytes())
            .unwrap();
        second
            .write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
            .unwrap();

        // Prime the shared exclusive-watch page before either worker runs in
        // parallel. Later ordinary stores to that page use the synchronization
        // hook without invalidating translated code.
        let prime = second
            .start_run(Run {
                begin: 0x9000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        assert!(matches!(
            poll_to_completion(&second, prime).unwrap(),
            Exit::Stopped
        ));

        for cpu in [&first, &second] {
            cpu.set_execution_policy(ExecutionPolicy::Interactive)
                .unwrap();
        }
        let mut first_probe = Probe(Cell::new(0));
        let mut second_probe = Probe(Cell::new(0));
        for (cpu, probe) in [(&first, &mut first_probe), (&second, &mut second_probe)] {
            unsafe {
                cpu.install_hook(Hook::Synchronization {
                    callback: barrier,
                    data: (probe as *mut Probe).cast(),
                })
                .unwrap();
            }
        }
        let before = first.exit_counters().unwrap();
        let first_run = first
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(8),
            })
            .unwrap();
        let second_run = second
            .start_run(Run {
                begin: 0x9000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let first_parked = wait_for_callback(&first, first_run);
        let second_parked = wait_for_callback(&second, second_run);
        first.request_pause(first_run).unwrap();
        second.request_pause(second_run).unwrap();
        if first_parked {
            let _ = first.service_pending_callback(first_run);
        }
        let (first_result, first_extra_callbacks) = finish_run(&first, first_run);
        if second_parked {
            let _ = second.service_pending_callback(second_run);
        }
        let (second_result, second_extra_callbacks) = finish_run(&second, second_run);

        let first_exit = first_result.unwrap_or(Exit::Stopped);
        let second_exit = second_result.unwrap_or(Exit::Stopped);
        let after = first.exit_counters().unwrap();
        assert!(
            first_parked && second_parked,
            "both workers must park before the barrier"
        );
        assert!(matches!(first_exit, Exit::Stopped));
        assert!(matches!(second_exit, Exit::Stopped));
        assert_eq!(first_extra_callbacks, 0);
        assert_eq!(second_extra_callbacks, 0);
        assert_eq!(first.pause_requested.load(Ordering::Acquire), 1);
        assert_eq!(second.pause_requested.load(Ordering::Acquire), 1);
        assert_eq!(first_probe.0.get(), 1);
        assert_eq!(second_probe.0.get(), 1); // the concurrent LDREX barrier
        assert_eq!(
            after["worker_callback_synchronization"] - before["worker_callback_synchronization"],
            1
        );
        assert!(after["synchronization_requested"] - before["synchronization_requested"] >= 3);
        assert!(after["synchronization_elided"] - before["synchronization_elided"] >= 1);
        assert_eq!(
            after["synchronization_barriers"] - before["synchronization_barriers"],
            1
        );

        // The peer's LDREX callback was serviced only after the first run's
        // lease ended. Its new run observes the completed ordinary stores.
        let mut observed = [0; 4];
        second.read_memory(0x8000, &mut observed).unwrap();
        assert_eq!(u32::from_le_bytes(observed), 0x1357_9bdf);
        let load = second
            .start_run(Run {
                begin: 0x9000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let (load_result, _) = finish_run(&second, load);
        assert!(matches!(load_result.unwrap(), Exit::Stopped));
        assert_eq!(read_u32(&second, arm::CORE[0]), 0x1357_9bdf);

        write_words(&second, 0x9004, &[0xe1813f92]); // strex r3, r2, [r1]
        second
            .write_register(arm::CORE[2], &0x2468_ace0u32.to_le_bytes())
            .unwrap();
        let exclusive_run = second
            .start_run(Run {
                begin: 0x9004,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        let (exclusive_result, _) = finish_run(&second, exclusive_run);
        assert!(matches!(exclusive_result.unwrap(), Exit::Stopped));
        assert_eq!(read_u32(&second, arm::CORE[3]), 0);
        let mut exclusive_value = [0; 4];
        second.read_memory(0x8000, &mut exclusive_value).unwrap();
        assert_eq!(u32::from_le_bytes(exclusive_value), 0x2468_ace0);

        // Resume the stopped code-alias store in a fresh run. Its invalidation
        // must still reach every translated alias before the new instruction
        // is fetched.
        let alias_store = first
            .start_run(Run {
                begin: 0x1008,
                until: None,
                watchdog_us: 0,
                instructions: Some(8),
            })
            .unwrap();
        let (alias_result, _) = finish_run(&first, alias_store);
        assert!(matches!(
            alias_result.unwrap(),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        let mut replaced = [0; 4];
        first.read_memory(0x1000, &mut replaced).unwrap();
        assert_eq!(u32::from_le_bytes(replaced), 0xe320f003);
        let retranslated = first
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        assert!(matches!(
            poll_to_completion(&first, retranslated).unwrap(),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read_u32(&first, arm::CORE[0]), 0);

        let before_next_run = first.exit_counters().unwrap();
        let next_run = first
            .start_run(Run {
                begin: 0x11000,
                until: None,
                watchdog_us: 0,
                instructions: Some(16),
            })
            .unwrap();
        let next_parked = wait_for_callback(&first, next_run);
        first.request_pause(next_run).unwrap();
        if next_parked {
            let _ = first.service_pending_callback(next_run);
        }
        let (next_result, extra_callbacks) = finish_run(&first, next_run);
        let next_callbacks = u32::from(next_parked) + extra_callbacks;
        let after_next_run = first.exit_counters().unwrap();
        assert!(next_parked);
        assert!(matches!(
            next_result.unwrap(),
            Exit::Stopped | Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(next_callbacks, 1);
        assert_eq!(
            after_next_run["worker_callback_synchronization"]
                - before_next_run["worker_callback_synchronization"],
            1
        );
        assert_eq!(
            after_next_run["synchronization_elided"] - before_next_run["synchronization_elided"],
            1
        );
        assert_eq!(
            after_next_run["synchronization_barriers"]
                - before_next_run["synchronization_barriers"],
            1
        );
    }

    #[test]
    fn asynchronous_pause_stops_chained_interactive_blocks() {
        let cpu = worker(SharedMemory::default());
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        write_words(&cpu, 0x1000, &[0xeaff_fffe]); // b .
        let run = cpu
            .start_run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: None,
            })
            .unwrap();
        cpu.request_pause(run).unwrap();
        assert!(matches!(
            poll_to_completion(&cpu, run).unwrap(),
            Exit::Stopped
        ));
    }

    /// Four concurrently running A53 workers must each honor a pause. The owner
    /// services every parked callback only after all of them stop, so one core
    /// that misses the request stalls the whole cohort.
    #[test]
    fn four_concurrent_a53_workers_all_honor_a_pause() {
        let memory = SharedMemory::default();
        let backing = Backing::aligned_zeros(0x4000, 4096).unwrap();
        let cpus: Vec<_> = (0..4)
            .map(|core| {
                let cpu = spawn_aprofile(0, 1 << 20, memory.clone()).unwrap();
                cpu.set_execution_policy(ExecutionPolicy::Interactive)
                    .unwrap();
                let address = 0x1000 + core as u64 * 0x100;
                unsafe {
                    cpu.map_physical(0, 0, 0x4000, 7, NonNull::new(backing.as_ptr()).unwrap())
                        .unwrap();
                }
                let code = [0x9100_0400u32, 0x9100_0400, 0x17ff_fffe];
                let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
                cpu.write_memory(address, &bytes).unwrap();
                (cpu, address)
            })
            .collect::<Vec<_>>();
        let runs: Vec<_> = cpus
            .iter()
            .map(|(cpu, address)| {
                cpu.start_run(Run {
                    begin: *address,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(50_000_000),
                })
                .unwrap()
            })
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(10));
        for ((cpu, _), run) in cpus.iter().zip(&runs) {
            cpu.request_pause(*run).unwrap();
        }
        let started = std::time::Instant::now();
        for ((cpu, _), run) in cpus.iter().zip(&runs) {
            loop {
                match cpu.poll_run(*run).unwrap() {
                    RunStatus::Running => {
                        assert!(
                            started.elapsed() < std::time::Duration::from_secs(10),
                            "an A53 worker never reached a pause boundary"
                        );
                        std::thread::yield_now();
                    }
                    RunStatus::CallbackPending => cpu.service_pending_callback(*run).unwrap(),
                    RunStatus::Complete(result) => {
                        assert!(matches!(result.unwrap(), Exit::Stopped));
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn aprofile_pause_at_block_entry_counts_only_executed_instructions() {
        struct Pause<'a> {
            cpu: &'a CpuWorker,
            run: Cell<Option<RunToken>>,
            calls: Cell<usize>,
        }
        unsafe fn pause(_: Block, data: *mut c_void) {
            let probe = unsafe { &*data.cast::<Pause<'_>>() };
            probe.calls.set(probe.calls.get() + 1);
            probe.cpu.request_pause(probe.run.get().unwrap()).unwrap();
        }
        for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
            let cpu = spawn_aprofile(0, 1 << 20, SharedMemory::default()).unwrap();
            cpu.set_execution_policy(policy).unwrap();
            cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
            // Three adds and a branch to the next block. The register and PC
            // independently identify whether this four-instruction block ran.
            write_words(
                &cpu,
                0x1000,
                &[
                    0x9100_0400,
                    0x9100_0400,
                    0x9100_0400,
                    0x1400_0001,
                    0x1400_0000,
                ],
            );
            let mut probe = Pause {
                cpu: &cpu,
                run: Cell::new(None),
                calls: Cell::new(0),
            };
            let hook = unsafe {
                cpu.install_hook(Hook::Block {
                    range: HookRange::All,
                    callback: pause,
                    data: (&mut probe as *mut Pause<'_>).cast(),
                })
                .unwrap()
            };
            let run = cpu
                .start_run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(64),
                })
                .unwrap();
            probe.run.set(Some(run));
            assert!(matches!(
                poll_to_completion(&cpu, run).unwrap(),
                Exit::Stopped
            ));
            let pc = read_scalar(&cpu, Register::Pc).unwrap();
            let adds = read_scalar(&cpu, Register::X(0)).unwrap();
            let progress = cpu.instruction_progress().unwrap();
            assert_eq!(probe.calls.get(), 1, "{policy:?}");
            // A pause may stop at this entry or the next. It must never charge
            // the admitted block when native execution skipped its body.
            assert!(
                matches!((pc, adds, progress), (0x1000, 0, 0) | (0x1010, 3, 4)),
                "{policy:?}: pc={pc:#x}, adds={adds}, progress={progress}"
            );
            cpu.remove_hook(hook).unwrap();
        }
    }

    /// Every interactive window must start and stop a worker promptly, and a
    /// pause must be honored across repeated windows without the owner's
    /// request outliving the run that observed it.
    #[test]
    fn interactive_windows_start_and_stop_an_a53_worker_promptly() {
        let cpu = spawn_aprofile(0, 1 << 20, SharedMemory::default()).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        let address = 0x1000u64;
        cpu.map_zeroed(address, 0x4000, 7).unwrap();
        let code = [0x9100_0400u32, 0x9100_0400, 0x17ff_fffe]; // add; add; b .
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(address, &bytes).unwrap();
        for window in 0..500u64 {
            let run = cpu
                .start_run(Run {
                    begin: address,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(1024),
                })
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let exit = loop {
                match cpu.poll_run(run).unwrap() {
                    RunStatus::Running => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "window {window} did not stop"
                        );
                        std::thread::yield_now();
                    }
                    RunStatus::CallbackPending => cpu.service_pending_callback(run).unwrap(),
                    RunStatus::Complete(result) => break result.unwrap(),
                }
            };
            assert!(matches!(exit, Exit::Stopped), "window {window}: {exit:?}");
            // The pause handle is cleared before every run; a request left
            // set by a previous window would stop this one before entry.
            assert!(
                cpu.instruction_progress().unwrap() >= 1024,
                "window {window} retired no work"
            );
        }
    }

    /// An interactive window ends when the cohort crosses its boundary. A core
    /// still inside its instruction budget must therefore stop at the next
    /// block boundary, not when its budget runs out: the owner requests a
    /// pause and every parked peer waits for this core to reach it.
    #[test]
    fn aprofile_worker_honors_a_pause_well_before_its_instruction_budget() {
        let cpu = spawn_aprofile(0, 1 << 20, SharedMemory::default()).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        let address = 0x1000u64;
        cpu.map_zeroed(address, 0x4000, 7).unwrap();
        let code = [0x9100_0400u32, 0x9100_0400, 0x17ff_fffe]; // add; add; b .
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(address, &bytes).unwrap();
        // Far more than a fast host retires before the pause arrives.
        let budget = 50_000_000_000usize;
        let run = cpu
            .start_run(Run {
                begin: address,
                until: None,
                watchdog_us: 0,
                instructions: Some(budget),
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        cpu.request_pause(run).unwrap();
        let started = std::time::Instant::now();
        let exit = loop {
            match cpu.poll_run(run).unwrap() {
                RunStatus::Running => {
                    assert!(
                        started.elapsed() < std::time::Duration::from_secs(5),
                        "pause was not honored before the instruction budget ran out"
                    );
                    std::thread::yield_now();
                }
                RunStatus::CallbackPending => cpu.service_pending_callback(run).unwrap(),
                RunStatus::Complete(result) => break result.unwrap(),
            }
        };
        assert!(matches!(exit, Exit::Stopped), "unexpected exit: {exit:?}");
        assert!(
            cpu.instruction_progress().unwrap() < budget as u64,
            "pause waited for the whole budget"
        );
    }

    /// The owner raises the pause from another thread while the worker is
    /// starting its run, which is the window where a request used to be lost:
    /// the run cleared its stop flag just after the request arrived.
    #[test]
    fn a_pause_raised_around_run_start_is_never_lost() {
        let cpu = spawn_aprofile(0, 1 << 20, SharedMemory::default()).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        let address = 0x1000u64;
        cpu.map_zeroed(address, 0x4000, 7).unwrap();
        let code = [0x9100_0400u32, 0x9100_0400, 0x17ff_fffe]; // add; add; b .
        let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
        cpu.write_memory(address, &bytes).unwrap();
        for iteration in 0..10_000 {
            let run = cpu
                .start_run(Run {
                    begin: address,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(100_000_000),
                })
                .unwrap();
            // Racy by design: the request may land before, during or after the
            // run's own entry.
            cpu.request_pause(run).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                match cpu.poll_run(run).unwrap() {
                    RunStatus::Running => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "iteration {iteration} never observed the pause"
                        );
                        std::thread::yield_now();
                    }
                    RunStatus::CallbackPending => cpu.service_pending_callback(run).unwrap(),
                    RunStatus::Complete(result) => {
                        assert!(
                            matches!(result.unwrap(), Exit::Stopped),
                            "iteration {iteration} ended without stopping"
                        );
                        break;
                    }
                }
            }
        }
    }
}
