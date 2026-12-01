//! Version-pinned Unicorn backend. Raw handles, register IDs and extension
//! calls are confined here; observers receive architectural execution events.
// Links the static Unicorn archive that `ffi` binds.
use fujimod_unicorn_sys as _;
pub mod accounting;
pub mod aprofile;
#[cfg(target_os = "emscripten")]
mod available_memory;
pub mod memory;
mod observers;
pub mod rprofile;
#[cfg(test)]
mod test_support;
#[cfg(not(target_os = "emscripten"))]
pub mod worker;

use fujimod_emulator_cpu::*;
use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    any::Any,
    ffi::c_void,
    ptr::NonNull,
};
mod aarch64;
#[cfg(test)]
mod actlr_tests;
#[cfg(test)]
mod alignment_tests;
mod architecture;
#[cfg(test)]
mod code_store_tests;
mod code_tracking;
#[cfg(test)]
mod dual_architecture_tests;
mod durable;
mod ffi;
mod frozen;
#[cfg(test)]
mod frozen_tests;
#[cfg(test)]
mod hook_tlb_flush_tests;
pub mod jit;
pub mod maintenance;
#[cfg(test)]
mod maintenance_tests;
#[cfg(test)]
mod register_batch_tests;
#[cfg(test)]
mod store_hook_parking_tests;
use std::cell::{Cell, Ref, RefCell};
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::rc::Rc;

#[cfg(target_os = "emscripten")]
pub use available_memory::remaining_heap_bytes;

macro_rules! guard_sample_names {
    ($($slot:literal),*) => {
        [$(
            concat!("guard_sample_", stringify!($slot), "_sequence"),
            concat!("guard_sample_", stringify!($slot), "_pc"),
            concat!("guard_sample_", stringify!($slot), "_word"),
        )*]
    };
}
const GUARD_SAMPLE_NAMES: [&str; 96] = guard_sample_names!(
    00, 01, 02, 03, 04, 05, 06, 07, 08, 09, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
    24, 25, 26, 27, 28, 29, 30, 31
);
macro_rules! m4_classifier_counter_names {
    ($($class:literal),* $(,)?) => {
        [$(
            concat!("guard_classifier_", $class, "_callbacks"),
            concat!("guard_classifier_", $class, "_translated_tb_instruction_opportunities"),
        )*]
    };
}
const M4_CLASSIFIER_COUNTER_NAMES: [&str; 94] = m4_classifier_counter_names!(
    "thumb16_hi_0",
    "thumb16_hi_1",
    "thumb16_hi_2",
    "thumb16_hi_3",
    "thumb16_4_register_data",
    "thumb16_4_bx_blx",
    "thumb16_4_literal_ldr",
    "thumb16_hi_5",
    "thumb16_hi_6",
    "thumb16_hi_7",
    "thumb16_hi_8",
    "thumb16_hi_9",
    "thumb16_hi_a",
    "thumb16_b_it_hints",
    "thumb16_b_push",
    "thumb16_b_pop",
    "thumb16_b_cbz_cbnz",
    "thumb16_b_misc",
    "thumb16_hi_c",
    "thumb16_hi_d",
    "thumb16_hi_e",
    "thumb16_hi_f",
    "thumb32_1d_major_0",
    "thumb32_1d_major_1",
    "thumb32_1d_major_2",
    "thumb32_1d_major_3",
    "thumb32_1d_major_4",
    "thumb32_1d_major_5",
    "thumb32_1d_major_6",
    "thumb32_1d_major_7",
    "thumb32_1e_major_0",
    "thumb32_1e_major_1",
    "thumb32_1e_major_2",
    "thumb32_1e_major_3",
    "thumb32_1e_major_4",
    "thumb32_1e_major_5",
    "thumb32_1e_major_6",
    "thumb32_1e_major_7",
    "thumb32_1f_major_0",
    "thumb32_1f_major_1",
    "thumb32_1f_major_2",
    "thumb32_1f_major_3",
    "thumb32_1f_major_4",
    "thumb32_1f_major_5",
    "thumb32_1f_major_6",
    "thumb32_1f_major_7",
    "other_or_non_thumb",
);
const TRANSLATION_REPEAT_COUNTER_NAMES: [&str; 24] = [
    "translation_repeat_across_global_flush_count",
    "translation_repeat_across_global_flush_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_count",
    "translation_repeat_same_generation_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_unknown_cause_count",
    "translation_repeat_same_generation_unknown_cause_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_restore_nocache_count",
    "translation_repeat_same_generation_invalidation_restore_nocache_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_exec_nocache_count",
    "translation_repeat_same_generation_invalidation_exec_nocache_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_io_recompile_count",
    "translation_repeat_same_generation_invalidation_io_recompile_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_guest_store_count",
    "translation_repeat_same_generation_invalidation_guest_store_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_exit_address_count",
    "translation_repeat_same_generation_invalidation_exit_address_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_embedder_count",
    "translation_repeat_same_generation_invalidation_embedder_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_watchpoint_count",
    "translation_repeat_same_generation_invalidation_watchpoint_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_restart_count",
    "translation_repeat_same_generation_invalidation_restart_tb_gen_code_elapsed_ns",
    "translation_repeat_same_generation_invalidation_physical_write_count",
    "translation_repeat_same_generation_invalidation_physical_write_tb_gen_code_elapsed_ns",
];

pub struct Library {
    api: Rc<ffi::Api>,
}
impl Library {
    pub fn linked() -> Result<Self, String> {
        Self::checked(ffi::Api::linked()?)
    }
    /// Ask a live engine to pause, from any thread. The engine stays owned by
    /// its creating thread for every other operation.
    pub fn request_pause(identity: Identity) -> Result<(), String> {
        frozen::request_pause(identity)
    }
    fn checked(api: ffi::Api) -> Result<Self, String> {
        let api = Rc::new(api);
        let (mut major, mut minor) = (0, 0);
        let version = unsafe { (api.uc_version)(&mut major, &mut minor) };
        if major != 2 || minor != 1 || ((version >> 8) & 255) != 4 {
            return Err(format!("Unicorn 2.1.4 required; loaded {version:#x}"));
        }
        Ok(Self { api })
    }
    pub fn open(&self, model: Model, translation_cache_size_bytes: u32) -> Result<Core, String> {
        if model == Model::CortexM4 && self.api.extensions.features & 4 == 0 {
            return Err(
                "M-profile requires stoppable Thumb IT hooks from pinned Unicorn; see the crate README"
                    .into(),
            );
        }
        let (architecture, mode, id) = match model {
            Model::CortexR5F => (1, 0, 13i32),
            Model::Arm926EjS => (1, 0, 0),
            Model::Arm946Es => (1, 0, 1),
            Model::CortexA7 => (1, 0, 14),
            Model::CortexM4 => (1, (1 << 4) | (1 << 5), 9),
            Model::ArmV8A => (2, 0, 1),
        };
        let mut raw = std::ptr::null_mut();
        check(&self.api, unsafe {
            (self.api.uc_open)(architecture, mode, &mut raw)
        })?;
        let core = Core {
            api: self.api.clone(),
            raw,
            model,
            identity: Identity::allocate(),
            hooks: RefCell::new(BTreeMap::new()),
            next_hook: Cell::new(1),
            parked_store_hook: RefCell::new(None),
            translation: RefCell::new(None),
            code_store: RefCell::new(None),
            code_tracking: None,
            thumb_metadata: Rc::new(Cell::new(false)),
            instruction_active: Rc::new(Cell::new(false)),
            callback_error: Rc::new(RefCell::new(None)),
            inspection: Rc::new(Inspection::default()),
            run_until: Cell::new(None),
            tlbi_owner: Cell::new(None),
            tlbi_executing: Cell::new(false),
            memory_regions: RefCell::new(None),
            has_engine_ram: Cell::new(false),
            execution_started: Cell::new(false),
            tcm_configured: Cell::new(false),
            tcm_poisoned: Cell::new(false),
            tcm_backings: RefCell::new(None),
            #[cfg(test)]
            memory_region_queries: Cell::new(0),
            mmio: RefCell::new(BTreeMap::new()),
            mmio_contexts: RefCell::new(Vec::new()),
            unmapped: Box::new(Cell::new(None)),
        };
        frozen::register_engine(core.identity, raw as usize);
        check(&core.api, unsafe {
            (core.api.uc_ctl)(raw, ffi::ctl(7, 1, 1), id)
        })?;
        // An absent end address means no address exit. In the legacy API,
        // passing zero instead makes address zero an exit, breaking low vectors.
        check(&core.api, unsafe {
            (core.api.uc_ctl)(raw, ffi::ctl(4, 1, 1), 1i32)
        })?;
        if matches!(
            model,
            Model::CortexA7 | Model::Arm926EjS | Model::Arm946Es | Model::CortexM4 | Model::ArmV8A
        ) {
            // UC_CTL_TLB_TYPE = 12, UC_TLB_CPU = 0 (pinned unicorn.h).
            // System emulation must apply the processor's MMU/MPU view.
            check(&core.api, unsafe {
                (core.api.uc_ctl)(raw, ffi::ctl(12, 1, 1), 0i32)
            })?;
        }
        check(&core.api, unsafe {
            (core.api.uc_ctl)(raw, ffi::ctl(13, 1, 1), translation_cache_size_bytes)
        })?;
        // Page-hook code invalidation requires translation-installed watches.
        // A plain AArch64 core has none; the A-profile execution installs a
        // translation filter that watches every page it translates and then
        // switches page hooks on itself (`Core::set_page_hooks`).
        if let Some(enable) = core.api.extensions.page_hooks {
            check(&core.api, unsafe { enable(raw, model != Model::ArmV8A) })?;
        }
        if std::env::var_os("FUJIMOD_EXECUTION_COUNTERS").is_some()
            && core.api.extensions.features & ffi::FEATURE_GUARD_REFUSAL_COUNTERS != 0
        {
            let enable = core
                .api
                .extensions
                .set_guard_diagnostics
                .ok_or("CPU backend has no block guard refusal diagnostics")?;
            check(&core.api, unsafe { enable(raw, true) })?;
        }
        // UC_HOOK_MEM_{READ,WRITE,FETCH}_UNMAPPED: record, never handle.
        let mut key = 0;
        check(&core.api, unsafe {
            (core.api.uc_hook_add)(
                raw,
                &mut key,
                0x70,
                (record_unmapped as *const ()).cast_mut().cast(),
                (&*core.unmapped as *const Cell<Option<u64>>)
                    .cast_mut()
                    .cast(),
                1,
                0,
            )
        })?;
        if model == Model::CortexA7 {
            // Cortex-A7 MPCore TRM DDI0464F Table 4-3: SCR, NSACR, ACTLR,
            // and CPACR reset to zero. Unicorn's compatibility setup starts
            // in Non-secure state, so restore the architectural Secure reset
            // state explicitly. Leave other CPU models alone.
            core.coprocessor(
                arm::Coprocessor {
                    cp: 15,
                    opc1: 0,
                    crn: 1,
                    crm: 1,
                    opc2: 0,
                    secure: 1,
                    wide: false,
                },
                Some(0),
            )?;
            for opc2 in [1, 2] {
                core.coprocessor(
                    arm::Coprocessor {
                        cp: 15,
                        opc1: 0,
                        crn: 1,
                        crm: 0,
                        opc2,
                        secure: 0,
                        wide: false,
                    },
                    Some(0),
                )?;
            }
        }
        Ok(core)
    }
}
fn check(api: &ffi::Api, status: i32) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(unsafe { CStr::from_ptr((api.uc_strerror)(status)) }
            .to_string_lossy()
            .into_owned())
    }
}
pub struct Core {
    api: Rc<ffi::Api>,
    raw: ffi::Engine,
    model: Model,
    identity: Identity,
    hooks: RefCell<BTreeMap<usize, StoredHook>>,
    next_hook: Cell<usize>,
    /// A removed whole-address-space store hook, kept installed but watched
    /// (and its callback skipped) so that installing it again need not add a
    /// hook and flush the TLB. Its key is the one it was installed under.
    parked_store_hook: RefCell<Option<(usize, StoredHook)>>,
    translation: RefCell<Option<Box<InstalledTranslationHooks>>>,
    code_store: RefCell<Option<Box<InstalledCodeStore>>>,
    code_tracking: Option<Box<code_tracking::CodeTracking>>,
    thumb_metadata: Rc<Cell<bool>>,
    instruction_active: Rc<Cell<bool>>,
    callback_error: Rc<RefCell<Option<String>>>,
    inspection: Rc<Inspection>,
    run_until: Cell<Option<u64>>,
    tlbi_owner: Cell<Option<u64>>,
    tlbi_executing: Cell<bool>,
    memory_regions: RefCell<Option<Vec<MemoryRegion>>>,
    has_engine_ram: Cell<bool>,
    execution_started: Cell<bool>,
    tcm_configured: Cell<bool>,
    tcm_poisoned: Cell<bool>,
    tcm_backings: RefCell<Option<Arm946TcmBackings>>,
    #[cfg(test)]
    memory_region_queries: Cell<u64>,
    // Stable callback contexts survive partial unmaps and remapping. They are
    // released only after uc_close has destroyed all remaining mappings.
    #[allow(clippy::vec_box)]
    mmio_contexts: RefCell<Vec<Box<MmioData>>>,
    mmio: RefCell<BTreeMap<u64, MmioMapping>>,
    // The address of the latest unmapped access, which failure messages name.
    unmapped: Box<Cell<Option<u64>>>,
}

const ARM946_ITCM_PRIVATE_PA: u64 = 0x1_0000_0000;
const ARM946_DTCM_PRIVATE_PA: u64 = 0x1_0100_0000;
const ARM946_TCM_MIN_BYTES: usize = 4096;
const ARM946_TCM_MAX_BYTES: usize = 8 * 1024 * 1024;

struct AlignedTcmBacking {
    pointer: NonNull<u8>,
    layout: Layout,
}
impl AlignedTcmBacking {
    fn new(bytes: usize) -> Result<Self, String> {
        let layout = Layout::from_size_align(bytes, ARM946_TCM_MIN_BYTES)
            .map_err(|_| "invalid ARM946E-S TCM allocation layout")?;
        let pointer = NonNull::new(unsafe { alloc_zeroed(layout) })
            .ok_or("could not allocate ARM946E-S TCM backing")?;
        Ok(Self { pointer, layout })
    }
}
impl Drop for AlignedTcmBacking {
    fn drop(&mut self) {
        unsafe { dealloc(self.pointer.as_ptr(), self.layout) };
    }
}
struct Arm946TcmBackings {
    instruction: Option<AlignedTcmBacking>,
    data: Option<AlignedTcmBacking>,
}
impl Arm946TcmBackings {
    fn new(instruction_bytes: usize, data_bytes: usize) -> Result<Self, String> {
        Ok(Self {
            instruction: (instruction_bytes != 0)
                .then(|| AlignedTcmBacking::new(instruction_bytes))
                .transpose()?,
            data: (data_bytes != 0)
                .then(|| AlignedTcmBacking::new(data_bytes))
                .transpose()?,
        })
    }
}

/// One installed code-store observer: the Rust callback and its context.
struct InstalledCodeStore {
    callback: unsafe fn(*mut c_void, u64, usize),
    data: *mut c_void,
}
struct InstalledTranslationHooks {
    hooks: TranslationHooks,
    native_execute_end: bool,
    native_it_accounting: bool,
}
impl Core {
    /// Install private instruction and data TCM banks on an ARM946E-S before
    /// execution. A zero size leaves that bank unmapped/private state absent.
    pub fn configure_arm946_tcm(
        &self,
        instruction_bytes: usize,
        data_bytes: usize,
    ) -> Result<(), String> {
        if self.model != Model::Arm946Es {
            return Err("ARM946E-S TCM configuration requires an ARM946E-S core".into());
        }
        if self.execution_started.get() {
            return Err("ARM946E-S TCM must be configured before guest execution".into());
        }
        if self.tcm_configured.get() || self.tcm_poisoned.get() {
            return Err("ARM946E-S TCM configuration is only allowed once".into());
        }
        for (name, bytes) in [("instruction", instruction_bytes), ("data", data_bytes)] {
            if bytes != 0
                && (bytes < ARM946_TCM_MIN_BYTES
                    || bytes > ARM946_TCM_MAX_BYTES
                    || !bytes.is_power_of_two())
            {
                return Err(format!(
                    "ARM946E-S {name} TCM size must be zero or a power of two from 4096 through 8388608 bytes"
                ));
            }
        }

        let backings = Arm946TcmBackings::new(instruction_bytes, data_bytes)?;
        let mut mapped_instruction = false;
        let mut mapped_data = false;
        if let Some(backing) = &backings.instruction {
            if let Err(error) = unsafe {
                self.map_backing(
                    ARM946_ITCM_PRIVATE_PA,
                    instruction_bytes,
                    7,
                    backing.pointer,
                )
            } {
                // Retain allocation if native protection rollback left a view.
                *self.tcm_backings.borrow_mut() = Some(backings);
                self.tcm_poisoned.set(true);
                return Err(error);
            }
            mapped_instruction = true;
        }
        if let Some(backing) = &backings.data {
            if let Err(error) =
                unsafe { self.map_backing(ARM946_DTCM_PRIVATE_PA, data_bytes, 7, backing.pointer) }
            {
                let mut rollback_errors = Vec::new();
                if mapped_instruction {
                    if let Err(rollback) = self.unmap(ARM946_ITCM_PRIVATE_PA, instruction_bytes) {
                        rollback_errors.push(format!("instruction alias: {rollback}"));
                    }
                }
                if !rollback_errors.is_empty() {
                    *self.tcm_backings.borrow_mut() = Some(backings);
                    self.tcm_poisoned.set(true);
                    return Err(format!(
                        "ARM946E-S TCM data mapping failed ({error}); rollback failed ({}); destroy core",
                        rollback_errors.join(", ")
                    ));
                }
                // Retain allocation if native protection rollback left a view.
                *self.tcm_backings.borrow_mut() = Some(backings);
                self.tcm_poisoned.set(true);
                return Err(error);
            }
            mapped_data = true;
        }

        let configured = self.check(unsafe {
            (self.api.uc_ctl)(
                self.raw,
                ffi::ctl(15, 4, 1),
                instruction_bytes as u32,
                ARM946_ITCM_PRIVATE_PA,
                data_bytes as u32,
                ARM946_DTCM_PRIVATE_PA,
            )
        });
        if let Err(error) = configured {
            let mut rollback_errors = Vec::new();
            if mapped_data {
                if let Err(rollback) = self.unmap(ARM946_DTCM_PRIVATE_PA, data_bytes) {
                    rollback_errors.push(format!("data alias: {rollback}"));
                }
            }
            if mapped_instruction {
                if let Err(rollback) = self.unmap(ARM946_ITCM_PRIVATE_PA, instruction_bytes) {
                    rollback_errors.push(format!("instruction alias: {rollback}"));
                }
            }
            if !rollback_errors.is_empty() {
                *self.tcm_backings.borrow_mut() = Some(backings);
                self.tcm_poisoned.set(true);
                return Err(format!(
                    "ARM946E-S TCM control failed ({error}); rollback failed ({}); destroy core",
                    rollback_errors.join(", ")
                ));
            }
            return Err(error);
        }

        if instruction_bytes != 0 || data_bytes != 0 {
            *self.tcm_backings.borrow_mut() = Some(backings);
        }
        self.tcm_configured.set(true);
        Ok(())
    }

    fn reject_tcm_snapshot(&self) -> Result<(), String> {
        if self.tcm_backings.borrow().is_some() || self.tcm_poisoned.get() {
            Err("CPU snapshots do not preserve private ARM946E-S TCM memory".into())
        } else {
            Ok(())
        }
    }

    fn capture_context(&self) -> Result<Context, String> {
        let mut raw = std::ptr::null_mut();
        self.check(unsafe { (self.api.uc_context_alloc)(self.raw, &mut raw) })?;
        let mut context = Context {
            api: self.api.clone(),
            raw,
            owner: self.identity,
            durable: Err("processor architecture has not been captured".into()),
        };
        self.check(unsafe { (self.api.uc_context_save)(self.raw, raw) })?;
        context.durable = durable::capture(self, &context);
        Ok(context)
    }

    pub(crate) fn set_parallel_cpus(&self, enabled: bool) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let set = self
            .api
            .extensions
            .set_parallel_cpus
            .ok_or("CPU backend has no per-engine parallel TCG control")?;
        check(&self.api, unsafe { set(self.raw, enabled) })
    }
    /// Test exit requests only at block entry. Device callbacks' stop requests
    /// then take effect at the next block; instruction-hook exits stay immediate.
    pub(crate) fn set_block_exits(&self, enabled: bool) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let set = self
            .api
            .extensions
            .set_block_exits
            .ok_or("CPU backend has no block-entry exit control")?;
        check(&self.api, unsafe { set(self.raw, enabled) })
    }
    /// Keep the exit helper at block entry but call it only when an exit or a
    /// block retry is pending, and test no exit request after memory accesses.
    /// Every stop a device or exception callback raises then takes effect at
    /// the next block entry; accesses that can stop end their blocks.
    pub(crate) fn set_entry_exits(&self, enabled: bool) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let set = self
            .api
            .extensions
            .set_entry_exits
            .ok_or("CPU backend has no entry-exit control")?;
        check(&self.api, unsafe { set(self.raw, enabled) })
    }
    #[cfg(test)]
    fn set_guard_diagnostics(&self, enabled: bool) -> Result<(), String> {
        let set = self
            .api
            .extensions
            .set_guard_diagnostics
            .ok_or("CPU backend has no block guard refusal diagnostics")?;
        check(&self.api, unsafe { set(self.raw, enabled) })
    }
    pub(crate) fn set_instruction_counter(&self, enabled: bool) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let set = self
            .api
            .extensions
            .set_instruction_counter
            .ok_or("CPU backend has no translated instruction counter")?;
        check(&self.api, unsafe { set(self.raw, enabled) })
    }
    pub(crate) fn reset_instruction_counter(&self) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let reset = self
            .api
            .extensions
            .reset_instruction_counter
            .ok_or("CPU backend has no translated instruction counter")?;
        check(&self.api, unsafe { reset(self.raw) })
    }
    pub(crate) fn instruction_counter(&self) -> Result<u64, String> {
        let read = self
            .api
            .extensions
            .instruction_counter
            .ok_or("CPU backend has no translated instruction counter")?;
        Ok(unsafe { read(self.raw) })
    }
}
#[derive(Default)]
struct Inspection {
    depth: Cell<usize>,
    blocked: Cell<bool>,
}
struct InspectionGuard<'a>(&'a Inspection);
impl Drop for InspectionGuard<'_> {
    fn drop(&mut self) {
        self.0.depth.set(self.0.depth.get() - 1);
    }
}
#[derive(Clone)]
struct MmioMapping {
    end: u64,
    callbacks: Mmio,
    fast_reads: Vec<FastMmioRead>,
    offset: u64,
    clocked_poll: Option<ClockedPoll>,
}
thread_local! {
    static GUEST_CLOCK_TICK: Cell<Option<u64>> = const { Cell::new(None) };
    static FAST_MMIO_READS: Cell<Option<bool>> = const { Cell::new(None) };
}

pub(crate) fn approximate_guest_tick() -> Option<u64> {
    GUEST_CLOCK_TICK.get()
}

pub(crate) struct GuestClockTickScope {
    previous_tick: Option<u64>,
    previous_fast_reads: Option<bool>,
}
impl GuestClockTickScope {
    pub(crate) fn new(policy: ExecutionPolicy) -> Self {
        let previous_tick = approximate_guest_tick();
        Self::publish(None);
        Self {
            previous_tick,
            previous_fast_reads: FAST_MMIO_READS
                .replace(Some(policy == ExecutionPolicy::Interactive)),
        }
    }

    #[cfg(test)]
    pub(crate) fn enter(tick: Option<u64>) -> Self {
        let previous_tick = approximate_guest_tick();
        Self::publish(tick);
        Self {
            previous_tick,
            previous_fast_reads: FAST_MMIO_READS.get(),
        }
    }

    pub(crate) fn publish(tick: Option<u64>) {
        GUEST_CLOCK_TICK.set(tick);
    }
}
impl Drop for GuestClockTickScope {
    fn drop(&mut self) {
        Self::publish(self.previous_tick);
        FAST_MMIO_READS.set(self.previous_fast_reads);
    }
}

struct MmioData {
    callbacks: Mmio,
    fast_reads: Vec<FastMmioRead>,
    inspection: Rc<Inspection>,
    offset: u64,
    clocked_poll: Option<ClockedPoll>,
}
type ClockedPoll = Rc<dyn Fn(u64, u32, u64, u64)>;
fn protection(access: Access) -> u32 {
    match access {
        Access::Read => 1,
        Access::Write => 2,
        Access::Fetch => 4,
    }
}

unsafe extern "C" fn mmio_read(_: ffi::Engine, offset: u64, size: u32, data: *mut c_void) -> u64 {
    let context = unsafe { &*data.cast::<MmioData>() };
    if context.inspection.depth.get() != 0 {
        context.inspection.blocked.set(true);
        return 0;
    }
    let offset = context.offset + offset;
    let reads = &context.fast_reads;
    let first = reads.partition_point(|read| read.register_offset < offset);
    let mut candidates = reads[first..]
        .iter()
        .take_while(|read| read.register_offset == offset);
    if reads
        .get(first)
        .is_some_and(|read| read.register_offset == offset)
    {
        let policy = FAST_MMIO_READS.get();
        let tick = approximate_guest_tick();
        if let Some(value) = candidates.find_map(|read| match policy {
            Some(true) => {
                if let Some(poll) = &context.clocked_poll {
                    let (value, until) = read.published_held_at(offset, size, tick)?;
                    if let Some(until) = until {
                        poll(offset, size, value, until);
                    }
                    Some(value)
                } else {
                    read.published_at(offset, size, tick)
                }
            }
            Some(false) => None,
            None => read.read_at(offset, size, tick),
        }) {
            return value;
        }
    }
    unsafe { (context.callbacks.read)(offset, size, context.callbacks.data) }
}
unsafe extern "C" fn mmio_write(
    _: ffi::Engine,
    offset: u64,
    size: u32,
    value: u64,
    data: *mut c_void,
) {
    let context = unsafe { &*data.cast::<MmioData>() };
    if context.inspection.depth.get() != 0 {
        context.inspection.blocked.set(true);
        return;
    }
    unsafe {
        (context.callbacks.write)(context.offset + offset, size, value, context.callbacks.data)
    }
}
impl Drop for Core {
    fn drop(&mut self) {
        unsafe {
            (self.api.uc_close)(self.raw);
        }
        frozen::drop_core(self.identity);
    }
}
struct StoredHook {
    native: usize,
    _context: Option<Box<HookData>>,
}
struct HookData {
    hook: Hook,
    /// Set while the hook is parked: removed as far as callers can tell.
    parked: Cell<bool>,
    thumb_metadata: Rc<Cell<bool>>,
    instruction_active: Rc<Cell<bool>>,
    error: Rc<RefCell<Option<String>>>,
    api: Rc<ffi::Api>,
}
impl HookData {
    fn fail(&self, raw: ffi::Engine, message: String) {
        *self.error.borrow_mut() = Some(message);
        unsafe {
            (self.api.uc_emu_stop)(raw);
        }
    }
}
struct Context {
    api: Rc<ffi::Api>,
    raw: ffi::Context,
    owner: Identity,
    durable: Result<durable::Architecture, String>,
}
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            (self.api.uc_context_free)(self.raw);
        }
    }
}
impl Snapshot for Context {
    fn owner(&self) -> Identity {
        self.owner
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn export(&self) -> Result<Vec<u8>, String> {
        durable::export(self.durable.as_ref().map_err(Clone::clone)?)
    }
}
fn register_id(register: Register) -> Result<i32, String> {
    use arm::Register as R;
    match register {
        Register::Pc => Ok(11),
        Register::Sp => Ok(12),
        Register::Pstate => Ok(3),
        Register::Arm32(R::R(n @ 0..=12)) => Ok(66 + i32::from(n)),
        Register::Arm32(R::R(13)) => Ok(12),
        Register::Arm32(R::R(14)) => Ok(10),
        Register::Arm32(R::R(15)) => Ok(11),
        Register::Arm32(R::Cpsr) => Ok(3),
        Register::Arm32(R::Spsr) => Ok(13),
        Register::Arm32(R::Fpexc) => Ok(4),
        Register::Arm32(R::Cpacr) => Ok(111),
        Register::Diagnostic(Diagnostic::ExceptionSyndrome) => Ok(140),
        Register::Arm32(R::Fpscr) => Ok(6),
        Register::Arm32(R::Fpsid) => Ok(8),
        Register::Arm32(R::D(n @ 0..=31)) => Ok(14 + i32::from(n)),
        Register::Arm32(R::Q(n @ 0..=15)) => Ok(50 + i32::from(n)),
        Register::Arm32(R::S(n @ 0..=31)) => Ok(79 + i32::from(n)),
        Register::Arm32(R::Ipsr) => Ok(114),
        Register::Arm32(R::Msp) => Ok(115),
        Register::Arm32(R::Psp) => Ok(116),
        Register::Arm32(R::Control) => Ok(117),
        Register::Arm32(R::Xpsr) => Ok(120),
        Register::Arm32(R::Primask) => Ok(123),
        Register::Arm32(R::Basepri) => Ok(124),
        Register::Arm32(R::Faultmask) => Ok(126),
        _ => Err(format!(
            "register {register:?} is not supported by this ARM32 backend"
        )),
    }
}
fn range(range: HookRange) -> (u64, u64) {
    match range {
        HookRange::All => (1, 0),
        HookRange::Inclusive { begin, end } => (begin, end),
    }
}
impl Core {
    /// Route stores and hooked accesses to the engine's slow path only on
    /// pages a hook covers. The caller must watch every page it translates
    /// from (`watch_stores`), in every alias, before that code runs.
    pub(crate) fn set_page_hooks(&self, on: bool) -> Result<(), String> {
        let set = self
            .api
            .extensions
            .page_hooks
            .ok_or("CPU backend has no page hooks")?;
        self.check(unsafe { set(self.raw, on) })
    }
    fn check(&self, status: i32) -> Result<(), String> {
        check(&self.api, status)
    }
    /// Invalidate code backed by a host address range in this native engine.
    /// `pointer` is a host address, not a guest or physical address.
    pub(crate) fn invalidate_backing(&self, pointer: usize, bytes: usize) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        self.check(unsafe {
            ffi::uc_embedder_invalidate_backing(self.raw, pointer as *const c_void, bytes)
        })
    }
    fn inspect(&self, operation: impl FnOnce() -> i32) -> Result<(), String> {
        if self.inspection.depth.get() == 0 {
            self.inspection.blocked.set(false);
        }
        self.inspection.depth.set(self.inspection.depth.get() + 1);
        let _guard = InspectionGuard(&self.inspection);
        let result = self.check(operation());
        if self.inspection.blocked.get() {
            Err("host inspection cannot access MMIO".into())
        } else {
            result
        }
    }
    /// Pointer-map splitting in the native engine preserves permission metadata
    /// but loses the real read-only backing flag on retained fragments. Partition
    /// first, then protect complete current regions, so no final protection call
    /// can split and thaw a previously repaired frozen neighbor.
    fn reprotect_frozen_views(&self) -> Result<(), String> {
        let views = frozen::views(self.identity);
        if views.is_empty() {
            return Ok(());
        }
        let repair = (|| {
            self.invalidate_memory_regions();
            for region in self.memory_regions()? {
                for &(start, size) in &views {
                    let lo = region.begin.max(start);
                    let hi = (region.end + 1).min(start + size as u64);
                    if lo < hi && (lo != region.begin || hi != region.end + 1) {
                        self.check(unsafe {
                            (self.api.uc_mem_protect)(
                                self.raw,
                                lo,
                                hi - lo,
                                region.permissions & !2,
                            )
                        })?;
                    }
                }
            }
            self.invalidate_memory_regions();
            for region in self.memory_regions()? {
                let intersects = views.iter().any(|&(start, size)| {
                    start <= region.end && region.begin < start + size as u64
                });
                if !intersects {
                    continue;
                }
                if !views
                    .iter()
                    .any(|&(start, size)| start <= region.begin && region.end < start + size as u64)
                {
                    return Err("frozen backing fragment could not be isolated".into());
                }
                self.check(unsafe {
                    (self.api.uc_mem_protect)(
                        self.raw,
                        region.begin,
                        region.end - region.begin + 1,
                        region.permissions & !2,
                    )
                })?;
            }
            self.invalidate_memory_regions();
            Ok(())
        })();
        repair.map_err(|error: String| {
            frozen::poison(
                self.identity,
                format!("frozen backing reprotection failed: {error}; destroy CPU"),
            )
        })
    }
    fn mapping_result(&self, result: Result<(), String>) -> Result<(), String> {
        if let Err(error) = result {
            // A failed native split/replacement has no atomicity guarantee. Do
            // not resume a processor with ambiguous physical views.
            if frozen::any(self.identity) {
                return Err(frozen::poison(
                    self.identity,
                    format!("mapping operation failed with frozen backing: {error}; destroy CPU"),
                ));
            }
            return Err(error);
        }
        Ok(())
    }
    fn finish_backing_outcome(
        &self,
        reservation: frozen::Reservation,
        protection: Result<(), String>,
        rollback: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if let Err(error) = protection {
            if let Err(rollback) = rollback() {
                // Keep the actual live mapping in the policy registry. Its owner
                // must retain the allocation and destroy this CPU after refusal.
                reservation.commit();
                return Err(frozen::poison(
                    self.identity,
                    format!(
                        "backing protection failed ({error}); mapping rollback failed ({rollback}); destroy CPU"
                    ),
                ));
            }
            return Err(error);
        }
        self.invalidate_memory_regions();
        reservation.commit();
        Ok(())
    }
    fn finish_backing_map(
        &self,
        address: u64,
        bytes: usize,
        permissions: u32,
        reservation: frozen::Reservation,
    ) -> Result<(), String> {
        let protection = self.check(unsafe {
            (self.api.uc_mem_protect)(self.raw, address, bytes as u64, permissions)
        });
        self.finish_backing_outcome(reservation, protection, || {
            self.check(unsafe { (self.api.uc_mem_unmap)(self.raw, address, bytes as u64) })
        })
    }
    unsafe fn map_io(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
        offset: u64,
        clocked_poll: Option<ClockedPoll>,
    ) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        frozen::check(self.identity, address, bytes)?;
        let end = address
            .checked_add(bytes as u64)
            .ok_or("MMIO address overflow")?;
        // Sorted by register so a read finds its candidates by binary search.
        // The sort is stable: reads of one register keep their order.
        let mut by_register = fast_reads.clone();
        by_register.sort_by_key(|read| read.register_offset);
        let mut context = Box::new(MmioData {
            callbacks,
            fast_reads: by_register,
            inspection: self.inspection.clone(),
            offset,
            clocked_poll: clocked_poll.clone(),
        });
        let pointer = (&mut *context as *mut MmioData).cast();
        self.check(unsafe {
            (self.api.uc_mmio_map)(
                self.raw,
                address,
                bytes as u64,
                mmio_read as *mut c_void,
                pointer,
                mmio_write as *mut c_void,
                pointer,
            )
        })?;
        self.invalidate_memory_regions();
        self.mmio_contexts.borrow_mut().push(context);
        self.mmio.borrow_mut().insert(
            address,
            MmioMapping {
                end,
                callbacks,
                fast_reads,
                offset,
                clocked_poll,
            },
        );
        Ok(())
    }
    /// The mapped device window `[begin, end)` holding `address`, if any.
    ///
    /// A batched cache-maintenance range must refuse rather than run through a
    /// device: a line that names device registers has no cached copy here, and
    /// one call cannot deliver the per-line effects the loop would have had.
    pub(crate) fn mmio_window(&self, address: u64) -> Option<(u64, u64)> {
        self.mmio
            .borrow()
            .range(..=address)
            .next_back()
            .filter(|(_, mapping)| address < mapping.end)
            .map(|(&base, mapping)| (base, mapping.end))
    }
    fn affected_mmio(&self, address: u64, bytes: usize) -> Result<Vec<(u64, MmioMapping)>, String> {
        let end = address
            .checked_add(bytes as u64)
            .ok_or("memory range overflow")?;
        Ok(self
            .mmio
            .borrow()
            .range(..end)
            .filter_map(|(&base, mapping)| {
                (address < mapping.end).then_some((base, mapping.clone()))
            })
            .collect())
    }
    fn normalize_mmio(&self, affected: Vec<(u64, MmioMapping)>) -> Result<(), String> {
        if affected.is_empty() {
            return Ok(());
        }
        let regions = self.cached_memory_regions()?.to_vec();
        for (base, mapping) in affected {
            let fragments = regions
                .iter()
                .filter(|r| r.begin < mapping.end && base <= r.end)
                .collect::<Vec<_>>();
            if fragments.len() == 1
                && fragments[0].begin == base
                && fragments[0].end + 1 == mapping.end
            {
                continue;
            }
            self.mmio.borrow_mut().remove(&base);
            for fragment in fragments {
                if fragment.begin < base || fragment.end >= mapping.end {
                    return Err("backend MMIO fragment exceeds its original mapping".into());
                }
                let bytes = fragment.end - fragment.begin + 1;
                // Unicorn rebases callbacks when unmap/protect splits MMIO.
                // Rebind only those fragments, retaining original offsets and
                // permissions. Large windows remain a single native mapping.
                self.check(unsafe { (self.api.uc_mem_unmap)(self.raw, fragment.begin, bytes) })?;
                self.invalidate_memory_regions();
                unsafe {
                    self.map_io(
                        fragment.begin,
                        bytes as usize,
                        mapping.callbacks,
                        mapping.fast_reads.clone(),
                        mapping.offset + fragment.begin - base,
                        mapping.clocked_poll.clone(),
                    )?;
                }
                self.check(unsafe {
                    (self.api.uc_mem_protect)(self.raw, fragment.begin, bytes, fragment.permissions)
                })?;
                self.invalidate_memory_regions();
            }
        }
        Ok(())
    }
    fn cached_memory_regions(&self) -> Result<Ref<'_, [MemoryRegion]>, String> {
        if self.memory_regions.borrow().is_none() {
            let regions = self.query_memory_regions()?;
            *self.memory_regions.borrow_mut() = Some(regions);
        }
        Ok(Ref::map(self.memory_regions.borrow(), |regions| {
            regions.as_deref().expect("region cache populated")
        }))
    }
    fn query_memory_regions(&self) -> Result<Vec<MemoryRegion>, String> {
        #[cfg(test)]
        self.memory_region_queries
            .set(self.memory_region_queries.get().saturating_add(1));
        let mut raw = std::ptr::null_mut();
        let mut count = 0;
        self.check(unsafe { (self.api.uc_mem_regions)(self.raw, &mut raw, &mut count) })?;
        let regions = if count == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(raw, count as usize) }
                .iter()
                .map(|r| MemoryRegion {
                    begin: r.begin,
                    end: r.end,
                    permissions: r.perms,
                })
                .collect()
        };
        self.check(unsafe { (self.api.uc_free)(raw.cast()) })?;
        Ok(regions)
    }
    fn invalidate_memory_regions(&self) {
        *self.memory_regions.borrow_mut() = None;
    }
    /// Whether removing the hook under `key` may park it instead: an
    /// unwatched store hook over every address on an engine that tracks its
    /// translated code. Such a hook is removed and installed again around
    /// many runs. Each removal and installation changes the engine's hook
    /// lists, and an installation flushes the TLB.
    fn parks(&self, key: usize) -> bool {
        self.code_tracking.is_some()
            && self.api.extensions.hook_watched.is_some()
            && self
                .hooks
                .borrow()
                .get(&key)
                .and_then(|stored| stored._context.as_ref())
                .is_some_and(|context| {
                    matches!(
                        context.hook,
                        Hook::Memory {
                            read: false,
                            write: true,
                            range: HookRange::All,
                            ..
                        }
                    )
                })
    }
    /// Install `hook` by unparking the parked store hook, when that is the same
    /// hook and the last one installed: the engine then calls it in the
    /// order a new installation would, after every other hook.
    fn unpark_store_hook(&self, hook: Hook) -> Result<Option<HookId>, String> {
        let same = |parked: Hook| match (parked, hook) {
            (
                Hook::Memory {
                    callback: a,
                    data: x,
                    read: false,
                    write: true,
                    range: HookRange::All,
                },
                Hook::Memory {
                    callback: b,
                    data: y,
                    read: false,
                    write: true,
                    range: HookRange::All,
                },
            ) => std::ptr::fn_addr_eq(a, b) && x == y,
            _ => false,
        };
        let key = self.next_hook.get();
        let Some((_, stored)) = self
            .parked_store_hook
            .borrow_mut()
            .take_if(|(parked, stored)| {
                *parked + 1 == key && same(stored._context.as_ref().unwrap().hook)
            })
        else {
            self.discard_parked_store_hook()?;
            return Ok(None);
        };
        let Some(next) = key.checked_add(1) else {
            self.check(unsafe { (self.api.uc_hook_del)(self.raw, stored.native) })?;
            return Err("CPU hook identity overflow".into());
        };
        let set = self.api.extensions.hook_watched.unwrap();
        self.check(unsafe { set(self.raw, stored.native, false) })?;
        stored._context.as_ref().unwrap().parked.set(false);
        self.next_hook.set(next);
        self.hooks.borrow_mut().insert(key, stored);
        Ok(Some(HookId {
            owner: self.identity,
            key,
        }))
    }
    fn discard_parked_store_hook(&self) -> Result<(), String> {
        if let Some((_, stored)) = self.parked_store_hook.borrow_mut().take() {
            self.check(unsafe { (self.api.uc_hook_del)(self.raw, stored.native) })?;
        }
        Ok(())
    }
    fn hook_key(&self, hook: HookId) -> Result<usize, String> {
        if hook.owner != self.identity || !self.hooks.borrow().contains_key(&hook.key) {
            return Err("hook belongs to a different CPU or was removed".into());
        }
        Ok(self.hooks.borrow().get(&hook.key).unwrap().native)
    }
    fn translation_repeat_counter_snapshot(&self) -> Result<BTreeMap<&'static str, u64>, String> {
        if self.api.extensions.features & ffi::FEATURE_TRANSLATION_REPEAT_DETAILS == 0 {
            return Ok(BTreeMap::new());
        }
        let read = self
            .api
            .extensions
            .translation_repeat_counters
            .ok_or("CPU backend has no translation repeat counters")?;
        let mut count = 0;
        let values = unsafe { read(self.raw, &mut count) };
        if count != TRANSLATION_REPEAT_COUNTER_NAMES.len() || values.is_null() {
            return Err(format!(
                "CPU backend returned {count} translation repeat counters; expected {}",
                TRANSLATION_REPEAT_COUNTER_NAMES.len()
            ));
        }
        let values = unsafe { std::slice::from_raw_parts(values, count) };
        let counters: BTreeMap<_, _> = TRANSLATION_REPEAT_COUNTER_NAMES
            .into_iter()
            .zip(values.iter().copied())
            .collect();
        let attributed_same_generation =
            std::iter::once(counters["translation_repeat_same_generation_unknown_cause_count"])
                .chain(
                    (6..TRANSLATION_REPEAT_COUNTER_NAMES.len())
                        .step_by(2)
                        .map(|index| values[index]),
                )
                .fold(0u64, u64::saturating_add);
        if attributed_same_generation != counters["translation_repeat_same_generation_count"] {
            return Err("same-generation translation repeat causes do not reconcile".into());
        }
        Ok(counters)
    }
}
const TRANSLATION_GENERATION_COUNTER_NAMES: [&str; 12] = [
    "translation_generation_first_count",
    "translation_generation_first_tb_gen_code_elapsed_ns",
    "translation_generation_after_invalidation_count",
    "translation_generation_after_invalidation_tb_gen_code_elapsed_ns",
    "translation_generation_after_flush_count",
    "translation_generation_after_flush_tb_gen_code_elapsed_ns",
    "translation_generation_last_io_count",
    "translation_generation_last_io_tb_gen_code_elapsed_ns",
    "translation_generation_cached_variant_count",
    "translation_generation_cached_variant_tb_gen_code_elapsed_ns",
    "translation_generation_limited_count",
    "translation_generation_limited_tb_gen_code_elapsed_ns",
];
impl Cpu for Core {
    fn identity(&self) -> Identity {
        self.identity
    }

    fn configure_arm946_tcm(
        &self,
        instruction_bytes: usize,
        data_bytes: usize,
    ) -> Result<(), String> {
        Core::configure_arm946_tcm(self, instruction_bytes, data_bytes)
    }

    fn model(&self) -> Model {
        self.model
    }
    fn features(&self) -> Features {
        let e = &self.api.extensions;
        let frontend =
            self.model != Model::ArmV8A || e.features & ffi::FEATURE_AARCH64_ACCOUNTING != 0;
        let block_accounting = frontend
            && e.features & 2 != 0
            && e.features & ffi::FEATURE_PAUSE_ACCOUNTING_LAYOUT != 0
            && e.features & ffi::FEATURE_PARALLEL_TCG != 0
            && e.set_parallel_cpus.is_some()
            && e.accounting.is_some();
        let thumb_block_accounting =
            block_accounting && e.features & ffi::FEATURE_THUMB_BLOCK_ACCOUNTING != 0;
        Features {
            asynchronous_runs: false,
            guest_clock: false,
            architectural_exits: false,
            tighten_instruction_limit: false,
            instruction_limit: true,
            shared_physical_maps: false,
            instruction_progress: false,
            translation_filter: frontend
                && e.insn_filter.is_some()
                && e.retry_block.is_some()
                && e.request_restart.is_some(),
            // The R-profile backend writes the appended pause pointer. Require
            // its ABI bit before exposing the accounting record to that backend.
            block_accounting,
            thumb_block_accounting,
            thumb_block_recovery: thumb_block_accounting
                && e.features & ffi::FEATURE_THUMB_BLOCK_RECOVERY != 0
                && e.features & ffi::FEATURE_THUMB_PAGE_BITMAP != 0,
            watched_stores: e.hook_watched.is_some() && e.watch.is_some(),
            backing_observation: e.observe_backings.is_some(),
            store_pc_control: e.write_hook_pc_sync.is_some(),
            code_store_observation: e.set_code_store.is_some(),
        }
    }
    fn set_execution_policy(&self, _policy: ExecutionPolicy) -> Result<(), String> {
        // Unicorn keeps exact instruction limits for both policies. The board
        // decides whether to serialize this synchronous backend with peers.
        Ok(())
    }
    fn read_register(&self, register: Register, out: &mut [u8]) -> Result<usize, String> {
        let mut size = out.len();
        if self.model == Model::ArmV8A {
            return self.read_aarch64(register, out);
        }
        let id = register_id(register)?;
        self.check(unsafe {
            (self.api.uc_reg_read2)(self.raw, id, out.as_mut_ptr().cast(), &mut size)
        })?;
        if size > out.len() {
            return Err("CPU register exceeds supplied output buffer".into());
        }
        Ok(size)
    }
    fn read_scalars(&self, registers: &[Register], values: &mut [u64]) -> Result<(), String> {
        const MOST: usize = 8;
        if registers.len() != values.len() {
            return Err("register and value counts differ".into());
        }
        if self.model == Model::ArmV8A || registers.len() > MOST {
            for (&register, value) in registers.iter().zip(values) {
                let mut bytes = [0; 8];
                if !matches!(self.read_register(register, &mut bytes)?, 4 | 8) {
                    return Err("invalid scalar register width".into());
                }
                *value = u64::from_le_bytes(bytes);
            }
            return Ok(());
        }
        // One engine call for every register instead of one call each.
        let mut ids = [0; MOST];
        for (id, &register) in ids.iter_mut().zip(registers) {
            *id = register_id(register)?;
        }
        let mut bytes = [[0u8; 8]; MOST];
        let mut sizes = [8usize; MOST];
        let pointers: [*mut c_void; MOST] =
            std::array::from_fn(|index| bytes[index].as_mut_ptr().cast());
        self.check(unsafe {
            (self.api.uc_reg_read_batch2)(
                self.raw,
                ids.as_ptr(),
                pointers.as_ptr(),
                sizes.as_mut_ptr(),
                registers.len() as std::ffi::c_int,
            )
        })?;
        for ((value, bytes), size) in values.iter_mut().zip(&bytes).zip(&sizes) {
            if !matches!(size, 4 | 8) {
                return Err("invalid scalar register width".into());
            }
            *value = u64::from_le_bytes(*bytes);
        }
        Ok(())
    }
    fn write_register(&self, register: Register, bytes: &[u8]) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        if self.model == Model::ArmV8A {
            return self.write_aarch64(register, bytes);
        }
        let mut size = bytes.len();
        let id = register_id(register)?;
        if matches!(register, arm::PC | Register::Pc) {
            if bytes.len() < 4 {
                return Err("PC write requires four bytes".into());
            }
            // In pinned 2.1.4, write2 omits skip_sync_pc_on_exit. A PC change
            // from an instruction observer must survive the translated block
            // exit; the scalar write API supplies that guarantee (uc.c).
            return self
                .check(unsafe { (self.api.uc_reg_write)(self.raw, id, bytes.as_ptr().cast()) });
        }
        self.check(unsafe {
            (self.api.uc_reg_write2)(self.raw, id, bytes.as_ptr().cast(), &mut size)
        })
    }
    fn coprocessor(&self, register: arm::Coprocessor, value: Option<u64>) -> Result<u64, String> {
        if value.is_some() {
            self.check_tlbi_mutation()?;
            if self.tlbi_owner.get().is_some() && maintenance::shared_selector(register) {
                return Err(
                    "Shared translation maintenance requires an accepted guest instruction".into(),
                );
            }
        }
        if self.model == Model::ArmV8A {
            return Err("ARM32 coprocessor selector on an AArch64 processor".into());
        }
        let mut raw = ffi::CpReg {
            cp: register.cp,
            is64: u32::from(register.wide),
            sec: register.secure,
            crn: register.crn,
            crm: register.crm,
            opc1: register.opc1,
            opc2: register.opc2,
            val: value.unwrap_or(0),
        };
        let status = unsafe {
            if value.is_some() {
                (self.api.uc_reg_write)(self.raw, 139, (&raw as *const ffi::CpReg).cast())
            } else {
                (self.api.uc_reg_read)(self.raw, 139, (&mut raw as *mut ffi::CpReg).cast())
            }
        };
        self.check(status)?;
        Ok(raw.val)
    }
    fn read_memory(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.inspect(|| unsafe {
            (self.api.uc_mem_read)(
                self.raw,
                address,
                bytes.as_mut_ptr().cast(),
                bytes.len() as u64,
            )
        })
    }
    fn translate(&self, address: u64, access: Access) -> Result<u64, String> {
        let mut physical = 0;
        self.inspect(|| unsafe {
            (self.api.uc_vmem_translate)(self.raw, address, protection(access), &mut physical)
        })?;
        Ok(physical)
    }
    fn read_virtual(&self, address: u64, access: Access, bytes: &mut [u8]) -> Result<(), String> {
        address
            .checked_add(bytes.len() as u64)
            .ok_or("virtual read range overflow")?;
        let mut page: u32 = 0;
        self.check(unsafe {
            (self.api.uc_ctl)(self.raw, ffi::ctl(1, 1, 2), &mut page as *mut u32)
        })?;
        if !page.is_power_of_two() {
            return Err("invalid backend page size".into());
        }
        // uc_vmem_read uses a fast host-pointer lookup, which refuses writable
        // pages carrying a write observer/dirty flag. Translate with the requested
        // access, then use the observational physical read instead.
        let mut offset = 0;
        while offset < bytes.len() {
            let at = address + offset as u64;
            let n = (bytes.len() - offset).min((page as u64 - (at & (page as u64 - 1))) as usize);
            let physical = self.translate(at, access)?;
            let end = physical
                .checked_add(n as u64 - 1)
                .ok_or("physical read range overflow")?;
            // The cached map is borrowed for this check only, not copied.
            if !self.cached_memory_regions()?.iter().any(|r| {
                r.begin <= physical && end <= r.end && r.permissions & protection(access) != 0
            }) {
                return Err(format!(
                    "physical memory denies {access:?} inspection at {physical:#x}"
                ));
            }
            self.read_memory(physical, &mut bytes[offset..offset + n])?;
            offset += n;
        }
        Ok(())
    }
    fn write_memory(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        frozen::check(self.identity, address, bytes.len())?;
        self.check(unsafe {
            (self.api.uc_mem_write)(self.raw, address, bytes.as_ptr().cast(), bytes.len() as u64)
        })
    }
    fn memory_regions(&self) -> Result<Vec<MemoryRegion>, String> {
        Ok(self.cached_memory_regions()?.to_vec())
    }
    fn hook_count(&self) -> Option<usize> {
        Some(self.hooks.borrow().len())
    }
    fn backing_pointer(&self, address: u64, bytes: usize) -> Option<NonNull<u8>> {
        frozen::pointer(self.identity, address, bytes)
    }
    fn checkpoint_backings(&self) -> Result<Vec<(NonNull<u8>, usize)>, String> {
        self.reject_tcm_snapshot()?;
        if self.has_engine_ram.get() {
            return Err("processor has engine-owned RAM outside the board checkpoint".into());
        }
        Ok(frozen::backings(self.identity))
    }
    unsafe fn backing_written(
        &self,
        _physical: u64,
        backing: NonNull<u8>,
        bytes: usize,
    ) -> Result<(), String> {
        self.invalidate_backing(backing.as_ptr() as usize, bytes)
    }
    unsafe fn map_backing(
        &self,
        address: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let reservation = frozen::reserve(
            self.identity,
            address,
            backing.as_ptr() as usize,
            bytes,
            false,
        )?;
        self.check(unsafe {
            (self.api.uc_mem_map_ptr)(
                self.raw,
                address,
                bytes as u64,
                permissions,
                backing.as_ptr().cast(),
            )
        })?;
        // The pointer-mapping API records permissions without setting QEMU's
        // read-only backing flag. Apply them through the protection API too,
        // so CPU-managed translation cannot write through a ROM mapping.
        self.finish_backing_map(address, bytes, permissions, reservation)
    }
    unsafe fn map_frozen_backing(
        &self,
        address: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        if bytes == 0 || permissions == 0 || permissions & !5 != 0 {
            return Err("frozen backing requires read/execute-only permissions".into());
        }
        let reservation = frozen::reserve(
            self.identity,
            address,
            backing.as_ptr() as usize,
            bytes,
            true,
        )?;
        self.check(unsafe {
            (self.api.uc_mem_map_ptr)(
                self.raw,
                address,
                bytes as u64,
                permissions,
                backing.as_ptr().cast(),
            )
        })?;
        // Apply the real read-only backing flag without relaxing the frozen policy.
        self.finish_backing_map(address, bytes, permissions, reservation)
    }
    unsafe fn replace_physical(
        &self,
        address: u64,
        _physical: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        // Replacing a view may not introduce an alias of a frozen allocation.
        let reservation =
            frozen::reserve_replacement(self.identity, address, backing.as_ptr() as usize, bytes)?;
        if self.model != Model::CortexA7
            || address & 0xfff != 0
            || bytes == 0
            || !bytes.is_multiple_of(4096)
            || permissions & !7 != 0
            || address
                .checked_add(bytes as u64)
                .is_none_or(|end| end > 1 << 32)
        {
            return Err("Unsupported physical window replacement".into());
        }
        let replace = self
            .api
            .extensions
            .replace_backing
            .ok_or("CPU backend has no physical window replacement")?;
        // The native replacement ABI accepts only an entire current region.
        // Partition a strict subrange first using its existing permissions; then
        // restore every retained frozen fragment before replacing the target.
        let end = address + bytes as u64;
        let region = self
            .memory_regions()?
            .into_iter()
            .find(|region| region.begin <= address && end - 1 <= region.end)
            .ok_or("physical replacement must fit one current region")?;
        if region.begin != address || region.end + 1 != end {
            let partition = self.check(unsafe {
                (self.api.uc_mem_protect)(self.raw, address, bytes as u64, region.permissions)
            });
            self.invalidate_memory_regions();
            self.reprotect_frozen_views()?;
            self.mapping_result(partition)?;
        }
        let result = self.check(unsafe {
            replace(
                self.raw,
                address,
                bytes as u64,
                permissions,
                backing.as_ptr().cast(),
            )
        });
        if result.is_ok() {
            frozen::remove_except(self.identity, address, bytes, Some(reservation.id()));
            reservation.commit();
        }
        self.invalidate_memory_regions();
        self.reprotect_frozen_views()?;
        self.mapping_result(result)
    }
    fn map_zeroed(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        frozen::check(self.identity, address, bytes)?;
        self.check(unsafe { (self.api.uc_mem_map)(self.raw, address, bytes as u64, permissions) })?;
        self.has_engine_ram.set(true);
        self.invalidate_memory_regions();
        Ok(())
    }
    unsafe fn map_mmio(&self, address: u64, bytes: usize, callbacks: Mmio) -> Result<(), String> {
        unsafe { self.map_io(address, bytes, callbacks, Vec::new(), 0, None) }
    }
    unsafe fn map_mmio_fast(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
    ) -> Result<(), String> {
        unsafe { self.map_io(address, bytes, callbacks, fast_reads, 0, None) }
    }
    fn unmap(&self, address: u64, bytes: usize) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        frozen::ready(self.identity)?;
        let affected = self.affected_mmio(address, bytes)?;
        let result =
            self.check(unsafe { (self.api.uc_mem_unmap)(self.raw, address, bytes as u64) });
        if result.is_ok() {
            frozen::remove(self.identity, address, bytes);
        }
        self.invalidate_memory_regions();
        self.reprotect_frozen_views()?;
        self.mapping_result(result)?;
        self.normalize_mmio(affected)
    }
    fn protect(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        frozen::ready(self.identity)?;
        if permissions & 2 != 0 {
            frozen::check(self.identity, address, bytes)?;
        }
        let affected = self.affected_mmio(address, bytes)?;
        let result = self.check(unsafe {
            (self.api.uc_mem_protect)(self.raw, address, bytes as u64, permissions)
        });
        self.invalidate_memory_regions();
        self.reprotect_frozen_views()?;
        self.mapping_result(result)?;
        self.normalize_mmio(affected)
    }
    fn invalidate_code(&self, range: Option<(u64, u64)>) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        self.check(unsafe {
            match range {
                Some((start, end)) => (self.api.uc_ctl)(self.raw, ffi::ctl(9, 2, 1), start, end),
                None => (self.api.uc_ctl)(self.raw, ffi::ctl(10, 0, 1)),
            }
        })
    }
    fn run(&self, request: Run) -> Result<Exit, ExecutionError> {
        if self.tcm_poisoned.get() {
            return Err(ExecutionError::Backend(
                "ARM946E-S TCM mapping rollback failed; destroy core".into(),
            ));
        }
        frozen::ready(self.identity)?;
        self.check_tlbi_ready()?;
        let _tlbi_run = maintenance::RunGuard::enter(self)?;
        if request.instructions == Some(0) {
            return Ok(Exit::Stopped);
        }
        if request.until != self.run_until.get() {
            let address = request.until.unwrap_or(0);
            self.check(unsafe {
                (self.api.uc_ctl)(
                    self.raw,
                    ffi::ctl(6, 2, 1),
                    &address as *const u64,
                    usize::from(request.until.is_some()),
                )
            })?;
            // Exits are compiled into the blocks that contain them. Discard
            // only those blocks when the exit moves; unrelated translations
            // stay valid.
            if let Some(old) = self.run_until.get() {
                let end = old.saturating_add(4);
                self.invalidate_code(Some((old, end)))?;
            }
            if let Some(new) = request.until {
                let end = new.saturating_add(4);
                self.invalidate_code(Some((new, end)))?;
            }
            self.run_until.set(request.until);
        }
        if let Some(tracking) = &self.code_tracking {
            tracking.before_run(self)?;
        }
        self.callback_error.borrow_mut().take();
        self.unmapped.set(None);
        self.execution_started.set(true);
        let status = unsafe {
            (self.api.uc_emu_start)(
                self.raw,
                request.begin,
                request.until.unwrap_or(0),
                request.watchdog_us,
                request.instructions.unwrap_or(0),
            )
        };
        if let Some(error) = self.callback_error.borrow_mut().take() {
            return Err(ExecutionError::Backend(error));
        }
        if let Err(message) = self.check(status) {
            // A faulting access leaves the PC at the instruction that made it.
            let mut pc = [0u8; 4];
            let message = match self.read_register(Register::Pc, &mut pc) {
                Ok(_) => format!("{message} at PC {:#x}", u32::from_le_bytes(pc)),
                Err(_) => message,
            };
            let message = match (status, self.unmapped.get()) {
                (6..=8, Some(address)) => format!("{message}, address {address:#x}"),
                _ => message,
            };
            return Err(match status {
                10 => ExecutionError::InvalidInstruction(message),
                6 => ExecutionError::Memory {
                    fault: Fault::ReadUnmapped,
                    message,
                },
                7 => ExecutionError::Memory {
                    fault: Fault::WriteUnmapped,
                    message,
                },
                8 => ExecutionError::Memory {
                    fault: Fault::FetchUnmapped,
                    message,
                },
                12 => ExecutionError::Memory {
                    fault: Fault::WriteProtected,
                    message,
                },
                13 => ExecutionError::Memory {
                    fault: Fault::ReadProtected,
                    message,
                },
                14 => ExecutionError::Memory {
                    fault: Fault::FetchProtected,
                    message,
                },
                _ => ExecutionError::Backend(message),
            });
        }
        Ok(Exit::Stopped)
    }
    fn stop(&self) -> Result<(), String> {
        self.check(unsafe { (self.api.uc_emu_stop)(self.raw) })
    }
    fn stop_before_instruction(&self) -> Result<(), String> {
        if !self.instruction_active.replace(false) {
            return Err("instruction interception requires a live, unconsumed entry".into());
        }
        self.stop()
    }
    fn snapshot(&self, _previous: Option<&dyn Snapshot>) -> Result<Box<dyn Snapshot>, String> {
        self.reject_tcm_snapshot()?;
        if self.tlbi_owner.get().is_some() {
            return Err("Attached Cortex-A7 snapshots require whole-owner coordination".into());
        }
        Ok(Box::new(self.capture_context()?))
    }
    fn restore(&self, snapshot: &dyn Snapshot) -> Result<(), String> {
        self.reject_tcm_snapshot()?;
        if frozen::any(self.identity) {
            return Err("CPU restore with frozen backing requires owner validation".into());
        }
        if self.tlbi_owner.get().is_some() {
            return Err("Attached Cortex-A7 restore requires whole-owner coordination".into());
        }
        if snapshot.owner() != self.identity {
            return Err("CPU snapshot belongs to a different processor".into());
        }
        if let Some(imported) = snapshot.as_any().downcast_ref::<durable::Imported>() {
            return imported.restore(self);
        }
        let context = snapshot
            .as_any()
            .downcast_ref::<Context>()
            .ok_or("CPU snapshot belongs to a different backend")?;
        self.check(unsafe { (self.api.uc_context_restore)(self.raw, context.raw) })
    }
    fn import_snapshot(&self, bytes: &[u8]) -> Result<Box<dyn Snapshot>, String> {
        self.reject_tcm_snapshot()?;
        durable::import(self, bytes)
    }
    unsafe fn install_hook(&self, hook: Hook) -> Result<HookId, String> {
        self.check_tlbi_mutation()?;
        let (kind, callback, span) = match hook {
            Hook::Instruction { range, .. } => (4, instruction as *const (), range),
            Hook::Block { range, .. } => (8, block as *const (), range),
            Hook::Exception { .. } => (1, exception as *const (), HookRange::All),
            Hook::HostWrite { .. } => {
                return Err("host-write hooks require the R-profile backend".into());
            }
            Hook::Memory {
                read, write, range, ..
            } => {
                if !read && !write {
                    return Err("memory hook has no selected accesses".into());
                }
                (
                    (i32::from(read) << 10) | (i32::from(write) << 11),
                    memory as *const (),
                    range,
                )
            }
            Hook::Fault { .. } => (0x3f0, fault as *const (), HookRange::All),
            Hook::CompletedStore { .. } => {
                return Err("completed-store hooks require the R-profile execution adapter".into());
            }
            Hook::Synchronization { .. } => {
                return Err(
                    "owner synchronization hooks require the R-profile execution adapter".into(),
                );
            }
        };
        if let Some(id) = self.unpark_store_hook(hook)? {
            return Ok(id);
        }
        let mut data = Box::new(HookData {
            hook,
            parked: Cell::new(false),
            thumb_metadata: self.thumb_metadata.clone(),
            instruction_active: self.instruction_active.clone(),
            error: self.callback_error.clone(),
            api: self.api.clone(),
        });
        let (begin, end) = range(span);
        let mut key = 0;
        self.check(unsafe {
            (self.api.uc_hook_add)(
                self.raw,
                &mut key,
                kind,
                callback.cast_mut().cast(),
                (&mut *data as *mut HookData).cast(),
                begin,
                end,
            )
        })?;
        let native = key;
        let key = self.next_hook.get();
        let Some(next) = key.checked_add(1) else {
            self.check(unsafe { (self.api.uc_hook_del)(self.raw, native) })?;
            return Err("CPU hook identity overflow".into());
        };
        self.next_hook.set(next);
        self.hooks.borrow_mut().insert(
            key,
            StoredHook {
                native,
                _context: Some(data),
            },
        );
        Ok(HookId {
            owner: self.identity,
            key,
        })
    }
    fn install_memory_restart_boundary(&self, span: HookRange) -> Result<HookId, String> {
        self.check_tlbi_mutation()?;
        self.discard_parked_store_hook()?;
        let add = self.api.extensions.add_restart_boundary;
        if self.api.extensions.features & ffi::FEATURE_NATIVE_RESTART_BOUNDARY == 0 || add.is_none()
        {
            return unsafe {
                self.install_hook(Hook::Memory {
                    callback: memory_restart_boundary_noop,
                    data: std::ptr::null_mut(),
                    read: true,
                    write: true,
                    range: span,
                })
            };
        }
        let (begin, end) = range(span);
        let mut native = 0;
        self.check(unsafe { add.unwrap()(self.raw, &mut native, begin, end) })?;
        let key = self.next_hook.get();
        let Some(next) = key.checked_add(1) else {
            self.check(unsafe { (self.api.uc_hook_del)(self.raw, native) })?;
            return Err("CPU hook identity overflow".into());
        };
        self.next_hook.set(next);
        self.hooks.borrow_mut().insert(
            key,
            StoredHook {
                native,
                _context: None,
            },
        );
        Ok(HookId {
            owner: self.identity,
            key,
        })
    }
    fn remove_hook(&self, hook: HookId) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let key = self.hook_key(hook)?;
        if self.parks(hook.key) {
            self.discard_parked_store_hook()?;
            let set = self.api.extensions.hook_watched.unwrap();
            // A watched hook sees only watched pages (none unless something
            // watches them), and its callback is skipped there.
            self.check(unsafe { set(self.raw, key, true) })?;
            let stored = self.hooks.borrow_mut().remove(&hook.key).unwrap();
            stored._context.as_ref().unwrap().parked.set(true);
            *self.parked_store_hook.borrow_mut() = Some((hook.key, stored));
            return Ok(());
        }
        self.check(unsafe { (self.api.uc_hook_del)(self.raw, key) })?;
        self.hooks.borrow_mut().remove(&hook.key);
        Ok(())
    }
    unsafe fn translation_hooks(&self, hooks: Option<TranslationHooks>) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        if !self.features().translation_filter {
            return Err("CPU backend has no translation observer".into());
        }
        let install = self.api.extensions.insn_filter.unwrap();
        let mut context = hooks.map(|hooks| {
            Box::new(InstalledTranslationHooks {
                hooks,
                native_execute_end: self.api.extensions.features & ffi::FEATURE_THUMB_EXECUTE_END
                    != 0,
                native_it_accounting: self.api.extensions.features
                    & ffi::FEATURE_THUMB_IT_ACCOUNTING
                    != 0,
            })
        });
        let data = context.as_mut().map_or(std::ptr::null_mut(), |h| {
            (&mut **h as *mut InstalledTranslationHooks).cast()
        });
        let on = context.is_some();
        self.check(unsafe {
            install(
                self.raw,
                on.then_some(classify),
                on.then_some(restart),
                data,
            )
        })?;
        *self.translation.borrow_mut() = context;
        self.thumb_metadata
            .set(on && self.api.extensions.features & 1 != 0);
        Ok(())
    }
    unsafe fn observe_code_stores(
        &self,
        callback: Option<unsafe fn(*mut c_void, u64, usize)>,
        data: *mut c_void,
    ) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let install = self
            .api
            .extensions
            .set_code_store
            .ok_or("CPU backend has no code-store observer")?;
        // The engine calls the C trampoline with a context this core owns, so
        // the pointer stays valid for as long as the observer is installed.
        let mut context = callback.map(|callback| Box::new(InstalledCodeStore { callback, data }));
        let user = context.as_mut().map_or(std::ptr::null_mut(), |c| {
            (&mut **c as *mut InstalledCodeStore).cast()
        });
        self.check(unsafe { install(self.raw, context.is_some().then_some(code_store), user) })?;
        *self.code_store.borrow_mut() = context;
        Ok(())
    }
    fn retry_block(&self, instructions: u32) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let retry = self
            .api
            .extensions
            .retry_block
            .ok_or("CPU backend has no block retry")?;
        self.check(unsafe { retry(self.raw, instructions) })
    }
    fn request_restart(&self) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let restart = self
            .api
            .extensions
            .request_restart
            .ok_or("CPU backend has no instruction restart")?;
        self.check(unsafe { restart(self.raw) })
    }
    fn accounting(&self) -> Option<NonNull<BlockAccounting>> {
        if !self.features().block_accounting {
            return None;
        }
        NonNull::new(unsafe { self.api.extensions.accounting.unwrap()(self.raw) }.cast())
    }
    fn thumb_accounting(&self) -> Option<NonNull<ThumbBlockAccounting>> {
        if !self.features().thumb_block_accounting {
            return None;
        }
        let record = NonNull::<ffi::ThumbAccounting>::new(unsafe {
            self.api.extensions.accounting.unwrap()(self.raw).cast()
        })?;
        Some(record.cast())
    }
    fn thumb_recovery_accounting(&self) -> Option<NonNull<ThumbBlockRecoveryAccounting>> {
        if !self.features().thumb_block_recovery {
            return None;
        }
        let record = NonNull::<ffi::ThumbRecoveryAccounting>::new(unsafe {
            self.api.extensions.accounting.unwrap()(self.raw).cast()
        })?;
        Some(record.cast())
    }
    unsafe fn observe_backings(&self, ranges: &[BackingObserver]) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let observe = self
            .api
            .extensions
            .observe_backings
            .ok_or("CPU backend has no backing observer")?;
        self.check(unsafe { observe(self.raw, ranges.as_ptr(), ranges.len()) })
    }
    fn watch_stores(&self, address: u64, bytes: u64) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let watch = self
            .api
            .extensions
            .watch
            .ok_or("CPU backend has no watched stores")?;
        self.check(unsafe { watch(self.raw, address, bytes) })
    }
    fn hook_watched(&self, hook: HookId, watched: bool) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let key = self.hook_key(hook)?;
        let set = self
            .api
            .extensions
            .hook_watched
            .ok_or("CPU backend has no watched hooks")?;
        self.check(unsafe { set(self.raw, key, watched) })
    }
    fn precise_store_pc(&self, on: bool) -> Result<(), String> {
        self.check_tlbi_mutation()?;
        let set = self
            .api
            .extensions
            .write_hook_pc_sync
            .ok_or("CPU backend has no store-PC control")?;
        self.check(unsafe { set(self.raw, on) })
    }
    fn exit_counters(&self) -> Result<BTreeMap<&'static str, u64>, String> {
        let read = self
            .api
            .extensions
            .exit_counters
            .ok_or("CPU backend has no exit counters")?;
        let names = [
            "cpu_loop_exit",
            "cpu_loop_exit_restore",
            "cpu_loop_exit_noexc",
            "cpu_loop_exit_atomic",
            "check_exit_restore",
            "check_exit_no_sync",
            "embedder_retry",
            "restart_requests",
            "retry_requests",
            "stop_requests",
            "normal_check_exit",
            "normal_retry",
            "translations",
            "limited_translations",
            "translation_flushes",
            "translation_invalidations",
            "tb_restore_lookups",
            "tb_restart_lookups",
            "translation_invalidations_restore_nocache",
            "translation_invalidations_exec_nocache",
            "translation_invalidations_io_recompile",
            "translation_invalidations_guest_store",
            "translation_invalidations_exit_address",
            "translation_invalidations_embedder",
            "translation_invalidations_watchpoint",
            "translation_invalidations_restart",
            "translation_invalidations_physical_write",
        ];
        let watched = [
            "watched_store_sites",
            "watched_store_terminal_requests",
            "watched_store_cap_misses",
        ];
        let extra: &[&str] =
            if self.api.extensions.features & ffi::FEATURE_WATCHED_STORE_COUNTERS != 0 {
                &watched
            } else {
                &[]
            };
        let guard = [
            "guard_classifier_slow_callbacks",
            "guard_other_slow_callbacks",
            "guard_thumb_page_span_callbacks",
            "guard_disarmed_callbacks",
            "guard_page_mismatch_callbacks",
            "guard_budget_callbacks",
            "guard_pause_callbacks",
            "guard_sample_count",
        ];
        let guard_extra: &[&str] =
            if self.api.extensions.features & ffi::FEATURE_GUARD_REFUSAL_COUNTERS != 0 {
                &guard
            } else {
                &[]
            };
        let guard_samples: &[&str] =
            if self.api.extensions.features & ffi::FEATURE_GUARD_REFUSAL_COUNTERS != 0 {
                &GUARD_SAMPLE_NAMES
            } else {
                &[]
            };
        let translation_timing = [
            "translation_first_lookup_key_count",
            "translation_first_lookup_key_tb_gen_code_elapsed_ns",
            "translation_repeated_lookup_key_count",
            "translation_repeated_lookup_key_tb_gen_code_elapsed_ns",
            "translation_untracked_lookup_key_count",
            "translation_untracked_lookup_key_tb_gen_code_elapsed_ns",
        ];
        let translation_timing_extra: &[&str] =
            if self.api.extensions.features & ffi::FEATURE_TRANSLATION_TIMING_COUNTERS != 0 {
                &translation_timing
            } else {
                &[]
            };
        let classifier_histogram_extra: &[&str] =
            if self.api.extensions.features & ffi::FEATURE_M4_CLASSIFIER_HISTOGRAM != 0 {
                &M4_CLASSIFIER_COUNTER_NAMES
            } else {
                &[]
            };
        let values = unsafe {
            std::slice::from_raw_parts(
                read(self.raw),
                names.len()
                    + extra.len()
                    + guard_extra.len()
                    + guard_samples.len()
                    + translation_timing_extra.len()
                    + classifier_histogram_extra.len(),
            )
        };
        let mut counters: BTreeMap<_, _> = names
            .into_iter()
            .chain(extra.iter().copied())
            .chain(guard_extra.iter().copied())
            .chain(guard_samples.iter().copied())
            .chain(translation_timing_extra.iter().copied())
            .chain(classifier_histogram_extra.iter().copied())
            .zip(values.iter().copied())
            .collect();
        if translation_timing_extra.len() == translation_timing.len() {
            let classified = counters["translation_first_lookup_key_count"]
                .saturating_add(counters["translation_repeated_lookup_key_count"])
                .saturating_add(counters["translation_untracked_lookup_key_count"]);
            if classified > counters["translations"] {
                return Err("translation key classifications exceed translation attempts".into());
            }
        }
        if !classifier_histogram_extra.is_empty() {
            if !guard_extra.contains(&"guard_classifier_slow_callbacks") {
                return Err("M4 classifier histogram requires guard refusal counters".into());
            }
            let class_callbacks = M4_CLASSIFIER_COUNTER_NAMES
                .iter()
                .step_by(2)
                .map(|name| counters[*name])
                .fold(0u64, u64::saturating_add);
            if class_callbacks != counters["guard_classifier_slow_callbacks"] {
                return Err("M4 classifier buckets do not match guard classifier callbacks".into());
            }
        }
        counters.extend(self.translation_repeat_counter_snapshot()?);
        if self.api.extensions.features & ffi::FEATURE_TRANSLATION_REPEAT_DETAILS != 0
            && let Some(read) = self.api.extensions.translation_generation_counters
        {
            let mut count = 0;
            let values = unsafe { read(self.raw, &mut count) };
            if count != TRANSLATION_GENERATION_COUNTER_NAMES.len() || values.is_null() {
                return Err(format!(
                    "CPU backend returned {count} translation generation counters; expected {}",
                    TRANSLATION_GENERATION_COUNTER_NAMES.len()
                ));
            }
            let values = unsafe { std::slice::from_raw_parts(values, count) };
            counters.extend(
                TRANSLATION_GENERATION_COUNTER_NAMES
                    .into_iter()
                    .zip(values.iter().copied()),
            );
        }
        Ok(counters)
    }
}

unsafe extern "C" fn instruction(_: ffi::Engine, address: u64, size: u32, data: *mut c_void) {
    let data = unsafe { &*data.cast::<HookData>() };
    if let Hook::Instruction {
        callback,
        data: argument,
        ..
    } = data.hook
    {
        data.instruction_active.set(true);
        unsafe {
            callback(address, size, argument);
        }
        data.instruction_active.set(false);
    }
}
unsafe extern "C" fn block(_: ffi::Engine, address: u64, size: u32, data: *mut c_void) {
    let context = unsafe { &*data.cast::<HookData>() };
    if let Hook::Block { callback, data, .. } = context.hook {
        let thumb = context.thumb_metadata.get().then_some(size >> 31 != 0);
        unsafe {
            callback(
                Block {
                    address,
                    bytes: if thumb.is_some() {
                        size & 0x1fffffff
                    } else {
                        size
                    },
                    thumb,
                    local_only: thumb == Some(false) && size & 0x20000000 != 0,
                },
                data,
            );
        }
    }
}
unsafe extern "C" fn exception(_: ffi::Engine, number: u32, data: *mut c_void) {
    let data = unsafe { &*data.cast::<HookData>() };
    let exception = match number {
        1 => arm::Exception::UndefinedInstruction,
        2 => arm::Exception::SupervisorCall,
        3 => arm::Exception::PrefetchAbort,
        4 => arm::Exception::DataAbort,
        5 => arm::Exception::Irq,
        6 => arm::Exception::Fiq,
        7 => arm::Exception::Breakpoint,
        n => arm::Exception::Unknown(n),
    };
    if let Hook::Exception { callback, data } = data.hook {
        unsafe {
            callback(exception, data);
        }
    }
}
unsafe extern "C" fn memory(
    raw: ffi::Engine,
    kind: i32,
    address: u64,
    size: i32,
    value: i64,
    data: *mut c_void,
) {
    let context = unsafe { &*data.cast::<HookData>() };
    let access = match kind {
        16 => Access::Read,
        17 => Access::Write,
        18 => Access::Fetch,
        _ => {
            context.fail(raw, format!("unknown backend memory access {kind}"));
            return;
        }
    };
    if let Hook::Memory { callback, data, .. } = context.hook
        && !context.parked.get()
    {
        unsafe {
            callback(access, address, size, value, data);
        }
    }
}
unsafe fn memory_restart_boundary_noop(_: Access, _: u64, _: i32, _: i64, _: *mut c_void) {}
unsafe extern "C" fn record_unmapped(
    _raw: ffi::Engine,
    _kind: i32,
    address: u64,
    _size: i32,
    _value: i64,
    data: *mut c_void,
) -> bool {
    unsafe { &*data.cast::<Cell<Option<u64>>>() }.set(Some(address));
    false
}
unsafe extern "C" fn fault(
    raw: ffi::Engine,
    kind: i32,
    address: u64,
    size: i32,
    value: i64,
    data: *mut c_void,
) -> bool {
    let context = unsafe { &*data.cast::<HookData>() };
    let fault = match kind {
        19 => Fault::ReadUnmapped,
        20 => Fault::WriteUnmapped,
        21 => Fault::FetchUnmapped,
        22 => Fault::WriteProtected,
        23 => Fault::ReadProtected,
        24 => Fault::FetchProtected,
        _ => {
            context.fail(raw, format!("unknown backend memory fault {kind}"));
            return false;
        }
    };
    if let Hook::Fault { callback, data } = context.hook {
        unsafe { callback(fault, address, size, value, data) }
    } else {
        false
    }
}
unsafe extern "C" fn classify(data: *mut c_void, address: u64, word: u32) -> i32 {
    let context = unsafe { &*data.cast::<InstalledTranslationHooks>() };
    let hooks = &context.hooks;
    let decision = unsafe { (hooks.classify)(hooks.data, address, word) };
    let action = match decision.instruction {
        InstructionDisposition::Execute => 0,
        InstructionDisposition::ExecuteItSafe => 0,
        InstructionDisposition::Observe => 1,
        InstructionDisposition::ObserveAndEndBlock => 2,
        InstructionDisposition::ExecuteAndEndBlock if context.native_execute_end => 8,
        InstructionDisposition::ExecuteAndEndBlock => 2,
        InstructionDisposition::Replace => 3,
    };
    action
        | if matches!(decision.instruction, InstructionDisposition::ExecuteItSafe)
            && context.native_it_accounting
        {
            16
        } else {
            0
        }
        | if decision.observe_block
            || (matches!(
                decision.instruction,
                InstructionDisposition::ExecuteAndEndBlock
            ) && !context.native_execute_end)
        {
            4
        } else {
            0
        }
}
pub(crate) unsafe extern "C" fn code_store(data: *mut c_void, address: u64, size: i32) {
    let context = unsafe { &*data.cast::<InstalledCodeStore>() };
    unsafe {
        (context.callback)(context.data, address, size.max(0) as usize);
    }
}
/// The same trampoline as an ordinary Rust function pointer, for a backend
/// that forwards the observer across a thread boundary.
pub(crate) unsafe fn code_store_trampoline(data: *mut c_void, address: u64, size: usize) {
    // `data` is a `CodeStoreContext` this backend owns for the life of the
    // observer (`observe_code_stores`), the same layout `InstalledCodeStore`
    // has: the callback first, then the owner's user pointer.
    let context = unsafe { &*data.cast::<InstalledCodeStore>() };
    unsafe { (context.callback)(context.data, address, size) }
}
unsafe extern "C" fn restart(data: *mut c_void, pc: u64) {
    let context = unsafe { &*data.cast::<InstalledTranslationHooks>() };
    let hooks = &context.hooks;
    unsafe {
        (hooks.restart)(hooks.data, pc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::UnsafeCell;
    #[derive(Default)]
    struct Probe {
        instructions: u64,
        stores: Vec<(Access, u64, i32, i64)>,
    }
    struct ThumbBlockProbe {
        cpu: *const Core,
        callbacks: usize,
        stop_after: usize,
        classifications: usize,
        observe_block: bool,
    }
    struct ThumbRecoveryProbe {
        cpu: *const Core,
        accounting: *const ThumbBlockRecoveryAccounting,
        restart_pc: Option<u64>,
        restart_span: Option<(u64, i64, u32, u32)>,
        memory_events: usize,
    }
    unsafe fn instruction_probe(_: u64, _: u32, data: *mut c_void) {
        unsafe {
            (*data.cast::<Probe>()).instructions += 1;
        }
    }
    unsafe fn store_probe(access: Access, address: u64, size: i32, value: i64, data: *mut c_void) {
        unsafe {
            (*data.cast::<Probe>())
                .stores
                .push((access, address, size, value));
        }
    }
    unsafe fn thumb_execute(data: *mut c_void, _: u64, _: u32) -> Translation {
        unsafe { (*data.cast::<ThumbBlockProbe>()).classifications += 1 };
        Translation {
            instruction: InstructionDisposition::Execute,
            observe_block: unsafe { (*data.cast::<ThumbBlockProbe>()).observe_block },
        }
    }
    unsafe fn thumb_memory_execute(_: *mut c_void, _: u64, _: u32) -> Translation {
        Translation {
            instruction: InstructionDisposition::Execute,
            observe_block: false,
        }
    }
    unsafe fn thumb_execute_and_end(_: *mut c_void, _: u64, _: u32) -> Translation {
        Translation {
            instruction: InstructionDisposition::ExecuteAndEndBlock,
            observe_block: false,
        }
    }
    unsafe fn thumb_execute_it_safe(_: *mut c_void, _: u64, _: u32) -> Translation {
        Translation {
            instruction: InstructionDisposition::ExecuteItSafe,
            observe_block: false,
        }
    }
    struct ThumbItProbe {
        cpu: *const Core,
        seen: Vec<(u64, u32)>,
    }
    unsafe fn thumb_it_filter(data: *mut c_void, pc: u64, word: u32) -> Translation {
        if pc < 0x1006 {
            unsafe { (*data.cast::<ThumbItProbe>()).seen.push((pc, word)) };
        }
        Translation {
            instruction: if matches!(word, 0xbf08 | 0x4608) {
                InstructionDisposition::ExecuteItSafe
            } else {
                InstructionDisposition::Execute
            },
            observe_block: false,
        }
    }
    unsafe fn thumb_it_block_stop(_: Block, data: *mut c_void) {
        let probe = unsafe { &*data.cast::<ThumbItProbe>() };
        unsafe { &*probe.cpu }.stop().unwrap();
    }
    #[test]
    fn execute_and_end_uses_native_bit_or_observed_fallback() {
        let native = InstalledTranslationHooks {
            hooks: TranslationHooks {
                classify: thumb_execute_and_end,
                restart: thumb_restart,
                data: std::ptr::null_mut(),
            },
            native_execute_end: true,
            native_it_accounting: false,
        };
        let fallback = InstalledTranslationHooks {
            native_execute_end: false,
            ..native
        };
        assert_eq!(
            unsafe { classify(&native as *const _ as *mut c_void, 0x1000, 0xb480) },
            8
        );
        assert_eq!(
            unsafe { classify(&fallback as *const _ as *mut c_void, 0x1000, 0xb480) },
            6
        );
    }
    #[test]
    fn it_safe_disposition_requires_native_feature() {
        let native = InstalledTranslationHooks {
            hooks: TranslationHooks {
                classify: thumb_execute_it_safe,
                restart: thumb_restart,
                data: std::ptr::null_mut(),
            },
            native_execute_end: false,
            native_it_accounting: true,
        };
        let fallback = InstalledTranslationHooks {
            native_it_accounting: false,
            ..native
        };
        assert_eq!(
            unsafe { classify(&native as *const _ as *mut c_void, 0x1000, 0xbf08) },
            16
        );
        assert_eq!(
            unsafe { classify(&fallback as *const _ as *mut c_void, 0x1000, 0xbf08) },
            0
        );
    }
    #[test]
    fn mode4_it_pure_instructions_use_native_accounting() {
        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.set_guard_diagnostics(true).unwrap();
        assert_ne!(
            cpu.api.extensions.features & ffi::FEATURE_THUMB_IT_ACCOUNTING,
            0
        );
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        // IT EQ; MOV R0,R1; B . The fast TB contains only pure IT work before
        // its terminal branch, then the exhausted guard stops the next entry.
        cpu.write_memory(0x1000, &[0x08, 0xbf, 0x08, 0x46, 0xfe, 0xe7])
            .unwrap();
        cpu.write_register(arm::CORE[0], &0u32.to_le_bytes())
            .unwrap();
        cpu.write_register(arm::CORE[1], &0x1234u32.to_le_bytes())
            .unwrap();
        cpu.write_register(
            Register::Arm32(arm::Register::Cpsr),
            &0x4100_0020u32.to_le_bytes(),
        )
        .unwrap();
        let mut it_probe = ThumbItProbe {
            cpu: &cpu,
            seen: Vec::new(),
        };
        unsafe {
            cpu.translation_hooks(Some(TranslationHooks {
                classify: thumb_it_filter,
                restart: thumb_restart,
                data: (&mut it_probe as *mut ThumbItProbe).cast(),
            }))
            .unwrap();
            cpu.install_hook(Hook::Block {
                callback: thumb_it_block_stop,
                data: (&mut it_probe as *mut ThumbItProbe).cast(),
                range: HookRange::All,
            })
            .unwrap();
        }
        let accounting = cpu.thumb_recovery_accounting().unwrap();
        let accounting_ptr = accounting.as_ptr();
        unsafe {
            (*accounting_ptr).thumb_accounting.accounting.enabled = 4;
            (*accounting_ptr).thumb_accounting.accounting.budget = 3;
            (*accounting_ptr).thumb_accounting.thumb_page = 0x1000;
            (*accounting_ptr).thumb_page_bitmap = [0; 16];
            (*accounting_ptr).thumb_page_bitmap[0] = 1u64 << 4;
        }

        cpu.run(Run {
            begin: 0x1001,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 0x1234);
        assert_eq!(reg(&cpu, Register::Pc), 0x1004);
        let cpsr = reg(&cpu, Register::Arm32(arm::Register::Cpsr));
        let itstate = ((cpsr >> 25) & 3) | ((cpsr >> 8) & 0xfc);
        assert_eq!(itstate, 0);
        let counters = cpu.exit_counters().unwrap();
        assert_eq!(
            &it_probe.seen[..3],
            [(0x1000, 0xbf08), (0x1002, 0x4608), (0x1004, 0xe7fe)]
        );
        assert_eq!(counters["guard_budget_callbacks"], 1);
        assert_eq!(counters["guard_classifier_slow_callbacks"], 0);
        assert_eq!(counters["guard_other_slow_callbacks"], 0);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            0
        );
    }
    #[test]
    fn mode4_itstate_is_preserved_when_instruction_limit_splits_the_it_block() {
        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.set_guard_diagnostics(true).unwrap();
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        cpu.write_memory(0x1000, &[0x08, 0xbf, 0x08, 0x46]).unwrap();
        cpu.write_register(arm::CORE[0], &0u32.to_le_bytes())
            .unwrap();
        cpu.write_register(arm::CORE[1], &0x1234u32.to_le_bytes())
            .unwrap();
        cpu.write_register(
            Register::Arm32(arm::Register::Cpsr),
            &0x4100_0020u32.to_le_bytes(),
        )
        .unwrap();
        let mut it_probe = ThumbItProbe {
            cpu: &cpu,
            seen: Vec::new(),
        };
        unsafe {
            cpu.translation_hooks(Some(TranslationHooks {
                classify: thumb_it_filter,
                restart: thumb_restart,
                data: (&mut it_probe as *mut ThumbItProbe).cast(),
            }))
            .unwrap();
            cpu.install_hook(Hook::Block {
                callback: thumb_block_noop,
                data: std::ptr::null_mut(),
                range: HookRange::All,
            })
            .unwrap();
        }
        let accounting = cpu.thumb_recovery_accounting().unwrap();
        let accounting_ptr = accounting.as_ptr();
        unsafe {
            (*accounting_ptr).thumb_accounting.accounting.enabled = 4;
            (*accounting_ptr).thumb_accounting.accounting.budget = 2;
            (*accounting_ptr).thumb_accounting.thumb_page = 0x1000;
            (*accounting_ptr).thumb_page_bitmap = [0; 16];
            (*accounting_ptr).thumb_page_bitmap[0] = 1u64 << 4;
        }
        for (begin, expected_pc) in [(0x1001, 0x1002), (0x1003, 0x1004)] {
            cpu.run(Run {
                begin,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
            assert_eq!(reg(&cpu, Register::Pc), expected_pc);
        }
        assert_eq!(reg(&cpu, arm::CORE[0]), 0x1234);
        let cpsr = reg(&cpu, Register::Arm32(arm::Register::Cpsr));
        assert_eq!(((cpsr >> 25) & 3) | ((cpsr >> 8) & 0xfc), 0);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            2
        );
        assert_eq!(it_probe.seen[..2], [(0x1000, 0xbf08), (0x1002, 0x4608)]);
    }
    unsafe fn thumb_restart(_: *mut c_void, _: u64) {}
    unsafe fn thumb_block_noop(_: Block, _: *mut c_void) {}
    unsafe fn thumb_block_seen(block: Block, data: *mut c_void) {
        let probe = unsafe { &mut *data.cast::<ThumbBlockProbe>() };
        if block.address & !1 == 0x1000 {
            probe.callbacks += 1;
            if probe.callbacks == probe.stop_after {
                unsafe { &*probe.cpu }.stop().unwrap();
            }
        }
    }
    unsafe fn thumb_memory_restart(data: *mut c_void, pc: u64) {
        let probe = unsafe { &mut *data.cast::<ThumbRecoveryProbe>() };
        let accounting = unsafe { &*probe.accounting };
        probe.restart_pc = Some(pc);
        probe.restart_span = Some((
            accounting.last_block_start,
            accounting.last_block_remaining_budget,
            accounting.last_block_bytes,
            accounting.last_block_icount,
        ));
    }
    unsafe fn thumb_memory_stop(access: Access, address: u64, _: i32, _: i64, data: *mut c_void) {
        if access != Access::Write || address != 0x2000 {
            return;
        }
        let probe = unsafe { &mut *data.cast::<ThumbRecoveryProbe>() };
        probe.memory_events += 1;
        unsafe { &*probe.cpu }.stop().unwrap();
    }
    use crate::test_support::library;
    fn reg(cpu: &dyn Cpu, register: Register) -> u32 {
        let mut bytes = [0; 4];
        assert_eq!(cpu.read_register(register, &mut bytes).unwrap(), 4);
        u32::from_le_bytes(bytes)
    }

    fn cp15(crn: u32, crm: u32, opc2: u32) -> arm::Coprocessor {
        arm::Coprocessor {
            cp: 15,
            opc1: 0,
            crn,
            crm,
            opc2,
            secure: 0,
            wide: false,
        }
    }

    fn arm_words(cpu: &Core, address: u64, words: &[u32]) {
        let bytes = words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>();
        cpu.write_memory(address, &bytes).unwrap();
    }

    fn set_reg(cpu: &Core, register: Register, value: u32) {
        cpu.write_register(register, &value.to_le_bytes()).unwrap();
    }

    fn run_arm(cpu: &Core, address: u64, instructions: usize) -> Result<Exit, ExecutionError> {
        cpu.run(Run {
            begin: address,
            until: None,
            instructions: Some(instructions),
            watchdog_us: 1_000_000,
        })
    }

    fn arm946_test_core() -> Core {
        let cpu = library().open(Model::Arm946Es, 1024 * 1024).unwrap();
        cpu.map_zeroed(0, 0x10000, 7).unwrap();
        cpu.map_zeroed(0x10000, 0x2000, 7).unwrap();
        arm_words(&cpu, 0x11000, &[0xee01_cf10, 0xee09_cf11, 0xee09_cf31]);
        cpu
    }

    fn guest_cp15_write(
        cpu: &Core,
        selector: arm::Coprocessor,
        value: u64,
    ) -> Result<(), ExecutionError> {
        let offset = match (selector.crn, selector.crm, selector.opc2) {
            (1, 0, 0) => 0,
            (9, 1, 0) => 4,
            (9, 1, 1) => 8,
            _ => panic!("unsupported test CP15 selector"),
        };
        set_reg(cpu, arm::CORE[12], value as u32);
        run_arm(cpu, 0x11000 + offset, 1).map(|_| ())
    }

    #[test]
    fn arm946_tcm_sizes_modes_isolation_and_relocation_use_guest_accesses() {
        let cpu = arm946_test_core();
        cpu.map_zeroed(0x2800_0000, 4096, 7).unwrap();
        cpu.write_memory(0x2800_0000, &0x77u32.to_le_bytes())
            .unwrap();
        let pre_tcm_snapshot = cpu.snapshot(None).unwrap();
        arm_words(
            &cpu,
            0x10000,
            &[
                0xe5801000, // str r1, [r0]
                0xe5902000, // ldr r2, [r0]
                0xe5902000, // ldr r2, [r0]
                0xe5801000, // str r1, [r0]
                0xe5902000, // ldr r2, [r0]
                0xe5902000, // ldr r2, [r0]
                0xe5904000, // ldr r4, [r0]
                0xe5801000, // str r1, [r0]
                0xe5903000, // ldr r3, [r0]
                0xe3a01022, // mov r1, #0x22
                0xe5801000, // str r1, [r0]
                0xe5902000, // ldr r2, [r0]
            ],
        );
        cpu.configure_arm946_tcm(4096, 4096).unwrap();

        let tcm_type = cpu.coprocessor(cp15(0, 0, 2), None).unwrap() as u32;
        assert_eq!(tcm_type & 0x003c_03c0, (3 << 18) | (3 << 6));
        assert!(
            cpu.snapshot(None).is_err(),
            "snapshot must refuse private TCM"
        );
        assert!(cpu.checkpoint_backings().is_err());

        // DTCM load mode at 0x28000000 accesses the external underlay. Guest
        // LDR/STR alternation distinguishes that underlay from private TCM.
        guest_cp15_write(&cpu, cp15(9, 1, 0), 0x2800_0000 | (3 << 1)).unwrap();
        let control = cpu.coprocessor(cp15(1, 0, 0), None).unwrap();
        guest_cp15_write(&cpu, cp15(1, 0, 0), (control & !0xf0000) | 0x30000).unwrap();
        set_reg(&cpu, arm::CORE[0], 0x2800_0000);
        set_reg(&cpu, arm::CORE[1], 0x11);
        run_arm(&cpu, 0x10000 + 24, 6).unwrap();
        assert_eq!(
            (
                reg(&cpu, arm::CORE[4]),
                reg(&cpu, arm::CORE[3]),
                reg(&cpu, arm::CORE[2])
            ),
            (0x77, 0x77, 0x77)
        );

        // Clearing load mode exposes the private DTCM bank, independent of
        // the unchanged mapped external underlay.
        let control = cpu.coprocessor(cp15(1, 0, 0), None).unwrap();
        guest_cp15_write(&cpu, cp15(1, 0, 0), (control & !0xf0000) | 0x10000).unwrap();
        set_reg(&cpu, arm::CORE[0], 0x2800_0000);
        run_arm(&cpu, 0x10000 + 20, 1).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0x22);
        let mut underlay = [0; 4];
        cpu.read_memory(0x2800_0000, &mut underlay).unwrap();
        assert_eq!(u32::from_le_bytes(underlay), 0x77);

        // Relocate DTCM outside ITCM's fixed-zero region and test normal
        // private access, underlay visibility while disabled, and relocation.
        guest_cp15_write(&cpu, cp15(9, 1, 0), 0x4000 | (3 << 1)).unwrap();
        set_reg(&cpu, arm::CORE[0], 0x4100);
        set_reg(&cpu, arm::CORE[1], 0x55aa);
        run_arm(&cpu, 0x10000, 2).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0x55aa);

        // Disabling DTCM exposes its zeroed external underlay; re-enabling
        // reveals the private value again.
        let control = cpu.coprocessor(cp15(1, 0, 0), None).unwrap();
        guest_cp15_write(&cpu, cp15(1, 0, 0), control & !0x10000).unwrap();
        run_arm(&cpu, 0x10000 + 8, 1).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0);
        let control = cpu.coprocessor(cp15(1, 0, 0), None).unwrap();
        guest_cp15_write(&cpu, cp15(1, 0, 0), control | 0x10000).unwrap();
        run_arm(&cpu, 0x10000 + 8, 1).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0x55aa);

        // Move the DTCM region; its contents follow the private bank and the
        // former address once again reads the external underlay.
        guest_cp15_write(&cpu, cp15(9, 1, 0), 0x8000 | (3 << 1)).unwrap();
        set_reg(&cpu, arm::CORE[0], 0x4100);
        run_arm(&cpu, 0x10000 + 8, 1).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0);
        set_reg(&cpu, arm::CORE[0], 0x8100);
        run_arm(&cpu, 0x10000 + 8, 1).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0x55aa);
        assert!(cpu.configure_arm946_tcm(4096, 4096).is_err());
        assert!(cpu.restore(&*pre_tcm_snapshot).is_err());
    }

    #[test]
    fn arm946_itcm_load_mode_copies_underlay_without_modifying_it() {
        let cpu = arm946_test_core();
        arm_words(&cpu, 0x10000, &[0xe5901000, 0xe5801000, 0xe5902000]);
        cpu.write_memory(0x100, &0x66u32.to_le_bytes()).unwrap();
        cpu.configure_arm946_tcm(4096, 0).unwrap();
        let control = cpu.coprocessor(cp15(1, 0, 0), None).unwrap();
        guest_cp15_write(&cpu, cp15(1, 0, 0), (control & !0xf0000) | 0xc0000).unwrap();
        set_reg(&cpu, arm::CORE[0], 0x100);
        run_arm(&cpu, 0x10000, 3).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0x66);
        cpu.write_memory(0x100, &0x99u32.to_le_bytes()).unwrap();
        guest_cp15_write(&cpu, cp15(1, 0, 0), (control & !0xf0000) | 0x40000).unwrap();
        run_arm(&cpu, 0x10008, 1).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0x66);
        guest_cp15_write(&cpu, cp15(1, 0, 0), control & !0xf0000).unwrap();
        run_arm(&cpu, 0x10008, 1).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 0x99);
    }

    #[test]
    fn arm946_tcm_absent_bank_does_not_create_a_guest_alias() {
        for data_bytes in [0, 4096] {
            let cpu = arm946_test_core();
            arm_words(&cpu, 0x10000, &[0xe5902000]);
            cpu.configure_arm946_tcm(0, data_bytes).unwrap();
            guest_cp15_write(&cpu, cp15(9, 1, 0), 0x2800_0006).unwrap();
            let control = cpu.coprocessor(cp15(1, 0, 0), None).unwrap();
            guest_cp15_write(&cpu, cp15(1, 0, 0), (control & !0xf0000) | 0x10000).unwrap();
            set_reg(&cpu, arm::CORE[0], 0x2800_0000);
            let result = run_arm(&cpu, 0x10000, 1);
            if data_bytes == 0 {
                assert!(matches!(
                    result,
                    Err(ExecutionError::Memory {
                        fault: Fault::ReadUnmapped,
                        ..
                    })
                ));
            } else {
                result.unwrap();
                assert_eq!(reg(&cpu, arm::CORE[2]), 0);
            }
        }
    }

    #[test]
    fn arm946_tcm_rejects_invalid_sizes_other_models_and_post_execution_setup() {
        let other = library().open(Model::Arm926EjS, 1024 * 1024).unwrap();
        assert!(other.configure_arm946_tcm(4096, 4096).is_err());
        let cpu = arm946_test_core();
        for invalid in [1, 2048, 6144, 16 * 1024 * 1024] {
            assert!(cpu.configure_arm946_tcm(invalid, 0).is_err());
        }
        cpu.map_zeroed(0x20000, 4096, 7).unwrap();
        run_arm(&cpu, 0x20000, 1).unwrap();
        assert!(cpu.configure_arm946_tcm(4096, 0).is_err());
    }

    #[test]
    fn arm926_model_selects_the_arm926_cpu_id() {
        let cpu = library().open(Model::Arm926EjS, 1024 * 1024).unwrap();
        let midr = cpu
            .coprocessor(
                arm::Coprocessor {
                    cp: 15,
                    opc1: 0,
                    crn: 0,
                    crm: 0,
                    opc2: 0,
                    secure: 0,
                    wide: false,
                },
                None,
            )
            .unwrap() as u32;
        assert_eq!(cpu.model(), Model::Arm926EjS);
        assert_eq!(midr, 0x4106_9265);
    }

    #[test]
    fn absent_address_exit_allows_zero_and_changing_explicit_exits_retranslates_code() {
        let cpu = library().open(Model::CortexR5F, 1024 * 1024).unwrap();
        cpu.map_zeroed(0, 0x1000, 7).unwrap();
        cpu.write_memory(
            0,
            &[0xe2800001u32, 0xeafffffdu32]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for (begin, until, instructions, value) in [
            (0, None, 3, 2),
            (0, Some(4), 20, 3),
            (4, None, 2, 4),
            (0, Some(4), 20, 5),
            (0, None, 1, 6),
        ] {
            cpu.run(Run {
                begin,
                until,
                instructions: Some(instructions),
                watchdog_us: 1_000_000,
            })
            .unwrap_or_else(|e| panic!("{begin:#x}/{until:?}: {e}"));
            assert_eq!(reg(&cpu, arm::CORE[0]), value, "{begin:#x}/{until:?}");
        }
    }
    #[test]
    fn moving_an_address_exit_keeps_unrelated_translations() {
        let cpu = library().open(Model::CortexR5F, 1024 * 1024).unwrap();
        for page in [0, 0x2000] {
            cpu.map_zeroed(page, 0x1000, 7).unwrap();
            cpu.write_memory(
                page,
                &[0xe2800001u32, 0xeafffffdu32]
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        }
        let run = |begin, until| {
            cpu.run(Run {
                begin,
                until,
                instructions: Some(1000),
                watchdog_us: 0,
            })
            .unwrap();
        };
        run(0, None);
        run(0x2000, None);
        let before = cpu.exit_counters().unwrap()["translations"];
        // The new exit is on page zero. The loop on page two keeps its block.
        run(0x2000, Some(4));
        assert_eq!(
            cpu.exit_counters().unwrap()["translations"],
            before,
            "an exit on another page must not retranslate this loop"
        );
    }
    #[test]
    fn synthetic_arm_runs_through_typed_registers_maps_hooks_and_snapshots() {
        let library = library();
        let words = [0xe3a0002au32, 0xe2800001, 0xe5810000, 0xe3a02007];
        let code: Vec<UnsafeCell<u8>> = (0..4096).map(|_| UnsafeCell::new(0)).collect();
        let data: Vec<UnsafeCell<u8>> = (0..4096).map(|_| UnsafeCell::new(0)).collect();
        for (at, byte) in words.into_iter().flat_map(u32::to_le_bytes).enumerate() {
            unsafe {
                *code[at].get() = byte;
            }
        }
        // Owned cells outlive every mapping; no Rust slice aliases guest writes.
        let cpu = library.open(Model::CortexR5F, 4 * 1024 * 1024).unwrap();
        unsafe {
            let pointer = NonNull::new(code.as_ptr().cast::<u8>().cast_mut()).unwrap();
            cpu.map_backing(0x1000, 4096, 7, pointer).unwrap();
            cpu.map_backing(0x40001000, 4096, 7, pointer).unwrap();
            cpu.map_backing(
                0x2000,
                4096,
                7,
                NonNull::new(data.as_ptr().cast::<u8>().cast_mut()).unwrap(),
            )
            .unwrap();
        }
        let mut probe = Box::<Probe>::default();
        let pointer = (&mut *probe as *mut Probe).cast();
        let instruction = unsafe {
            cpu.install_hook(Hook::Instruction {
                callback: instruction_probe,
                data: pointer,
                range: HookRange::All,
            })
        }
        .unwrap();
        let store = unsafe {
            cpu.install_hook(Hook::Memory {
                callback: store_probe,
                data: pointer,
                read: false,
                write: true,
                range: HookRange::All,
            })
        }
        .unwrap();
        cpu.write_register(arm::CORE[1], &0x2000u32.to_le_bytes())
            .unwrap();
        let pc = reg(&cpu, Register::Pc);
        cpu.run(Run {
            begin: 0xdead0000,
            until: None,
            watchdog_us: 0,
            instructions: Some(0),
        })
        .unwrap();
        assert_eq!(reg(&cpu, Register::Pc), pc);
        assert_eq!(probe.instructions, 0);
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(2),
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 43);
        assert_eq!(reg(&cpu, arm::CORE[15]), 0x1008);
        assert_eq!(probe.instructions, 2);
        assert!(probe.stores.is_empty());
        cpu.run(Run {
            begin: 0x1008,
            until: Some(0x1010),
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[2]), 7);
        assert_eq!(probe.instructions, 4);
        assert_eq!(probe.stores, [(Access::Write, 0x2000, 4, 43)]);
        let mut bytes = [0; 4];
        cpu.read_memory(0x2000, &mut bytes).unwrap();
        assert_eq!(u32::from_le_bytes(bytes), 43);
        let snapshot = cpu.snapshot(None).unwrap();
        cpu.write_register(arm::CORE[0], &99u32.to_le_bytes())
            .unwrap();
        cpu.restore(snapshot.as_ref()).unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 43);
        let other = library.open(Model::CortexR5F, 4 * 1024 * 1024).unwrap();
        assert!(other.restore(snapshot.as_ref()).is_err());
        assert!(other.remove_hook(store).is_err());
        cpu.remove_hook(instruction).unwrap();
        cpu.remove_hook(store).unwrap();
        cpu.run(Run {
            begin: 0x40001000,
            until: None,
            watchdog_us: 0,
            instructions: Some(1),
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 42);
        assert_eq!(probe.instructions, 4);
        assert!(cpu.remove_hook(store).is_err());
    }
    struct Redirect<'a> {
        cpu: &'a dyn Cpu,
        error: Option<String>,
    }
    unsafe fn redirect_pc(address: u64, _: u32, data: *mut c_void) {
        let context = unsafe { &mut *data.cast::<Redirect<'_>>() };
        if address == 0x1000
            && let Err(error) = context
                .cpu
                .write_register(Register::Pc, &0x1004u32.to_le_bytes())
        {
            context.error = Some(error);
            let _ = context.cpu.stop();
        }
    }
    #[test]
    fn observer_pc_write_survives_the_translation_exit() {
        let library = library();
        let cpu = library.open(Model::CortexR5F, 4 * 1024 * 1024).unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        let code = [0xe3a0002au32, 0xe3a01007]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        cpu.write_memory(0x1000, &code).unwrap();
        let mut context = Redirect {
            cpu: &cpu,
            error: None,
        };
        let hook = unsafe {
            cpu.install_hook(Hook::Instruction {
                callback: redirect_pc,
                data: (&mut context as *mut Redirect<'_>).cast(),
                range: HookRange::All,
            })
        }
        .unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: Some(0x1008),
            watchdog_us: 0,
            instructions: Some(4),
        })
        .unwrap();
        assert!(context.error.is_none());
        assert_eq!(reg(&cpu, arm::CORE[0]), 0);
        assert_eq!(reg(&cpu, arm::CORE[1]), 7);
        assert_eq!(reg(&cpu, arm::PC), 0x1008);
        cpu.remove_hook(hook).unwrap();
    }
    #[test]
    fn m4_thumb_execution_and_banked_stack_registers_use_the_same_backend() {
        let library = library();
        let cpu = library.open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.map_zeroed(0x1000, 0x2000, 7).unwrap();
        // MOVS R0,#7; STR R0,[R1]; MOVS R2,#3.
        cpu.write_memory(0x1000, &[0x07, 0x20, 0x08, 0x60, 0x03, 0x22])
            .unwrap();
        let msp = Register::Arm32(arm::Register::Msp);
        let psp = Register::Arm32(arm::Register::Psp);
        cpu.write_register(msp, &0x2ff0u32.to_le_bytes()).unwrap();
        cpu.write_register(psp, &0x2f00u32.to_le_bytes()).unwrap();
        cpu.write_register(arm::CORE[1], &0x2000u32.to_le_bytes())
            .unwrap();
        cpu.run(Run {
            begin: 0x1001,
            until: None,
            watchdog_us: 0,
            instructions: Some(2),
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::PC), 0x1004);
        assert_eq!(reg(&cpu, arm::CORE[2]), 0);
        let mut bytes = [0; 4];
        cpu.read_memory(0x2000, &mut bytes).unwrap();
        assert_eq!(u32::from_le_bytes(bytes), 7);
        let snapshot = cpu.snapshot(None).unwrap();
        cpu.write_register(msp, &0x2e00u32.to_le_bytes()).unwrap();
        cpu.restore(snapshot.as_ref()).unwrap();
        assert_eq!(reg(&cpu, msp), 0x2ff0);
        assert_eq!(reg(&cpu, Register::Sp), 0x2ff0);
        assert_eq!(reg(&cpu, Register::Pstate), reg(&cpu, arm::CPSR));
        assert_eq!(reg(&cpu, psp), 0x2f00);
    }
    #[test]
    fn m4_accepts_interactive_policy_while_preserving_exact_instruction_limits() {
        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        cpu.write_memory(0x1000, &[0x07, 0x20, 0x08, 0x22]).unwrap();
        cpu.run(Run {
            begin: 0x1001,
            until: None,
            watchdog_us: 0,
            instructions: Some(1),
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::PC), 0x1002);
        assert_eq!(reg(&cpu, arm::CORE[0]), 7);
    }
    #[test]
    fn thumb_coarse_guard_reuses_cached_mixed_width_block_only_on_its_page() {
        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.set_guard_diagnostics(true).unwrap();
        assert!(cpu.features().thumb_block_accounting);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        // MOVS R0,#1; MOVW R1,#0x1234 (32-bit); ADDS R0,#1 twice; B 0x1000.
        cpu.write_memory(
            0x1000,
            &[
                0x01, 0x20, 0x41, 0xf2, 0x34, 0x21, 0x01, 0x30, 0x01, 0x30, 0xf9, 0xe7,
            ],
        )
        .unwrap();
        let mut blocks = ThumbBlockProbe {
            cpu: &cpu,
            callbacks: 0,
            stop_after: 1,
            classifications: 0,
            observe_block: false,
        };
        unsafe {
            cpu.translation_hooks(Some(TranslationHooks {
                classify: thumb_execute,
                restart: thumb_restart,
                data: (&mut blocks as *mut ThumbBlockProbe).cast(),
            }))
            .unwrap();
        }
        unsafe {
            cpu.install_hook(Hook::Block {
                callback: thumb_block_seen,
                data: (&mut blocks as *mut ThumbBlockProbe).cast(),
                range: HookRange::All,
            })
            .unwrap();
        }

        let accounting = cpu.thumb_recovery_accounting().unwrap();
        let accounting_ptr = accounting.as_ptr();
        let run_block = || {
            cpu.write_register(arm::CORE[0], &0u32.to_le_bytes())
                .unwrap();
            cpu.write_register(arm::CORE[1], &0u32.to_le_bytes())
                .unwrap();
            cpu.run(Run {
                begin: 0x1001,
                until: None,
                watchdog_us: 0,
                instructions: None,
            })
            .unwrap();
            assert_eq!(reg(&cpu, arm::CORE[0]), 3);
            assert_eq!(reg(&cpu, arm::CORE[1]), 0x1234);
        };
        let set_accounting = |enabled, page: u64, budget| unsafe {
            (*accounting_ptr).thumb_accounting.accounting.enabled = enabled;
            (*accounting_ptr).thumb_accounting.accounting.budget = budget;
            (*accounting_ptr).thumb_accounting.thumb_page = page;
            (*accounting_ptr).thumb_page_bitmap = [0; 16];
            let page_idx = page >> 10;
            if page_idx < 1024 {
                (*accounting_ptr).thumb_page_bitmap[(page_idx >> 6) as usize] =
                    1u64 << (page_idx & 63);
            }
        };

        // Translate the TB with the Thumb fast path enabled and the matching
        // page, then reuse that cached translation under all three conditions.
        set_accounting(3, 0x1000, 5);
        run_block();
        assert_eq!(blocks.callbacks, 1);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            0
        );
        let classifications = blocks.classifications;
        assert!(classifications > 0);

        set_accounting(0, 0x1000, 5);
        blocks.stop_after = blocks.callbacks + 2;
        run_block();
        assert_eq!(blocks.callbacks, 3);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            5
        );

        set_accounting(3, 0x2000, 5);
        blocks.stop_after = blocks.callbacks + 2;
        run_block();
        assert_eq!(blocks.callbacks, 5);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            5
        );

        set_accounting(3, 0x1000, 5);
        blocks.stop_after = blocks.callbacks + 1;
        run_block();
        assert_eq!(blocks.callbacks, 6);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            0
        );
        assert_eq!(blocks.classifications, classifications);

        let counters = cpu.exit_counters().unwrap();
        assert!(counters["guard_budget_callbacks"] >= 2);
        assert_eq!(counters["guard_disarmed_callbacks"], 2);
        assert_eq!(counters["guard_page_mismatch_callbacks"], 2);
        assert_eq!(counters["guard_classifier_slow_callbacks"], 0);
        assert_eq!(counters["guard_other_slow_callbacks"], 0);
        assert_eq!(counters["guard_thumb_page_span_callbacks"], 0);

        // An explicit filter request is attributed to the classifier refusal
        // counter, separately from runtime guard misses.
        blocks.observe_block = true;
        let callbacks_before_classifier = blocks.callbacks;
        cpu.write_memory(
            0x1000,
            &[
                0x01, 0x20, 0x41, 0xf2, 0x34, 0x21, 0x01, 0x30, 0x01, 0x30, 0xf9, 0xe7,
            ],
        )
        .unwrap();
        cpu.invalidate_code(None).unwrap();
        blocks.stop_after = blocks.callbacks + 1;
        cpu.run(Run {
            begin: 0x1001,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(blocks.callbacks, callbacks_before_classifier + 1);
        let after_classifier = cpu.exit_counters().unwrap();
        assert!(after_classifier["guard_classifier_slow_callbacks"] > 0);
        assert_eq!(after_classifier["guard_sample_count"], 1);
        assert_eq!(after_classifier["guard_sample_00_sequence"], 1);
        assert_eq!(after_classifier["guard_sample_00_pc"], 0x1000);
        assert_eq!(after_classifier["guard_sample_00_word"], 0x2001);
        assert!(after_classifier["guard_classifier_thumb16_hi_2_callbacks"] > 0);
        assert!(
            after_classifier["guard_classifier_thumb16_hi_2_translated_tb_instruction_opportunities"]
                > 0
        );
        let class_callbacks = M4_CLASSIFIER_COUNTER_NAMES
            .iter()
            .step_by(2)
            .map(|name| after_classifier[*name])
            .fold(0u64, u64::saturating_add);
        assert_eq!(
            class_callbacks,
            after_classifier["guard_classifier_slow_callbacks"]
        );
    }
    #[test]
    fn thumb_memory_restart_exposes_exact_precharged_mixed_width_span() {
        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        assert!(cpu.features().thumb_block_recovery);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        cpu.map_zeroed(0x2000, 0x1000, 7).unwrap();
        // MOVS R0,#0x2a; MOVW R1,#0x2000 (32-bit); STR R0,[R1];
        // ADDS R2,#1; B 0x1000. The store restarts out of this 12-byte TB.
        cpu.write_memory(
            0x1000,
            &[
                0x2a, 0x20, 0x42, 0xf2, 0x00, 0x01, 0x08, 0x60, 0x01, 0x32, 0xf9, 0xe7,
            ],
        )
        .unwrap();
        let accounting = cpu.thumb_recovery_accounting().unwrap();
        let accounting_ptr = accounting.as_ptr();
        unsafe {
            (*accounting_ptr).thumb_accounting.accounting.enabled = 4;
            (*accounting_ptr).thumb_accounting.accounting.budget = 20;
            (*accounting_ptr).thumb_accounting.thumb_page = 0x1000;
            (*accounting_ptr).last_block_bytes = 0;
            (*accounting_ptr).thumb_page_bitmap = [0; 16];
            (*accounting_ptr).thumb_page_bitmap[0] = 1u64 << 4;
        }
        let mut probe = ThumbRecoveryProbe {
            cpu: &cpu,
            accounting: accounting_ptr,
            restart_pc: None,
            restart_span: None,
            memory_events: 0,
        };
        let data = (&mut probe as *mut ThumbRecoveryProbe).cast();
        unsafe {
            cpu.translation_hooks(Some(TranslationHooks {
                classify: thumb_memory_execute,
                restart: thumb_memory_restart,
                data,
            }))
            .unwrap();
            cpu.install_hook(Hook::Block {
                callback: thumb_block_noop,
                data: std::ptr::null_mut(),
                range: HookRange::All,
            })
            .unwrap();
            cpu.install_hook(Hook::Memory {
                callback: thumb_memory_stop,
                data,
                read: false,
                write: true,
                range: HookRange::Inclusive {
                    begin: 0x2000,
                    end: 0x2003,
                },
            })
            .unwrap();
        }
        cpu.run(Run {
            begin: 0x1001,
            until: None,
            watchdog_us: 1_000_000,
            instructions: None,
        })
        .unwrap();
        assert_eq!(probe.restart_pc, Some(0x1006));
        assert_eq!(probe.restart_span, Some((0x1000, 15, 12, 5)));
        assert_eq!(probe.memory_events, 1);
        assert_eq!(reg(&cpu, arm::PC), 0x1006);
        assert_eq!(reg(&cpu, arm::CORE[0]), 0x2a);
        assert_eq!(reg(&cpu, arm::CORE[1]), 0x2000);
    }
    #[test]
    fn a7_page_tables_translate_and_read_across_virtual_sections() {
        let library = library();
        let mut probe = Box::<MmioProbe>::default();
        let cpu = library.open(Model::CortexA7, 4 * 1024 * 1024).unwrap();
        cpu.map_zeroed(0, 0x200000, 7).unwrap();
        let table = [0x00000c02u32, 0, 0x00100c02, 0x00000c02]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        cpu.write_memory(0x4000, &table).unwrap();
        cpu.write_memory(0x100100, &[0x34, 0x12, 0xed, 0xfe])
            .unwrap();
        cpu.write_memory(0x1ffffe, &[1, 2]).unwrap();
        cpu.write_memory(0, &[3, 4]).unwrap();
        // The Secure bank: a Cortex-A7 resets Secure (SCR.NS clear).
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            opc1: 0,
            crn,
            crm: 0,
            opc2: 0,
            secure: 1,
            wide: false,
        };
        cpu.coprocessor(cp(2), Some(0x4000)).unwrap(); // TTBR0
        cpu.coprocessor(cp(3), Some(0xffffffff)).unwrap(); // DACR
        let sctlr = cpu.coprocessor(cp(1), None).unwrap();
        cpu.coprocessor(cp(1), Some(sctlr | 1)).unwrap();
        for access in [Access::Read, Access::Write, Access::Fetch] {
            assert_eq!(cpu.translate(0x200100, access).unwrap(), 0x100100);
            let mut bytes = [0; 4];
            cpu.read_virtual(0x200100, access, &mut bytes).unwrap();
            assert_eq!(bytes, [0x34, 0x12, 0xed, 0xfe]);
        }
        let mut boundary = [0; 4];
        cpu.read_virtual(0x2ffffe, Access::Read, &mut boundary)
            .unwrap();
        assert_eq!(boundary, [1, 2, 3, 4]);
        assert!(cpu.translate(0x400000, Access::Read).is_err());
        assert!(
            cpu.read_virtual(0x400000, Access::Read, &mut boundary)
                .is_err()
        );
        unsafe {
            cpu.map_mmio(
                0x400000,
                0x4000,
                Mmio {
                    read: device_read,
                    write: device_write,
                    data: (&mut *probe as *mut MmioProbe).cast(),
                },
            )
            .unwrap();
        }
        cpu.coprocessor(cp(2), Some(0x400000)).unwrap();
        assert!(
            cpu.translate(0x500000, Access::Read)
                .unwrap_err()
                .contains("MMIO")
        );
        assert!(probe.accesses.is_empty());
    }
    #[test]
    fn virtual_reads_reuse_mapped_regions_until_mapping_changes() {
        let library = library();
        let cpu = library.open(Model::CortexR5F, 4 * 1024 * 1024).unwrap();
        cpu.map_zeroed(0x1000, 0x2000, 7).unwrap();
        cpu.write_memory(0x1000, &[0x34, 0x12, 0xed, 0xfe]).unwrap();

        let mut bytes = [0; 4];
        cpu.read_virtual(0x1000, Access::Read, &mut bytes).unwrap();
        cpu.read_virtual(0x1000, Access::Read, &mut bytes).unwrap();
        assert_eq!(bytes, [0x34, 0x12, 0xed, 0xfe]);
        assert_eq!(cpu.memory_region_queries.get(), 1);

        cpu.protect(0x1000, 0x1000, 1).unwrap();
        cpu.read_virtual(0x1000, Access::Read, &mut bytes).unwrap();
        assert_eq!(cpu.memory_region_queries.get(), 2);
        assert!(cpu.read_virtual(0x1000, Access::Write, &mut bytes).is_err());
        assert_eq!(cpu.memory_region_queries.get(), 2);

        cpu.unmap(0x1000, 0x1000).unwrap();
        assert!(cpu.read_virtual(0x1000, Access::Read, &mut bytes).is_err());
        assert_eq!(cpu.memory_region_queries.get(), 3);

        cpu.map_zeroed(0x1000, 0x1000, 3).unwrap();
        cpu.read_virtual(0x1000, Access::Read, &mut bytes).unwrap();
        assert_eq!(bytes, [0; 4]);
        assert_eq!(cpu.memory_region_queries.get(), 4);
    }
    #[derive(Default)]
    struct MmioProbe {
        accesses: Vec<(Access, u64, u32, u64)>,
    }
    unsafe fn device_read(offset: u64, bytes: u32, data: *mut c_void) -> u64 {
        let probe = unsafe { &mut *data.cast::<MmioProbe>() };
        probe.accesses.push((Access::Read, offset, bytes, 0));
        0x12345678
    }
    unsafe fn device_write(offset: u64, bytes: u32, value: u64, data: *mut c_void) {
        let probe = unsafe { &mut *data.cast::<MmioProbe>() };
        probe.accesses.push((Access::Write, offset, bytes, value));
    }
    #[test]
    fn typed_mmio_preserves_offsets_after_partial_unmap_and_refuses_host_reads() {
        let library = library();
        let mut probe = Box::<MmioProbe>::default();
        let cpu = library.open(Model::CortexR5F, 4 * 1024 * 1024).unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        let code = [0xe5910000u32, 0xe5810004] // LDR R0,[R1]; STR R0,[R1,#4]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        cpu.write_memory(0x1000, &code).unwrap();
        unsafe {
            cpu.map_mmio(
                0x8000,
                0x3000,
                Mmio {
                    read: device_read,
                    write: device_write,
                    data: (&mut *probe as *mut MmioProbe).cast(),
                },
            )
            .unwrap();
        }
        cpu.protect(0x9000, 0x1000, 1).unwrap();
        cpu.write_register(arm::CORE[1], &0x9020u32.to_le_bytes())
            .unwrap();
        let fault = cpu
            .run(Run {
                begin: 0x1000,
                until: Some(0x1008),
                watchdog_us: 0,
                instructions: Some(2),
            })
            .unwrap_err();
        assert!(matches!(
            fault,
            ExecutionError::Memory {
                fault: Fault::WriteProtected,
                ..
            }
        ));
        assert_eq!(probe.accesses, [(Access::Read, 0x1020, 4, 0)]);
        probe.accesses.clear();
        cpu.unmap(0x9000, 0x1000).unwrap();
        let mut bytes = [0; 4];
        assert!(cpu.read_memory(0xa020, &mut bytes).is_err());
        assert!(cpu.read_virtual(0xa020, Access::Read, &mut bytes).is_err());
        assert!(probe.accesses.is_empty());
        cpu.write_register(arm::CORE[1], &0xa020u32.to_le_bytes())
            .unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: Some(0x1008),
            watchdog_us: 0,
            instructions: Some(2),
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 0x12345678);
        assert_eq!(
            probe.accesses,
            [
                (Access::Read, 0x2020, 4, 0),
                (Access::Write, 0x2024, 4, 0x12345678)
            ]
        );
        cpu.unmap(0x8000, 0x1000).unwrap();
        cpu.unmap(0xa000, 0x1000).unwrap();
        unsafe {
            cpu.map_mmio(
                0x10000000,
                0x1000000,
                Mmio {
                    read: device_read,
                    write: device_write,
                    data: (&mut *probe as *mut MmioProbe).cast(),
                },
            )
            .unwrap();
        }
        let regions = cpu.memory_regions().unwrap();
        let window = regions
            .iter()
            .filter(|r| r.begin >= 0x10000000)
            .collect::<Vec<_>>();
        assert_eq!(window.len(), 1, "large MMIO windows must stay compact");
        assert_eq!(window[0].end, 0x10ffffff);
        cpu.unmap(0x10800000, 0x1000).unwrap();
        cpu.write_register(arm::CORE[1], &0x10801020u32.to_le_bytes())
            .unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: Some(0x1008),
            watchdog_us: 0,
            instructions: Some(2),
        })
        .unwrap();
        assert_eq!(
            &probe.accesses[2..],
            &[
                (Access::Read, 0x801020, 4, 0),
                (Access::Write, 0x801024, 4, 0x12345678)
            ]
        );
    }

    #[test]
    fn thumb_page_bitmap_covers_multiple_sram_pages_and_falls_back_above_1mib() {
        unsafe fn stop_on_block(_: Block, data: *mut c_void) {
            unsafe { &*data.cast::<Core>() }.stop().unwrap();
        }

        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.set_guard_diagnostics(true).unwrap();
        assert_ne!(
            cpu.api.extensions.features & ffi::FEATURE_THUMB_PAGE_BITMAP,
            0
        );
        assert!(cpu.features().thumb_block_recovery);

        // Two SRAM pages in different bitmap words: 1 KiB page 4 (0x0000_1000, word 0 bit 4)
        // and 1 KiB page 772 (0x000c_1000, word 12 bit 4), plus a high page >= 1 MiB (0x0010_0000).
        cpu.map_zeroed(0x0000_1000, 0x1000, 7).unwrap();
        cpu.map_zeroed(0x000c_1000, 0x1000, 7).unwrap();
        cpu.map_zeroed(0x0010_0000, 0x1000, 7).unwrap();

        // 0x0000_1000: ADDS R0, #1 (0x3001); B.W 0x000c_1000 (0xf0bf 0xbffd)
        cpu.write_memory(0x0000_1000, &[0x01, 0x30, 0xbf, 0xf0, 0xfd, 0xbf])
            .unwrap();
        // 0x000c_1000: ADDS R1, #1 (0x3101); B.W 0x0000_1000 (0xf73f 0xbffd)
        cpu.write_memory(0x000c_1000, &[0x01, 0x31, 0x3f, 0xf7, 0xfd, 0xbf])
            .unwrap();
        // 0x0010_0000: ADDS R0, #1 (0x3001); B 0x0010_0000 (0xe7fd)
        cpu.write_memory(0x0010_0000, &[0x01, 0x30, 0xfd, 0xe7])
            .unwrap();

        unsafe {
            cpu.translation_hooks(Some(TranslationHooks {
                classify: thumb_memory_execute,
                restart: thumb_restart,
                data: std::ptr::null_mut(),
            }))
            .unwrap();
            cpu.install_hook(Hook::Block {
                callback: stop_on_block,
                data: (&cpu as *const Core).cast_mut().cast(),
                range: HookRange::All,
            })
            .unwrap();
        }

        let accounting = cpu.thumb_recovery_accounting().unwrap();
        let accounting_ptr = accounting.as_ptr();
        unsafe {
            (*accounting_ptr).thumb_accounting.accounting.enabled = 4;
            (*accounting_ptr).thumb_accounting.accounting.budget = 8;
            (*accounting_ptr).thumb_accounting.thumb_page = u64::MAX;
            (*accounting_ptr).thumb_page_bitmap = [0; 16];
            (*accounting_ptr).thumb_page_bitmap[0] = 1u64 << 4;
            (*accounting_ptr).thumb_page_bitmap[12] = 1u64 << 4;
        }

        // Cross-page loop runs 4 blocks (8 instructions) with zero page mismatches.
        cpu.run(Run {
            begin: 0x0000_1001,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 2);
        assert_eq!(reg(&cpu, arm::CORE[1]), 2);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            0
        );
        let counters = cpu.exit_counters().unwrap();
        assert_eq!(counters["guard_page_mismatch_callbacks"], 0);
        assert_eq!(counters["guard_budget_callbacks"], 1);

        // Clearing word 12 bit 4 causes 1 KiB page 772 to miss after page 4 runs fast.
        unsafe {
            (*accounting_ptr).thumb_accounting.accounting.budget = 8;
            (*accounting_ptr).thumb_page_bitmap[12] = 0;
        }
        cpu.run(Run {
            begin: 0x0000_1001,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 3);
        assert_eq!(reg(&cpu, arm::CORE[1]), 2);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            6
        );
        let counters = cpu.exit_counters().unwrap();
        assert_eq!(counters["guard_page_mismatch_callbacks"], 1);

        // Addresses >= 0x100000 fall back to matching 1 KiB thumb_page.
        cpu.write_register(arm::CORE[0], &0u32.to_le_bytes())
            .unwrap();
        unsafe {
            (*accounting_ptr).thumb_page_bitmap = [0; 16];
            (*accounting_ptr).thumb_accounting.thumb_page = 0x0010_0000;
            (*accounting_ptr).thumb_accounting.accounting.budget = 4;
        }
        cpu.run(Run {
            begin: 0x0010_0001,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 2);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            0
        );
        let counters = cpu.exit_counters().unwrap();
        assert_eq!(counters["guard_page_mismatch_callbacks"], 1);
        assert_eq!(counters["guard_budget_callbacks"], 2);

        unsafe {
            (*accounting_ptr).thumb_accounting.thumb_page = 0x0010_0400;
            (*accounting_ptr).thumb_accounting.accounting.budget = 4;
        }
        cpu.run(Run {
            begin: 0x0010_0001,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            4
        );
        let counters = cpu.exit_counters().unwrap();
        assert_eq!(counters["guard_page_mismatch_callbacks"], 2);
    }

    #[test]
    fn thumb_page_bitmap_isolates_adjacent_1kib_subpages_within_4kib_page() {
        unsafe fn stop_on_block(_: Block, data: *mut c_void) {
            unsafe { &*data.cast::<Core>() }.stop().unwrap();
        }

        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.set_guard_diagnostics(true).unwrap();

        // One 4 KiB mapping containing two adjacent 1 KiB pages: 0x10000..0x10400
        // (page 64, word 1 bit 0) and 0x10400..0x10800 (page 65, word 1 bit 1).
        cpu.map_zeroed(0x0001_0000, 0x1000, 7).unwrap();

        // 0x10000: ADDS R0, #1 (0x3001); B 0x10400 (0xe1fd)
        cpu.write_memory(0x0001_0000, &[0x01, 0x30, 0xfd, 0xe1])
            .unwrap();
        // 0x10400: ADDS R1, #1 (0x3101); B 0x10000 (0xe5fd)
        cpu.write_memory(0x0001_0400, &[0x01, 0x31, 0xfd, 0xe5])
            .unwrap();

        unsafe {
            cpu.translation_hooks(Some(TranslationHooks {
                classify: thumb_memory_execute,
                restart: thumb_restart,
                data: std::ptr::null_mut(),
            }))
            .unwrap();
            cpu.install_hook(Hook::Block {
                callback: stop_on_block,
                data: (&cpu as *const Core).cast_mut().cast(),
                range: HookRange::All,
            })
            .unwrap();
        }

        let accounting = cpu.thumb_recovery_accounting().unwrap();
        let accounting_ptr = accounting.as_ptr();
        unsafe {
            (*accounting_ptr).thumb_accounting.accounting.enabled = 4;
            (*accounting_ptr).thumb_accounting.accounting.budget = 8;
            (*accounting_ptr).thumb_accounting.thumb_page = u64::MAX;
            (*accounting_ptr).thumb_page_bitmap = [0; 16];
            // Arm only 0x10000..0x10400 (page 64 = word 1 bit 0).
            (*accounting_ptr).thumb_page_bitmap[1] = 1u64 << 0;
        }

        cpu.run(Run {
            begin: 0x0001_0001,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 1);
        assert_eq!(reg(&cpu, arm::CORE[1]), 0);
        assert_eq!(reg(&cpu, Register::Pc), 0x0001_0400);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            6
        );
        let counters = cpu.exit_counters().unwrap();
        assert_eq!(counters["guard_page_mismatch_callbacks"], 1);

        // Now arm 0x10400..0x10800 (page 65 = word 1 bit 1) as well; both run fast.
        unsafe {
            (*accounting_ptr).thumb_page_bitmap[1] |= 1u64 << 1;
            (*accounting_ptr).thumb_accounting.accounting.budget = 4;
        }
        cpu.run(Run {
            begin: 0x0001_0401,
            until: None,
            watchdog_us: 0,
            instructions: None,
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 2);
        assert_eq!(reg(&cpu, arm::CORE[1]), 1);
        assert_eq!(
            unsafe { (*accounting_ptr).thumb_accounting.accounting.budget },
            0
        );
        let counters = cpu.exit_counters().unwrap();
        assert_eq!(counters["guard_page_mismatch_callbacks"], 1);
        assert_eq!(counters["guard_budget_callbacks"], 1);
    }

    #[test]
    fn shared_guest_clock_tick_drives_clocked_fast_mmio_reads() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        unsafe fn fallback_read(_: u64, _: u32, data: *mut c_void) -> u64 {
            let count = unsafe { &*data.cast::<AtomicUsize>() };
            count.fetch_add(1, Ordering::Relaxed);
            0xdead_beef
        }
        unsafe fn fallback_write(_: u64, _: u32, _: u64, _: *mut c_void) {}

        assert_eq!(approximate_guest_tick(), None);
        {
            let _outer = GuestClockTickScope::enter(Some(42));
            assert_eq!(approximate_guest_tick(), Some(42));
            {
                let _inner = GuestClockTickScope::enter(Some(99));
                assert_eq!(approximate_guest_tick(), Some(99));
            }
            assert_eq!(approximate_guest_tick(), Some(42));
        }
        assert_eq!(approximate_guest_tick(), None);

        let cpu = library().open(Model::CortexM4, 4 * 1024 * 1024).unwrap();
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        // LDR R0, [R1, #0]
        cpu.write_memory(0x1000, &[0x08, 0x68]).unwrap();
        cpu.write_register(arm::CORE[1], &0x4000_0000u32.to_le_bytes())
            .unwrap();

        let fallback_count = AtomicUsize::new(0);
        let fast = FastMmioRead::clocked_u32(
            0,
            Arc::new(|tick| Some(((tick as u32).wrapping_add(1000), tick + 1))),
        );
        fast.set_enabled(true);
        unsafe {
            cpu.map_mmio_fast(
                0x4000_0000,
                0x1000,
                Mmio {
                    read: fallback_read,
                    write: fallback_write,
                    data: (&fallback_count as *const AtomicUsize).cast_mut().cast(),
                },
                vec![fast],
            )
            .unwrap();
        }

        {
            let _scope = GuestClockTickScope::enter(Some(77));
            cpu.run(Run {
                begin: 0x1001,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            })
            .unwrap();
        }
        assert_eq!(reg(&cpu, arm::CORE[0]), 1077);
        assert_eq!(fallback_count.load(Ordering::Relaxed), 0);

        cpu.run(Run {
            begin: 0x1001,
            until: None,
            watchdog_us: 0,
            instructions: Some(1),
        })
        .unwrap();
        assert_eq!(reg(&cpu, arm::CORE[0]), 0xdead_beef);
        assert_eq!(fallback_count.load(Ordering::Relaxed), 1);
    }
}
