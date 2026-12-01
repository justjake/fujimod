//! Minimal, version-pinned Unicorn 2.1.4 public C ABI. No Python binding handles.
//! Definitions checked against include/unicorn/{unicorn,arm}.h at tag 2.1.4.
use fujimod_emulator_cpu::BackingObserver;
use std::ffi::{c_char, c_int, c_void};

pub type Engine = *mut c_void;
pub type Context = *mut c_void;
pub type Error = c_int;
pub const FEATURE_PAUSE_ACCOUNTING_LAYOUT: u32 = 1 << 3;
pub const FEATURE_PARALLEL_TCG: u32 = 1 << 4;
pub const FEATURE_REPLACED_INSTRUCTIONS: u32 = 1 << 5;
pub const FEATURE_AARCH64_ACCOUNTING: u32 = 1 << 6;
pub const FEATURE_INLINE_INSTRUCTION_COUNTER: u32 = 1 << 7;
pub const FEATURE_INLINE_BLOCK_ACCOUNTING: u32 = 1 << 8;
pub const FEATURE_TLBI_OWNER: u32 = 1 << 9;
pub const FEATURE_THUMB_BLOCK_ACCOUNTING: u32 = 1 << 20;
pub const FEATURE_THUMB_BLOCK_RECOVERY: u32 = 1 << 21;
pub const FEATURE_WATCHED_STORE_COUNTERS: u32 = 1 << 22;
pub const FEATURE_GUARD_REFUSAL_COUNTERS: u32 = 1 << 23;
pub const FEATURE_NATIVE_RESTART_BOUNDARY: u32 = 1 << 24;
pub const FEATURE_THUMB_EXECUTE_END: u32 = 1 << 25;
pub const FEATURE_THUMB_IT_ACCOUNTING: u32 = 1 << 26;
pub const FEATURE_TRANSLATION_TIMING_COUNTERS: u32 = 1 << 27;
pub const FEATURE_M4_CLASSIFIER_HISTOGRAM: u32 = 1 << 28;
pub const FEATURE_TRANSLATION_REPEAT_DETAILS: u32 = 1 << 29;
pub const FEATURE_THUMB_PAGE_BITMAP: u32 = 1 << 30;
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TlbiEvent {
    pub owner: u64,
    pub sequence: u64,
    pub vttbr: u64,
    pub hcr: u64,
    pub cpsr: u32,
    pub scr: u32,
    pub nsacr: u32,
    pub actlr: u32,
    pub exception_level: u32,
    pub secure: u32,
    pub selector: u32,
    pub operand: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TlbiInfo {
    pub owner: u64,
    pub next_sequence: u64,
    pub pending: u32,
    pub poison: u32,
    pub front: TlbiEvent,
    pub failed: TlbiEvent,
}
pub const fn ctl(kind: u32, count: u32, direction: u32) -> u32 {
    kind | (count << 26) | (direction << 30)
}

#[repr(C)]
pub struct CpReg {
    pub cp: u32,
    pub is64: u32,
    pub sec: u32,
    pub crn: u32,
    pub crm: u32,
    pub opc1: u32,
    pub opc2: u32,
    pub val: u64,
}
#[repr(C)]
pub struct MemRegion {
    pub begin: u64,
    pub end: u64,
    pub perms: u32,
}

/// Acceleration exports added by the pinned Unicorn source build.
/// Missing exports require the explicit slow-Unicorn opt-in before loading.
pub struct Extensions {
    pub tlbi_attach: Option<unsafe extern "C" fn(Engine, u32, u64) -> Error>,
    pub tlbi_status: Option<unsafe extern "C" fn(Engine, u32, *mut TlbiInfo) -> Error>,
    pub tlbi_ack: Option<unsafe extern "C" fn(Engine, u32, u64, u64) -> Error>,
    pub replace_backing: Option<unsafe extern "C" fn(Engine, u64, u64, u32, *mut c_void) -> Error>,
    pub write_hook_pc_sync: Option<unsafe extern "C" fn(Engine, bool) -> Error>,
    pub page_hooks: Option<unsafe extern "C" fn(Engine, bool) -> Error>,
    pub observe_backings:
        Option<unsafe extern "C" fn(Engine, *const BackingObserver, usize) -> Error>,
    pub hook_watched: Option<unsafe extern "C" fn(Engine, usize, bool) -> Error>,
    pub watch: Option<unsafe extern "C" fn(Engine, u64, u64) -> Error>,
    pub insn_filter: Option<
        unsafe extern "C" fn(Engine, Option<InsnFilter>, Option<Restart>, *mut c_void) -> Error,
    >,
    pub retry_block: Option<unsafe extern "C" fn(Engine, u32) -> Error>,
    pub request_restart: Option<unsafe extern "C" fn(Engine) -> Error>,
    pub set_parallel_cpus: Option<unsafe extern "C" fn(Engine, bool) -> Error>,
    /// Test exit requests inline at block entry and after memory accesses.
    pub set_block_exits: Option<unsafe extern "C" fn(Engine, bool) -> Error>,
    pub set_entry_exits: Option<unsafe extern "C" fn(Engine, bool) -> Error>,
    /// Request a pause from another thread. The request survives into the
    /// next run and wakes a run that is already executing.
    pub request_pause: Option<unsafe extern "C" fn(Engine) -> Error>,
    pub set_instruction_counter: Option<unsafe extern "C" fn(Engine, bool) -> Error>,
    pub set_guard_diagnostics: Option<unsafe extern "C" fn(Engine, bool) -> Error>,
    pub add_restart_boundary: Option<unsafe extern "C" fn(Engine, *mut usize, u64, u64) -> Error>,
    /// Report a guest store that covered bytes a translation was made from,
    /// before that translation is retired (physical first byte, width).
    pub set_code_store:
        Option<unsafe extern "C" fn(Engine, Option<CodeStore>, *mut c_void) -> Error>,
    pub reset_instruction_counter: Option<unsafe extern "C" fn(Engine) -> Error>,
    pub instruction_counter: Option<unsafe extern "C" fn(Engine) -> u64>,
    // uc_embedder_features bits (0 without the export): 1 = block hook size bit 31
    // is the Thumb state while a translation filter is installed.
    // Bit 4: stoppable Thumb instruction entries with synchronized ITSTATE.
    // Bit 32: filter decision 3 replaces an ARM instruction with its code hook.
    // Bit 128: translated instruction entries are counted in CPU state.
    pub features: u32,
    // uc_embedder_accounting (features bit 2): the engine's accounting record.
    pub accounting: Option<unsafe extern "C" fn(Engine) -> *mut Accounting>,
    pub exit_counters: Option<unsafe extern "C" fn(Engine) -> *const u64>,
    pub translation_repeat_counters: Option<unsafe extern "C" fn(Engine, *mut usize) -> *const u64>,
    pub translation_generation_counters:
        Option<unsafe extern "C" fn(Engine, *mut usize) -> *const u64>,
}

impl Extensions {
    /// Direct native clients must acknowledge the same slow path as the
    /// Python selector.
    fn require_acceleration(&self) -> Result<(), String> {
        if self.features & FEATURE_PAUSE_ACCOUNTING_LAYOUT == 0 {
            return Err(
                "The Unicorn accounting ABI predates asynchronous pause support; rebuild the matching Unicorn library".into(),
            );
        }
        let missing: Vec<_> = [
            (
                self.write_hook_pc_sync.is_some(),
                "uc_embedder_set_write_hook_pc_sync",
            ),
            (self.page_hooks.is_some(), "uc_embedder_set_page_hooks"),
            (
                self.observe_backings.is_some(),
                "uc_embedder_observe_backings",
            ),
            (self.hook_watched.is_some(), "uc_embedder_set_hook_watched"),
            (self.watch.is_some(), "uc_embedder_watch"),
            (self.insn_filter.is_some(), "uc_embedder_set_insn_filter"),
            (self.retry_block.is_some(), "uc_embedder_retry_block"),
            (
                self.request_restart.is_some(),
                "uc_embedder_request_restart",
            ),
            (
                self.set_parallel_cpus.is_some() && self.features & FEATURE_PARALLEL_TCG != 0,
                "uc_embedder_set_parallel_cpus",
            ),
            (self.accounting.is_some(), "uc_embedder_accounting"),
            (
                self.set_block_exits.is_some(),
                "uc_embedder_set_block_exits",
            ),
            (
                self.set_entry_exits.is_some(),
                "uc_embedder_set_entry_exits",
            ),
            (self.request_pause.is_some(), "uc_emu_request_pause"),
            (
                self.set_instruction_counter.is_some()
                    && self.reset_instruction_counter.is_some()
                    && self.instruction_counter.is_some()
                    && self.features & FEATURE_INLINE_INSTRUCTION_COUNTER != 0,
                "uc_embedder_instruction_counter",
            ),
            (
                self.features & 3 == 3,
                "uc_embedder_features (Thumb block state and budgeted accounting)",
            ),
            (
                self.features & FEATURE_REPLACED_INSTRUCTIONS != 0,
                "uc_embedder_features (replaced ARM instructions)",
            ),
            (
                self.features & FEATURE_INLINE_BLOCK_ACCOUNTING != 0,
                "uc_embedder_features (translated block accounting)",
            ),
            (
                self.features & FEATURE_THUMB_PAGE_BITMAP != 0,
                "uc_embedder_features (Thumb proven-page bitmap)",
            ),
        ]
        .into_iter()
        .filter_map(|(present, name)| (!present).then_some(name))
        .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(format!(
            "The linked pinned Unicorn build is missing required embedder features: {}.",
            missing.join(", ")
        ))
    }
}
/// Unicorn's embedder budgeted block accounting record (uc_priv.h embedder_acct).
/// `enabled` selects exact ring accounting (1), coarse interactive accounting
/// without ring writes (2), or disabled accounting (0).
#[repr(C)]
pub struct Accounting {
    pub budget: i64,
    pub head: u64,
    pub ring: *mut u64,
    pub mask: u64,
    pub enabled: u64,
    pub pause_requested: *const u32,
}
/// Extended accounting layout, available only when
/// `FEATURE_THUMB_BLOCK_ACCOUNTING` is reported by the linked library.
#[repr(C)]
pub struct ThumbAccounting {
    pub accounting: Accounting,
    pub thumb_page: u64,
}
/// Recovery extension to the Thumb accounting layout. Read only when the
/// linked library reports `FEATURE_THUMB_BLOCK_RECOVERY` and
/// `FEATURE_THUMB_PAGE_BITMAP`.
#[repr(C)]
pub struct ThumbRecoveryAccounting {
    pub thumb_accounting: ThumbAccounting,
    pub last_block_start: u64,
    pub last_block_remaining_budget: i64,
    pub last_block_bytes: u32,
    pub last_block_icount: u32,
    pub thumb_page_bitmap: [u64; 16],
}
const _: () = {
    assert!(std::mem::size_of::<Accounting>() == 48);
    assert!(std::mem::offset_of!(Accounting, pause_requested) == 40);
    assert!(std::mem::size_of::<ThumbAccounting>() == 56);
    assert!(std::mem::offset_of!(ThumbAccounting, thumb_page) == 48);
    assert!(std::mem::size_of::<ThumbRecoveryAccounting>() == 208);
    assert!(std::mem::offset_of!(ThumbRecoveryAccounting, last_block_start) == 56);
    assert!(std::mem::offset_of!(ThumbRecoveryAccounting, last_block_remaining_budget) == 64);
    assert!(std::mem::offset_of!(ThumbRecoveryAccounting, last_block_bytes) == 72);
    assert!(std::mem::offset_of!(ThumbRecoveryAccounting, last_block_icount) == 76);
    assert!(std::mem::offset_of!(ThumbRecoveryAccounting, thumb_page_bitmap) == 80);
    assert!(
        std::mem::size_of::<ThumbRecoveryAccounting>()
            == std::mem::size_of::<fujimod_emulator_cpu::ThumbBlockRecoveryAccounting>()
    );
    assert!(
        std::mem::align_of::<ThumbRecoveryAccounting>()
            == std::mem::align_of::<fujimod_emulator_cpu::ThumbBlockRecoveryAccounting>()
    );
    assert!(
        std::mem::offset_of!(ThumbRecoveryAccounting, thumb_page_bitmap)
            == std::mem::offset_of!(
                fujimod_emulator_cpu::ThumbBlockRecoveryAccounting,
                thumb_page_bitmap
            )
    );
};
pub type InsnFilter = unsafe extern "C" fn(*mut c_void, u64, u32) -> c_int;
pub type Restart = unsafe extern "C" fn(*mut c_void, u64);
/// A guest store covered translated bytes: physical first byte and width.
pub type CodeSpan = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> bool;
pub type BackingStore = unsafe extern "C" fn(*mut c_void, *const u8, usize, bool);
pub type CodeStore = unsafe extern "C" fn(*mut c_void, u64, i32);
macro_rules! api {
    ($($field:ident : unsafe extern "C" fn($($args:tt)*) -> $result:ty),+ $(,)?) => {
        pub struct Api {
            $(pub $field: unsafe extern "C" fn($($args)*) -> $result,)+
            pub extensions: Extensions,
        }
        unsafe extern "C" { $(fn $field($($args)*) -> $result;)+ }
        impl Api {
            pub fn linked() -> Result<Self, String> {
                let api = Self { $($field,)+ extensions: linked::extensions() };
                api.extensions.require_acceleration()?;
                Ok(api)
            }
        }
    }
}
api! {
    uc_version: unsafe extern "C" fn(_: *mut u32, _: *mut u32) -> u32,
    uc_open: unsafe extern "C" fn(_: c_int, _: c_int, _: *mut Engine) -> Error,
    uc_close: unsafe extern "C" fn(_: Engine) -> Error,
    uc_strerror: unsafe extern "C" fn(_: Error) -> *const c_char,
    uc_ctl: unsafe extern "C" fn(_: Engine, _: u32,  ...) -> Error,
    uc_reg_read: unsafe extern "C" fn(_: Engine, _: c_int, _: *mut c_void) -> Error,
    uc_reg_write: unsafe extern "C" fn(_: Engine, _: c_int, _: *const c_void) -> Error,
    uc_reg_read2: unsafe extern "C" fn(_: Engine, _: c_int, _: *mut c_void, _: *mut usize) -> Error,
    uc_reg_write2: unsafe extern "C" fn(_: Engine, _: c_int, _: *const c_void, _: *mut usize) -> Error,
    uc_reg_read_batch2: unsafe extern "C" fn(_: Engine, _: *const c_int, _: *const *mut c_void, _: *mut usize, _: c_int) -> Error,
    uc_mem_read: unsafe extern "C" fn(_: Engine, _: u64, _: *mut c_void, _: u64) -> Error,
    uc_mem_write: unsafe extern "C" fn(_: Engine, _: u64, _: *const c_void, _: u64) -> Error,
    uc_vmem_translate: unsafe extern "C" fn(_: Engine, _: u64, _: u32, _: *mut u64) -> Error,
    uc_mem_map: unsafe extern "C" fn(_: Engine, _: u64, _: u64, _: u32) -> Error,
    uc_mem_map_ptr: unsafe extern "C" fn(_: Engine, _: u64, _: u64, _: u32, _: *mut c_void) -> Error,
    uc_mmio_map: unsafe extern "C" fn(_: Engine, _: u64, _: u64, _: *mut c_void, _: *mut c_void, _: *mut c_void, _: *mut c_void) -> Error,
    uc_mem_unmap: unsafe extern "C" fn(_: Engine, _: u64, _: u64) -> Error,
    uc_mem_protect: unsafe extern "C" fn(_: Engine, _: u64, _: u64, _: u32) -> Error,
    uc_mem_regions: unsafe extern "C" fn(_: Engine, _: *mut *mut MemRegion, _: *mut u32) -> Error,
    uc_free: unsafe extern "C" fn(_: *mut c_void) -> Error,
    uc_emu_start: unsafe extern "C" fn(_: Engine, _: u64, _: u64, _: u64, _: usize) -> Error,
    uc_emu_stop: unsafe extern "C" fn(_: Engine) -> Error,
    uc_hook_add: unsafe extern "C" fn(_: Engine, _: *mut usize, _: c_int, _: *mut c_void, _: *mut c_void, _: u64, _: u64,  ...) -> Error,
    uc_hook_del: unsafe extern "C" fn(_: Engine, _: usize) -> Error,
    uc_context_alloc: unsafe extern "C" fn(_: Engine, _: *mut Context) -> Error,
    uc_context_reg_read2: unsafe extern "C" fn(_: Context, _: c_int, _: *mut c_void, _: *mut usize) -> Error,
    uc_context_reg_write2: unsafe extern "C" fn(_: Context, _: c_int, _: *const c_void, _: *mut usize) -> Error,
    uc_context_save: unsafe extern "C" fn(_: Engine, _: Context) -> Error,
    uc_context_restore: unsafe extern "C" fn(_: Engine, _: Context) -> Error,
    uc_context_free: unsafe extern "C" fn(_: Context) -> Error,
}

/// The crate links the pinned Unicorn archive at build time; no runtime loader.
mod linked {
    use super::*;
    unsafe extern "C" {
        pub(crate) fn uc_embedder_invalidate_backing(
            engine: Engine,
            host: *const c_void,
            size: usize,
        ) -> Error;
        fn uc_embedder_tlbi_attach(engine: Engine, abi: u32, owner: u64) -> Error;
        fn uc_embedder_tlbi_status(engine: Engine, abi: u32, info: *mut TlbiInfo) -> Error;
        fn uc_embedder_tlbi_ack(engine: Engine, abi: u32, owner: u64, sequence: u64) -> Error;
        fn uc_embedder_replace_backing(
            engine: Engine,
            address: u64,
            size: u64,
            permissions: u32,
            backing: *mut c_void,
        ) -> Error;
        pub(crate) fn uc_embedder_watch_all_stores(engine: Engine, enabled: bool) -> Error;
        pub(crate) fn uc_embedder_retire_a64_replacement(engine: Engine, address: u64) -> Error;
        pub(crate) fn uc_embedder_set_a64_coarse_guard(engine: Engine, enabled: bool) -> Error;
        fn uc_embedder_set_write_hook_pc_sync(engine: Engine, enabled: bool) -> Error;
        fn uc_embedder_set_page_hooks(engine: Engine, enabled: bool) -> Error;
        fn uc_embedder_observe_backings(
            engine: Engine,
            ranges: *const BackingObserver,
            count: usize,
        ) -> Error;
        fn uc_embedder_set_hook_watched(engine: Engine, hook: usize, watched: bool) -> Error;
        fn uc_embedder_watch(engine: Engine, begin: u64, size: u64) -> Error;
        fn uc_embedder_set_insn_filter(
            engine: Engine,
            filter: Option<InsnFilter>,
            restart: Option<Restart>,
            data: *mut c_void,
        ) -> Error;
        fn uc_embedder_retry_block(engine: Engine, count: u32) -> Error;
        fn uc_embedder_request_restart(engine: Engine) -> Error;
        fn uc_embedder_set_parallel_cpus(engine: Engine, enabled: bool) -> Error;
        fn uc_embedder_set_block_exits(engine: Engine, enabled: bool) -> Error;
        fn uc_embedder_set_entry_exits(engine: Engine, enabled: bool) -> Error;
        fn uc_emu_request_pause(engine: Engine) -> Error;
        fn uc_embedder_set_instruction_counter(engine: Engine, enabled: bool) -> Error;
        fn uc_embedder_set_guard_diagnostics(engine: Engine, enabled: bool) -> Error;
        fn uc_embedder_add_restart_boundary(
            engine: Engine,
            hook: *mut usize,
            begin: u64,
            end: u64,
        ) -> Error;
        pub(crate) fn uc_embedder_set_a64_exclusive(
            engine: Engine,
            callback: Option<unsafe extern "C" fn(*mut c_void, u64, usize, u32) -> bool>,
            data: *mut c_void,
        ) -> Error;
        pub(crate) fn uc_embedder_set_code_tracking(
            engine: Engine,
            watched: Option<CodeSpan>,
            translated: Option<CodeSpan>,
            store: Option<BackingStore>,
            data: *mut c_void,
        ) -> Error;
        pub(crate) fn uc_embedder_sync_code_tracking(engine: Engine) -> Error;
        fn uc_embedder_set_code_store(
            engine: Engine,
            callback: Option<CodeStore>,
            user: *mut c_void,
        ) -> Error;
        fn uc_embedder_reset_instruction_counter(engine: Engine) -> Error;
        fn uc_embedder_instruction_counter(engine: Engine) -> u64;
        fn uc_embedder_accounting(engine: Engine) -> *mut Accounting;
        fn uc_embedder_exit_counters(engine: Engine) -> *const u64;
        fn uc_embedder_translation_repeat_counters(engine: Engine, count: *mut usize)
        -> *const u64;
        fn uc_embedder_translation_generation_counters(
            engine: Engine,
            count: *mut usize,
        ) -> *const u64;
        fn uc_embedder_features() -> u32;
    }
    pub fn extensions() -> Extensions {
        Extensions {
            tlbi_attach: Some(uc_embedder_tlbi_attach),
            tlbi_status: Some(uc_embedder_tlbi_status),
            tlbi_ack: Some(uc_embedder_tlbi_ack),
            replace_backing: Some(uc_embedder_replace_backing),
            write_hook_pc_sync: Some(uc_embedder_set_write_hook_pc_sync),
            page_hooks: Some(uc_embedder_set_page_hooks),
            observe_backings: Some(uc_embedder_observe_backings),
            hook_watched: Some(uc_embedder_set_hook_watched),
            watch: Some(uc_embedder_watch),
            insn_filter: Some(uc_embedder_set_insn_filter),
            retry_block: Some(uc_embedder_retry_block),
            request_restart: Some(uc_embedder_request_restart),
            set_parallel_cpus: Some(uc_embedder_set_parallel_cpus),
            set_block_exits: Some(uc_embedder_set_block_exits),
            set_entry_exits: Some(uc_embedder_set_entry_exits),
            request_pause: Some(uc_emu_request_pause),
            set_instruction_counter: Some(uc_embedder_set_instruction_counter),
            set_guard_diagnostics: Some(uc_embedder_set_guard_diagnostics),
            add_restart_boundary: Some(uc_embedder_add_restart_boundary),
            set_code_store: Some(uc_embedder_set_code_store),
            reset_instruction_counter: Some(uc_embedder_reset_instruction_counter),
            instruction_counter: Some(uc_embedder_instruction_counter),
            accounting: Some(uc_embedder_accounting),
            exit_counters: Some(uc_embedder_exit_counters),
            translation_repeat_counters: Some(uc_embedder_translation_repeat_counters),
            translation_generation_counters: Some(uc_embedder_translation_generation_counters),
            features: unsafe { uc_embedder_features() },
        }
    }
}

pub(super) use linked::{
    uc_embedder_invalidate_backing, uc_embedder_retire_a64_replacement,
    uc_embedder_set_a64_coarse_guard, uc_embedder_set_a64_exclusive, uc_embedder_set_code_tracking,
    uc_embedder_sync_code_tracking, uc_embedder_watch_all_stores,
};
