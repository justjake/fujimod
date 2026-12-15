//! Shared backing identities, translated bytes and alias-coherent code writes.
//! Only the CPU backend uses this execution mechanism. It never supplies a
//! device with program inspection or private RAM predicates.
pub(crate) trait CodeOwner {
    fn watch_code(&self, address: u64, bytes: u64) -> Result<(), String>;
    fn invalidate_backing_page(&self, backing_page: usize) -> Result<(), String>;
    fn prepare_code_write(&self) -> Result<(), String>;
}
use fujimod_emulator_cpu::ExecutionPolicy;
use fujimod_emulator_cpu::exclusive;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap as StdMap, HashSet as StdSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Multiplicative hash for the small integer keys of the per-run lookups.
/// The keys are processor ids and page numbers, never attacker chosen, so a
/// keyed hash would only cost time on every run and block.
#[derive(Default)]
pub(crate) struct IntegerHasher(u64);
impl Hasher for IntegerHasher {
    fn finish(&self) -> u64 {
        // The multiply leaves the low bits of a 4 KiB-aligned key zero, and
        // the table indexes buckets by the low bits: rotate high bits down.
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(byte)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }
    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}
pub(crate) type HashMap<K, V> = StdMap<K, V, BuildHasherDefault<IntegerHasher>>;
type HashSet<K> = StdSet<K, BuildHasherDefault<IntegerHasher>>;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
struct View {
    core: usize,
    address: u64,
    pointer: usize,
    bytes: usize,
    physical: Option<u64>,
}
struct Chunks<'a> {
    views: &'a [View],
    core: usize,
    cursor: u64,
    end: u64,
    require_backing: bool,
}
impl<'a> Chunks<'a> {
    fn new(
        views: &'a [View],
        core: usize,
        address: u64,
        bytes: usize,
        require_backing: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            views,
            core,
            cursor: address,
            end: address
                .checked_add(bytes as u64)
                .ok_or("CPU memory range overflow")?,
            require_backing,
        })
    }
}
impl Iterator for Chunks<'_> {
    type Item = Result<(usize, usize), String>;
    fn next(&mut self) -> Option<Self::Item> {
        while self.cursor < self.end {
            if let Some(v) = self.views.iter().find(|v| {
                v.core == self.core
                    && self.cursor >= v.address
                    && self.cursor < v.address + v.bytes as u64
            }) {
                let bytes = (self.end.min(v.address + v.bytes as u64) - self.cursor) as usize;
                let pointer = v.pointer + (self.cursor - v.address) as usize;
                self.cursor += bytes as u64;
                return Some(Ok((pointer, bytes)));
            }
            if self.require_backing {
                let address = self.cursor;
                self.cursor = self.end;
                return Some(Err(format!(
                    "CPU memory has no owned backing at {address:#x}"
                )));
            }
            self.cursor = self
                .views
                .iter()
                .filter(|v| v.core == self.core && v.address > self.cursor)
                .map(|v| v.address)
                .min()
                .unwrap_or(self.end)
                .min(self.end);
        }
        None
    }
}
// Unicorn's store-watch bitmap uses 1 KiB regions, independent of the
// 4 KiB backing pages used for code invalidation.
const WATCH_BYTES: usize = 1024;
const WATCHES_PER_PAGE: usize = 4096 / WATCH_BYTES;

struct Page {
    bits: Box<[u64; 64]>,
    watches: u8,
}
#[derive(Clone, Copy, PartialEq)]
struct Invalidation {
    core: usize,
    backing: usize,
}
#[derive(Default)]
struct State {
    cores: Vec<bool>,
    views: Vec<View>,
    bindings: Vec<View>,
    // Consecutive DMA writes tend to touch the same page. This proves only
    // the correspondence of host and physical bytes, never write visibility.
    validated_page: Option<(usize, u64)>,
    pages: HashMap<usize, Page>,
    watches: HashMap<usize, Vec<u64>>,
    exclusive_pages: HashSet<u64>,
    invalidations: Vec<Invalidation>,
    invalidation_owners: Vec<Arc<AtomicBool>>,
    active: HashSet<usize>,
    run_policies: HashMap<usize, (ExecutionPolicy, bool)>,
    parked: HashMap<usize, usize>,
    owner_barrier: Option<usize>,
}
/// Thread-safe ownership for memory identities and cross-processor code
/// coherence. It contains no CPU handles; each processor creates its own
/// thread-affine [`Memory`] view inside its owner thread.
#[derive(Clone)]
pub struct SharedMemory {
    state: Arc<Mutex<State>>,
    // A processor may cache that a data page has no translated code until
    // the next backing page receives a translation.
    code_pages: Arc<AtomicU64>,
    monitors: exclusive::Shared,
    window_write_watches: Arc<AtomicBool>,
    data_lines: Arc<std::sync::OnceLock<Arc<crate::rprofile::data_cache::Lines>>>,
}
impl Default for SharedMemory {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            code_pages: Arc::default(),
            monitors: Arc::new(exclusive::SpinMutex::new(exclusive::Monitors::default())),
            window_write_watches: Arc::default(),
            data_lines: Arc::default(),
        }
    }
}
impl SharedMemory {
    /// Create the thread-affine view used by one processor owner thread.
    pub fn processor(&self) -> Memory {
        Memory {
            shared: self.clone(),
            local: Rc::new(Local::default()),
            monitors: self.monitors.clone(),
        }
    }
    pub fn exclusive_domain(&self) -> exclusive::Shared {
        self.monitors.clone()
    }

    /// Activate reservation watches with the processor cohort stopped. Each
    /// A-profile worker installs its queued watches before it can execute.
    pub fn begin_exclusive_window(&self) -> Result<ExclusiveWindow<'_>, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "shared CPU memory poisoned")?;
        if !state.run_policies.is_empty() {
            return Err("arming exclusive watches requires stopped processors".into());
        }
        let pages = self
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")
            .map(|mut monitors| {
                // Parallel windows check store-conditionals by value,
                // QEMU-style (ABA passes); unit tests here exercise the
                // page watches instead.
                monitors.set_value_checked(!cfg!(test));
                monitors.begin_write_watch_window()
            })?;
        let State {
            bindings,
            views,
            exclusive_pages,
            watches,
            ..
        } = &mut *state;
        for page in pages {
            Memory::watch_physical_page(bindings, views, page, watches);
            exclusive_pages.insert(page);
        }
        self.window_write_watches.store(true, Ordering::Release);
        Ok(ExclusiveWindow { memory: self })
    }
    /// The dirty-line owners shared by every data cache of this memory space.
    pub(crate) fn data_lines(
        &self,
        geometry: crate::rprofile::data_cache::Geometry,
    ) -> Result<Arc<crate::rprofile::data_cache::Lines>, String> {
        if let Some(lines) = self.data_lines.get() {
            if lines.geometry() != geometry {
                return Err(
                    "processors sharing memory declare different data-cache geometry".into(),
                );
            }
            return Ok(lines.clone());
        }
        let lines = Arc::new(crate::rprofile::data_cache::Lines::new(geometry)?);
        Ok(self.data_lines.get_or_init(|| lines).clone())
    }
}

pub struct ExclusiveWindow<'a> {
    memory: &'a SharedMemory,
}

impl Drop for ExclusiveWindow<'_> {
    fn drop(&mut self) {
        self.memory
            .monitors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .end_write_watch_window();
        self.memory
            .window_write_watches
            .store(false, Ordering::Release);
    }
}
#[derive(Default)]
struct Local {
    cores: RefCell<HashMap<usize, Weak<dyn CodeOwner>>>,
    active: Cell<Option<usize>>,
    invalidations_pending: Arc<AtomicBool>,
    stores: [Cell<Option<StorePage>>; 8],
}

#[derive(Clone, Copy)]
struct StorePage {
    core: usize,
    address: u64,
    physical: u64,
    code_pages: u64,
}
#[derive(Clone)]
pub struct Memory {
    shared: SharedMemory,
    local: Rc<Local>,
    pub(crate) monitors: exclusive::Shared,
}
pub(crate) struct RunReservation<'a> {
    memory: &'a Memory,
    core: usize,
}
pub(crate) struct OwnerBarrierLease {
    shared: SharedMemory,
    core: usize,
}
impl Drop for OwnerBarrierLease {
    fn drop(&mut self) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.owner_barrier == Some(self.core) {
            state.owner_barrier = None;
        }
    }
}
impl Drop for RunReservation<'_> {
    fn drop(&mut self) {
        self.memory.finish_run(self.core);
    }
}
impl Default for Memory {
    fn default() -> Self {
        SharedMemory::default().processor()
    }
}
impl Memory {
    /// Return the send-safe cross-thread coordinator for this memory space.
    pub fn shared(&self) -> SharedMemory {
        self.shared.clone()
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    pub(crate) fn require_stopped(&self) -> Result<(), String> {
        if !Self::quiescent(&self.state()) {
            return Err("memory mapping requires all processors to be stopped".into());
        }
        Ok(())
    }
    pub(crate) fn acquire_owner_barrier(&self, core: usize) -> Option<OwnerBarrierLease> {
        let mut state = self.state();
        let has_peer = state
            .cores
            .iter()
            .enumerate()
            .any(|(id, live)| id != core && *live);
        let all_parked = state
            .run_policies
            .keys()
            .all(|id| state.active.contains(id) && state.parked.get(id).copied().unwrap_or(0) != 0);
        if !has_peer
            || state.owner_barrier.is_some()
            || !state.run_policies.contains_key(&core)
            || !state.active.contains(&core)
            || state.parked.get(&core).copied().unwrap_or(0) == 0
            || !all_parked
        {
            return None;
        }
        state.owner_barrier = Some(core);
        Some(OwnerBarrierLease {
            shared: self.shared.clone(),
            core,
        })
    }
    fn quiescent(state: &State) -> bool {
        Self::quiescent_except(state, None)
    }
    fn quiescent_except(state: &State, allowed: Option<usize>) -> bool {
        state
            .active
            .iter()
            .all(|core| Some(*core) == allowed || state.parked.get(core).copied().unwrap_or(0) != 0)
    }
    pub(crate) fn set_parked(&self, core: usize, parked: bool) -> Result<(), String> {
        let mut state = self.state();
        if !parked && state.owner_barrier.is_some_and(|owner| owner != core) {
            return Err(
                "cannot resume a peer during another processor's synchronization barrier".into(),
            );
        }
        if !state.active.contains(&core) {
            return Err("cannot park a processor outside a run".into());
        }
        if parked {
            *state.parked.entry(core).or_default() += 1;
        } else {
            let depth = state
                .parked
                .get_mut(&core)
                .ok_or("processor is not parked")?;
            *depth -= 1;
            if *depth == 0 {
                state.parked.remove(&core);
            }
        }
        Ok(())
    }
    pub(crate) fn reserve_run(
        &self,
        core: usize,
        policy: ExecutionPolicy,
        parallel_tcg: bool,
    ) -> Result<RunReservation<'_>, String> {
        let mut state = self.state();
        if state.owner_barrier.is_some_and(|owner| owner != core) {
            return Err("a peer run is held at an owner synchronization barrier".into());
        }
        if state.run_policies.contains_key(&core) {
            return Err("processor is already running".into());
        }
        if !state.run_policies.is_empty()
            && (policy != ExecutionPolicy::Interactive
                || !parallel_tcg
                || state
                    .run_policies
                    .values()
                    .any(|(active, parallel)| *active != ExecutionPolicy::Interactive || !parallel))
        {
            return Err(
                "concurrent processor runs require interactive execution policy and parallel TCG on every processor".into(),
            );
        }
        state.run_policies.insert(core, (policy, parallel_tcg));
        Ok(RunReservation { memory: self, core })
    }
    pub(crate) fn run_reserved(&self, core: usize) -> bool {
        self.state().run_policies.contains_key(&core)
    }
    fn finish_run(&self, core: usize) {
        if self.local.active.get() == Some(core) {
            self.end();
        }
        let mut state = self.state();
        state.active.remove(&core);
        state.run_policies.remove(&core);
        state.parked.remove(&core);
    }
    pub(crate) fn register(&self, core: Weak<dyn CodeOwner>) -> usize {
        let mut s = self.state();
        let id = s.cores.len();
        s.cores.push(true);
        s.invalidation_owners
            .push(self.local.invalidations_pending.clone());
        let capacity = s.cores.len().saturating_mul(s.pages.len());
        let len = s.invalidations.len();
        s.invalidations.reserve(capacity.saturating_sub(len));
        self.local.cores.borrow_mut().insert(id, core);
        id
    }
    pub(crate) fn start(&self, core: usize) -> Result<(), String> {
        let mut state = self.state();
        if !state.run_policies.contains_key(&core) {
            return Err("processor run was not reserved".into());
        }
        if !state.active.insert(core) {
            return Err("processor is already running".into());
        }
        state.parked.remove(&core);
        self.local.active.set(Some(core));
        Ok(())
    }
    pub(crate) fn end(&self) {
        let active = self.local.active.replace(None);
        let mut state = self.state();
        if let Some(active) = active {
            state.active.remove(&active);
            state.parked.remove(&active);
        }
    }
    pub(crate) fn validate_mapping(
        &self,
        pointer: usize,
        bytes: usize,
        physical: Option<u64>,
    ) -> Result<(), String> {
        let Some(physical) = physical else {
            return Ok(());
        };
        Self::validate_span(&self.state().bindings, pointer, bytes, physical)
    }
    fn validate_span(
        bindings: &[View],
        pointer: usize,
        bytes: usize,
        physical: u64,
    ) -> Result<(), String> {
        for v in bindings {
            let Some(other) = v.physical else {
                continue;
            };
            let begin = pointer.max(v.pointer);
            let end = (pointer + bytes).min(v.pointer + v.bytes);
            if begin < end
                && physical + (begin - pointer) as u64 != other + (begin - v.pointer) as u64
            {
                return Err("shared backing has conflicting physical RAM identities".into());
            }
            let begin = physical.max(other);
            let end = (physical + bytes as u64).min(other + v.bytes as u64);
            if begin < end
                && pointer + (begin - physical) as usize != v.pointer + (begin - other) as usize
            {
                return Err("physical RAM identity has different shared backing".into());
            }
        }
        Ok(())
    }
    pub(crate) fn declare(
        &self,
        core: usize,
        address: u64,
        pointer: usize,
        bytes: usize,
        physical: Option<u64>,
    ) {
        let mut s = self.state();
        s.validated_page = None;
        s.bindings.push(View {
            core,
            address,
            pointer,
            bytes,
            physical,
        });
        let capacity = s.bindings.len() + s.cores.len() * 4;
        let len = s.views.len();
        s.views.reserve(capacity.saturating_sub(len));
    }
    /// The backings declared for `core`: external mutable memory a whole-board
    /// keyframe must own. Aliases of one backing appear once per alias.
    pub(crate) fn backings(&self, core: usize) -> Vec<(std::ptr::NonNull<u8>, usize)> {
        self.state()
            .bindings
            .iter()
            .filter(|v| v.core == core)
            .filter_map(|v| Some((std::ptr::NonNull::new(v.pointer as *mut u8)?, v.bytes)))
            .collect()
    }
    pub(crate) fn undeclare(&self, core: usize, address: u64, bytes: usize) {
        let mut s = self.state();
        s.validated_page = None;
        Self::remove_range(&mut s.bindings, core, address, bytes);
    }
    pub(crate) fn forget(&self, core: usize) {
        let mut s = self.state();
        s.views.retain(|v| v.core != core);
        s.validated_page = None;
        s.bindings.retain(|v| v.core != core);
        s.watches.remove(&core);
        s.invalidations
            .retain(|invalidation| invalidation.core != core);
        s.cores[core] = false;
        let mut local = self.local.cores.borrow_mut();
        local.remove(&core);
        if !s
            .invalidations
            .iter()
            .any(|entry| local.contains_key(&entry.core))
        {
            self.local
                .invalidations_pending
                .store(false, Ordering::Release);
        }
    }
    pub(crate) fn map(
        &self,
        core: usize,
        address: u64,
        pointer: usize,
        bytes: usize,
        physical: Option<u64>,
    ) {
        for store in &self.local.stores {
            store.set(None);
        }
        let mut s = self.state();
        let view = View {
            core,
            address,
            pointer,
            bytes,
            physical,
        };
        // A newly mapped alias must watch code already translated elsewhere.
        let State {
            bindings,
            exclusive_pages,
            pages,
            watches,
            ..
        } = &mut *s;
        for (&base, page) in pages.iter() {
            Self::watch_aliases(&[view], base, page.watches, watches);
        }
        for &page in exclusive_pages.iter() {
            Self::watch_physical_page(bindings, &[view], page, watches);
        }
        s.views.push(view);
    }
    pub(crate) fn unmap(&self, core: usize, address: u64, bytes: usize) {
        for store in &self.local.stores {
            store.set(None);
        }
        Self::remove_range(&mut self.state().views, core, address, bytes);
    }
    fn remove_range(views: &mut Vec<View>, core: usize, address: u64, bytes: usize) {
        let end = address + bytes as u64;
        let mut i = 0;
        while i < views.len() {
            let v = views[i];
            if v.core != core || v.address >= end || address >= v.address + v.bytes as u64 {
                i += 1;
                continue;
            }
            let left = v.address < address;
            if left {
                views[i].bytes = (address - v.address) as usize;
            }
            if v.address + v.bytes as u64 > end {
                let right = View {
                    address: end,
                    pointer: v.pointer + (end - v.address) as usize,
                    bytes: (v.address + v.bytes as u64 - end) as usize,
                    core,
                    physical: v.physical.map(|p| p + end - v.address),
                };
                if left {
                    views.push(right);
                } else {
                    views[i] = right;
                }
            } else if !left {
                views.swap_remove(i);
                continue;
            }
            i += 1;
        }
    }
    fn watch_aliases(
        views: &[View],
        base: usize,
        watches: u8,
        out: &mut HashMap<usize, Vec<u64>>,
    ) -> bool {
        let mut queued = false;
        for block in 0..WATCHES_PER_PAGE {
            if watches & (1 << block) == 0 {
                continue;
            }
            let start = base + block * WATCH_BYTES;
            queued |= Self::watch_backing_span(views, start, start + WATCH_BYTES, out);
        }
        queued
    }

    fn watch_backing_span(
        views: &[View],
        start: usize,
        stop: usize,
        out: &mut HashMap<usize, Vec<u64>>,
    ) -> bool {
        let granule = WATCH_BYTES as u64;
        let mut queued = false;
        for view in views {
            let begin = start.max(view.pointer);
            let end = stop.min(view.pointer + view.bytes);
            if begin < end {
                let first = (view.address + (begin - view.pointer) as u64) / granule;
                let last = (view.address + (end - view.pointer - 1) as u64) / granule;
                out.entry(view.core)
                    .or_default()
                    .extend((first..=last).map(|page| page * granule));
                queued = true;
            }
        }
        queued
    }

    fn watch_physical_page(
        bindings: &[View],
        views: &[View],
        page: u64,
        out: &mut HashMap<usize, Vec<u64>>,
    ) {
        let mut covered = HashSet::default();
        for binding in bindings {
            let Some(physical) = binding.physical else {
                continue;
            };
            let first = page.max(physical);
            let end = page
                .saturating_add(exclusive::WRITE_WATCH_PAGE)
                .min(physical + binding.bytes as u64);
            if first < end {
                let start = binding.pointer + (first - physical) as usize;
                let stop = binding.pointer + (end - physical) as usize;
                if covered.insert((start, stop)) {
                    Self::watch_backing_span(views, start, stop, out);
                }
            }
        }
    }

    pub(crate) fn window_write_watches(&self) -> bool {
        self.shared.window_write_watches.load(Ordering::Acquire)
    }
    fn invalidation_aliases(
        views: &[View],
        backing: usize,
        out: &mut Vec<Invalidation>,
        owners: &[Arc<AtomicBool>],
    ) {
        for v in views {
            let begin = backing.max(v.pointer);
            let end = (backing + 4096).min(v.pointer + v.bytes);
            if begin >= end {
                continue;
            }
            let invalidation = Invalidation {
                core: v.core,
                backing,
            };
            // One backing-page invalidation covers every guest alias and every
            // translation made before its processor flushes.
            if !out.contains(&invalidation) {
                out.push(invalidation);
                if let Some(owner) = owners.get(v.core) {
                    owner.store(true, Ordering::Release);
                }
            }
        }
    }
    fn canonical_pointer(views: &[View], pointer: usize, bytes: usize) -> Option<u64> {
        views.iter().find_map(|v| {
            if pointer >= v.pointer && pointer.checked_add(bytes)? <= v.pointer + v.bytes {
                v.physical.map(|p| p + (pointer - v.pointer) as u64)
            } else {
                None
            }
        })
    }
    pub(crate) fn canonical(&self, core: usize, address: u64, bytes: usize) -> Result<u64, String> {
        let s = self.state();
        let (pointer, _) = Chunks::new(&s.views, core, address, bytes, true)?
            .next()
            .ok_or("empty exclusive range")??;
        Self::canonical_pointer(&s.bindings, pointer, bytes)
            .ok_or_else(|| "exclusive is outside checked physical RAM views".into())
    }
    pub(crate) fn watch_exclusive(
        &self,
        core: usize,
        address: u64,
        bytes: usize,
    ) -> Result<(), String> {
        {
            let mut s = self.state();
            let (pointer, _) = Chunks::new(&s.views, core, address, bytes, true)?
                .next()
                .ok_or("empty exclusive range")??;
            let State { views, watches, .. } = &mut *s;
            for page in ((pointer & !4095)..=((pointer + bytes - 1) & !4095)).step_by(4096) {
                Self::watch_aliases(views, page, (1 << WATCHES_PER_PAGE) - 1, watches);
            }
        }
        self.apply_watches()
    }
    /// The 4 KiB guest pages of `[begin, end)` that hold translated code, or
    /// None when part of the range has no owned memory (code there is not
    /// tracked). A bounded code observer re-translates just these pages.
    pub(crate) fn translated_pages(&self, core: usize, begin: u64, end: u64) -> Option<Vec<u64>> {
        let s = self.state();
        let bytes = end.checked_sub(begin)? as usize;
        let mut guest = begin;
        let mut pages = std::collections::BTreeSet::new();
        for chunk in Chunks::new(&s.views, core, begin, bytes, true).ok()? {
            let (pointer, length) = chunk.ok()?;
            let mut host = pointer & !4095;
            while host < pointer + length {
                if s.pages.contains_key(&host) {
                    let low = guest + (host.max(pointer) - pointer) as u64;
                    let high = guest + ((host + 4096).min(pointer + length) - pointer) as u64;
                    pages.extend(((low & !4095)..high).step_by(4096));
                }
                host += 4096;
            }
            guest += length as u64;
        }
        Some(pages.into_iter().collect())
    }
    pub(crate) fn note_code(
        &self,
        core: usize,
        address: u64,
        bytes: usize,
    ) -> Result<bool, String> {
        let mut s = self.state();
        let State {
            views,
            pages,
            watches,
            cores,
            invalidations,
            ..
        } = &mut *s;
        let mut queued = false;
        for chunk in Chunks::new(views, core, address, bytes, true)? {
            let (pointer, bytes) = chunk?;
            let mut cursor = pointer;
            let end = pointer
                .checked_add(bytes)
                .ok_or("CPU memory range overflow")?;
            while cursor < end {
                let base = cursor & !4095;
                let page_end = end.min(base + 4096);
                let begin_offset = cursor - base;
                let end_offset = page_end - base;
                let page_count = pages.len();
                let page = pages.entry(base).or_insert_with(|| Page {
                    bits: Box::new([0; 64]),
                    watches: 0,
                });
                Self::mark_code_range(page.bits.as_mut(), begin_offset, end_offset);
                let first = begin_offset / WATCH_BYTES;
                let last = (end_offset - 1) / WATCH_BYTES;
                let mask = ((1 << (last - first + 1)) - 1) << first;
                let added = mask & !page.watches;
                if added != 0 {
                    page.watches |= added;
                    queued |= Self::watch_aliases(views, base, added, watches);
                }
                if pages.len() != page_count {
                    self.shared.code_pages.fetch_add(1, Ordering::Release);
                    let capacity = pages.len().saturating_mul(cores.len());
                    invalidations.reserve(capacity.saturating_sub(invalidations.len()));
                }
                cursor = page_end;
            }
        }
        Ok(queued)
    }
    fn mark_code_range(bits: &mut [u64; 64], begin: usize, end: usize) {
        let mut offset = begin;
        while offset < end {
            let word = offset / 64;
            let bit = offset % 64;
            let count = (end - offset).min(64 - bit);
            let mask = if count == 64 {
                u64::MAX
            } else {
                ((1u64 << count) - 1) << bit
            };
            bits[word] |= mask;
            offset += count;
        }
    }
    pub(crate) fn apply_watches(&self) -> Result<(), String> {
        loop {
            let next = {
                let local = self.local.cores.borrow();
                let mut s = self.state();
                local.iter().find_map(|(id, core)| {
                    s.watches
                        .get_mut(id)
                        .and_then(Vec::pop)
                        .map(|page| (core.upgrade(), page))
                })
            };
            let Some((core, page)) = next else {
                return Ok(());
            };
            if let Some(core) = core {
                core.watch_code(page, WATCH_BYTES as u64)?;
            }
        }
    }
    pub(crate) fn written(&self, core: usize, address: u64, bytes: usize) -> Result<bool, String> {
        self.record_write(core, address, bytes, true)
    }
    pub(crate) fn guest_store(
        &self,
        core: usize,
        address: u64,
        bytes: usize,
    ) -> Result<bool, String> {
        // Unicorn's MMIO slow path calls every covering store hook, including
        // watched hooks. Non-RAM accesses have no translated backing here;
        // the mapped device or the processor's fault path owns their effects.
        self.record_write(core, address, bytes, false)
    }
    pub(crate) fn window_guest_store(
        &self,
        core: usize,
        address: u64,
        bytes: usize,
    ) -> Result<bool, String> {
        let page = address & !4095;
        let offset = address - page;
        if bytes == 0 || bytes > 4096 - offset as usize {
            return self.guest_store(core, address, bytes);
        }
        let cache = &self.local.stores[(page >> 12) as usize % self.local.stores.len()];
        let code_pages = self.shared.code_pages.load(Ordering::Acquire);
        let cached = cache.get().filter(|view| {
            view.core == core && view.address == page && view.code_pages == code_pages
        });
        let view = cached.or_else(|| {
            let end = page.checked_add(4096)?;
            let state = self.state();
            let view = state.views.iter().find(|v| {
                v.core == core && v.address <= page && end <= v.address + v.bytes as u64
            })?;
            let pointer = view.pointer + (page - view.address) as usize;
            if pointer & 4095 != 0 || state.pages.contains_key(&pointer) {
                return None;
            }
            let physical = Self::canonical_pointer(&state.bindings, pointer, 4096)?;
            let view = StorePage {
                core,
                address: page,
                physical,
                code_pages,
            };
            cache.set(Some(view));
            Some(view)
        });
        let Some(view) = view else {
            return self.guest_store(core, address, bytes);
        };
        // The native code tracker separately observes completed stores to
        // pages made executable by another processor during this access.
        // Ordinary RAM still invalidates exclusive reservations, including a
        // store that writes the same value.
        self.monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .written(Some((view.physical + offset, bytes)))?;
        Ok(false)
    }
    fn record_write(
        &self,
        core: usize,
        address: u64,
        bytes: usize,
        require_backing: bool,
    ) -> Result<bool, String> {
        if bytes == 0 {
            return Ok(false);
        }
        let mut s = self.state();
        let State {
            views,
            bindings,
            pages,
            invalidations,
            invalidation_owners,
            ..
        } = &mut *s;
        let mut changed = false;
        for chunk in Chunks::new(views, core, address, bytes, require_backing)? {
            let (pointer, count) = chunk?;
            if let Some(physical) = Self::canonical_pointer(bindings, pointer, count) {
                self.shared
                    .monitors
                    .lock()
                    .map_err(|_| "exclusive monitors poisoned")?
                    .written(Some((physical, count)))?;
            }
            changed |= Self::record_backing(
                views,
                pages,
                invalidations,
                invalidation_owners,
                pointer,
                count,
            );
        }
        Ok(changed)
    }
    fn validate_write(&self, pointer: usize, bytes: usize, physical: u64) -> Result<(), String> {
        const PAGE: usize = 4096;
        let offset = pointer % PAGE;
        let mut state = self.state();
        if bytes <= PAGE - offset
            && let Some(base) = physical.checked_sub(offset as u64)
            && base.checked_add(PAGE as u64).is_some()
            && (pointer - offset).checked_add(PAGE).is_some()
        {
            let page = (pointer - offset, base);
            if state.validated_page == Some(page) {
                return Ok(());
            }
            if Self::validate_span(&state.bindings, page.0, PAGE, base).is_ok() {
                state.validated_page = Some(page);
                return Ok(());
            }
        }
        // A page may contain unrelated sub-page mappings. A conflict outside
        // the actual write must neither reject the write nor certify the page.
        Self::validate_span(&state.bindings, pointer, bytes, physical)
    }
    pub(crate) fn backing_written(
        &self,
        physical: u64,
        pointer: usize,
        bytes: usize,
    ) -> Result<bool, String> {
        if bytes == 0 {
            return Ok(false);
        }
        self.validate_write(pointer, bytes, physical)?;
        self.shared
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .written(Some((physical, bytes)))?;
        let mut s = self.state();
        let State {
            views,
            pages,
            invalidations,
            invalidation_owners,
            ..
        } = &mut *s;
        Ok(Self::record_backing(
            views,
            pages,
            invalidations,
            invalidation_owners,
            pointer,
            bytes,
        ))
    }
    fn record_backing(
        views: &[View],
        pages: &mut HashMap<usize, Page>,
        invalidations: &mut Vec<Invalidation>,
        owners: &[Arc<AtomicBool>],
        pointer: usize,
        bytes: usize,
    ) -> bool {
        let mut changed = false;
        for base in ((pointer & !4095)..=((pointer + bytes - 1) & !4095)).step_by(4096) {
            let Some(page) = pages.get_mut(&base) else {
                continue;
            };
            // Cleared bits mark code invalidated by an earlier write. Bits set
            // again come from a later translation, which this write must
            // invalidate even while a peer's earlier invalidation is queued.
            let touched = (pointer.max(base)..(pointer + bytes).min(base + 4096)).any(|p| {
                let offset = p & 4095;
                page.bits[offset / 64] & (1 << (offset % 64)) != 0
            });
            if !touched {
                continue;
            }
            page.bits.fill(0);
            changed = true;
            Self::invalidation_aliases(views, base, invalidations, owners);
        }
        changed
    }
    pub(crate) fn flush_pending(&self) -> bool {
        self.local.invalidations_pending.load(Ordering::Acquire)
    }
    pub(crate) fn prepare_external_write(&self) -> Result<(), String> {
        let state = self.state();
        if !Self::quiescent_except(&state, self.local.active.get()) {
            return Err(
                "code write requires all running processors to reach an owner barrier".into(),
            );
        }
        let active = state.active.clone();
        drop(state);
        for id in active {
            if let Some(core) = self.local.cores.borrow().get(&id).and_then(Weak::upgrade) {
                core.prepare_code_write()?;
            }
        }
        self.flush()?;
        Ok(())
    }
    pub(crate) fn flush(&self) -> Result<(), String> {
        if let Some(core) = self.local.active.get() {
            let state = self.state();
            if !state.active.contains(&core)
                || state.parked.get(&core).copied().unwrap_or(0) == 0
                    && !Self::quiescent_except(&state, Some(core))
            {
                return Err(
                    "code invalidation requires the local processor to be stopped or at an owner barrier".into(),
                );
            }
        }
        let local = self.local.cores.borrow();
        loop {
            let next = {
                let mut s = self.state();
                let position = s
                    .invalidations
                    .iter()
                    .rposition(|invalidation| local.contains_key(&invalidation.core));
                if let Some(position) = position {
                    let invalidation = s.invalidations.swap_remove(position);
                    Some((
                        invalidation,
                        local.get(&invalidation.core).and_then(Weak::upgrade),
                    ))
                } else {
                    // Unpublish under the queue lock so a peer enqueue cannot
                    // have its notification cleared by this flush.
                    self.local
                        .invalidations_pending
                        .store(false, Ordering::Release);
                    None
                }
            };
            let Some((invalidation, core)) = next else {
                break;
            };
            if let Some(core) = core
                && let Err(error) = core.invalidate_backing_page(invalidation.backing)
            {
                let mut state = self.state();
                if !state.invalidations.contains(&invalidation) {
                    state.invalidations.push(invalidation);
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct RecordingOwner {
        watches: RefCell<Vec<(u64, u64)>>,
        invalidation_attempts: RefCell<Vec<usize>>,
        fail_next_invalidation: Cell<bool>,
    }

    impl CodeOwner for RecordingOwner {
        fn watch_code(&self, address: u64, bytes: u64) -> Result<(), String> {
            self.watches.borrow_mut().push((address, bytes));
            Ok(())
        }

        fn invalidate_backing_page(&self, backing_page: usize) -> Result<(), String> {
            self.invalidation_attempts.borrow_mut().push(backing_page);
            if self.fail_next_invalidation.replace(false) {
                return Err("injected backing invalidation failure".into());
            }
            Ok(())
        }

        fn prepare_code_write(&self) -> Result<(), String> {
            Ok(())
        }
    }

    fn register_owner(memory: &Memory, owner: &Rc<RecordingOwner>) -> (usize, Rc<dyn CodeOwner>) {
        let owner_ref: Rc<dyn CodeOwner> = owner.clone();
        let id = memory.register(Rc::downgrade(&owner_ref));
        (id, owner_ref)
    }

    #[test]
    fn dma_validation_is_scoped_to_both_addresses_and_current_bindings() {
        let memory = Memory::default();
        let peer = memory.shared().processor();
        let (id, _owner) = register_owner(&peer, &Rc::new(RecordingOwner::default()));
        peer.declare(id, 0, 0x4000, 4096, Some(0x8000));
        memory.backing_written(0x8000, 0x4000, 4).unwrap();
        assert_eq!(memory.state().validated_page, Some((0x4000, 0x8000)));
        memory.backing_written(0x8010, 0x4010, 4).unwrap();
        assert!(memory.backing_written(0x9010, 0x4010, 4).is_err());
        assert!(memory.backing_written(0x8010, 0x5010, 4).is_err());
        peer.undeclare(id, 0, 4096);
        memory.backing_written(0x8000, 0x4000, 4).unwrap();
        peer.declare(id, 0, 0x4000, 4096, Some(0x9000));
        assert!(memory.backing_written(0x8000, 0x4000, 4).is_err());
        memory.backing_written(0x9000, 0x4000, 4).unwrap();
        peer.forget(id);
        assert_eq!(memory.state().validated_page, None);
    }

    #[test]
    fn dma_validation_checks_crossings_and_allows_distinct_subpage_bindings() {
        let memory = Memory::default();
        memory.declare(0, 0, 0x4ff0, 16, Some(0xaff0));
        memory.backing_written(0x8000, 0x4000, 4).unwrap();
        assert!(memory.state().validated_page.is_none());
        assert!(memory.backing_written(0x8fef, 0x4fef, 2).is_err());
        memory.declare(0, 16, 0x5000, 4096, Some(0xb000));
        memory.backing_written(0xb000, 0x5000, 4).unwrap();
        memory.declare(0, 4112, 0x6000, 4096, Some(0xd000));
        memory.backing_written(0xb000, 0x5000, 4).unwrap();
        assert!(memory.backing_written(0xbfff, 0x5fff, 2).is_err());
    }

    #[test]
    fn backing_invalidations_deduplicate_aliases_per_core_and_keep_alias_watches() {
        const BACKING: usize = 0x80000;
        let shared = SharedMemory::default();
        let first = shared.processor();
        let second = shared.processor();
        let first_owner = Rc::new(RecordingOwner::default());
        let second_owner = Rc::new(RecordingOwner::default());
        let (first_id, _first_owner_ref) = register_owner(&first, &first_owner);
        let (second_id, _second_owner_ref) = register_owner(&second, &second_owner);

        first.map(first_id, 0x1000, BACKING, 4096, None);
        first.map(first_id, 0x3000, BACKING, 4096, None);
        second.map(second_id, 0x5000, BACKING, 4096, None);
        second.map(second_id, 0x7000, BACKING, 4096, None);
        first.note_code(first_id, 0x1000, 4).unwrap();
        second.note_code(second_id, 0x5000, 4).unwrap();
        first.apply_watches().unwrap();
        second.apply_watches().unwrap();
        let first_watches = first_owner.watches.borrow();
        assert_eq!(first_watches.len(), 2);
        assert!(first_watches.contains(&(0x1000, WATCH_BYTES as u64)));
        assert!(first_watches.contains(&(0x3000, WATCH_BYTES as u64)));
        let second_watches = second_owner.watches.borrow();
        assert_eq!(second_watches.len(), 2);
        assert!(second_watches.contains(&(0x5000, WATCH_BYTES as u64)));
        assert!(second_watches.contains(&(0x7000, WATCH_BYTES as u64)));

        assert!(first.backing_written(0, BACKING, 4).unwrap());
        {
            let state = shared.state.lock().unwrap();
            assert_eq!(state.invalidations.len(), 2);
            assert!(state.invalidations.capacity() >= state.cores.len() * state.pages.len());
            assert!(
                state
                    .invalidations
                    .iter()
                    .any(|entry| { entry.core == first_id && entry.backing == BACKING })
            );
            assert!(
                state
                    .invalidations
                    .iter()
                    .any(|entry| { entry.core == second_id && entry.backing == BACKING })
            );
        }

        first.flush().unwrap();
        assert_eq!(*first_owner.invalidation_attempts.borrow(), [BACKING]);
        assert!(!first.flush_pending());
        assert!(second.flush_pending());
        second.flush().unwrap();
        assert_eq!(*second_owner.invalidation_attempts.borrow(), [BACKING]);
        assert!(!second.flush_pending());
    }

    #[test]
    fn window_store_cache_invalidates_peer_reservations_and_new_code() {
        const BACKING: usize = 0x80000;
        const PHYSICAL: u64 = 0x2000;
        let shared = SharedMemory::default();
        let reader = shared.processor();
        let writer = shared.processor();
        let reader_owner = Rc::new(RecordingOwner::default());
        let writer_owner = Rc::new(RecordingOwner::default());
        let (reader_id, _reader_owner) = register_owner(&reader, &reader_owner);
        let (writer_id, _writer_owner) = register_owner(&writer, &writer_owner);
        reader.declare(reader_id, 0x1000, BACKING, 4096, Some(PHYSICAL));
        reader.map(reader_id, 0x1000, BACKING, 4096, Some(PHYSICAL));
        writer.map(writer_id, 0x4000, BACKING, 4096, Some(PHYSICAL));
        assert!(!writer.window_guest_store(writer_id, 0x4000, 4).unwrap());

        let monitor = writer.monitors.lock().unwrap().register(64).unwrap();
        writer.monitors.lock().unwrap().load(monitor, PHYSICAL, 4);
        assert!(!writer.window_guest_store(writer_id, 0x4000, 4).unwrap());
        assert_eq!(writer.monitors.lock().unwrap().reservation(monitor), None);

        reader.note_code(reader_id, 0x1000, 4).unwrap();
        assert!(writer.window_guest_store(writer_id, 0x4000, 4).unwrap());
        reader.flush().unwrap();
        assert_eq!(*reader_owner.invalidation_attempts.borrow(), [BACKING]);
    }

    #[test]
    fn failed_backing_invalidation_delivery_remains_queued_for_retry() {
        const BACKING: usize = 0x90000;
        let shared = SharedMemory::default();
        let memory = shared.processor();
        let owner = Rc::new(RecordingOwner::default());
        let (id, _owner_ref) = register_owner(&memory, &owner);
        memory.map(id, 0x1000, BACKING, 4096, None);
        memory.note_code(id, 0x1000, 4).unwrap();
        memory.apply_watches().unwrap();
        owner.fail_next_invalidation.set(true);
        assert!(memory.backing_written(0, BACKING, 4).unwrap());

        assert!(matches!(
            memory.flush(),
            Err(error) if error.contains("injected backing invalidation failure")
        ));
        assert!(memory.flush_pending());
        {
            let state = shared.state.lock().unwrap();
            assert_eq!(state.invalidations.len(), 1);
            assert_eq!(state.invalidations[0].core, id);
            assert_eq!(state.invalidations[0].backing, BACKING);
        }

        memory.flush().unwrap();
        assert_eq!(*owner.invalidation_attempts.borrow(), [BACKING, BACKING]);
        assert!(!memory.flush_pending());
    }

    #[test]
    fn a_code_span_marks_only_the_overlapping_watch_regions_in_each_alias() {
        let memory = Memory::default();
        let backing = 0x10_0000;
        memory.map(0, 0x1000, backing, 4096, None);
        assert!(memory.note_code(0, 0x13fe, 4).unwrap());
        assert!(!memory.note_code(0, 0x1400, 2).unwrap());
        memory.map(1, 0x8400, backing, 4096, None);
        assert_eq!(memory.state().watches[&0], [0x1000, 0x1400]);
        assert_eq!(memory.state().watches[&1], [0x8400, 0x8800]);
        assert!(!memory.written(1, 0x8c00, 4).unwrap());
        assert!(memory.written(1, 0x8800, 1).unwrap());
        assert!(!memory.note_code(0, 0x13fe, 4).unwrap());
    }

    #[test]
    fn stopped_mapping_barrier_accepts_parked_cores_only() {
        let shared = SharedMemory::default();
        let a = shared.processor();
        let b = shared.processor();
        let _a_run = a
            .reserve_run(1, ExecutionPolicy::Interactive, true)
            .unwrap();
        let _b_run = b
            .reserve_run(2, ExecutionPolicy::Interactive, true)
            .unwrap();
        a.start(1).unwrap();
        b.start(2).unwrap();

        a.set_parked(1, true).unwrap();
        assert!(a.require_stopped().is_err());
        b.set_parked(2, true).unwrap();
        assert!(a.require_stopped().is_ok());

        // A worker may invalidate its own stopped translation cache while a
        // peer is still executing; shared mapping changes still need a barrier.
        b.set_parked(2, false).unwrap();
        assert!(a.require_stopped().is_err());
        assert!(a.flush().is_ok());

        a.end();
        b.end();
        assert!(a.require_stopped().is_ok());
    }

    #[test]
    fn callback_write_requires_every_peer_to_be_parked() {
        let shared = SharedMemory::default();
        let a = shared.processor();
        let b = shared.processor();
        let _a_run = a
            .reserve_run(1, ExecutionPolicy::Interactive, true)
            .unwrap();
        let _b_run = b
            .reserve_run(2, ExecutionPolicy::Interactive, true)
            .unwrap();
        a.start(1).unwrap();
        b.start(2).unwrap();

        // A synchronous callback can invalidate the source CPU's local cache
        // while it is active, once every other CPU has reached the barrier.
        b.set_parked(2, true).unwrap();
        a.prepare_external_write().unwrap();
        b.set_parked(2, false).unwrap();
        assert!(a.prepare_external_write().is_err());

        a.end();
        b.end();
    }

    #[test]
    fn owner_barrier_lease_holds_parked_peers_until_the_run_ends() {
        let shared = SharedMemory::default();
        let a = shared.processor();
        let b = shared.processor();
        let _a_run = a
            .reserve_run(1, ExecutionPolicy::Interactive, true)
            .unwrap();
        let _b_run = b
            .reserve_run(2, ExecutionPolicy::Interactive, true)
            .unwrap();
        a.start(1).unwrap();
        b.start(2).unwrap();
        a.set_parked(1, true).unwrap();
        assert!(a.acquire_owner_barrier(1).is_none());
        b.set_parked(2, true).unwrap();
        {
            let mut state = shared.state.lock().unwrap();
            state.cores = vec![false, true, true];
        }

        let lease = a
            .acquire_owner_barrier(1)
            .expect("all processors are parked");
        assert!(
            b.reserve_run(3, ExecutionPolicy::Interactive, true)
                .err()
                .unwrap()
                .contains("owner synchronization barrier")
        );
        assert!(
            b.set_parked(2, false)
                .unwrap_err()
                .contains("cannot resume a peer")
        );
        assert_eq!(shared.state.lock().unwrap().parked.get(&2), Some(&1));

        drop(lease);
        b.set_parked(2, false).unwrap();
        assert_eq!(shared.state.lock().unwrap().parked.get(&2), None);
        drop(_b_run);
        let next_b_run = b
            .reserve_run(2, ExecutionPolicy::Interactive, true)
            .expect("a released barrier permits a new peer run");
        drop(next_b_run);
        drop(_a_run);
    }

    #[test]
    fn overlapping_runs_require_interactive_policy_on_every_core() {
        let shared = SharedMemory::default();
        let a = shared.processor();
        let b = shared.processor();

        let a_exact = a.reserve_run(1, ExecutionPolicy::Exact, true).unwrap();
        assert!(
            b.reserve_run(2, ExecutionPolicy::Exact, true)
                .err()
                .unwrap()
                .contains("require interactive execution policy")
        );
        drop(a_exact);

        let a_interactive = a
            .reserve_run(1, ExecutionPolicy::Interactive, true)
            .unwrap();
        assert!(
            b.reserve_run(2, ExecutionPolicy::Exact, true)
                .err()
                .unwrap()
                .contains("require interactive execution policy")
        );
        let b_interactive = b
            .reserve_run(2, ExecutionPolicy::Interactive, true)
            .unwrap();
        a.start(1).unwrap();
        b.start(2).unwrap();
        assert!(a.require_stopped().is_err());
        a.end();
        b.end();
        assert!(a.require_stopped().is_ok());
        drop(b_interactive);
        drop(a_interactive);
    }

    #[test]
    fn overlapping_interactive_runs_require_parallel_tcg_on_every_core() {
        let shared = SharedMemory::default();
        let memory = shared.processor();

        let serialized = memory
            .reserve_run(1, ExecutionPolicy::Interactive, false)
            .unwrap();
        assert!(matches!(
            memory.reserve_run(2, ExecutionPolicy::Interactive, true),
            Err(error) if error.contains("parallel TCG on every processor")
        ));
        drop(serialized);

        let parallel = memory
            .reserve_run(1, ExecutionPolicy::Interactive, true)
            .unwrap();
        assert!(matches!(
            memory.reserve_run(2, ExecutionPolicy::Interactive, false),
            Err(error) if error.contains("parallel TCG on every processor")
        ));
        drop(parallel);

        let first = memory
            .reserve_run(1, ExecutionPolicy::Interactive, true)
            .unwrap();
        let second = memory
            .reserve_run(2, ExecutionPolicy::Interactive, true)
            .unwrap();
        drop(second);
        drop(first);
    }
}
