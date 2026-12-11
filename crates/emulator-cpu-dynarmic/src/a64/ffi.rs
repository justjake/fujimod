use std::ffi::c_void;

pub enum Raw {}

#[repr(C)]
pub struct Callbacks {
    pub data: *mut c_void,
    pub halt_word: *mut u32,
    pub read_pages: *mut *mut c_void,
    pub write_revision: *const u64,
    pub watch_revision: *const std::sync::atomic::AtomicU64,
    pub fetch: unsafe extern "C" fn(*mut c_void, u64, *mut u32) -> bool,
    pub read: unsafe extern "C" fn(*mut c_void, u64, u32, u64, u64, *mut [u64; 2]) -> bool,
    pub write: unsafe extern "C" fn(*mut c_void, u64, u32, u64, u64, *const [u64; 2]) -> bool,
    pub exclusive:
        unsafe extern "C" fn(*mut c_void, u64, u32, u64, u64, *mut [u64; 2], bool) -> u32,
    pub observe_write: unsafe extern "C" fn(*mut c_void, u64, u32),
}

pub const PROFILE_SAMPLES: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProfileBlock {
    pub address: u64,
    pub entries: u64,
    pub idle_instructions: u64,
    pub key_instructions: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProfileWatch {
    pub address: u64,
    pub entries: u64,
    pub registers: [[u64; 8]; PROFILE_SAMPLES],
}

pub const STOPPED: u32 = 0;
pub const SYSTEM: u32 = 1;
pub const WAIT_IRQ: u32 = 2;
pub const WAIT_EVENT: u32 = 3;
pub const SEND_EVENT: u32 = 4;
pub const SEND_LOCAL_EVENT: u32 = 5;
pub const FETCH_ABORT: u32 = 6;
pub const DATA_ABORT: u32 = 7;
pub const RECHECK_INTERRUPTS: u32 = 8;
pub const ASYNC_BOUNDARY: u32 = 9;
pub const CREDIT_BOUNDARY: u32 = 10;
pub const UNSUPPORTED: u32 = 11;
pub const POLL_BOUNDARY: u32 = 12;
pub const UNDEFINED: u32 = 13;
pub const SVC: u32 = 14;
pub const ASYNC_HALT_MASK: u32 = 0x0200_0000;
pub const EXCLUSIVE_FAILED: u32 = 1;
pub const EXCLUSIVE_ABORT: u32 = 2;

#[repr(C)]
#[derive(Default)]
pub struct Run {
    pub retired: u64,
    pub pc: u64,
    pub instruction: u32,
    pub reason: u32,
}

unsafe extern "C" {
    pub fn dynarmic_a64_create(callbacks: *const Callbacks) -> *mut Raw;
    pub fn dynarmic_a64_destroy(jit: *mut Raw);
    pub fn dynarmic_a64_profile_supported() -> bool;
    pub fn dynarmic_a64_profile_start(jit: *mut Raw, watched: *const u64, count: usize);
    pub fn dynarmic_a64_profile_phase(jit: *mut Raw, phase: u32);
    pub fn dynarmic_a64_profile_stop(jit: *mut Raw);
    pub fn dynarmic_a64_profile_block_count(jit: *const Raw) -> usize;
    pub fn dynarmic_a64_profile_blocks(
        jit: *const Raw,
        out: *mut ProfileBlock,
        capacity: usize,
    ) -> usize;
    pub fn dynarmic_a64_profile_watches(
        jit: *const Raw,
        out: *mut ProfileWatch,
        capacity: usize,
    ) -> usize;
    pub fn dynarmic_a64_run(jit: *mut Raw, budget: u64, fill_budget: bool, run: *mut Run);
    pub fn dynarmic_a64_local_instructions(jit: *mut Raw) -> u64;
    pub fn dynarmic_a64_run_local(jit: *mut Raw, maximum: u64) -> u64;
    pub fn dynarmic_a64_stop(jit: *mut Raw);
    pub fn dynarmic_a64_stop_for_poll(jit: *mut Raw);
    pub fn dynarmic_a64_clear_cache(jit: *mut Raw);
    pub fn dynarmic_a64_invalidate(jit: *mut Raw, address: u64, length: usize);

    pub fn dynarmic_a64_get_reg(jit: *const Raw, register: u32) -> u64;
    pub fn dynarmic_a64_set_reg(jit: *mut Raw, register: u32, value: u64) -> bool;
    pub fn dynarmic_a64_get_vector(jit: *const Raw, register: u32, value: *mut [u64; 2]);
    pub fn dynarmic_a64_set_vector(jit: *mut Raw, register: u32, value: *const [u64; 2]);
    pub fn dynarmic_a64_get_system(jit: *const Raw, encoding: u16, value: *mut u64) -> bool;
    pub fn dynarmic_a64_set_system(jit: *mut Raw, encoding: u16, value: u64) -> bool;
}
