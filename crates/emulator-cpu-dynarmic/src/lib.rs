#![cfg(all(
    feature = "jit",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos")
))]

mod ffi;
mod loops;
mod mprofile;
mod status;

use fujimod_emulator_cpu::{
    code::{CodeTracker, Invalidations},
    memory::Backing,
    *,
};
use std::any::Any;
use std::cell::{Cell, RefCell, UnsafeCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Mapping {
    Backing {
        bytes: usize,
        permissions: u32,
        ptr: NonNull<u8>,
        canonical_base: u64,
    },
    Mmio {
        bytes: usize,
        callbacks: Mmio,
        project: Option<DeviceReadProjection>,
    },
}

extern "C" fn batch_instruction(word: u32) -> u32 {
    let body = word & 0x0fff_ffff;
    if matches!(word & !15, 0xf57ff040 | 0xf57ff050) {
        return 1;
    }
    if armv7a::data_cache_set_way(word) {
        return 4;
    }
    if word == 0xf10c_0080 {
        return 5;
    }
    if armv7a::mpidr_read(word) && word >> 28 != 15 {
        return 6;
    }
    if word >> 28 == 15
        || armv7a::framework_instruction(word)
        || armv7a::exclusive_instruction(word)
    {
        return 0;
    }
    if body & 0x0fff_0fff == 0x010f_0000 && (body >> 12) & 15 != 15 {
        return 1;
    }
    if matches!(
        body & 0x0ff0_03f0,
        0x06e0_0070 | 0x06f0_0070 | 0x06a0_0070 | 0x06b0_0070
    ) || matches!(
        body & 0x0fe0_00f0,
        0x0000_0090 | 0x0020_0090 | 0x0080_0090 | 0x00a0_0090 | 0x00c0_0090 | 0x00e0_0090
    ) || body & 0x0ff0_00f0 == 0x0060_0090
        || matches!(body & 0x0fe0_0070, 0x07e0_0050 | 0x07a0_0050 | 0x07c0_0010)
    {
        return 1;
    }
    let rn = (word >> 16) & 15;
    let rd = (word >> 12) & 15;
    let pre = body & (1 << 24) != 0;
    let writeback = body & (1 << 21) != 0;
    let unconditional = word >> 28 == 14;
    match (body >> 25) & 7 {
        5 => {
            if word >> 28 != 10 {
                1
            } else if body & 0x0180_0000 == 0x0080_0000 {
                7
            } else {
                0
            }
        }
        2 | 3 => {
            let register_shift = body & (1 << 25) != 0 && body & 16 != 0;
            if !writeback && !register_shift && (pre || (rn != 15 && rd != 15)) {
                2
            } else if unconditional
                && pre
                && writeback
                && !register_shift
                && rn != 15
                && rd != 15
                && rn != rd
            {
                3
            } else {
                0
            }
        }
        4 => {
            let registers = body & 0xffff;
            if unconditional
                && body & (1 << 22) == 0
                && rn != 15
                && registers != 0
                && (!writeback || registers & (1 << rn) == 0)
            {
                3
            } else {
                0
            }
        }
        0 | 1 => {
            if unconditional
                && body & 0x0e00_0090 == 0x0000_0090
                && body & 0x60 != 0
                && rn != 15
                && rd < 14
                && (pre || !writeback)
            {
                3
            } else if body & 0x0fbf_0fff == 0x010f_0000
                || body & 0x0fb0_fff0 == 0x0120_f000
                || body & 0x0fb0_f000 == 0x0320_f000
                || body & 0x0c10_f000 == 0x0010_f000
                || body & 0x0e00_0090 == 0x0000_0090
            {
                0
            } else {
                1
            }
        }
        _ => 0,
    }
}

struct FaultHook {
    id: usize,
    callback: unsafe fn(Fault, u64, i32, i64, *mut c_void) -> bool,
    data: *mut c_void,
}

#[derive(Clone, Copy)]
enum GuardedTransfer {
    Start {
        word: u32,
        base: u32,
    },
    Span {
        next: u32,
        remaining: usize,
        pointer: *mut u8,
        canonical: u64,
    },
}

#[derive(Clone, Copy)]
struct NativePage {
    generation: u64,
    page: u32,
    physical_page: u64,
    mapped_base: u64,
    mapping: Mapping,
    descriptors: [Option<(*const [u8; 4], u32)>; 2],
}

#[derive(Clone, Copy)]
struct PreparedMmio {
    callbacks: Mmio,
    offset: u64,
    project: Option<DeviceReadProjection>,
}

enum NativeAccess {
    Ram(*mut u8, u64),
    Mmio(PreparedMmio),
}

impl NativePage {
    fn prepare(self, offset: usize, len: usize, access: Access) -> Option<NativeAccess> {
        let physical = self.physical_page + offset as u64;
        let mapped_offset = usize::try_from(physical.checked_sub(self.mapped_base)?).ok()?;
        let end = mapped_offset.checked_add(len)?;
        match self.mapping {
            Mapping::Backing {
                bytes,
                permissions,
                ptr,
                canonical_base,
            } if end <= bytes => {
                let required = match access {
                    Access::Read => 1,
                    Access::Write => 2,
                    Access::Fetch => 4,
                };
                (permissions & required != 0).then(|| {
                    NativeAccess::Ram(
                        unsafe { ptr.as_ptr().add(mapped_offset) },
                        canonical_base + mapped_offset as u64,
                    )
                })
            }
            Mapping::Mmio {
                bytes,
                callbacks,
                project,
            } if access != Access::Fetch && end <= bytes => {
                Some(NativeAccess::Mmio(PreparedMmio {
                    callbacks,
                    offset: mapped_offset as u64,
                    project,
                }))
            }
            _ => None,
        }
    }
}

#[derive(Clone)]
struct BoardExclusive {
    monitors: exclusive::Shared,
    owner: exclusive::Owner,
}

struct NativeReadWindow {
    address: u32,
    generation: u64,
    descriptors: [Option<(*const [u8; 4], u32)>; 2],
    data: *mut c_void,
    entry_limit: u64,
    value: u64,
    window: ProjectedDeviceWindow,
    additional_reads: u64,
}

struct CoreShared {
    thumb_only: bool,
    thumb_observe_stores: Cell<bool>,
    thumb_native_store_guard: Cell<bool>,
    /// The JIT's shared store guard: raised by `store_gate`'s monitors while a
    /// reservation is live, so native stores reach the store hooks again.
    store_guard: std::sync::Arc<std::sync::atomic::AtomicU8>,
    store_gate: RefCell<Option<exclusive::Shared>>,
    thumb_transfer_rejected: Cell<bool>,
    #[cfg(test)]
    thumb_ram_store_callbacks: Cell<u64>,
    thumb_fast_reads: RefCell<HashMap<u64, Vec<FastMmioRead>>>,
    /// Device regions a Thumb batch serves without leaving translated code.
    inline_devices: RefCell<Vec<InlineDevice>>,
    parallel_ram: Cell<bool>,
    parallel_domain: RefCell<Option<exclusive::Shared>>,
    sole_code_translator: Cell<bool>,
    sole_window_processor: Cell<bool>,
    window_write_pages: RefCell<Option<Arc<BTreeSet<u64>>>>,
    guest_clock: Cell<Option<Clock>>,
    batch_entries: Cell<u64>,
    thumb_cpacr: Cell<u32>,
    thumb_stepping: Cell<bool>,
    exclusive: RefCell<Option<BoardExclusive>>,
    observe_exclusive_stores: Cell<bool>,
    #[cfg(test)]
    inlined_exclusives: Cell<u64>,
    mappings: RefCell<BTreeMap<u64, Mapping>>,
    code_tracker: CodeTracker,
    invalidations: RefCell<Invalidations>,
    seen_watch_revision: Cell<u64>,
    memory_flushes: Cell<u64>,
    selective_pages: Cell<u64>,
    compiled_words: RefCell<HashMap<usize, BTreeSet<u32>>>,
    compiled_descriptors: RefCell<HashMap<usize, BTreeSet<u32>>>,
    unreported_writes: Cell<bool>,
    thumb_code: RefCell<HashMap<u32, mprofile::CodePage>>,
    control_flushes: Cell<u64>,
    mmu_context: Cell<Option<ffi::DynarmicMemoryControl>>,
    contexts: RefCell<Vec<ffi::DynarmicMemoryControl>>,
    fault_hooks: RefCell<Vec<FaultHook>>,
    next_hook_id: Cell<usize>,
    observers: RefCell<Vec<(usize, Hook)>>,
    stopped: Cell<bool>,
    device_accessed: Cell<bool>,
    batching: Cell<bool>,
    read_anchor: Cell<Option<DeviceReadAnchor>>,
    projected_reads: Cell<u64>,
    native_base: Cell<u64>,
    native_budget: Cell<u64>,
    direct_read: UnsafeCell<ffi::DynarmicDirectRead>,
    #[cfg(test)]
    inline_device_reads: Cell<u64>,
    native_read_window: RefCell<Option<NativeReadWindow>>,
    replay_memory: Cell<Option<u32>>,
    /// The core's entry count while a Thumb device access is served inside
    /// a batch: the instructions before it, and itself.
    access_progress: Cell<Option<u64>>,
    /// A device access was served inside the batch, which stopped after it.
    served_in_batch: Cell<bool>,
    /// The board lowered the run's limit below the batch's end while an
    /// access was served in the batch.
    limit_lowered: Cell<bool>,
    replay_mmio: Cell<Option<PreparedMmio>>,
    replay_base: Cell<Option<(u32, u32)>>,
    transfer: Cell<Option<GuardedTransfer>>,
    native_generation: Cell<u64>,
    direct_pages: Cell<*mut *mut u8>,
    direct_code_watches: Cell<*mut *const u64>,
    touched_pages: RefCell<Vec<u32>>,

    native_pages: [Cell<Option<NativePage>>; 24],
    fault: RefCell<Option<ExecutionError>>,
    abort: Cell<Option<(u32, u32, Access)>>,
    inst: Cell<*mut ffi::DynarmicInstance>,
}

fn contains(range: HookRange, address: u64) -> bool {
    match range {
        HookRange::All => true,
        HookRange::Inclusive { begin, end } => (begin..=end).contains(&address),
    }
}

impl CoreShared {
    /// Whether a store must reach the store hooks: every store while a hook
    /// observes them all, or any store while the shared guard is raised.
    fn stores_observed(&self) -> bool {
        self.thumb_observe_stores.get()
            || self.store_guard.load(std::sync::atomic::Ordering::Acquire) != 0
    }

    /// Before a run: observe every store for ungated write hooks; with a
    /// gate, run stores natively unless a reservation is live.
    fn settle_store_observation(&self, write_hooks: bool) -> Result<bool, String> {
        let gate = self.store_gate.borrow();
        let observe_all = write_hooks && gate.is_none();
        match &*gate {
            Some(domain) if write_hooks => {
                domain
                    .lock()
                    .map_err(|_| "exclusive monitors poisoned")?
                    .settle_store_guard(&self.store_guard);
            }
            _ => self
                .store_guard
                .store(0, std::sync::atomic::Ordering::SeqCst),
        }
        Ok(observe_all)
    }

    fn refresh_exclusive_stores(&self) -> Result<(), String> {
        let context = self.exclusive.borrow();
        let observing = match &*context {
            Some(context) => context
                .monitors
                .lock()
                .map_err(|_| "exclusive monitors poisoned")?
                .active(),
            None => false,
        };
        if self.observe_exclusive_stores.replace(observing) != observing {
            unsafe { ffi::dynarmic_observe_stores(self.inst.get(), observing) };
        }
        Ok(())
    }

    unsafe fn load_ram(&self, pointer: *mut u8, out: &mut [u8]) {
        if self.parallel_ram.get() {
            unsafe { memory::read_shared(pointer, out) };
        } else {
            unsafe { std::ptr::copy_nonoverlapping(pointer, out.as_mut_ptr(), out.len()) };
        }
    }

    fn load_ram_word(&self, pointer: *const [u8; 4]) -> [u8; 4] {
        let mut bytes = [0; 4];
        unsafe { self.load_ram(pointer.cast_mut().cast(), &mut bytes) };
        bytes
    }

    unsafe fn store_ram(&self, pointer: *mut u8, bytes: &[u8], tracked: bool) {
        if self.parallel_ram.get() {
            unsafe { memory::write_shared(pointer, bytes) };
            self.code_tracker.note_possible_write(pointer, bytes.len());
        } else {
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len()) };
            if tracked {
                unsafe { self.code_tracker.note_write(pointer, bytes.len()) };
            }
        }
    }

    fn note_guest_store(&self, canonical: u64, size: usize) {
        if let Some(domain) = self.parallel_domain.borrow().as_ref() {
            if self.outside_write_watches(canonical, size) {
                return;
            }
            let result = domain
                .lock()
                .map_err(|_| "exclusive monitors poisoned".to_string())
                .and_then(|mut monitor| monitor.written(Some((canonical, size))));
            if let Err(error) = result {
                self.fail(Fault::WriteProtected, error);
            }
            return;
        }
        if !self.observe_exclusive_stores.get() {
            return;
        }
        let context = self.exclusive.borrow();
        let Some(context) = context.as_ref() else {
            return;
        };
        let result = context
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned".to_string())
            .and_then(|mut monitors| monitors.written(Some((canonical, size))));
        if let Err(error) = result {
            self.fail(Fault::WriteProtected, error);
        }
    }

    fn observe_memory(&self, access: Access, addr: u32, size: i32, value: i64) {
        if self.thumb_only
            && access == Access::Write
            && self.store_gate.borrow().is_some()
            && !self.stores_observed()
        {
            return;
        }
        type Observer = (unsafe fn(Access, u64, i32, i64, *mut c_void), *mut c_void);
        // A callback may install or remove hooks, so collect the matching
        // observers before calling any. Every store takes this path: keep the
        // usual few on the stack.
        let mut inline: [Option<Observer>; 4] = [None; 4];
        let mut more = Vec::new();
        for (index, observer) in self
            .observers
            .borrow()
            .iter()
            .filter_map(|&(_, hook)| match hook {
                Hook::Memory {
                    callback,
                    data,
                    range,
                    read,
                    write,
                } if ((access == Access::Write && write) || (access == Access::Read && read))
                    && contains(range, addr.into()) =>
                {
                    Some((callback, data))
                }
                _ => None,
            })
            .enumerate()
        {
            match inline.get_mut(index) {
                Some(slot) => *slot = Some(observer),
                None => more.push(observer),
            }
        }
        for (callback, data) in inline.into_iter().flatten().chain(more) {
            unsafe { callback(access, addr.into(), size, value, data) };
        }
    }

    fn observe_instruction(&self, pc: u32, bytes: u32) {
        let single = {
            let hooks = self.observers.borrow();
            match hooks.as_slice() {
                [] => return,
                [(_, hook)] => Some(*hook),
                _ => None,
            }
        };
        let invoke = |hook| {
            if let Hook::Instruction {
                callback,
                data,
                range,
            } = hook
                && contains(range, pc.into())
            {
                unsafe { callback(pc.into(), bytes, data) };
            }
        };
        if let Some(hook) = single {
            invoke(hook);
        } else {
            let hooks = self.observers.borrow().clone();
            for (_, hook) in hooks {
                invoke(hook);
                if self.stopped.get() {
                    break;
                }
            }
        }
    }

    fn mapping(&self, address: u64, bytes: usize) -> Option<(Mapping, usize)> {
        let mappings = self.mappings.borrow();
        let (&base, &mapping) = mappings.range(..=address).next_back()?;
        let size = match mapping {
            Mapping::Backing { bytes, .. } | Mapping::Mmio { bytes, .. } => bytes,
        };
        let offset = usize::try_from(address - base).ok()?;
        (offset.checked_add(bytes)? <= size).then_some((mapping, offset))
    }

    fn translate(&self, address: u32, access: Access) -> Result<u64, String> {
        self.walk(address, access)?
            .map_err(|status| format!("ARMv7 page fault at {address:#010x} (status {status:#04x})"))
    }

    fn walk(&self, address: u32, access: Access) -> Result<Result<u64, u32>, String> {
        self.walk_descriptors(address, access, |_, _| {})
    }

    fn walk_descriptors(
        &self,
        address: u32,
        access: Access,
        mut descriptor: impl FnMut(*const [u8; 4], u32),
    ) -> Result<Result<u64, u32>, String> {
        let inst = self.inst.get();
        let mut control = ffi::DynarmicMemoryControl::default();
        unsafe { ffi::dynarmic_memory_control(inst, &mut control) };
        let ffi::DynarmicMemoryControl {
            sctlr,
            ttbr0,
            ttbr1,
            ttbcr,
            dacr,
            fcseidr,
            cpsr,
        } = control;
        if sctlr & 1 == 0 {
            return Ok(Ok(address.into()));
        }
        let cp15 = |crn, crm, opc2| {
            Ok(match (crn, crm, opc2) {
                (1, 0, 0) => sctlr,
                (2, 0, 0) => ttbr0,
                (2, 0, 1) => ttbr1,
                (2, 0, 2) => ttbcr,
                (3, 0, 0) => dacr,
                (13, 0, 0) => fcseidr,
                _ => return Err("Dynarmic MMU control selection is unavailable".into()),
            })
        };
        let mmu = armv7a::mmu::Mmu::read(cp15, cpsr)?;
        mmu.translate(address, access, mmu.user, |physical| {
            let Some((Mapping::Backing { ptr, .. }, offset)) = self.mapping(physical.into(), 4)
            else {
                return Err(format!(
                    "Dynarmic page table outside RAM at {physical:#010x}"
                ));
            };
            let pointer = unsafe { ptr.as_ptr().add(offset).cast::<[u8; 4]>() };
            let value = u32::from_le_bytes(self.load_ram_word(pointer));
            descriptor(pointer, value);
            Ok(value)
        })
    }

    fn fetch(&self, address: u32) -> Result<Result<u32, u32>, String> {
        self.fetch_code(address, false)
    }

    fn watch_code_backing(&self, pointer: *const u8) {
        let bytes = self.load_ram_word(pointer.cast());
        let Some(revision) = self.code_tracker.watch_bytes(pointer, &bytes) else {
            return;
        };
        // Leave a peer's unseen registration pending for the next entry even
        // when this translation's registration followed it.
        if self.seen_watch_revision.get().wrapping_add(1) == revision {
            self.seen_watch_revision.set(revision);
        }
        let page = pointer.addr() & !4095;
        for slot in self.touched_pages.borrow().iter().copied() {
            if self.inline_page(slot << 12).addr() & !4095 == page {
                self.clear_inline_page(slot);
            }
        }
    }

    fn before_run(&self, inline_allowed: bool) {
        let revision = self.code_tracker.watch_revision();
        if self.seen_watch_revision.replace(revision) != revision || !inline_allowed {
            self.clear_inline_pages();
        }
    }

    fn refresh_write_watches(&self) -> Result<bool, String> {
        let domain = self.parallel_domain.borrow();
        let Some(domain) = domain.as_ref() else {
            return Ok(false);
        };
        let next = domain
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .start_unwatched_stores()?;
        let mut cached = self.window_write_pages.borrow_mut();
        let same = match (&*cached, &next) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.clear_inline_pages();
            *cached = next;
        }
        // With peers running, the native guard keeps stores on the tracked
        // path. The watch set still lets that path avoid the reservation lock.
        Ok(cached.is_some()
            && (self.sole_code_translator.get() || self.sole_window_processor.get()))
    }

    fn mapping_changed(&self) {
        self.clear_inline_pages();
        self.compiled_words.borrow_mut().clear();
        self.compiled_descriptors.borrow_mut().clear();
        self.thumb_code.borrow_mut().clear();
        unsafe { ffi::dynarmic_clear_cache(self.inst.get()) };
    }

    fn flush_changed_code(&self, read_context: bool) {
        let mut recycle_contexts = false;
        if read_context {
            let mut control = ffi::DynarmicMemoryControl::default();
            unsafe { ffi::dynarmic_memory_control(self.inst.get(), &mut control) };
            // Key the native translations by the inputs the short-descriptor
            // walker uses. Guest reads still see unmodified CP15 registers.
            control.cpsr = u32::from(control.cpsr & 31 == 0x10);
            control.sctlr &= (1 << 29) | (1 << 25) | (1 << 23) | 1;
            control.ttbcr &= (1 << 31) | (1 << 5) | (1 << 4) | 7;
            let split = control.ttbcr & 7;
            control.ttbr0 &= u32::MAX << (14 - split);
            control.ttbr1 &= 0xffff_c000;
            control.fcseidr &= 0xfe00_0000;
            if split == 0 {
                control.ttbr1 = 0;
                control.ttbcr &= !(1 << 5);
            }
            if control.sctlr & 1 == 0 {
                control = ffi::DynarmicMemoryControl {
                    cpsr: control.cpsr,
                    ..Default::default()
                };
            }
            if self.mmu_context.replace(Some(control)) != Some(control) {
                self.clear_inline_pages();
                self.control_flushes.set(self.control_flushes.get() + 1);
                if cfg!(target_arch = "aarch64") {
                    let mut contexts = self.contexts.borrow_mut();
                    let position =
                        contexts
                            .iter()
                            .position(|c| *c == control)
                            .unwrap_or_else(|| {
                                if contexts.len() == 32 {
                                    contexts.clear();
                                    recycle_contexts = true;
                                }
                                let id = contexts.len();
                                contexts.push(control);
                                id
                            });
                    unsafe {
                        ffi::dynarmic_set_translation_context(self.inst.get(), position as u32)
                    };
                } else {
                    recycle_contexts = true;
                }
            }
        }
        let mut words = BTreeSet::new();
        let mut pages = BTreeSet::new();
        let invalidated = {
            let mut compiled = self.compiled_words.borrow_mut();
            let mut descriptors = self.compiled_descriptors.borrow_mut();
            self.invalidations.borrow_mut().drain(|word| {
                if let Some(targets) = compiled.remove(&word) {
                    words.extend(targets);
                }
                if let Some(targets) = descriptors.remove(&word) {
                    pages.extend(targets);
                }
            })
        };
        if invalidated.is_some() {
            self.memory_flushes.set(self.memory_flushes.get() + 1);
            self.clear_inline_pages();
        }
        if recycle_contexts || invalidated == Some(false) {
            self.mapping_changed();
        } else if invalidated == Some(true) {
            self.selective_pages
                .set(self.selective_pages.get() + pages.len() as u64);
            for word in words {
                if !pages.contains(&(word & !4095)) {
                    unsafe { ffi::dynarmic_invalidate_cache(self.inst.get(), word, 4) };
                }
            }
            for page in pages {
                unsafe { ffi::dynarmic_invalidate_cache(self.inst.get(), page, 4096) };
            }
        }
    }

    fn watch_compiled_descriptor(&self, pointer: *const [u8; 4], address: u32) {
        self.watch_code_backing(pointer.cast());
        self.compiled_descriptors
            .borrow_mut()
            .entry(pointer.addr() & !3)
            .or_default()
            .insert(address & !4095);
    }

    fn watch_compiled_word(&self, pointer: *const u8, address: u32) {
        if self.unreported_writes.get() {
            self.watch_thumb_code(address, pointer);
        }
        self.watch_code_backing(pointer);
        self.compiled_words
            .borrow_mut()
            .entry(pointer.addr() & !3)
            .or_default()
            .insert(address);
    }

    fn fetch_code(&self, address: u32, compiled: bool) -> Result<Result<u32, u32>, String> {
        if compiled
            && self.batching.get()
            && let Some((page, NativeAccess::Ram(pointer, _))) =
                self.native_page(address, 4, Access::Fetch)
        {
            for (descriptor, _) in page.descriptors.into_iter().flatten() {
                self.watch_compiled_descriptor(descriptor, address);
            }
            self.watch_compiled_word(pointer, address);
            return Ok(Ok(u32::from_le_bytes(self.load_ram_word(pointer.cast()))));
        }
        let physical = match self.walk_descriptors(address, Access::Fetch, |p, _| {
            if compiled {
                self.watch_compiled_descriptor(p, address);
            }
        })? {
            Ok(physical) => physical,
            Err(status) => return Ok(Err(status)),
        };
        let Some((
            Mapping::Backing {
                ptr, permissions, ..
            },
            offset,
        )) = self.mapping(physical, 4)
        else {
            return Err(format!(
                "Dynarmic instruction fetch outside RAM at {address:#010x}"
            ));
        };
        if permissions & 4 == 0 {
            return Err(format!(
                "Dynarmic instruction fetch denied at {address:#010x}"
            ));
        }
        let pointer = unsafe { ptr.as_ptr().add(offset) };
        if compiled {
            self.watch_compiled_word(pointer, address);
        }
        let bytes = self.load_ram_word(pointer.cast());
        Ok(Ok(u32::from_le_bytes(bytes)))
    }

    fn fail(&self, fault: Fault, message: String) {
        let mut pending = self.fault.borrow_mut();
        if pending.is_none() {
            *pending = Some(ExecutionError::Memory { fault, message });
        }
        unsafe { ffi::dynarmic_abort_access(self.inst.get()) };
    }

    fn walk_for_guest(&self, address: u32, access: Access, protected: Fault) -> Option<u64> {
        match self.walk(address, access) {
            Ok(Ok(physical)) => Some(physical),
            Ok(Err(status)) => {
                self.abort.set(Some((address, status, access)));
                unsafe { ffi::dynarmic_abort_access(self.inst.get()) };
                None
            }
            Err(message) => {
                self.fail(protected, message);
                None
            }
        }
    }

    fn cross_page_ram(
        &self,
        address: u32,
        size: usize,
        split: usize,
        access: Access,
        protected: Fault,
        output: Option<u64>,
    ) -> u64 {
        let pieces = [
            (address, split),
            (address.wrapping_add(split as u32), size - split),
        ];
        let mut addresses = [(std::ptr::null_mut(), 0); 2];
        let needed = if output.is_some() { 2 } else { 1 };
        for (index, &(virtual_address, count)) in pieces.iter().enumerate() {
            let Some(physical) = self.walk_for_guest(virtual_address, access, protected) else {
                return 0;
            };
            let Some((Mapping::Backing { ptr, permissions, canonical_base, .. }, offset)) = self
                .mapping(physical, count)
                .filter(|(mapping, _)| matches!(mapping, Mapping::Backing { permissions, .. } if permissions & needed != 0))
            else {
                self.fail(protected, format!("Dynarmic cross-page {access:?} requires RAM at {virtual_address:#010x}"));
                return 0;
            };
            debug_assert!(permissions & needed != 0);
            addresses[index] = (
                unsafe { ptr.as_ptr().add(offset) },
                canonical_base + offset as u64,
            );
        }
        let mut bytes = output.unwrap_or(0).to_le_bytes();
        let (first, second) = bytes.split_at_mut(split);
        for ((&(virtual_address, count), (pointer, canonical)), piece) in
            pieces.iter().zip(addresses).zip([first, second])
        {
            let mut value = [0; 8];
            value[..count].copy_from_slice(&piece[..count]);
            self.observe_memory(
                access,
                virtual_address,
                count as i32,
                i64::from_le_bytes(value),
            );
            if output.is_some() {
                unsafe { self.store_ram(pointer, piece, true) };
                self.note_guest_store(canonical, count);
            } else {
                unsafe { self.load_ram(pointer, piece) };
            }
        }
        u64::from_le_bytes(bytes)
    }

    fn inline_page(&self, address: u32) -> *mut u8 {
        unsafe { self.direct_pages.get().add((address >> 12) as usize).read() }
    }

    fn clear_inline_page(&self, page: u32) {
        unsafe {
            self.direct_pages
                .get()
                .add(page as usize)
                .write(std::ptr::null_mut())
        }
    }

    fn clear_inline_pages(&self) {
        self.native_generation
            .set(self.native_generation.get().wrapping_add(1));
        for page in self.touched_pages.borrow_mut().drain(..) {
            self.clear_inline_page(page);
        }
    }

    fn install_inline_page(&self, address: u32, pointer: *mut u8, access: Access) {
        if !self.inline_page(address).is_null() {
            return;
        }
        let Ok(Ok(physical)) = self.walk_descriptors(address, Access::Read, |p, _| {
            self.watch_code_backing(p.cast())
        }) else {
            return;
        };
        let Some((
            Mapping::Backing {
                ptr,
                permissions,
                canonical_base,
                ..
            },
            offset,
        )) = self.mapping(physical & !4095, 4096)
        else {
            return;
        };
        let within = (address & 4095) as usize;
        let backing_page = unsafe { ptr.as_ptr().add(offset) };
        let watches = self.direct_code_watches.get();
        let pointer_mask = if watches.is_null() { 1 } else { 3 };
        if permissions & 1 == 0
            || backing_page.addr() & pointer_mask != 0
            || unsafe { backing_page.add(within) } != pointer
        {
            return;
        }
        let write_allowed = permissions & 2 != 0
            && !self.thumb_observe_stores.get()
            && self.inline_writes_allowed(backing_page, canonical_base + offset as u64)
            && (access == Access::Write
                || self.walk(address, Access::Write).ok().and_then(Result::ok) == Some(physical));
        let page = address >> 12;
        let slot = unsafe { self.direct_pages.get().add(page as usize) };
        let tag = if !write_allowed {
            1
        } else if let Some(words) = self.code_tracker.watched_words(pointer) {
            if self.sole_code_translator.get() && !watches.is_null() {
                // No peer can add code watches during native execution.
                // Keep this page read-only for whole-transfer preflight.
                unsafe { watches.add(page as usize).write(words.as_ptr().cast()) };
                3
            } else {
                1
            }
        } else {
            0
        };
        let tagged = backing_page.map_addr(|p| p | tag);
        unsafe { slot.write(tagged) };
        self.touched_pages.borrow_mut().push(page);
    }

    fn inline_writes_allowed(&self, backing_page: *mut u8, canonical: u64) -> bool {
        !self.parallel_ram.get()
            || (backing_page.addr().is_multiple_of(4096)
                && self.outside_write_watches(canonical, 4096))
    }

    fn outside_write_watches(&self, canonical: u64, size: usize) -> bool {
        let Some(end) = canonical
            .checked_add(size as u64)
            .filter(|&end| end > canonical)
        else {
            return false;
        };
        let mask = !(exclusive::WRITE_WATCH_PAGE - 1);
        let first = canonical & mask;
        let last = (end - 1) & mask;
        self.window_write_pages
            .borrow()
            .as_ref()
            .is_some_and(|pages| {
                if first == last {
                    !pages.contains(&first)
                } else {
                    pages.range(first..=last).next().is_none()
                }
            })
    }

    fn write_transfer(word: u32) -> bool {
        if (word >> 25) & 7 <= 1 && word & 0x0e10_00f0 == 0x0000_00d0 {
            return false;
        }
        word & (1 << 20) == 0
    }

    fn guarded_span(&self, word: u32, base: u32) -> (u32, u32) {
        let major = (word >> 25) & 7;
        let before = word & (1 << 24) != 0;
        let up = word & (1 << 23) != 0;
        if major == 4 {
            let len = 4 * (word & 0xffff).count_ones();
            let start = if up {
                base.wrapping_add(4 * u32::from(before))
            } else {
                base.wrapping_sub(len - 4 * u32::from(!before))
            };
            return (start, len);
        }
        let extra = major <= 1;
        let len = if extra {
            if word & 0x0e10_00d0 == 0x0000_00d0 {
                8
            } else if word & 0x60 == 0x40 {
                1
            } else {
                2
            }
        } else if word & (1 << 22) != 0 {
            1
        } else {
            4
        };
        if !before {
            return (base, len);
        }
        let immediate = if extra {
            word & (1 << 22) != 0
        } else {
            word & (1 << 25) == 0
        };
        let offset = if immediate {
            if extra {
                ((word >> 4) & 0xf0) | (word & 15)
            } else {
                word & 4095
            }
        } else {
            let raw = unsafe { ffi::dynarmic_get_reg(self.inst.get(), word & 15) };
            if extra {
                raw
            } else {
                let count = (word >> 7) & 31;
                match (word >> 5) & 3 {
                    0 => raw << count,
                    1 => {
                        if count != 0 {
                            raw >> count
                        } else {
                            0
                        }
                    }
                    2 => ((raw as i32) >> if count == 0 { 31 } else { count }) as u32,
                    _ if count != 0 => raw.rotate_right(count),
                    _ => {
                        let flags = unsafe { ffi::dynarmic_get_cpsr(self.inst.get()) };
                        (raw >> 1) | ((flags & (1 << 29)) << 2)
                    }
                }
            }
        };
        (
            if up {
                base.wrapping_add(offset)
            } else {
                base.wrapping_sub(offset)
            },
            len,
        )
    }

    fn native_access(&self, address: u32, len: usize, access: Access) -> Option<NativeAccess> {
        self.native_page(address, len, access)
            .map(|(_, prepared)| prepared)
    }

    fn tracked_thumb_store_span(&self, start: u32, len: usize) -> Option<GuardedTransfer> {
        let (page, NativeAccess::Ram(pointer, canonical)) =
            self.native_page(start, len, Access::Write)?
        else {
            return None;
        };
        let end = page.physical_page + u64::from(start & 4095) + len as u64;
        // A later mapping can shadow part of a RAM page. The entire
        // transfer must use this backing, even if its first word does.
        if self
            .mappings
            .borrow()
            .range((
                std::ops::Bound::Excluded(page.mapped_base),
                std::ops::Bound::Excluded(end),
            ))
            .next()
            .is_some()
            || self.code_tracker.overlaps(pointer, len)
        {
            return None;
        }
        Some(GuardedTransfer::Span {
            next: start,
            remaining: len,
            pointer,
            canonical,
        })
    }

    #[inline]
    fn native_page(
        &self,
        address: u32,
        len: usize,
        access: Access,
    ) -> Option<(NativePage, NativeAccess)> {
        let page = address >> 12;
        let offset = (address & 4095) as usize;
        if len > 4096 - offset {
            return None;
        }
        let generation = self.native_generation.get();
        let group = match access {
            Access::Read => 0,
            Access::Write => 8,
            Access::Fetch => 16,
        };
        let slot = &self.native_pages[group + (page as usize & 7)];
        if let Some(cached) = slot.get()
            && cached.generation == generation
            && cached.page == page
            && cached
                .descriptors
                .into_iter()
                .flatten()
                .all(|(pointer, value)| u32::from_le_bytes(self.load_ram_word(pointer)) == value)
            && let Some(prepared) = cached.prepare(offset, len, access)
        {
            return Some((cached, prepared));
        }
        let mut descriptors = [None; 2];
        let mut n = 0;
        let physical = self
            .walk_descriptors(address, access, |ptr, value| {
                descriptors[n] = Some((ptr, value));
                n += 1;
            })
            .ok()?
            .ok()?;
        let (mapping, mapped_offset) = self.mapping(physical, len)?;
        let cached = NativePage {
            generation,
            page,
            physical_page: physical.checked_sub(offset as u64)?,
            mapped_base: physical - mapped_offset as u64,
            mapping,
            descriptors,
        };
        let prepared = cached.prepare(offset, len, access)?;
        slot.set(Some(cached));
        Some((cached, prepared))
    }

    fn fetch_with_cached_page(&self, address: u32) -> Result<Result<u32, u32>, String> {
        if let Some(NativeAccess::Ram(pointer, _)) = self.native_access(address, 4, Access::Fetch) {
            Ok(Ok(u32::from_le_bytes(self.load_ram_word(pointer.cast()))))
        } else {
            self.fetch(address)
        }
    }

    fn access(&self, address: u32, size: usize, output: Option<u64>) -> u64 {
        self.access_at(address, size, output, None)
    }

    #[inline]
    fn repeat_projected_read(&self, address: u32, elapsed: u64) -> Option<u32> {
        let mut window = self.native_read_window.borrow_mut();
        let cached = window.as_mut()?;
        if cached.address != address
            || cached.generation != self.native_generation.get()
            || self.transfer.get().is_some()
            || !cached
                .descriptors
                .iter()
                .flatten()
                .all(|&(pointer, value)| u32::from_le_bytes(self.load_ram_word(pointer)) == value)
        {
            return None;
        }
        let anchor = self.read_anchor.get()?;
        let relative = self
            .native_base
            .get()
            .checked_add(elapsed)?
            .checked_sub(anchor.entries)?;
        if relative >= cached.entry_limit {
            return None;
        }
        let value = match cached.window.countdown_expiry {
            Some(expiry) => (expiry - anchor.clock.after(relative).ok()?.now - 1) as u32,
            None => cached.value as u32,
        };
        cached.additional_reads += 1;
        self.projected_reads.set(self.projected_reads.get() + 1);
        Some(value)
    }

    fn direct_read_cache(
        &self,
        address: u32,
        anchor: DeviceReadAnchor,
        page: NativePage,
        value: u64,
        countdown_expiry: Option<u64>,
        entry_limit: u64,
    ) -> Option<ffi::DynarmicDirectRead> {
        let origin = self
            .native_base
            .get()
            .checked_add(self.native_budget.get())?
            .checked_sub(anchor.entries)?;
        let (value, denominator, numerator, scaled_origin) = match countdown_expiry {
            Some(expiry) => {
                let (numerator, denominator) = anchor.clock.ratio.parts();
                let scaled_origin = origin
                    .checked_mul(denominator)?
                    .checked_add(anchor.clock.phase)?;
                let initial_value = expiry.checked_sub(anchor.clock.now)?.checked_sub(1)?;
                (initial_value, denominator, numerator, scaled_origin)
            }
            None => (value, 0, 0, 0),
        };
        static UNCHANGED_DESCRIPTOR: u32 = 0;
        let inactive = (&raw const UNCHANGED_DESCRIPTOR).cast();
        let [
            (first_descriptor, first_value),
            (second_descriptor, second_value),
        ] = page
            .descriptors
            .map(|descriptor| descriptor.unwrap_or((inactive, 0)));
        Some(ffi::DynarmicDirectRead {
            remaining_floor: origin.saturating_sub(entry_limit),
            value: u64::from(value as u32),
            count: 0,
            first_descriptor: first_descriptor.cast(),
            second_descriptor: second_descriptor.cast(),
            expected: u64::from(first_value) | (u64::from(second_value) << 32),
            denominator,
            numerator,
            scaled_origin,
            address,
        })
    }

    fn inline_access(&self, address: u32, size: usize, output: Option<u64>) -> Option<u64> {
        let address = u64::from(address);
        let device = self
            .inline_devices
            .borrow()
            .iter()
            .find(|device| address.wrapping_sub(device.base) < device.bytes)
            .cloned()?;
        (device.access)(address - device.base, size as u8, output)
    }

    fn project_read(
        &self,
        address: u32,
        page: NativePage,
        prepared: PreparedMmio,
        elapsed: Option<u64>,
    ) -> Option<u64> {
        let project = prepared.project?;
        let anchor = self.read_anchor.get()?;
        let entries = self.native_base.get().checked_add(elapsed?)?;
        let relative = entries.checked_sub(anchor.entries)?;
        self.account_read_window();
        let at = anchor.clock.after(relative).ok()?.now;
        let read = unsafe { project(prepared.offset, 4, at, prepared.callbacks.data) }?;
        if let Some(window) = read.window
            && let Ok(entry_limit) =
                anchor
                    .clock
                    .ratio
                    .budget(anchor.clock.now, anchor.clock.phase, window.before)
            && relative < entry_limit
        {
            self.native_read_window.replace(Some(NativeReadWindow {
                address,
                generation: page.generation,
                descriptors: page.descriptors,
                data: prepared.callbacks.data,
                entry_limit,
                value: read.value,
                window,
                additional_reads: 0,
            }));
            if cfg!(all(target_arch = "aarch64", target_endian = "little"))
                && let Some(cache) = self.direct_read_cache(
                    address,
                    anchor,
                    page,
                    read.value,
                    window.countdown_expiry,
                    entry_limit,
                )
            {
                // JIT execution and its callbacks are on this CPU's Rust thread.
                unsafe { self.direct_read.get().write(cache) };
            }
        }
        Some(read.value)
    }

    fn account_read_window(&self) {
        let cache = unsafe { &mut *self.direct_read.get() };
        let inline = cache.count;
        cache.address = u32::MAX;
        cache.remaining_floor = u64::MAX;
        cache.count = 0;
        if inline != 0 {
            #[cfg(test)]
            self.inline_device_reads
                .set(self.inline_device_reads.get() + inline);
            self.projected_reads
                .set(self.projected_reads.get() + inline);
        }
        if let Some(cached) = self.native_read_window.take() {
            let count = inline + cached.additional_reads;
            if count != 0 {
                unsafe { (cached.window.account)(cached.window.source, count, cached.data) };
            }
        }
    }

    fn batch_access_progress(&self) -> Option<u64> {
        let remaining = unsafe { ffi::dynarmic_access_ticks_remaining(self.inst.get()) };
        let before = self.native_budget.get().checked_sub(remaining)?;
        self.native_base.get().checked_add(before)?.checked_add(1)
    }

    /// Serve a Thumb device access from inside a batch, where Dynarmic
    /// recorded its exact position: board callbacks see the same entry count
    /// and PC as in a single step. The batch stops after the instruction
    /// when the run must recheck before the next one: the board lowered the
    /// limit (a new deadline or a ready exception), stopped the core, or
    /// the access changed code.
    fn device_access_in_batch(
        &self,
        address: u32,
        size: usize,
        output: Option<u64>,
    ) -> Option<u64> {
        self.access_progress
            .set(Some(self.batch_access_progress()?));
        self.batching.set(false);
        let value = self.access_at(address, size, output, None);
        self.batching.set(true);
        self.access_progress.set(None);
        if self.limit_lowered.replace(false)
            || self.stopped.get()
            || self.fault.borrow().is_some()
            || self.invalidations.borrow().pending()
        {
            self.served_in_batch.set(true);
            unsafe { ffi::dynarmic_halt_after_access(self.inst.get()) };
        }
        Some(value)
    }

    fn access_at(
        &self,
        address: u32,
        size: usize,
        output: Option<u64>,
        elapsed: Option<u64>,
    ) -> u64 {
        if self.thumb_only && self.batching.get() {
            if let Some(value) = output
                && let Some(GuardedTransfer::Span {
                    next,
                    remaining,
                    pointer,
                    canonical,
                }) = self.transfer.take()
            {
                if address != next || size > remaining {
                    self.fail(
                        Fault::WriteProtected,
                        "Dynarmic Thumb store left its checked span".into(),
                    );
                    return 0;
                }
                #[cfg(test)]
                self.thumb_ram_store_callbacks
                    .set(self.thumb_ram_store_callbacks.get() + 1);
                unsafe { self.store_ram(pointer, &value.to_le_bytes()[..size], false) };
                self.note_guest_store(canonical, size);
                if size < remaining {
                    self.transfer.set(Some(GuardedTransfer::Span {
                        next: next.wrapping_add(size as u32),
                        remaining: remaining - size,
                        pointer: unsafe { pointer.add(size) },
                        canonical: canonical + size as u64,
                    }));
                } else if self.invalidations.borrow().pending() {
                    // Each Thumb memory instruction is its own block. A
                    // peer may have registered a watch after preflight.
                    unsafe { ffi::dynarmic_halt_after_access(self.inst.get()) };
                }
                return 0;
            }
            let access = if output.is_some() {
                Access::Write
            } else {
                Access::Read
            };
            let transfer_rejected = self.thumb_transfer_rejected.replace(false);
            let mut device = false;
            if !transfer_rejected
                && (output.is_none() || !self.stores_observed())
                && let Some((page, mapping)) = self.native_page(address, size, access)
            {
                device = matches!(mapping, NativeAccess::Mmio(_));
                match mapping {
                    NativeAccess::Ram(pointer, canonical)
                        if output.is_none() || !self.code_tracker.overlaps(pointer, size) =>
                    {
                        if cfg!(target_arch = "aarch64") {
                            self.install_inline_page(address, pointer, access);
                        }
                        if let Some(value) = output {
                            #[cfg(test)]
                            self.thumb_ram_store_callbacks
                                .set(self.thumb_ram_store_callbacks.get() + 1);
                            unsafe { self.store_ram(pointer, &value.to_le_bytes()[..size], false) };
                            if self.parallel_ram.get() {
                                self.note_guest_store(canonical, size);
                            }
                            return 0;
                        }
                        let mut value = [0; 8];
                        unsafe { self.load_ram(pointer, &mut value[..size]) };
                        return u64::from_le_bytes(value);
                    }
                    NativeAccess::Mmio(prepared) if output.is_none() => {
                        let reads = self.thumb_fast_reads.borrow();
                        if let Some(reads) = reads.get(&page.mapped_base) {
                            let first = reads
                                .partition_point(|read| read.register_offset < prepared.offset);
                            let tick = self.guest_clock.get().and_then(|clock| {
                                // Halfword and byte callbacks use the same
                                // recorded entry position as ordinary MMIO.
                                let entries = elapsed
                                    .map(|elapsed| self.batch_entries.get().saturating_add(elapsed))
                                    .or_else(|| self.batch_access_progress())?;
                                clock.after(entries).ok().map(|clock| clock.now)
                            });
                            if let Some(value) = reads[first..]
                                .iter()
                                .take_while(|read| read.register_offset == prepared.offset)
                                .find_map(|read| read.read_at(prepared.offset, size as u32, tick))
                            {
                                return value;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if !transfer_rejected
                && (output.is_none() || !self.stores_observed())
                && let Some(value) = self.inline_access(address, size, output)
            {
                return value;
            }
            if device && let Some(value) = self.device_access_in_batch(address, size, output) {
                return value;
            }
            // Other accesses and observed stores run once in a single step,
            // where board callbacks see the entry's exact count and PC.
            self.replay_memory.set(Some(address));
            unsafe { ffi::dynarmic_abort_access(self.inst.get()) };
            return 0;
        }
        if self.batching.get() {
            let access = if output.is_some() {
                Access::Write
            } else {
                Access::Read
            };
            let transfer = self.transfer.take();
            let len = match transfer {
                Some(GuardedTransfer::Start { word, .. }) if word & 0x0e00_0000 == 0x0800_0000 => {
                    4 * (word & 0xffff).count_ones() as usize
                }
                Some(GuardedTransfer::Start { word, .. }) if word & 0x0e10_00d0 == 0x0000_00d0 => 8,
                _ => size,
            };
            let memory = match transfer {
                Some(GuardedTransfer::Span {
                    next,
                    remaining,
                    pointer,
                    canonical,
                }) if next == address && size <= remaining => Some((pointer, canonical, remaining)),
                _ => match self.native_page(address, len, access) {
                    Some((_, NativeAccess::Ram(pointer, canonical))) => {
                        Some((pointer, canonical, len))
                    }
                    Some((page, NativeAccess::Mmio(prepared))) if len == size => {
                        if output.is_none()
                            && size == 4
                            && transfer.is_none()
                            && let Some(value) = self.project_read(address, page, prepared, elapsed)
                        {
                            self.projected_reads.set(self.projected_reads.get() + 1);
                            return value;
                        }
                        self.replay_mmio.set(Some(prepared));
                        None
                    }
                    _ => None,
                },
            };
            if let Some((pointer, canonical, room)) = memory
                && (output.is_none() || !self.code_tracker.overlaps(pointer, room))
            {
                if room > size {
                    self.transfer.set(Some(GuardedTransfer::Span {
                        next: address.wrapping_add(size as u32),
                        remaining: room - size,
                        pointer: unsafe { pointer.add(size) },
                        canonical: canonical + size as u64,
                    }));
                }
                if let Some(value) = output {
                    unsafe {
                        std::ptr::copy_nonoverlapping(value.to_le_bytes().as_ptr(), pointer, size)
                    };
                    self.note_guest_store(canonical, size);
                }
                if room == size {
                    self.install_inline_page(address, pointer, access);
                }
                if output.is_some() {
                    return 0;
                }
                let mut value = [0; 8];
                unsafe { std::ptr::copy_nonoverlapping(pointer, value.as_mut_ptr(), size) };
                return u64::from_le_bytes(value);
            }
            if let Some(GuardedTransfer::Start { word, base }) = transfer {
                self.replay_base.set(Some(((word >> 16) & 15, base)));
            }
            self.replay_memory.set(Some(address));
            unsafe { ffi::dynarmic_abort_access(self.inst.get()) };
            return 0;
        }
        if self.fault.borrow().is_some() || self.abort.get().is_some() {
            return 0;
        }
        let (access, unmapped, protected) = if output.is_some() {
            (Access::Write, Fault::WriteUnmapped, Fault::WriteProtected)
        } else {
            (Access::Read, Fault::ReadUnmapped, Fault::ReadProtected)
        };
        let room = 4096 - (address as usize & 4095);
        if size > room {
            return self.cross_page_ram(address, size, room, access, protected, output);
        }
        let Some(physical) = self.walk_for_guest(address, access, protected) else {
            return 0;
        };
        let mut mapped = self.mapping(physical, size);
        if mapped.is_none() {
            let hooks: Vec<_> = self
                .fault_hooks
                .borrow()
                .iter()
                .map(|h| (h.callback, h.data))
                .collect();
            for (callback, data) in hooks {
                if unsafe {
                    callback(
                        unmapped,
                        address.into(),
                        size as i32,
                        output.unwrap_or(0) as i64,
                        data,
                    )
                } {
                    mapped = self.mapping(physical, size);
                    if mapped.is_some() {
                        break;
                    }
                }
            }
        }
        let Some((mapping, offset)) = mapped else {
            self.fail(
                unmapped,
                format!(
                    "Dynarmic unmapped {access:?} at {address:#010x} (physical {physical:#010x})"
                ),
            );
            return 0;
        };
        if let Mapping::Backing { permissions, .. } = mapping {
            let required = if output.is_some() { 2 } else { 1 };
            if permissions & required == 0 {
                self.fail(
                    protected,
                    format!("Dynarmic protected {access:?} at {address:#010x}"),
                );
                return 0;
            }
        }
        self.observe_memory(access, address, size as i32, output.unwrap_or(0) as i64);
        match (mapping, output) {
            (Mapping::Backing { ptr, .. }, None) => {
                let mut bytes = [0; 8];
                unsafe {
                    self.load_ram(ptr.as_ptr().add(offset), &mut bytes[..size]);
                };
                u64::from_le_bytes(bytes)
            }
            (
                Mapping::Backing {
                    ptr,
                    canonical_base,
                    ..
                },
                Some(value),
            ) => {
                unsafe {
                    let pointer = ptr.as_ptr().add(offset);
                    self.store_ram(pointer, &value.to_le_bytes()[..size], true);
                }
                self.note_guest_store(canonical_base + offset as u64, size);
                0
            }
            (Mapping::Mmio { callbacks, .. }, value) => {
                self.read_anchor.set(None);
                // A device operation can create a new deadline inside this slice.
                self.device_accessed.set(true);
                if let Some(value) = value {
                    unsafe { (callbacks.write)(offset as u64, size as u32, value, callbacks.data) };
                    0
                } else {
                    unsafe { (callbacks.read)(offset as u64, size as u32, callbacks.data) }
                }
            }
        }
    }
}

pub struct Core {
    inst: *mut ffi::DynarmicInstance,
    identity: Identity,
    model: Model,
    shared: Box<CoreShared>,
    memory_regions: RefCell<Vec<MemoryRegion>>,
    last_progress: Cell<u64>,
    thumb_batches: Cell<u64>,
    pending_anchor: Cell<Option<DeviceReadAnchor>>,

    run_limit: Cell<Option<u64>>,
    tightened: Cell<bool>,
    scheduler_hook: Cell<Option<HookId>>,
    board_owns_instructions: Cell<bool>,
    irq: Cell<bool>,
    exception_entries: Cell<armv7a::Entries>,
    loops: loops::Loops,
    owned: RefCell<BTreeMap<u64, Backing>>,
    banks: RefCell<status::Banks>,
    fpexc: Cell<u32>,
    mprofile: Box<Cell<mprofile::Registers>>,
}

impl Core {
    pub fn new(model: Model) -> Result<Self, String> {
        Self::new_with_code_tracker(model, CodeTracker::default())
    }

    /// Keep Thumb backing snapshots when peers cannot report code writes.
    /// Configure before running the core.
    pub fn enable_unreported_writes(&self) {
        self.shared
            .unreported_writes
            .set(self.model == Model::CortexM4);
    }

    /// Use the live backing while peers can execute concurrent stores.
    /// Set `sole_code_translator` only when peers cannot register new code
    /// watches. This core invalidates its own inline pages on registration.
    pub fn enable_parallel_ram(&self, domain: exclusive::Shared, sole_code_translator: bool) {
        self.shared.parallel_ram.set(true);
        self.shared.parallel_domain.replace(Some(domain));
        self.shared.sole_code_translator.set(sole_code_translator);
    }

    pub fn new_with_code_tracker(model: Model, code_tracker: CodeTracker) -> Result<Self, String> {
        if !matches!(model, Model::CortexA7 | Model::CortexM4) {
            return Err("Dynarmic requires a Cortex-A7 or Cortex-M4 processor".into());
        }
        let thumb_only = model == Model::CortexM4;
        let shared = Box::new(CoreShared {
            thumb_only,
            thumb_observe_stores: Cell::new(false),
            thumb_native_store_guard: Cell::new(false),
            store_guard: Default::default(),
            store_gate: RefCell::new(None),
            thumb_transfer_rejected: Cell::new(false),
            #[cfg(test)]
            thumb_ram_store_callbacks: Cell::new(0),
            thumb_fast_reads: RefCell::default(),
            inline_devices: RefCell::default(),
            parallel_ram: Cell::new(false),
            parallel_domain: RefCell::default(),
            sole_code_translator: Cell::new(false),
            sole_window_processor: Cell::new(false),
            window_write_pages: RefCell::default(),
            guest_clock: Cell::new(None),
            batch_entries: Cell::new(0),
            thumb_cpacr: Cell::new(0),
            thumb_stepping: Cell::new(false),
            exclusive: RefCell::new(None),
            observe_exclusive_stores: Cell::new(false),
            #[cfg(test)]
            inlined_exclusives: Cell::new(0),
            mappings: RefCell::new(BTreeMap::new()),
            invalidations: RefCell::new(code_tracker.subscribe()),
            code_tracker,
            seen_watch_revision: Cell::new(0),
            memory_flushes: Cell::new(0),
            selective_pages: Cell::new(0),
            compiled_words: RefCell::new(HashMap::new()),
            compiled_descriptors: RefCell::new(HashMap::new()),
            unreported_writes: Cell::new(false),
            thumb_code: RefCell::new(HashMap::new()),
            control_flushes: Cell::new(0),
            mmu_context: Default::default(),
            contexts: Default::default(),
            fault_hooks: RefCell::new(Vec::new()),
            next_hook_id: Cell::new(0),
            observers: RefCell::new(Vec::new()),
            stopped: Cell::new(false),
            device_accessed: Cell::new(false),
            batching: Cell::new(false),
            read_anchor: Cell::new(None),
            projected_reads: Cell::new(0),
            native_base: Cell::new(0),
            native_budget: Cell::new(0),
            direct_read: UnsafeCell::new(ffi::DynarmicDirectRead::DISABLED),
            #[cfg(test)]
            inline_device_reads: Cell::new(0),
            native_read_window: RefCell::new(None),
            replay_memory: Cell::new(None),
            access_progress: Cell::new(None),
            served_in_batch: Cell::new(false),
            limit_lowered: Cell::new(false),
            replay_mmio: Cell::new(None),
            replay_base: Cell::new(None),
            transfer: Cell::new(None),
            native_generation: Cell::new(0),
            direct_pages: Cell::new(std::ptr::null_mut()),
            direct_code_watches: Cell::new(std::ptr::null_mut()),
            touched_pages: RefCell::new(Vec::with_capacity(16)),

            native_pages: Default::default(),
            fault: RefCell::new(None),
            abort: Cell::new(None),
            inst: Cell::new(std::ptr::null_mut()),
        });
        let user_data = (&*shared as *const CoreShared as *mut CoreShared).cast();

        let mprofile = Box::new(Cell::default());
        let cb = ffi::DynarmicCallbacks {
            user_data,
            inline_read32: if cfg!(all(target_arch = "aarch64", target_endian = "little")) {
                shared.direct_read.get()
            } else {
                std::ptr::null_mut()
            },
            batch_instruction,
            thumb_batch_instruction: Self::thumb_batch_instruction,
            guard_transfer: Self::guard_transfer,
            guard_thumb_transfer: Self::guard_thumb_transfer,
            mprofile_registers: mprofile::Registers::native_fields(&mprofile),
            read_code: Self::read_code,
            read: Self::read,
            timed_read32: Self::timed_read32,
            write: Self::write,
        };

        let inst = unsafe { ffi::dynarmic_create(&cb, thumb_only) };
        if inst.is_null() {
            return Err("failed to create Dynarmic JIT instance".into());
        }
        shared.inst.set(inst);
        unsafe { ffi::dynarmic_set_store_guard(inst, shared.store_guard.as_ptr()) };
        shared
            .direct_pages
            .set(unsafe { ffi::dynarmic_data_pages(inst) });
        shared
            .direct_code_watches
            .set(unsafe { ffi::dynarmic_code_watch_pages(inst) });
        unsafe { ffi::dynarmic_set_cpsr(inst, 0xd3 | (u32::from(thumb_only) << 5)) };

        Ok(Self {
            inst,
            identity: Identity::allocate(),
            model,
            shared,
            memory_regions: RefCell::new(Vec::new()),
            last_progress: Cell::new(0),
            thumb_batches: Cell::new(0),
            pending_anchor: Cell::new(None),

            run_limit: Cell::new(None),
            tightened: Cell::new(false),
            scheduler_hook: Cell::new(None),
            board_owns_instructions: Cell::new(false),
            irq: Cell::new(false),
            exception_entries: Cell::new(armv7a::Entries::default()),
            loops: loops::Loops::default(),
            owned: RefCell::new(BTreeMap::new()),
            banks: RefCell::new(status::Banks::default()),
            fpexc: Cell::new(0),
            mprofile,
        })
    }

    fn reg(&self, r: u32) -> u32 {
        unsafe { ffi::dynarmic_get_reg(self.inst, r) }
    }

    fn set_reg(&self, r: u32, value: u32) {
        unsafe { ffi::dynarmic_set_reg(self.inst, r, value) };
    }

    fn cpsr(&self) -> u32 {
        unsafe { ffi::dynarmic_get_cpsr(self.inst) }
    }

    fn finish_run(status: ffi::DynarmicExitReason) -> Result<Exit, ExecutionError> {
        match status {
            ffi::DynarmicExitReason::Timeout | ffi::DynarmicExitReason::Stopped => {
                Ok(Exit::Stopped)
            }
            ffi::DynarmicExitReason::Wfi => {
                Ok(Exit::Hint(fujimod_emulator_cpu::Hint::WaitForInterrupt))
            }
            ffi::DynarmicExitReason::Wfe => {
                Ok(Exit::Hint(fujimod_emulator_cpu::Hint::WaitForEvent))
            }
            ffi::DynarmicExitReason::Sev => Ok(Exit::Hint(fujimod_emulator_cpu::Hint::SendEvent)),
            ffi::DynarmicExitReason::Svc => Err(ExecutionError::Backend(
                "Dynarmic cannot enter supervisor exceptions".into(),
            )),
            ffi::DynarmicExitReason::Undefined => Err(ExecutionError::InvalidInstruction(
                "undefined instruction".into(),
            )),
            ffi::DynarmicExitReason::NoExecute => Err(ExecutionError::Memory {
                fault: Fault::FetchUnmapped,
                message: "execution fault on unmapped code page".into(),
            }),
            ffi::DynarmicExitReason::Breakpoint => Ok(Exit::Stopped),
            ffi::DynarmicExitReason::Error
            | ffi::DynarmicExitReason::Replay
            | ffi::DynarmicExitReason::MProfileRecheck => {
                Err(ExecutionError::Backend("dynarmic execution error".into()))
            }
        }
    }

    fn install_mmio(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        project: Option<DeviceReadProjection>,
    ) -> Result<(), String> {
        self.shared.mapping_changed();
        self.shared.thumb_fast_reads.borrow_mut().remove(&address);
        self.shared.mappings.borrow_mut().insert(
            address,
            Mapping::Mmio {
                bytes,
                callbacks,
                project,
            },
        );
        self.memory_regions.borrow_mut().push(MemoryRegion {
            begin: address,
            end: address + (bytes as u64) - 1,
            permissions: 3,
        });
        Ok(())
    }

    pub fn set_cache_ids(&self, ids: [u32; 3]) {
        unsafe {
            ffi::dynarmic_set_cache_ids(self.inst, ids[0], ids[1], ids[2]);
        }
    }

    fn complete_mmio(
        &self,
        pc: u32,
        word: u32,
        address: u32,
        prepared: Option<PreparedMmio>,
    ) -> bool {
        // Native execution intercepted an actual single transfer before
        // any effects. Only forms without writeback or a PC write can finish here.
        let register = (word >> 12) & 15;
        if word & 0x0d20_0000 != 0x0500_0000
            || register == 15
            || unsafe { ffi::dynarmic_get_cpsr(self.inst) } & (1 << 9) != 0
        {
            return false;
        }
        let width = if word & (1 << 22) == 0 { 4 } else { 1 };
        if width > 4096 - (address as usize & 4095) {
            return false;
        }
        let read = word & (1 << 20) != 0;
        let PreparedMmio {
            callbacks, offset, ..
        } = if let Some(prepared) = prepared {
            prepared
        } else {
            let access = if read { Access::Read } else { Access::Write };
            let Some(NativeAccess::Mmio(prepared)) =
                self.shared.native_access(address, width, access)
            else {
                return false;
            };
            prepared
        };
        self.shared.read_anchor.set(None);
        self.shared.device_accessed.set(true);
        self.tightened.set(false);
        if read {
            let value = unsafe { (callbacks.read)(offset, width as u32, callbacks.data) };
            let mask = if width == 1 { 0xff } else { u32::MAX };
            unsafe {
                ffi::dynarmic_set_reg(self.inst, register, value as u32 & mask);
            }
        } else {
            let mask = if width == 1 { 0xff } else { u32::MAX };
            let value = unsafe { ffi::dynarmic_get_reg(self.inst, register) } & mask;
            unsafe { (callbacks.write)(offset, width as u32, u64::from(value), callbacks.data) };
        }
        unsafe { ffi::dynarmic_set_reg(self.inst, 15, pc.wrapping_add(4)) };
        self.last_progress.set(self.last_progress.get() + 1);

        if self.tightened.get() {
            self.shared.device_accessed.set(false);
        }
        true
    }

    unsafe extern "C" fn guard_transfer(user_data: *mut c_void, word: u32, base: u32) {
        let shared = unsafe { &*user_data.cast::<CoreShared>() };
        let (first, len) = shared.guarded_span(word, base);
        let last = first.wrapping_add(len - 1);
        if first >> 12 != last >> 12 {
            shared.clear_inline_page(first >> 12);
            shared.clear_inline_page(last >> 12);
        } else {
            let slot = shared.inline_page(first).addr();
            if slot != 0
                && (!CoreShared::write_transfer(word)
                    || slot & 1 == 0 && !shared.observe_exclusive_stores.get())
            {
                shared.transfer.set(None);
                return;
            }
        }
        // A multi-transfer has to go through the common memory path so
        // each word shares the instruction's span and permission checks.
        unsafe {
            let cache = &mut *shared.direct_read.get();
            cache.address = u32::MAX;
            cache.remaining_floor = u64::MAX;
        };
        shared
            .transfer
            .set(Some(GuardedTransfer::Start { word, base }));
    }

    unsafe extern "C" fn read_code(user_data: *mut c_void, address: u32, output: *mut u32) -> bool {
        let shared = unsafe { &*user_data.cast::<CoreShared>() };
        if let Ok(Ok(word)) = shared.fetch_code(address, true) {
            unsafe { *output = word };
            true
        } else {
            false
        }
    }

    unsafe extern "C" fn read(user_data: *mut c_void, address: u32, size: u32) -> u64 {
        let shared = unsafe { &*user_data.cast::<CoreShared>() };
        shared.access(address, size as usize, None)
    }

    unsafe extern "C" fn timed_read32(user_data: *mut c_void, address: u32, elapsed: u64) -> u32 {
        let shared = unsafe { &*user_data.cast::<CoreShared>() };
        if let Some(value) = shared.repeat_projected_read(address, elapsed) {
            return value;
        }
        shared.access_at(address, 4, None, Some(elapsed)) as u32
    }

    unsafe extern "C" fn write(user_data: *mut c_void, address: u32, size: u32, value: u64) {
        let shared = unsafe { &*user_data.cast::<CoreShared>() };
        shared.access(address, size as usize, Some(value));
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if let Some(domain) = self.shared.store_gate.take()
            && let Ok(mut monitors) = domain.lock()
        {
            monitors.remove_store_guard(&self.shared.store_guard);
        }
        if !self.inst.is_null() {
            unsafe { ffi::dynarmic_destroy(self.inst) };
        }
    }
}

pub struct SnapshotData {
    owner: Identity,
    regs: [u32; 16],
    cpsr: u32,
    fpscr: u32,
    banks: status::Banks,
    fpexc: u32,
    mprofile: Option<mprofile::Snapshot>,
}

impl Snapshot for SnapshotData {
    fn owner(&self) -> Identity {
        self.owner
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct ResetRunLimit<'a>(&'a Cell<Option<u64>>, &'a Cell<Option<DeviceReadAnchor>>);
impl Drop for ResetRunLimit<'_> {
    fn drop(&mut self) {
        self.0.set(None);
        self.1.set(None);
    }
}

impl Cpu for Core {
    fn identity(&self) -> Identity {
        self.identity
    }

    fn model(&self) -> Model {
        self.model
    }

    fn set_execution_policy(
        &self,
        policy: fujimod_emulator_cpu::ExecutionPolicy,
    ) -> Result<(), String> {
        if self.model == Model::CortexM4 || policy == fujimod_emulator_cpu::ExecutionPolicy::Exact {
            Ok(())
        } else {
            Err("Dynarmic Cortex-A7 requires exact execution policy".into())
        }
    }

    fn set_armv7a_affinity(&self, mpidr: u32) -> Result<(), String> {
        unsafe { ffi::dynarmic_set_cp15(self.inst, 0, 0, 0, 5, mpidr) };
        Ok(())
    }

    fn set_armv7a_owner_exclusives(&self, on: bool) -> Result<(), String> {
        if on {
            self.board_owns_instructions.set(true);
            Ok(())
        } else {
            Err("Dynarmic requires exact execution policy".into())
        }
    }

    fn set_armv7a_exclusive_context(&self, monitors: exclusive::Shared, owner: exclusive::Owner) {
        if cfg!(target_arch = "aarch64") {
            self.shared
                .exclusive
                .replace(Some(BoardExclusive { monitors, owner }));
        }
    }

    fn gate_store_hooks(&self, domain: Option<exclusive::Shared>) -> Result<bool, String> {
        if self.model != Model::CortexM4 {
            return Ok(false);
        }
        let mut gate = self.shared.store_gate.borrow_mut();
        let same = match (&*gate, &domain) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return Ok(true);
        }
        if let Some(old) = gate.take() {
            old.lock()
                .map_err(|_| "exclusive monitors poisoned")?
                .remove_store_guard(&self.shared.store_guard);
        }
        if let Some(domain) = &domain {
            domain
                .lock()
                .map_err(|_| "exclusive monitors poisoned")?
                .add_store_guard(self.shared.store_guard.clone());
        }
        *gate = domain;
        Ok(true)
    }

    fn exclusive_domain(&self) -> Option<exclusive::Shared> {
        self.shared
            .exclusive
            .borrow()
            .as_ref()
            .map(|context| context.monitors.clone())
    }

    fn reports_exclusive_writes(&self) -> bool {
        self.shared.parallel_ram.get()
    }

    fn features(&self) -> Features {
        Features {
            architectural_exits: true,
            instruction_limit: true,
            instruction_progress: true,
            tighten_instruction_limit: true,
            guest_clock: self.shared.parallel_ram.get(),
            ..Default::default()
        }
    }

    fn set_inline_device(&self, device: InlineDevice) -> Result<bool, String> {
        if !self.shared.thumb_only {
            return Ok(false);
        }
        self.shared.inline_devices.borrow_mut().push(device);
        Ok(true)
    }
    fn set_guest_clock(&self, clock: Clock) -> Result<(), String> {
        self.shared.guest_clock.set(Some(clock));
        Ok(())
    }

    fn set_window_sole_processor(&self, sole: bool) {
        self.shared.sole_window_processor.set(sole);
    }

    fn supports_projected_device_reads(&self) -> bool {
        self.model == Model::CortexA7 && cfg!(target_arch = "aarch64")
    }

    fn set_device_read_anchor(&self, anchor: Option<DeviceReadAnchor>) {
        if self.run_limit.get().is_some() {
            self.shared.read_anchor.set(anchor);
        } else {
            self.pending_anchor.set(anchor);
        }
    }

    fn set_interrupt(&self, line: Interrupt, asserted: bool) -> Result<(), String> {
        match line {
            Interrupt::Irq => self.irq.set(asserted),
            Interrupt::Fiq if asserted => return Err("Dynarmic prototype has no routed FIQ".into()),
            Interrupt::Fiq => (),
        }
        Ok(())
    }

    fn exception_entries(&self) -> Option<armv7a::Entries> {
        (self.model == Model::CortexA7).then(|| self.exception_entries.get())
    }

    fn read_register(&self, register: Register, out: &mut [u8]) -> Result<usize, String> {
        let val = if self.model == Model::CortexM4 {
            self.read_mprofile_register(register)?
        } else {
            match register {
                Register::Pc => unsafe { ffi::dynarmic_get_reg(self.inst, 15) },
                Register::Sp => unsafe { ffi::dynarmic_get_reg(self.inst, 13) },
                Register::Arm32(arm::Register::R(n @ 0..=15)) => unsafe {
                    ffi::dynarmic_get_reg(self.inst, u32::from(n))
                },
                Register::Arm32(arm::Register::Cpsr) | Register::Pstate => unsafe {
                    ffi::dynarmic_get_cpsr(self.inst)
                },
                Register::Arm32(arm::Register::Spsr) => self.spsr()?,
                Register::Arm32(arm::Register::Fpscr) => unsafe {
                    ffi::dynarmic_get_fpscr(self.inst)
                },
                Register::Arm32(arm::Register::Cpacr) => unsafe {
                    ffi::dynarmic_get_cp15(self.inst, 0, 1, 0, 2)
                },
                Register::Arm32(arm::Register::Fpexc) => self.fpexc.get(),
                _ => return Err(format!("unsupported register {register:?}")),
            }
        };
        let bytes = val.to_le_bytes();
        let len = bytes.len().min(out.len());
        out[..len].copy_from_slice(&bytes[..len]);
        Ok(len)
    }

    fn write_register(&self, register: Register, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() < 4 {
            return Err("register write requires at least 4 bytes".into());
        }
        let val = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        if self.model == Model::CortexM4 {
            return self.write_mprofile_register(register, val);
        }
        match register {
            Register::Pc => unsafe { ffi::dynarmic_set_reg(self.inst, 15, val) },
            Register::Sp => unsafe { ffi::dynarmic_set_reg(self.inst, 13, val) },
            Register::Arm32(arm::Register::R(n @ 0..=15)) => unsafe {
                ffi::dynarmic_set_reg(self.inst, u32::from(n), val)
            },
            Register::Arm32(arm::Register::Cpsr) | Register::Pstate => self.set_cpsr(val)?,
            Register::Arm32(arm::Register::Spsr) => self.set_spsr(val)?,
            Register::Arm32(arm::Register::Fpscr) => unsafe {
                ffi::dynarmic_set_fpscr(self.inst, val)
            },
            Register::Arm32(arm::Register::Fpexc) => self.set_fpexc(val)?,
            _ => return Err(format!("unsupported register {register:?}")),
        }
        Ok(())
    }

    fn coprocessor(&self, register: arm::Coprocessor, value: Option<u64>) -> Result<u64, String> {
        if self.model != Model::CortexA7 || register.cp != 15 || register.wide {
            return Err("Dynarmic only supports 32-bit CP15 accesses on Cortex-A7".into());
        }
        if let Some(val) = value {
            let word = u32::try_from(val).map_err(|_| "CP15 value exceeds 32 bits")?;
            unsafe {
                ffi::dynarmic_set_cp15(
                    self.inst,
                    register.opc1,
                    register.crn,
                    register.crm,
                    register.opc2,
                    word,
                );
            }
            Ok(val)
        } else {
            let val = unsafe {
                ffi::dynarmic_get_cp15(
                    self.inst,
                    register.opc1,
                    register.crn,
                    register.crm,
                    register.opc2,
                )
            };
            Ok(val as u64)
        }
    }

    fn read_memory(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        let mappings = self.shared.mappings.borrow();
        if let Some((&base, mapping)) = mappings.range(..=address).next_back() {
            match mapping {
                Mapping::Backing {
                    bytes: m_bytes,
                    ptr,
                    ..
                } => {
                    let offset = (address - base) as usize;
                    if offset + bytes.len() <= *m_bytes {
                        unsafe {
                            self.shared.load_ram(ptr.as_ptr().add(offset), bytes);
                        }
                        return Ok(());
                    }
                }
                Mapping::Mmio {
                    bytes: m_bytes,
                    callbacks,
                    ..
                } => {
                    let offset = address - base;
                    if offset + (bytes.len() as u64) <= *m_bytes as u64 {
                        for (i, b) in bytes.iter_mut().enumerate() {
                            *b = unsafe {
                                (callbacks.read)(offset + (i as u64), 1, callbacks.data) as u8
                            };
                        }
                        return Ok(());
                    }
                }
            }
        }
        Err(format!("unmapped read at {address:#x}"))
    }

    fn translate(&self, address: u64, access: Access) -> Result<u64, String> {
        let address =
            u32::try_from(address).map_err(|_| "Dynarmic virtual address exceeds 32 bits")?;
        self.shared.translate(address, access)
    }

    fn read_virtual(&self, address: u64, access: Access, bytes: &mut [u8]) -> Result<(), String> {
        let mut address = address;
        let mut bytes = bytes;
        let required = match access {
            Access::Read => 1,
            Access::Write => 2,
            Access::Fetch => 4,
        };
        while !bytes.is_empty() {
            let translated = self.translate(address, access)?;
            let room = 4096 - (address as usize & 4095);
            let (chunk, remaining) = bytes.split_at_mut(room.min(bytes.len()));
            let Some((
                Mapping::Backing {
                    ptr, permissions, ..
                },
                offset,
            )) = self.shared.mapping(translated, chunk.len())
            else {
                return Err(format!(
                    "Dynarmic virtual inspection requires RAM at {address:#x}"
                ));
            };
            if permissions & required == 0 {
                return Err(format!("Dynarmic virtual access denied at {address:#x}"));
            }
            unsafe {
                self.shared.load_ram(ptr.as_ptr().add(offset), chunk);
            }
            address += chunk.len() as u64;
            bytes = remaining;
        }
        Ok(())
    }

    fn write_memory(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        let mappings = self.shared.mappings.borrow();
        if let Some((&base, mapping)) = mappings.range(..=address).next_back() {
            match mapping {
                Mapping::Backing {
                    bytes: m_bytes,
                    ptr,
                    ..
                } => {
                    let offset = (address - base) as usize;
                    if offset + bytes.len() <= *m_bytes {
                        unsafe {
                            let pointer = ptr.as_ptr().add(offset);
                            self.shared.store_ram(pointer, bytes, true);
                            ffi::dynarmic_invalidate_cache(self.inst, address as u32, bytes.len());
                        }
                        return Ok(());
                    }
                }
                Mapping::Mmio {
                    bytes: m_bytes,
                    callbacks,
                    ..
                } => {
                    let offset = address - base;
                    if offset + (bytes.len() as u64) <= *m_bytes as u64 {
                        for (i, &b) in bytes.iter().enumerate() {
                            unsafe {
                                (callbacks.write)(
                                    offset + (i as u64),
                                    1,
                                    u64::from(b),
                                    callbacks.data,
                                )
                            };
                        }
                        return Ok(());
                    }
                }
            }
        }
        Err(format!("unmapped write at {address:#x}"))
    }

    fn memory_regions(&self) -> Result<Vec<MemoryRegion>, String> {
        Ok(self.memory_regions.borrow().clone())
    }

    unsafe fn map_backing(
        &self,
        address: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        unsafe { self.map_physical(address, address, bytes, permissions, backing) }
    }

    unsafe fn map_physical(
        &self,
        address: u64,
        physical: u64,
        bytes: usize,
        permissions: u32,
        backing: NonNull<u8>,
    ) -> Result<(), String> {
        let end = address
            .checked_add(bytes as u64)
            .ok_or("Dynarmic mapping overflows")?;
        if bytes == 0
            || end > 1 << 32
            || !address.is_multiple_of(4096)
            || !bytes.is_multiple_of(4096)
        {
            return Err("Dynarmic requires a nonempty page-aligned 32-bit mapping".into());
        }
        let canonical_base = if self.shared.parallel_ram.get() {
            physical
        } else {
            address
        };
        canonical_base
            .checked_add(bytes as u64)
            .ok_or("Dynarmic physical mapping overflows")?;
        self.shared.mapping_changed();
        self.shared.mappings.borrow_mut().insert(
            address,
            Mapping::Backing {
                bytes,
                permissions,
                ptr: backing,
                canonical_base,
            },
        );

        self.memory_regions.borrow_mut().push(MemoryRegion {
            begin: address,
            end: address + (bytes as u64) - 1,
            permissions,
        });

        Ok(())
    }

    fn map_zeroed(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        let backing = Backing::aligned_zeros(bytes, 4096)?;
        let ptr = NonNull::new(backing.as_ptr()).ok_or("null Dynarmic RAM backing")?;
        unsafe { self.map_backing(address, bytes, permissions, ptr)? };
        self.owned.borrow_mut().insert(address, backing);
        Ok(())
    }

    unsafe fn map_mmio(&self, address: u64, bytes: usize, callbacks: Mmio) -> Result<(), String> {
        self.install_mmio(address, bytes, callbacks, None)
    }

    unsafe fn map_mmio_fast(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        mut fast_reads: Vec<FastMmioRead>,
    ) -> Result<(), String> {
        self.install_mmio(address, bytes, callbacks, None)?;
        if self.model == Model::CortexM4 && !fast_reads.is_empty() {
            fast_reads.sort_by_key(|read| read.register_offset);
            self.shared
                .thumb_fast_reads
                .borrow_mut()
                .insert(address, fast_reads);
        }
        Ok(())
    }

    unsafe fn map_mmio_projected(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        mut fast_reads: Vec<FastMmioRead>,
        project: DeviceReadProjection,
    ) -> Result<(), String> {
        self.install_mmio(address, bytes, callbacks, Some(project))?;
        if self.model == Model::CortexM4 && !fast_reads.is_empty() {
            fast_reads.sort_by_key(|read| read.register_offset);
            self.shared
                .thumb_fast_reads
                .borrow_mut()
                .insert(address, fast_reads);
        }
        Ok(())
    }

    fn unmap(&self, address: u64, bytes: usize) -> Result<(), String> {
        if !self.memory_regions.borrow().iter().any(|r| {
            r.begin == address
                && r.end
                    .checked_sub(address)
                    .and_then(|delta| delta.checked_add(1))
                    == Some(bytes as u64)
        }) {
            return Err("Dynarmic can only unmap an entire mapped range".into());
        }
        self.shared.mapping_changed();
        self.shared.mappings.borrow_mut().remove(&address);
        self.shared.thumb_fast_reads.borrow_mut().remove(&address);
        self.owned.borrow_mut().remove(&address);
        self.invalidate_code(Some((address, address + bytes as u64)))?;
        self.memory_regions
            .borrow_mut()
            .retain(|r| r.begin != address);
        Ok(())
    }

    fn protect(&self, _address: u64, _bytes: usize, _permissions: u32) -> Result<(), String> {
        Err("Dynarmic cannot change mapping protection".into())
    }

    unsafe fn backing_written(
        &self,
        physical: u64,
        backing: NonNull<u8>,
        bytes: usize,
    ) -> Result<(), String> {
        unsafe {
            self.shared.code_tracker.note_write(backing.as_ptr(), bytes);
            ffi::dynarmic_invalidate_cache(self.inst, physical as u32, bytes);
        }
        Ok(())
    }

    fn invalidate_code(&self, range: Option<(u64, u64)>) -> Result<(), String> {
        if let Some((begin, end)) = range {
            unsafe {
                ffi::dynarmic_invalidate_cache(
                    self.inst,
                    begin as u32,
                    (end.saturating_sub(begin)) as usize,
                );
            }
        } else {
            self.shared.thumb_code.borrow_mut().clear();
            unsafe { ffi::dynarmic_clear_cache(self.inst) };
        }
        Ok(())
    }

    fn revalidate_code(&self) -> Result<(), String> {
        if self.model == Model::CortexM4 {
            self.shared.revalidate_thumb_code();
            Ok(())
        } else {
            self.invalidate_code(None)
        }
    }

    fn run(&self, request: Run) -> Result<Exit, ExecutionError> {
        if self.model == Model::CortexM4 {
            return self.run_thumb(request, None, None);
        }
        if self.run_limit.get().is_some() {
            return Err("nested Dynarmic execution is unsupported".into());
        }
        self.last_progress.set(0);
        let stable = self.loops.stable.replace(false);
        if request.watchdog_us != 0 {
            return Err("Dynarmic does not support a host watchdog".into());
        }
        if request.instructions == Some(0) {
            return Ok(Exit::Stopped);
        }
        let begin = u32::try_from(request.begin).map_err(|_| "Dynarmic start exceeds 32 bits")?;
        unsafe { ffi::dynarmic_set_reg(self.inst, 15, begin & !1) };
        self.run_limit
            .set(Some(request.instructions.unwrap_or(usize::MAX) as u64));
        self.shared.read_anchor.set(self.pending_anchor.take());
        let _reset_run_limit = ResetRunLimit(&self.run_limit, &self.shared.read_anchor);
        let remaining = || {
            self.run_limit
                .get()
                .unwrap()
                .saturating_sub(self.last_progress.get())
        };
        self.shared.device_accessed.set(false);
        self.shared.stopped.set(false);
        let allow_batch = stable
            && request.until.is_none()
            && self.shared.observers.borrow().is_empty()
            && self.shared.fault_hooks.borrow().is_empty();
        self.shared.before_run(allow_batch);
        self.shared.refresh_exclusive_stores()?;
        let mut check_irq = true;
        let mut check_context = true;
        let mut replay = false;
        let status = loop {
            if remaining() == 0 {
                break ffi::DynarmicExitReason::Timeout;
            }
            self.shared
                .flush_changed_code(std::mem::take(&mut check_context));
            if std::mem::take(&mut check_irq) && self.irq.get() && armv7a::enter_irq(self)? {
                let mut entries = self.exception_entries.get();
                entries.irq += 1;
                self.exception_entries.set(entries);
                return Ok(Exit::Stopped);
            }
            let must_step = std::mem::take(&mut replay);
            if !must_step && allow_batch && !self.shared.device_accessed.get() && remaining() >= 2 {
                let mut executed = 0;
                self.shared.native_base.set(self.last_progress.get());
                self.shared.native_budget.set(remaining());
                self.shared.batching.set(true);
                let native_exit =
                    unsafe { ffi::dynarmic_run(self.inst, remaining(), &mut executed) };
                self.shared.batching.set(false);
                self.shared.transfer.set(None);
                self.shared.account_read_window();

                if executed > remaining() {
                    return Err("Native instruction budget overrun".into());
                }
                self.last_progress.set(self.last_progress.get() + executed);
                if let Some(address) = self.shared.replay_memory.take() {
                    let prepared = self.shared.replay_mmio.take();
                    let pc = unsafe { ffi::dynarmic_get_reg(self.inst, 15) };
                    let instruction = self
                        .shared
                        .fetch_with_cached_page(pc)?
                        .map_err(|_| "Unable to fetch native memory instruction for replay")?;
                    if let Some((base, value)) = self.shared.replay_base.take() {
                        unsafe { ffi::dynarmic_set_reg(self.inst, base, value) };
                    } else if instruction & (1 << 24) == 0 {
                        let base = (instruction >> 16) & 15;
                        unsafe { ffi::dynarmic_set_reg(self.inst, base, address) };
                    }
                    if self.complete_mmio(pc, instruction, address, prepared) {
                        check_irq = true;
                        if self.shared.stopped.get() {
                            break ffi::DynarmicExitReason::Stopped;
                        }
                        continue;
                    }
                    replay = true;
                } else if native_exit == ffi::DynarmicExitReason::Replay {
                    replay = true;
                } else if native_exit != ffi::DynarmicExitReason::Timeout {
                    break native_exit;
                } else if remaining() != 0 {
                    // No whole native block fits the remaining exact budget.
                    replay = true;
                }
                continue;
            }
            let pc = unsafe { ffi::dynarmic_get_reg(self.inst, 15) };
            if request.until == Some(u64::from(pc)) {
                break ffi::DynarmicExitReason::Timeout;
            }
            let cpsr = unsafe { ffi::dynarmic_get_cpsr(self.inst) };
            if cpsr & 0x20 != 0 {
                return Err(format!(
                    "Dynarmic system emulation does not support Thumb at {pc:#010x}"
                )
                .into());
            }
            let fetched = if allow_batch {
                self.shared.fetch_with_cached_page(pc)
            } else {
                self.shared.fetch(pc)
            };
            let word = match fetched.map_err(|message| ExecutionError::Memory {
                fault: Fault::FetchUnmapped,
                message,
            })? {
                Ok(word) => word,
                Err(status) => {
                    armv7a::abort::enter_reported(self, pc, status, Access::Fetch)?;
                    return Ok(Exit::Stopped);
                }
            };
            self.shared.stopped.set(false);
            self.shared.observe_instruction(pc, 4);
            if self.shared.stopped.get() || remaining() == 0 {
                break ffi::DynarmicExitReason::Stopped;
            }
            if stable
                && word & 0x0f80_0000 == 0x0a80_0000
                && request.until.is_none()
                && self.advance_loop(pc, cpsr, word, remaining(), allow_batch)?
            {
                continue;
            }
            if allow_batch
                && remaining() > 1
                && self.board_owns_instructions.get()
                && armv7a::exclusive_instruction(word)
                && let Some(context) = self.shared.exclusive.borrow().clone()
            {
                if word >> 28 == 15 || arm::condition_passes(word >> 28, cpsr) {
                    armv7a::execute_exclusive(self, word, cpsr, context.owner, &context.monitors)?;
                    self.shared.refresh_exclusive_stores()?;
                }
                unsafe { ffi::dynarmic_set_reg(self.inst, 15, pc.wrapping_add(4)) };
                self.last_progress.set(self.last_progress.get() + 1);
                #[cfg(test)]
                self.shared
                    .inlined_exclusives
                    .set(self.shared.inlined_exclusives.get() + 1);
                continue;
            }
            if self.board_owns_instructions.get()
                && ((armv7a::framework_instruction(word) && !armv7a::mpidr_read(word))
                    || armv7a::exclusive_instruction(word))
            {
                return Ok(Exit::BeforeInstruction(word));
            }
            if let Some(next) = self
                .status_instruction(pc, word)
                .map_err(|error| format!("{error} (instruction {word:#010x} at {pc:#010x})"))?
            {
                check_irq = true;
                check_context = true;
                unsafe { ffi::dynarmic_set_reg(self.inst, 15, next) };
                self.last_progress.set(self.last_progress.get() + 1);
                continue;
            }
            if armv7a::is_vfp_instruction(word)
                && (word >> 28 == 15 || arm::condition_passes(word >> 28, cpsr))
                && !self.vfp_accessible()
            {
                return Err(ExecutionError::InvalidInstruction(format!(
                    "VFP or Advanced SIMD disabled at {pc:#010x}"
                )));
            }
            let mut executed = 0;
            if !must_step
                && allow_batch
                && !self.shared.device_accessed.get()
                && remaining() >= 2
                && batch_instruction(word) != 0
            {
                continue;
            }
            self.shared.fault.replace(None);
            self.shared.abort.set(None);
            self.tightened.set(false);
            if armv7a::block_boundary(word) {
                check_irq = true;
                check_context = true;
            }
            let status = unsafe { ffi::dynarmic_step(self.inst, &mut executed) };

            if self.tightened.get() && self.shared.device_accessed.replace(false) {
                // The device callback refreshed the board's deadline. The
                // next observer entry checks the newly published IRQ pins.
                check_irq = true;
            }
            if let Some((address, status, access)) = self.shared.abort.take() {
                armv7a::abort::enter_reported(self, address, status, access)
                    .map_err(|error| format!("ARMv7 abort at {pc:#010x}, {access:?} {address:#010x}, FSR {status:#04x}: {error}"))?;
                return Ok(Exit::Stopped);
            }
            if let Some(error) = self.shared.fault.take() {
                return Err(error);
            }
            self.last_progress.set(self.last_progress.get() + executed);
            if status != ffi::DynarmicExitReason::Timeout {
                break status;
            }
            if executed == 0 {
                return Err(format!("Dynarmic did not advance at {pc:#010x}").into());
            }
        };

        Self::finish_run(status)
    }

    fn run_mprofile_batch(
        &self,
        request: Run,
        observe: &mut MProfileObserver<'_>,
    ) -> Result<Exit, ExecutionError> {
        if self.model != Model::CortexM4 {
            return Err("M-profile batch requires a Cortex-M4".into());
        }
        self.thumb_batches.set(self.thumb_batches.get() + 1);
        self.run_thumb(request, Some(observe), None)
    }

    fn run_mprofile_batch_with_exits(
        &self,
        request: Run,
        observe: &mut MProfileObserver<'_>,
        exit: &mut MProfileExitObserver<'_>,
    ) -> Result<Exit, ExecutionError> {
        if self.model != Model::CortexM4 {
            return Err("M-profile batch requires a Cortex-M4".into());
        }
        self.thumb_batches.set(self.thumb_batches.get() + 1);
        self.run_thumb(request, Some(observe), Some(exit))
    }

    fn set_loop_window(&self, stable: bool) -> Result<(), String> {
        self.loops.stable.set(stable);
        Ok(())
    }

    fn set_loop_mode(&self, mode: fujimod_emulator_cpu::loops::LoopMode) -> Result<(), String> {
        if self.model == Model::CortexM4 && mode != fujimod_emulator_cpu::loops::LoopMode::Disabled
        {
            return Err("Dynarmic Cortex-M4 has no loop acceleration".into());
        }
        self.loops.mode.set(mode);
        Ok(())
    }

    fn tighten_instruction_limit(&self, total_entries: u64) -> Result<(), String> {
        let cap = self.run_limit.get().ok_or("Dynarmic has no active run")?;
        let limit = cap.min(total_entries);
        if self.shared.access_progress.get().is_some()
            && limit < self.shared.native_base.get() + self.shared.native_budget.get()
        {
            self.shared.limit_lowered.set(true);
        }
        self.run_limit.set(Some(limit));
        self.tightened.set(true);
        Ok(())
    }

    fn instruction_progress(&self) -> Option<u64> {
        Some(
            self.shared
                .access_progress
                .get()
                .unwrap_or(self.last_progress.get() + u64::from(self.shared.thumb_stepping.get())),
        )
    }

    fn stop(&self) -> Result<(), String> {
        self.shared.stopped.set(true);
        unsafe { ffi::dynarmic_stop(self.inst) };
        Ok(())
    }

    fn snapshot(&self, _previous: Option<&dyn Snapshot>) -> Result<Box<dyn Snapshot>, String> {
        let regs = std::array::from_fn(|i| self.reg(i as u32));
        let cpsr = self.cpsr();
        let fpscr = unsafe { ffi::dynarmic_get_fpscr(self.inst) };
        Ok(Box::new(SnapshotData {
            owner: self.identity,
            regs,
            cpsr,
            fpscr,
            banks: self.banks.borrow().clone(),
            fpexc: self.fpexc.get(),
            mprofile: (self.model == Model::CortexM4).then(|| self.snapshot_mprofile()),
        }))
    }

    fn restore(&self, snapshot: &dyn Snapshot) -> Result<(), String> {
        if snapshot.owner() != self.identity {
            return Err("Dynarmic CPU snapshot belongs to another processor".into());
        }
        let state = snapshot
            .as_any()
            .downcast_ref::<SnapshotData>()
            .ok_or("invalid snapshot type")?;
        *self.banks.borrow_mut() = state.banks.clone();
        self.fpexc.set(state.fpexc);
        for (i, &val) in state.regs.iter().enumerate() {
            self.set_reg(i as u32, val);
        }
        unsafe {
            ffi::dynarmic_set_cpsr(self.inst, state.cpsr);
            ffi::dynarmic_set_fpscr(self.inst, state.fpscr);
        }
        if let Some(mprofile) = &state.mprofile {
            self.restore_mprofile(mprofile);
        }
        Ok(())
    }

    unsafe fn install_scheduler_hook(
        &self,
        callback: unsafe fn(u64, u32, *mut c_void),
        data: *mut c_void,
    ) -> Result<HookId, String> {
        let hook = unsafe {
            self.install_hook(Hook::Instruction {
                callback,
                data,
                range: HookRange::All,
            })?
        };
        self.scheduler_hook.set(Some(hook));
        Ok(hook)
    }

    unsafe fn install_hook(&self, hook: Hook) -> Result<HookId, String> {
        let key = self.shared.next_hook_id.get() + 1;
        self.shared.next_hook_id.set(key);
        if let Hook::Fault { callback, data } = hook {
            self.shared.fault_hooks.borrow_mut().push(FaultHook {
                id: key,
                callback,
                data,
            });
        } else if matches!(hook, Hook::Instruction { .. } | Hook::Memory { .. }) {
            self.shared.observers.borrow_mut().push((key, hook));
        } else {
            return Err("Dynarmic does not support this CPU hook".into());
        }
        Ok(HookId {
            owner: self.identity,
            key,
        })
    }

    fn remove_hook(&self, hook: HookId) -> Result<(), String> {
        if hook.owner == self.identity {
            self.shared
                .observers
                .borrow_mut()
                .retain(|(id, _)| *id != hook.key);
            self.shared
                .fault_hooks
                .borrow_mut()
                .retain(|h| h.id != hook.key);
        }
        Ok(())
    }

    unsafe fn translation_hooks(&self, _hooks: Option<TranslationHooks>) -> Result<(), String> {
        Ok(())
    }

    fn retry_block(&self, _instructions: u32) -> Result<(), String> {
        Ok(())
    }

    fn request_restart(&self) -> Result<(), String> {
        Ok(())
    }

    fn accounting(&self) -> Option<NonNull<BlockAccounting>> {
        None
    }

    unsafe fn observe_backings(&self, _ranges: &[BackingObserver]) -> Result<(), String> {
        Ok(())
    }

    fn watch_stores(&self, _address: u64, _bytes: u64) -> Result<(), String> {
        Ok(())
    }

    fn hook_watched(&self, _hook: HookId, _watched: bool) -> Result<(), String> {
        Ok(())
    }

    fn precise_store_pc(&self, _on: bool) -> Result<(), String> {
        Ok(())
    }

    fn exit_counters(&self) -> Result<BTreeMap<&'static str, u64>, String> {
        let mut counters = BTreeMap::from([
            ("loop_accelerated_instructions", self.loops.skipped.get()),
            ("projected_mmio_reads", self.shared.projected_reads.get()),
        ]);
        if self.model == Model::CortexM4 {
            counters.insert("mprofile_batches", self.thumb_batches.get());
        }
        Ok(counters)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_push_tracks_every_word_in_a_batch_with_shared_ram() {
        let cpu = Core::new(Model::CortexM4).unwrap();
        let monitors = exclusive::Shared::default();
        let owner = monitors.lock().unwrap().register(64).unwrap();
        cpu.enable_parallel_ram(monitors.clone(), false);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        cpu.map_zeroed(0x4000, 0x1000, 3).unwrap();
        cpu.write_memory(0x1000, &[0x03, 0xb4]).unwrap(); // PUSH {R0,R1}
        cpu.set_reg(0, 19);
        cpu.set_reg(1, 29);
        cpu.set_reg(13, 0x4100);
        {
            let mut monitors = monitors.lock().unwrap();
            monitors.load(owner, 0x40fc, 4);
            monitors.begin_write_watch_window();
        }
        cpu.run_mprofile_batch(
            Run {
                begin: 0x1001,
                until: None,
                watchdog_us: 0,
                instructions: Some(1),
            },
            &mut |_| Ok(MProfileAction::Execute),
        )
        .unwrap();
        assert_eq!(cpu.instruction_progress(), Some(1));
        assert_eq!(cpu.shared.thumb_ram_store_callbacks.get(), 2);
        assert_eq!(cpu.reg(13), 0x40f8);
        let mut bytes = [0; 8];
        cpu.read_memory(0x40f8, &mut bytes).unwrap();
        assert_eq!(bytes, [19, 0, 0, 0, 29, 0, 0, 0]);
        assert_eq!(monitors.lock().unwrap().reservation(owner), None);
        monitors.lock().unwrap().end_write_watch_window();

        unsafe fn device_read(_: u64, _: u32, _: *mut c_void) -> u64 {
            0
        }
        unsafe fn device_write(_: u64, _: u32, _: u64, _: *mut c_void) {}
        unsafe {
            cpu.map_mmio(
                0x40fc,
                4,
                Mmio {
                    read: device_read,
                    write: device_write,
                    data: std::ptr::null_mut(),
                },
            )
            .unwrap();
        }
        assert!(cpu.shared.tracked_thumb_store_span(0x40f8, 8).is_none());
    }

    #[test]
    fn thumb_wide_transfers_match_stepping_within_and_across_pages() {
        for (stack, data) in [(0x6100u32, 0x3100u32), (0x6100, 0x3104), (0x6004, 0x3ffc)] {
            for step in [false, true] {
                let cpu = Core::new(Model::CortexM4).unwrap();
                cpu.map_zeroed(0x1000, 0x2000, 7).unwrap();
                cpu.map_zeroed(0x3000, 0x2000, 3).unwrap();
                cpu.map_zeroed(0x5000, 0x2000, 3).unwrap();
                // PUSH.W {r4,r5}; POP.W {r6,r7}; STRD r6,r7,[r0,#4];
                // LDRD r8,r9,[r0,#4]. The first opcode spans code pages.
                let code = [
                    0xe92du16, 0x0030, 0xe8bd, 0x00c0, 0xe9c0, 0x6701, 0xe9d0, 0x8901,
                ];
                let program: Vec<_> = code.into_iter().flat_map(u16::to_le_bytes).collect();
                cpu.write_memory(0x1ffe, &program).unwrap();
                cpu.set_reg(0, data - 4);
                cpu.set_reg(4, 0x1234_5678);
                cpu.set_reg(5, 0x9abc_def0);
                cpu.set_reg(13, stack);

                let exit = cpu
                    .run_mprofile_batch(
                        Run {
                            begin: 0x1fff,
                            until: step.then_some(0x200e),
                            watchdog_us: 0,
                            instructions: Some(4),
                        },
                        &mut |_| Ok(MProfileAction::Execute),
                    )
                    .unwrap();

                assert!(matches!(exit, Exit::Stopped));
                assert_eq!(cpu.instruction_progress(), Some(4));
                assert_eq!(cpu.reg(15), 0x200e);
                assert_eq!(cpu.reg(13), stack);
                assert_eq!((cpu.reg(6), cpu.reg(7)), (0x1234_5678, 0x9abc_def0));
                assert_eq!((cpu.reg(8), cpu.reg(9)), (0x1234_5678, 0x9abc_def0));
                for address in [stack - 8, data] {
                    let mut bytes = [0; 8];
                    cpu.read_memory(u64::from(address), &mut bytes).unwrap();
                    assert_eq!(u64::from_le_bytes(bytes), 0x9abc_def0_1234_5678);
                }
            }
        }
    }

    #[test]
    fn thumb_wide_pop_preserves_the_return_pc_on_the_stepped_path() {
        for step in [false, true] {
            let cpu = Core::new(Model::CortexM4).unwrap();
            cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
            cpu.map_zeroed(0x3000, 0x1000, 3).unwrap();
            // POP.W {r4-r11,pc}; WFI.
            cpu.write_memory(0x1000, &[0xbd, 0xe8, 0xf0, 0x8f, 0x30, 0xbf])
                .unwrap();
            let stack: Vec<_> = (0x2200u32..0x2208)
                .chain([0x1005])
                .flat_map(u32::to_le_bytes)
                .collect();
            cpu.write_memory(0x3100, &stack).unwrap();
            cpu.set_reg(13, 0x3100);

            let exit = cpu
                .run_mprofile_batch(
                    Run {
                        begin: 0x1001,
                        until: step.then_some(0x1004),
                        watchdog_us: 0,
                        instructions: Some(1),
                    },
                    &mut |_| Ok(MProfileAction::Execute),
                )
                .unwrap();
            assert!(matches!(exit, Exit::Stopped), "{exit:?}");
            assert_eq!(cpu.instruction_progress(), Some(1));
            assert_eq!(cpu.reg(15), 0x1004);
            assert_eq!(cpu.reg(13), 0x3124);
            assert_eq!(cpu.reg(4), 0x2200);
            assert_eq!(cpu.reg(11), 0x2207);
        }
    }

    #[test]
    fn thumb_wide_pop_replays_before_an_inline_device_read() {
        unsafe fn read(offset: u64, size: u32, data: *mut c_void) -> u64 {
            assert_eq!(size, 4);
            let reads = unsafe { &*data.cast::<Cell<u32>>() };
            reads.set(reads.get() + 1);
            10 + offset
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut c_void) {
            unreachable!()
        }

        let cpu = Core::new(Model::CortexM4).unwrap();
        let reads = Cell::new(0u32);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        unsafe {
            cpu.map_mmio(
                0x3000,
                0x1000,
                Mmio {
                    read,
                    write,
                    data: (&raw const reads).cast_mut().cast(),
                },
            )
            .unwrap();
        }
        let inline_reads = std::rc::Rc::new(Cell::new(0u32));
        let recorded_inline_reads = inline_reads.clone();
        cpu.set_inline_device(InlineDevice {
            base: 0x3000,
            bytes: 0x1000,
            access: std::rc::Rc::new(move |_, _, _| {
                recorded_inline_reads.set(recorded_inline_reads.get() + 1);
                Some(0)
            }),
        })
        .unwrap();
        // POP.W {r4,r5}; WFI.
        cpu.write_memory(0x1000, &[0xbd, 0xe8, 0x30, 0, 0x30, 0xbf])
            .unwrap();
        cpu.set_reg(13, 0x3000);
        let exit = cpu
            .run_mprofile_batch(
                Run {
                    begin: 0x1001,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(2),
                },
                &mut |_| Ok(MProfileAction::Execute),
            )
            .unwrap();
        assert!(matches!(
            exit,
            Exit::Hint(fujimod_emulator_cpu::Hint::WaitForInterrupt)
        ));
        assert_eq!(inline_reads.get(), 0);
        assert_eq!(reads.get(), 2);
        assert_eq!((cpu.reg(4), cpu.reg(5)), (10, 14));
        assert_eq!(cpu.reg(13), 0x3008);
        assert_eq!(cpu.instruction_progress(), Some(2));
    }

    #[test]
    fn tracked_stores_examine_the_entire_canonical_reservation_range() {
        const RESERVED: u64 = 0x5000;
        let cpu = Core::new(Model::CortexM4).unwrap();
        let monitors = exclusive::Shared::default();
        let owner = monitors.lock().unwrap().register(64).unwrap();
        cpu.enable_parallel_ram(monitors.clone(), false);
        {
            let mut monitors = monitors.lock().unwrap();
            monitors.load(owner, RESERVED, 4);
            assert_eq!(
                monitors.begin_write_watch_window(),
                BTreeSet::from([RESERVED])
            );
        }
        assert!(!cpu.shared.refresh_write_watches().unwrap());
        let saved = monitors.lock().unwrap().save(owner);
        cpu.shared.note_guest_store(RESERVED - 2, 2);
        {
            let mut monitors = monitors.lock().unwrap();
            monitors.restore(owner, saved);
            assert!(monitors.reservation(owner).is_some());
        }
        cpu.shared.note_guest_store(RESERVED - 2, 4);
        assert_eq!(monitors.lock().unwrap().reservation(owner), None);
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn a_peer_can_join_without_flushing_the_thumb_ram_entry() {
        const DATA: u32 = 0x3000;
        const RESERVED: u64 = 0x5000;
        let cpu = Core::new(Model::CortexM4).unwrap();
        let monitors = exclusive::Shared::default();
        let owner = monitors.lock().unwrap().register(64).unwrap();
        cpu.enable_parallel_ram(monitors.clone(), false);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        cpu.map_zeroed(u64::from(DATA), 0x1000, 3).unwrap();
        // str r1, [r0]; b 0x1000
        cpu.write_memory(0x1000, &[0x01, 0x60, 0xfd, 0xe7]).unwrap();
        cpu.set_reg(0, DATA);
        cpu.set_reg(1, 47);
        let run = |sole| {
            cpu.set_window_sole_processor(sole);
            cpu.run_mprofile_batch(
                Run {
                    begin: 0x1001,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(8),
                },
                &mut |_| Ok(MProfileAction::Execute),
            )
            .unwrap();
        };
        {
            let mut monitors = monitors.lock().unwrap();
            monitors.load(owner, RESERVED, 4);
            assert_eq!(
                monitors.begin_write_watch_window(),
                BTreeSet::from([RESERVED])
            );
        }
        run(true);
        let cached = cpu.shared.inline_page(DATA);
        assert_eq!(cached.addr() & 1, 0);
        assert!(!cached.is_null());
        let saved = monitors.lock().unwrap().save(owner);
        run(false);
        assert_eq!(cpu.shared.inline_page(DATA), cached);
        {
            let mut monitors = monitors.lock().unwrap();
            // The new run invalidated snapshots before its unmonitored stores.
            monitors.restore(owner, saved);
            assert_eq!(monitors.reservation(owner), None);
        }
        run(true);
        assert_eq!(cpu.shared.inline_page(DATA), cached);
        monitors.lock().unwrap().end_write_watch_window();
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn thumb_primask_updates_recheck_on_the_next_instruction() {
        for control in [0u32, 1] {
            let cpu = Core::new(Model::CortexM4).unwrap();
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            cpu.write_register(
                Register::Arm32(arm::Register::Control),
                &control.to_le_bytes(),
            )
            .unwrap();
            // CPSID i; CPSID i; MSR PRIMASK,r0; CPSIE i; MOVS r2,#7.
            let code = [0xb672u16, 0xb672, 0xf380, 0x8810, 0xb662, 0x2207];
            cpu.write_memory(
                0x1000,
                &code
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            cpu.set_reg(0, 0);
            let mut checks = Vec::new();
            cpu.run_mprofile_batch(
                Run {
                    begin: 0x1001,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(5),
                },
                &mut |observation| {
                    if let MProfileObservation::Recheck { pc } = observation {
                        let mut mask = [0; 4];
                        cpu.read_register(Register::Arm32(arm::Register::Primask), &mut mask)
                            .unwrap();
                        checks.push((pc, u32::from_le_bytes(mask)));
                    }
                    Ok(MProfileAction::Execute)
                },
            )
            .unwrap();
            let expected: &[(u32, u32)] = if control == 0 {
                &[(0x1002, 1), (0x1008, 0)]
            } else {
                &[]
            };
            assert_eq!(checks, expected);
            assert_eq!(cpu.instruction_progress(), Some(5));
            assert_eq!(cpu.reg(15), 0x100c);
            assert_eq!(cpu.reg(2), 7);
        }
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn thumb_halfword_reads_use_the_entry_tick_and_fall_back_at_the_deadline() {
        unsafe fn fallback(_: u64, _: u32, _: *mut c_void) -> u64 {
            0xabcd
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut c_void) {
            unreachable!()
        }

        let cpu = Core::new(Model::CortexM4).unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        let ticks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = ticks.clone();
        let read = FastMmioRead::clocked_u16(
            0,
            Arc::new(move |tick| {
                observed.lock().unwrap().push(tick);
                (tick < 104).then_some(0x1234)
            }),
        );
        read.set_enabled(true);
        unsafe {
            cpu.map_mmio_fast(
                0x3000,
                4096,
                Mmio {
                    read: fallback,
                    write,
                    data: std::ptr::null_mut(),
                },
                vec![read],
            )
            .unwrap();
        }
        // MOVS R3,#1; LDRH R0,[R1]; ADDS R3,#1; LDRH R2,[R1]; WFI.
        let code = [0x2301u16, 0x8808, 0x3301, 0x880a, 0xbf30];
        cpu.write_memory(
            0x1000,
            &code
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        cpu.set_reg(1, 0x3000);
        cpu.set_guest_clock(Clock {
            now: 100,
            phase: 0,
            ratio: timeline::Ratio::new(1, 1).unwrap(),
        })
        .unwrap();
        cpu.run_mprofile_batch(
            Run {
                begin: 0x1001,
                until: None,
                watchdog_us: 0,
                instructions: Some(8),
            },
            &mut |_| Ok(MProfileAction::Execute),
        )
        .unwrap();

        assert_eq!(*ticks.lock().unwrap(), [102, 104]);
        assert_eq!(cpu.reg(0), 0x1234);
        assert_eq!(cpu.reg(2), 0xabcd);
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn mprofile_inline_shared_stores_respect_new_physical_watches() {
        let cpu = Core::new(Model::CortexM4).unwrap();
        let monitors = exclusive::Shared::default();
        let owner = monitors.lock().unwrap().register(64).unwrap();
        cpu.enable_parallel_ram(monitors.clone(), true);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        let data = Backing::aligned_zeros(0x1000, 0x1000).unwrap();
        unsafe {
            cpu.map_physical(
                0x3000,
                0xa000 - 4,
                0x1000,
                3,
                NonNull::new(data.as_ptr()).unwrap(),
            )
            .unwrap();
        }
        // str r1, [r0]; b 0x1000
        cpu.write_memory(0x1000, &[0x01, 0x60, 0xfd, 0xe7]).unwrap();
        cpu.set_reg(0, 0x3000);
        cpu.set_reg(1, 47);
        let run = || {
            cpu.run_mprofile_batch(
                Run {
                    begin: 0x1001,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(8),
                },
                &mut |_| Ok(MProfileAction::Execute),
            )
            .unwrap();
            let mut stored = [0; 4];
            cpu.read_memory(0x3000, &mut stored).unwrap();
            assert_eq!(u32::from_le_bytes(stored), 47);
            assert_eq!(cpu.instruction_progress(), Some(8));
        };
        assert!(
            monitors
                .lock()
                .unwrap()
                .begin_write_watch_window()
                .is_empty()
        );
        run();
        assert_eq!(cpu.shared.inline_page(0x3000), data.as_ptr());
        {
            let mut monitors = monitors.lock().unwrap();
            monitors.load(owner, 0xa000, 4);
            assert_eq!(monitors.reservation(owner), None);
            monitors.end_write_watch_window();
            assert_eq!(
                monitors.begin_write_watch_window(),
                BTreeSet::from([0xa000])
            );
            monitors.load(owner, 0xa000, 4);
            assert!(monitors.reservation(owner).is_some());
        }
        // The backing starts on the previous physical page. A store there
        // can install the cached entry used by the following watched store.
        run();
        assert_eq!(cpu.shared.inline_page(0x3000).addr() & 1, 1);
        assert!(monitors.lock().unwrap().reservation(owner).is_some());
        cpu.set_reg(0, 0x3004);
        run();
        assert_eq!(monitors.lock().unwrap().reservation(owner), None);
        monitors.lock().unwrap().end_write_watch_window();
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn mprofile_inline_shared_store_demotes_an_executable_alias_when_translated() {
        let cpu = Core::new(Model::CortexM4).unwrap();
        let monitors = exclusive::Shared::default();
        cpu.enable_parallel_ram(monitors.clone(), true);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
        let data = Backing::aligned_zeros(0x1000, 0x1000).unwrap();
        for (address, permissions) in [(0x3000, 3), (0x5000, 5)] {
            unsafe {
                cpu.map_physical(
                    address,
                    0xa000,
                    0x1000,
                    permissions,
                    NonNull::new(data.as_ptr()).unwrap(),
                )
                .unwrap();
            }
        }
        // str r1, [r0]; b 0x1000
        cpu.write_memory(0x1000, &[0x01, 0x60, 0xfd, 0xe7]).unwrap();
        let run = |begin| {
            cpu.run_mprofile_batch(
                Run {
                    begin,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(8),
                },
                &mut |_| Ok(MProfileAction::Execute),
            )
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(8));
        };
        monitors.lock().unwrap().begin_write_watch_window();
        cpu.set_reg(0, 0x3000);
        cpu.set_reg(1, 0xe7fe_2001); // movs r0, #1; b .
        run(0x1001);
        assert_eq!(cpu.shared.inline_page(0x3000), data.as_ptr());
        run(0x5001);
        assert_eq!(cpu.reg(0), 1);
        assert!(cpu.shared.inline_page(0x3000).is_null());
        cpu.set_reg(0, 0x3000);
        cpu.set_reg(1, 0xe7fe_2009); // movs r0, #9; b .
        run(0x1001);
        run(0x5001);
        assert_eq!(cpu.reg(0), 9);
        monitors.lock().unwrap().end_write_watch_window();
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn mprofile_native_stores_consult_new_word_watches_in_an_existing_alias() {
        let cpu = Core::new(Model::CortexM4).unwrap();
        let monitors = exclusive::Shared::default();
        cpu.enable_parallel_ram(monitors.clone(), true);
        cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();

        let backing = Backing::aligned_zeros(0x1000, 0x1000).unwrap();
        for (address, permissions) in [(0x3000, 3), (0x5000, 5)] {
            unsafe {
                cpu.map_physical(
                    address,
                    0xa000,
                    0x1000,
                    permissions,
                    NonNull::new(backing.as_ptr()).unwrap(),
                )
                .unwrap();
            }
        }
        // str r1,[r0]; b 0x1000.
        cpu.write_memory(0x1000, &[0x01, 0x60, 0xfd, 0xe7]).unwrap();
        cpu.write_memory(0x3000, &[0xfe, 0xe7]).unwrap(); // b .
        let run = |begin, instructions| {
            cpu.run_mprofile_batch(
                Run {
                    begin,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(instructions),
                },
                &mut |_| Ok(MProfileAction::Execute),
            )
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(instructions as u64));
        };

        monitors.lock().unwrap().begin_write_watch_window();
        run(0x5001, 8);
        cpu.set_reg(0, 0x3100);
        cpu.set_reg(1, 0xe7fe_2201); // movs r2,#1; b .
        run(0x1001, 8);
        let inline = cpu.shared.inline_page(0x3100);
        assert_eq!(inline.addr() & 3, 3);
        assert_eq!(cpu.shared.thumb_ram_store_callbacks.get(), 1);

        run(0x5101, 8); // Adds words to the existing backing-page bitmap.
        assert_eq!(cpu.reg(2), 1);
        // Use the same cached virtual page and store through its writable alias.
        assert_eq!(cpu.shared.inline_page(0x3100), inline);
        cpu.set_reg(1, 0xe7fe_2209);
        run(0x1001, 8);
        run(0x5101, 8);
        assert_eq!(cpu.reg(2), 9);
        monitors.lock().unwrap().end_write_watch_window();
    }

    #[test]
    fn thumb_revalidation_covers_both_pages_of_an_instruction_and_their_aliases() {
        let ram = Backing::aligned_zeros(0x2000, 0x1000).unwrap();
        let cpu = Core::new(Model::CortexM4).unwrap();
        for base in [0x1000, 0x4000] {
            unsafe { cpu.map_backing(base, 0x2000, 7, NonNull::new(ram.as_ptr()).unwrap()) }
                .unwrap();
        }
        cpu.enable_unreported_writes();
        // movw r0, #1 across a page boundary, then a branch to itself.
        cpu.write_memory(0x1ffe, &[0x40, 0xf2, 1, 0, 0xfe, 0xe7])
            .unwrap();
        let run = |begin, expected| {
            cpu.run_mprofile_batch(
                Run {
                    begin,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(2),
                },
                &mut |_| Ok(MProfileAction::Execute),
            )
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(2));
            assert_eq!(cpu.reg(0), expected);
        };
        run(0x1fff, 1);
        run(0x4fff, 1);

        // A peer backend writes backing directly, without calling note_write.
        unsafe { ram.as_ptr().add(0x1000).write(9) };
        cpu.revalidate_code().unwrap();
        run(0x1fff, 9);
        run(0x4fff, 9);
    }

    #[test]
    fn test_dynarmic_execution() {
        let core = Core::new(Model::CortexA7).expect("create dynarmic core");
        let mut ram = vec![0u8; 0x10000];
        let ptr = NonNull::new(ram.as_mut_ptr()).unwrap();
        unsafe {
            core.map_backing(0x40000000, 0x10000, 7, ptr)
                .expect("map backing");
        }

        // ARM32 code:
        // mov r0, #42       (0xe3a0002a)
        // add r0, r0, #8    (0xe2800008)
        // wfi               (0xe320f003)
        let code: [u32; 3] = [0xe3a0002a, 0xe2800008, 0xe320f003];
        let mut code_bytes = Vec::new();
        for &w in &code {
            code_bytes.extend_from_slice(&w.to_le_bytes());
        }
        core.write_memory(0x40000000, &code_bytes)
            .expect("write code");

        let exit = core
            .run(Run {
                begin: 0x40000000,
                until: None,
                watchdog_us: 0,
                instructions: Some(10),
            })
            .expect("run");

        match exit {
            Exit::Hint(Hint::WaitForInterrupt) | Exit::Stopped => {}
            other => panic!("unexpected exit: {other:?}"),
        }

        let mut out = [0u8; 4];
        core.read_register(Register::Arm32(arm::Register::R(0)), &mut out)
            .expect("read r0");
        let r0 = u32::from_le_bytes(out);
        assert_eq!(r0, 50, "r0 should be 42 + 8 = 50");
    }

    #[test]
    fn a_translation_fault_enters_the_data_abort_vector() {
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0, 0x8000, 7).unwrap();
        // A first-level section maps VA 0–1 MiB to the same physical region.
        cpu.write_memory(0x4000, &(0x0000_0c02u32).to_le_bytes())
            .unwrap();
        cpu.write_memory(0x1000, &0xe591_0000u32.to_le_bytes())
            .unwrap(); // ldr r0, [r1]
        cpu.write_register(arm::CORE[1], &0x0200_0000u32.to_le_bytes())
            .unwrap();
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            crn,
            crm: 0,
            opc1: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        cpu.coprocessor(cp(2), Some(0x4000)).unwrap();
        cpu.coprocessor(cp(3), Some(1)).unwrap();
        cpu.coprocessor(cp(1), Some(0x0080_0001)).unwrap();
        assert!(matches!(
            cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(1)
            })
            .unwrap(),
            Exit::Stopped
        ));
        assert_eq!(unsafe { ffi::dynarmic_get_reg(cpu.inst, 15) }, 0x10);
        assert_eq!(cpu.spsr().unwrap(), 0xd3);
        assert_eq!(cpu.coprocessor(cp(5), None).unwrap(), 5);
        assert_eq!(cpu.coprocessor(cp(6), None).unwrap(), 0x0200_0000);
    }

    #[test]
    fn an_unaligned_load_reads_both_translated_pages() {
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0, 0x8000, 7).unwrap();
        cpu.write_memory(0x4000, &0x6001u32.to_le_bytes()).unwrap(); // coarse table
        for (index, physical) in [(1, 0x1000u32), (2, 0x2000), (3, 0x5000)] {
            cpu.write_memory(0x6000 + index * 4, &(physical | 0x32).to_le_bytes())
                .unwrap();
        }
        cpu.write_memory(0x1000, &0xe591_0000u32.to_le_bytes())
            .unwrap(); // ldr r0, [r1]
        cpu.write_memory(0x2ffe, &[0x12, 0x34]).unwrap();
        cpu.write_memory(0x5000, &[0x56, 0x78]).unwrap();
        cpu.write_register(arm::CORE[1], &0x2ffeu32.to_le_bytes())
            .unwrap();
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            crn,
            crm: 0,
            opc1: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        cpu.coprocessor(cp(2), Some(0x4000)).unwrap();
        cpu.coprocessor(cp(3), Some(1)).unwrap();
        cpu.coprocessor(cp(1), Some(0x0080_0001)).unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(1),
        })
        .unwrap();
        assert_eq!(unsafe { ffi::dynarmic_get_reg(cpu.inst, 0) }, 0x7856_3412);
    }
    #[test]
    fn peer_alias_write_is_visible_after_translation() {
        for allow_native in [false, true] {
            let backing = Backing::aligned_zeros(4096, 4096).unwrap();
            let ptr = NonNull::new(backing.as_ptr()).unwrap();
            let tracker = CodeTracker::default();
            let reader = Core::new_with_code_tracker(Model::CortexA7, tracker.clone()).unwrap();
            let writer = Core::new_with_code_tracker(Model::CortexA7, tracker).unwrap();
            unsafe {
                reader.map_backing(0x1000, 4096, 7, ptr).unwrap();
                writer.map_backing(0x3000, 4096, 7, ptr).unwrap();
            }
            reader
                .write_memory(0x1000, &0xe280_0001u32.to_le_bytes())
                .unwrap(); // add r0, r0, #1
            reader
                .write_memory(0x1004, &0xeaff_fffdu32.to_le_bytes())
                .unwrap(); // b 0x1000
            writer.map_zeroed(0x8000, 4096, 7).unwrap();
            writer
                .write_memory(0x8000, &0xe581_0000u32.to_le_bytes())
                .unwrap(); // str r0, [r1]
            writer
                .write_register(arm::CORE[0], &0xe280_0002u32.to_le_bytes())
                .unwrap();
            writer
                .write_register(arm::CORE[1], &0x3000u32.to_le_bytes())
                .unwrap();
            for (cpu, begin, count, window) in [
                (&reader, 0x1000, 40, allow_native),
                (&writer, 0x8000, 1, false),
                (&reader, 0x1000, 40, allow_native),
            ] {
                cpu.set_loop_window(window).unwrap();
                cpu.run(Run {
                    begin,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(count),
                })
                .unwrap();
            }
            let mut bytes = [0; 4];
            reader.read_register(arm::CORE[0], &mut bytes).unwrap();
            assert_eq!(u32::from_le_bytes(bytes), 60, "native={allow_native}");
        }
    }
    #[test]
    fn indirect_dispatch_refetches_code_written_through_a_peer_alias() {
        let backing = Backing::aligned_zeros(4096, 4096).unwrap();
        let ptr = NonNull::new(backing.as_ptr()).unwrap();
        let tracker = CodeTracker::default();
        let reader = Core::new_with_code_tracker(Model::CortexA7, tracker.clone()).unwrap();
        let writer = Core::new_with_code_tracker(Model::CortexA7, tracker).unwrap();
        unsafe {
            reader.map_backing(0x1000, 4096, 7, ptr).unwrap();
            writer.map_backing(0x3000, 4096, 7, ptr).unwrap();
        }
        reader
            .write_memory(0x1000, &0xe12f_ff11u32.to_le_bytes())
            .unwrap(); // bx r1
        reader
            .write_memory(0x1040, &0xe280_0001u32.to_le_bytes())
            .unwrap(); // add r0, r0, #1
        reader
            .write_memory(0x1044, &0xe12f_ff12u32.to_le_bytes())
            .unwrap(); // bx r2
        reader
            .write_register(arm::CORE[1], &0x1040u32.to_le_bytes())
            .unwrap();
        reader
            .write_register(arm::CORE[2], &0x1000u32.to_le_bytes())
            .unwrap();
        let run = || {
            reader.set_loop_window(true).unwrap();
            reader
                .run(Run {
                    begin: 0x1000,
                    until: None,
                    watchdog_us: 0,
                    instructions: Some(60),
                })
                .unwrap();
            assert_eq!(reader.instruction_progress(), Some(60));
            unsafe { ffi::dynarmic_get_reg(reader.inst, 0) }
        };
        assert_eq!(run(), 20);
        writer
            .write_memory(0x3040, &0xe280_0002u32.to_le_bytes())
            .unwrap();
        assert_eq!(run(), 60);
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn repeated_projected_read_observes_a_descriptor_written_in_the_same_run() {
        struct Port {
            value: u64,
            reads: Cell<u64>,
            repeats: Cell<u64>,
        }
        unsafe fn read(
            offset: u64,
            size: u32,
            _: u64,
            data: *mut c_void,
        ) -> Option<ProjectedDeviceRead> {
            assert_eq!((offset, size), (0, 4));
            let port = unsafe { &*data.cast::<Port>() };
            port.reads.set(port.reads.get() + 1);
            Some(ProjectedDeviceRead {
                value: port.value,
                window: Some(ProjectedDeviceWindow {
                    before: 100,
                    countdown_expiry: None,
                    source: 0,
                    account,
                }),
            })
        }
        unsafe fn account(_: usize, count: u64, data: *mut c_void) {
            let port = unsafe { &*data.cast::<Port>() };
            port.repeats.set(port.repeats.get() + count);
        }
        unsafe fn ordinary_read(_: u64, _: u32, _: *mut c_void) -> u64 {
            panic!("expected a projected read");
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut c_void) {
            panic!("the port is read only");
        }
        let left = Port {
            value: 19,
            reads: Cell::new(0),
            repeats: Cell::new(0),
        };
        let right = Port {
            value: 47,
            reads: Cell::new(0),
            repeats: Cell::new(0),
        };
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0, 0x8000, 7).unwrap();
        for (physical, port) in [(0x101000, &left), (0x201000, &right)] {
            unsafe {
                cpu.map_mmio_projected(
                    physical,
                    4096,
                    Mmio {
                        read: ordinary_read,
                        write,
                        data: (port as *const Port).cast_mut().cast(),
                    },
                    Vec::new(),
                    read,
                )
                .unwrap();
            }
        }
        cpu.write_memory(0x4000, &0x0000_0c02u32.to_le_bytes())
            .unwrap();
        cpu.write_memory(0x4004, &0x0010_0c02u32.to_le_bytes())
            .unwrap();
        let code = [
            0xe591_0000u32,
            0xe591_2000, // two reads of the first port
            0xe584_3000, // update the descriptor for the data page
            0xe591_5000,
            0xe591_6000, // the same address now selects the second port
            0xeaff_fffe,
        ];
        for (index, word) in code.into_iter().enumerate() {
            cpu.write_memory(0x1000 + index as u64 * 4, &word.to_le_bytes())
                .unwrap();
        }
        for (register, value) in [(1, 0x101000u32), (3, 0x0020_0c02), (4, 0x4004)] {
            cpu.write_register(arm::CORE[register], &value.to_le_bytes())
                .unwrap();
        }
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            crn,
            crm: 0,
            opc1: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        cpu.coprocessor(cp(2), Some(0x4000)).unwrap();
        cpu.coprocessor(cp(3), Some(1)).unwrap();
        cpu.coprocessor(cp(1), Some(0x0080_0001)).unwrap();
        cpu.set_device_read_anchor(Some(DeviceReadAnchor {
            entries: 0,
            clock: Clock {
                now: 0,
                phase: 0,
                ratio: timeline::Ratio::new(1, 1).unwrap(),
            },
        }));
        cpu.set_loop_window(true).unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(6),
        })
        .unwrap();
        let values = [0, 2, 5, 6].map(|r| unsafe { ffi::dynarmic_get_reg(cpu.inst, r) });
        assert_eq!(values, [19, 19, 47, 47]);
        assert_eq!(cpu.instruction_progress(), Some(6));
        #[cfg(target_endian = "little")]
        assert_eq!(cpu.shared.inline_device_reads.get(), 2);
        for port in [left, right] {
            assert_eq!((port.reads.get(), port.repeats.get()), (1, 1));
        }
    }

    #[test]
    fn cached_device_translation_follows_a_live_descriptor_write() {
        struct Probe {
            value: u64,
            reads: Cell<u32>,
        }
        unsafe fn read(offset: u64, size: u32, data: *mut c_void) -> u64 {
            let probe = unsafe { &*data.cast::<Probe>() };
            assert_eq!((offset, size), (0, 4));
            probe.reads.set(probe.reads.get() + 1);
            probe.value
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut c_void) {
            panic!("the program only reads the device");
        }
        let left = Probe {
            value: 19,
            reads: Cell::new(0),
        };
        let right = Probe {
            value: 47,
            reads: Cell::new(0),
        };
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0, 0x8000, 7).unwrap();
        for (physical, probe) in [(0x101000, &left), (0x201000, &right)] {
            unsafe {
                cpu.map_mmio(
                    physical,
                    4096,
                    Mmio {
                        read,
                        write,
                        data: (probe as *const Probe).cast_mut().cast(),
                    },
                )
                .unwrap();
            }
        }
        cpu.write_memory(0x4000, &0x0000_0c02u32.to_le_bytes())
            .unwrap();
        cpu.write_memory(0x4004, &0x0010_0c02u32.to_le_bytes())
            .unwrap();
        cpu.write_memory(0x1000, &0xe591_0000u32.to_le_bytes())
            .unwrap(); // ldr r0, [r1]
        cpu.write_memory(0x1004, &0xeaff_fffdu32.to_le_bytes())
            .unwrap(); // b 0x1000
        cpu.write_register(arm::CORE[1], &0x101000u32.to_le_bytes())
            .unwrap();
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            crn,
            crm: 0,
            opc1: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        cpu.coprocessor(cp(2), Some(0x4000)).unwrap();
        cpu.coprocessor(cp(3), Some(1)).unwrap();
        cpu.coprocessor(cp(1), Some(0x0080_0001)).unwrap();
        let run = || {
            cpu.set_loop_window(true).unwrap();
            cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(2),
            })
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(2));
            unsafe { ffi::dynarmic_get_reg(cpu.inst, 0) }
        };
        assert_eq!(run(), 19);
        assert_eq!(run(), 19);
        cpu.write_memory(0x4004, &0x0020_0c02u32.to_le_bytes())
            .unwrap();
        assert_eq!(run(), 47);
        assert_eq!((left.reads.get(), right.reads.get()), (2, 1));
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn native_store_through_a_virtual_alias_clears_the_exclusive_reservation() {
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0, 0x8000, 7).unwrap();
        for address in [0x4000, 0x4004] {
            cpu.write_memory(address, &0x0000_0c02u32.to_le_bytes())
                .unwrap();
        }
        cpu.write_memory(0x2000, &47u32.to_le_bytes()).unwrap();
        let instructions = [
            0xe583_0000u32, // str r0, [r3] primes the writable translation
            0xe192_0f9f,    // ldrex r0, [r2]
            0xe583_0000,    // str r0, [r3] stores the same value via the alias
            0xe182_4f90,    // strex r4, r0, [r2]
            0xeaff_fffe,    // b .
        ];
        for (index, instruction) in instructions.into_iter().enumerate() {
            cpu.write_memory(0x1000 + 4 * index as u64, &instruction.to_le_bytes())
                .unwrap();
        }
        for (index, value) in [(0, 47u32), (2, 0x2000), (3, 0x102000)] {
            cpu.write_register(arm::CORE[index], &value.to_le_bytes())
                .unwrap();
        }
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            crn,
            crm: 0,
            opc1: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        cpu.coprocessor(cp(2), Some(0x4000)).unwrap();
        cpu.coprocessor(cp(3), Some(1)).unwrap();
        cpu.coprocessor(cp(1), Some(0x0080_0001)).unwrap();
        let monitors = exclusive::Shared::default();
        let owner = monitors.lock().unwrap().register(64).unwrap();
        cpu.set_armv7a_owner_exclusives(true).unwrap();
        cpu.set_armv7a_exclusive_context(monitors.clone(), owner);
        cpu.set_loop_window(true).unwrap();
        cpu.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(12),
        })
        .unwrap();
        assert_eq!(cpu.instruction_progress(), Some(12));
        assert_eq!(cpu.shared.inlined_exclusives.get(), 2);
        assert_eq!(unsafe { ffi::dynarmic_get_reg(cpu.inst, 4) }, 1);
        assert_eq!(monitors.lock().unwrap().reservation(owner), None);
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn native_load_after_register_updates_uses_its_own_entry_tick() {
        unsafe fn normal_read(_: u64, _: u32, _: *mut c_void) -> u64 {
            panic!("the projected read should not fall back");
        }
        unsafe fn write(_: u64, _: u32, _: u64, _: *mut c_void) {
            panic!("the program only reads");
        }
        unsafe fn read(
            offset: u64,
            size: u32,
            tick: u64,
            data: *mut c_void,
        ) -> Option<ProjectedDeviceRead> {
            assert_eq!((offset, size), (0, 4));
            let observed = unsafe { &*data.cast::<RefCell<Vec<u64>>>() };
            observed.borrow_mut().push(tick);
            Some(ProjectedDeviceRead {
                value: 42,
                window: None,
            })
        }
        for mapped in [true, false] {
            let cpu = Core::new(Model::CortexA7).unwrap();
            cpu.map_zeroed(0x1000, 4096, 7).unwrap();
            let instructions = [
                0xe3a0_0005u32,
                0xe280_0007,
                0xe591_0000,
                0xe280_0001,
                0xe592_0000,
                0xeaff_fffe,
            ];
            for (index, instruction) in instructions.into_iter().enumerate() {
                cpu.write_memory(0x1000 + 4 * index as u64, &instruction.to_le_bytes())
                    .unwrap();
            }
            cpu.write_register(arm::CORE[1], &0x8000u32.to_le_bytes())
                .unwrap();
            cpu.write_register(arm::CORE[2], &0x8000u32.to_le_bytes())
                .unwrap();
            let observed = RefCell::new(Vec::<u64>::new());
            if mapped {
                unsafe {
                    cpu.map_mmio_projected(
                        0x8000,
                        4096,
                        Mmio {
                            read: normal_read,
                            write,
                            data: (&observed as *const RefCell<Vec<u64>>).cast_mut().cast(),
                        },
                        Vec::new(),
                        read,
                    )
                    .unwrap();
                }
            }
            cpu.set_device_read_anchor(Some(DeviceReadAnchor {
                entries: 0,
                clock: Clock {
                    now: 100,
                    phase: 0,
                    ratio: timeline::Ratio::new(1, 1).unwrap(),
                },
            }));
            cpu.set_loop_window(true).unwrap();
            let result = cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(8),
            });
            let loaded = unsafe { ffi::dynarmic_get_reg(cpu.inst, 0) };
            if mapped {
                result.unwrap();
                assert_eq!(*observed.borrow(), [102, 104]);
                assert_eq!(cpu.instruction_progress(), Some(8));
                assert_eq!(loaded, 42);
            } else {
                assert!(matches!(
                    result,
                    Err(ExecutionError::Memory {
                        fault: Fault::ReadUnmapped,
                        ..
                    })
                ));
                assert_eq!(cpu.instruction_progress(), Some(2));
                assert_eq!(loaded, 12);
            }
        }
    }

    #[test]
    fn disabled_mmu_and_enabled_translation_use_distinct_keys() {
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0, 0x102000, 7).unwrap();
        for (address, add) in [(0x1000, 0xe280_0001u32), (0x101000, 0xe280_0002u32)] {
            cpu.write_memory(address, &add.to_le_bytes()).unwrap();
            cpu.write_memory(address + 4, &0xeaff_fffdu32.to_le_bytes())
                .unwrap();
        }
        cpu.write_memory(0x4000, &0x0010_0c02u32.to_le_bytes())
            .unwrap();
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            crn,
            crm: 0,
            opc1: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        let run = |expected| {
            cpu.set_loop_window(true).unwrap();
            cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(8),
            })
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(8));
            assert_eq!(unsafe { ffi::dynarmic_get_reg(cpu.inst, 0) }, expected);
        };
        run(4);
        cpu.coprocessor(cp(2), Some(0x4000)).unwrap();
        cpu.coprocessor(cp(3), Some(1)).unwrap();
        cpu.coprocessor(cp(1), Some(0x0080_0001)).unwrap();
        run(12);
        cpu.coprocessor(cp(2), Some(0x4008)).unwrap();
        cpu.coprocessor(cp(1), Some(0x0080_1001)).unwrap();
        run(20);
        cpu.coprocessor(cp(1), Some(0x0080_1000)).unwrap();
        run(24);
        if cfg!(target_arch = "aarch64") {
            assert_eq!(cpu.shared.contexts.borrow().len(), 2);
            assert_eq!(cpu.shared.control_flushes.get(), 3);
        }
    }

    #[test]
    fn native_conditional_block_stops_at_the_instruction_budget() {
        for (cpsr, expected) in [(0x4000_00d3u32, 2), (0x0000_00d3, 0)] {
            let core = Core::new(Model::CortexA7).unwrap();
            core.map_zeroed(0x1000, 4096, 7).unwrap();
            for address in [0x1000, 0x1004, 0x1008, 0x100c] {
                // addeq r0, r0, #1
                core.write_memory(address, &0x0280_0001u32.to_le_bytes())
                    .unwrap();
            }
            // b .
            core.write_memory(0x1010, &0xeaff_fffeu32.to_le_bytes())
                .unwrap();
            core.write_register(arm::CPSR, &cpsr.to_le_bytes()).unwrap();
            core.set_loop_window(true).unwrap();
            core.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(2),
            })
            .unwrap();
            assert_eq!(core.instruction_progress(), Some(2));
            assert_eq!(unsafe { ffi::dynarmic_get_reg(core.inst, 0) }, expected);
            assert_eq!(unsafe { ffi::dynarmic_get_reg(core.inst, 15) }, 0x1008);
        }
    }

    #[test]
    fn native_backward_branch_counts_taken_and_fallthrough_paths() {
        let core = Core::new(Model::CortexA7).unwrap();
        core.map_zeroed(0x1000, 4096, 7).unwrap();
        for (offset, word) in [
            (0, 0xe280_0001u32), // add r0, r0, #1
            (4, 0xaaff_fffd),    // bge 0x1000
            (8, 0xe280_0002),    // add r0, r0, #2
            (12, 0xeaff_fffe),   // b .
        ] {
            core.write_memory(0x1000 + offset, &word.to_le_bytes())
                .unwrap();
        }
        for (cpsr, expected_pc, expected_value) in
            [(0x0000_00d3, 0x1004, 1), (0x8000_00d3, 0x100c, 2)]
        {
            core.set_cpsr(cpsr).unwrap();
            core.write_register(arm::CORE[0], &0u32.to_le_bytes())
                .unwrap();
            core.set_loop_window(true).unwrap();
            core.run(Run {
                begin: 0x1004,
                until: None,
                watchdog_us: 0,
                instructions: Some(2),
            })
            .unwrap();
            assert_eq!(core.instruction_progress(), Some(2));
            assert_eq!(
                unsafe { ffi::dynarmic_get_reg(core.inst, 0) },
                expected_value
            );
            assert_eq!(unsafe { ffi::dynarmic_get_reg(core.inst, 15) }, expected_pc);
        }
    }

    #[test]
    fn same_guest_pc_uses_the_current_translation_context() {
        let core = Core::new(Model::CortexA7).unwrap();
        core.map_zeroed(0, 0x102000, 7).unwrap();
        core.write_memory(0x4000, &0x0000_0c02u32.to_le_bytes())
            .unwrap();
        core.write_memory(0x8000, &0x0010_0c02u32.to_le_bytes())
            .unwrap();
        for (address, add) in [(0x1000, 0xe280_0001u32), (0x101000, 0xe280_0002u32)] {
            core.write_memory(address, &add.to_le_bytes()).unwrap();
            core.write_memory(address + 4, &0xeaff_fffdu32.to_le_bytes())
                .unwrap();
        }
        let cp = |crn| arm::Coprocessor {
            cp: 15,
            crn,
            crm: 0,
            opc1: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        core.coprocessor(cp(3), Some(1)).unwrap();
        core.coprocessor(cp(1), Some(0x0080_0001)).unwrap();
        for (ttbr, expected) in [(0x4000, 20), (0x8000, 60), (0x4000, 80)] {
            core.coprocessor(cp(2), Some(ttbr)).unwrap();
            core.set_loop_window(true).unwrap();
            core.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(40),
            })
            .unwrap();
            assert_eq!(core.instruction_progress(), Some(40));
            let mut bytes = [0; 4];
            core.read_register(arm::CORE[0], &mut bytes).unwrap();
            assert_eq!(u32::from_le_bytes(bytes), expected);
        }
        if cfg!(target_arch = "aarch64") {
            assert_eq!(core.shared.contexts.borrow().len(), 2);
        }
        assert_eq!(core.shared.memory_flushes.get(), 0);

        // Rewrite a live table entry without changing TTBR, then return to
        // the identical virtual PC. The former code must not be reused.
        core.write_memory(0x4000, &0x0010_0c02u32.to_le_bytes())
            .unwrap();
        core.set_loop_window(true).unwrap();
        core.run(Run {
            begin: 0x1000,
            until: None,
            watchdog_us: 0,
            instructions: Some(40),
        })
        .unwrap();
        assert_eq!(unsafe { ffi::dynarmic_get_reg(core.inst, 0) }, 120);
        if cfg!(target_arch = "aarch64") {
            assert_eq!(core.shared.contexts.borrow().len(), 2);
        }
        assert_eq!(core.shared.memory_flushes.get(), 1);
    }
    #[test]
    fn cached_loop_proof_checks_changed_instructions() {
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0x1000, 4096, 7).unwrap();
        cpu.write_memory(0x1004, &0xe250_0001u32.to_le_bytes())
            .unwrap(); // subs r0, r0, #1
        cpu.write_memory(0x1008, &0xaaff_fffcu32.to_le_bytes())
            .unwrap(); // bge 0x1000
        for value in [1u32, 1, 2] {
            cpu.write_memory(0x1000, &(0xe3a0_1000u32 | value).to_le_bytes())
                .unwrap();
            cpu.write_register(arm::CORE[0], &5u32.to_le_bytes())
                .unwrap();
            cpu.set_loop_window(true).unwrap();
            let skipped = cpu.loops.skipped.get();
            cpu.run(Run {
                begin: 0x1000,
                until: None,
                watchdog_us: 0,
                instructions: Some(18),
            })
            .unwrap();
            assert_eq!(cpu.instruction_progress(), Some(18));
            assert_eq!(unsafe { ffi::dynarmic_get_reg(cpu.inst, 1) }, value);
            assert!(cpu.loops.skipped.get() > skipped);
        }
    }
}
