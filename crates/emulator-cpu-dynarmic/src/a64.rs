//! A64 EL1 execution using Dynarmic and the board's physical address space.
mod checkpoint;
mod ffi;
mod pages;
mod poll;
mod system;

use fujimod_emulator_cpu::{
    code::{CodeTracker, Invalidations},
    memory::{self, Backing},
    *,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    ptr::NonNull,
    rc::Rc,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};

const SCTLR: u16 = 0xc080;
const TTBR0: u16 = 0xc100;
const TTBR1: u16 = 0xc101;
const TCR: u16 = 0xc102;
const MAIR: u16 = 0xc510;

#[derive(Clone)]
enum Region {
    Ram {
        pointer: NonNull<u8>,
        physical: u64,
        permissions: u32,
        _allocation: Option<Rc<Backing>>,
    },
    Mmio {
        callbacks: Mmio,
        origin: u64,
        published: Rc<PublishedReads>,
    },
}

struct PublishedReads {
    /// Sorted by register offset.
    registers: Box<[FastMmioRead]>,
    shared: Option<Arc<dyn SharedMmio>>,
    /// The last register read: its offset and its run in `registers`.
    /// Polling loops read the same register again and again.
    last: Cell<Option<(u64, usize, usize)>>,
}

impl PublishedReads {
    /// The fast reads of the register at `offset`.
    fn at(&self, offset: u64) -> &[FastMmioRead] {
        if let Some((last, first, count)) = self.last.get()
            && last == offset
        {
            return &self.registers[first..first + count];
        }
        let first = self
            .registers
            .partition_point(|read| read.register_offset < offset);
        let count = self.registers[first..]
            .iter()
            .take_while(|read| read.register_offset == offset)
            .count();
        if count != 0 {
            self.last.set(Some((offset, first, count)));
        }
        &self.registers[first..first + count]
    }
}

#[derive(Clone)]
struct Mapping {
    end: u64,
    region: Region,
}

struct State {
    poll: poll::Poll,
    jit: Cell<Option<NonNull<ffi::Raw>>>,
    maps: RefCell<BTreeMap<u64, Mapping>>,
    controls: RefCell<BTreeMap<u16, u64>>,
    count: Cell<u64>,
    run_base: Cell<u64>,
    clock: Cell<Option<Clock>>,
    fault: RefCell<Option<(u64, ExecutionError)>>,
    tracker: CodeTracker,
    invalidations: RefCell<Invalidations>,
    run_exit: Arc<RunExitSignal>,
    cluster: Cluster,
    reservation: exclusive::Owner,
    tlb_epoch: Cell<u64>,
    pages: pages::Translations,
    permission_state: Cell<u64>,
    code_descriptors: RefCell<BTreeMap<usize, (NonNull<u8>, u64)>>,
    instruction_pages: pages::InstructionPages,
    write_watches: RefCell<Option<Arc<BTreeSet<u64>>>>,
}

impl State {
    fn jit(&self) -> *mut ffi::Raw {
        self.jit.get().expect("initialized A64 engine").as_ptr()
    }

    fn control(&self, encoding: u16) -> u64 {
        self.controls.borrow().get(&encoding).copied().unwrap_or(0)
    }

    fn translation(&self) -> arm64::TranslationState {
        arm64::TranslationState {
            sctlr: self.control(SCTLR),
            tcr: self.control(TCR),
            ttbr0: self.control(TTBR0),
            ttbr1: self.control(TTBR1),
            pstate: unsafe { ffi::dynarmic_a64_get_reg(self.jit(), 33) },
        }
    }

    fn walk(
        &self,
        address: u64,
        access: Access,
        observe: bool,
    ) -> Result<(u64, Option<u8>), String> {
        self.translation().walk(address, access, |physical| {
            let (pointer, _) = self.ram(physical, 8, None)?;
            let mut bytes = [0; 8];
            unsafe { memory::read_shared(pointer, &mut bytes) };
            if observe {
                self.tracker.watch_bytes(pointer, &bytes);
                // A writer may have passed its watch check before this
                // descriptor became observed. Read it again after publishing.
                self.tracker.synchronize_native_watches();
                unsafe { memory::read_shared(pointer, &mut bytes) };
            }
            let descriptor = u64::from_le_bytes(bytes);
            if observe && access == Access::Fetch {
                self.code_descriptors
                    .borrow_mut()
                    .entry(pointer.addr())
                    .or_insert((NonNull::new(pointer).unwrap(), descriptor));
            }
            Ok(descriptor)
        })
    }

    fn resolve(&self, address: u64, access: Access) -> Result<(u64, Option<u8>), String> {
        self.pages
            .translate(address, access, || self.walk(address, access, true))
    }

    fn physical(&self, address: u64, access: Access) -> Result<u64, String> {
        self.resolve(address, access).map(|(physical, _)| physical)
    }

    fn cache_ram(&self, address: u64, physical: u64, attribute: Option<u8>, write: bool) {
        let normal = attribute.is_some_and(|index| (self.control(MAIR) >> (index * 8)) & 0xf0 != 0);
        if normal
            && self.control(SCTLR) & 2 == 0
            && let Ok((pointer, canonical)) =
                self.ram(physical & !0xfff, 0x1000, Some(Access::Read))
        {
            let writable = write
                && pointer.addr().is_multiple_of(4096)
                && self.outside_write_watches(canonical, 4096)
                && self
                    .ram(physical & !0xfff, 0x1000, Some(Access::Write))
                    .is_ok();
            if writable {
                self.pages.sync_write_revision(&self.tracker);
            }
            self.pages
                .allow_native(address, pointer, writable && !self.tracker.watched(pointer));
        }
    }

    fn refresh_write_watches(&self) -> Result<(), String> {
        let next = self.monitors()?.start_unwatched_stores()?;
        let mut current = self.write_watches.borrow_mut();
        let unchanged = match (&*current, &next) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            self.pages.disable_writes();
            *current = next;
        }
        Ok(())
    }

    fn outside_write_watches(&self, canonical: u64, bytes: usize) -> bool {
        let mask = !(exclusive::WRITE_WATCH_PAGE - 1);
        let first = canonical & mask;
        let Some(last) = canonical
            .checked_add(bytes as u64 - 1)
            .map(|last| last & mask)
        else {
            return false;
        };
        self.write_watches.borrow().as_ref().is_some_and(|pages| {
            if first == last {
                !pages.contains(&first)
            } else {
                pages.range(first..=last).next().is_none()
            }
        })
    }

    fn ram(
        &self,
        address: u64,
        bytes: usize,
        access: Option<Access>,
    ) -> Result<(*mut u8, u64), String> {
        let maps = self.maps.borrow();
        let (&base, map) = mapped(&maps, address, bytes)?;
        let Region::Ram {
            pointer,
            physical,
            permissions,
            ..
        } = map.region
        else {
            return Err(format!("inspected A64 address {address:#x} is MMIO"));
        };
        if let Some(access) = access {
            let required = match access {
                Access::Read => 1,
                Access::Write => 2,
                Access::Fetch => 4,
            };
            if permissions & required == 0 {
                return Err(format!(
                    "A64 {access:?} at protected physical address {address:#x}"
                ));
            }
        }
        let offset = address - base;
        Ok((
            unsafe { pointer.as_ptr().add(offset as usize) },
            physical + offset,
        ))
    }

    fn read_phys(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        let (pointer, _) = self.ram(address, bytes.len(), None)?;
        unsafe { memory::read_shared(pointer, bytes) };
        Ok(())
    }

    fn fetch(&self, address: u64) -> Result<u32, String> {
        let physical = self.physical(address, Access::Fetch)?;
        let (pointer, _) = self.ram(physical, 4, Some(Access::Fetch))?;
        let mut bytes = [0; 4];
        unsafe { memory::read_shared(pointer, &mut bytes) };
        self.tracker.watch_bytes(pointer, &bytes);
        self.instruction_pages.record(pointer.addr(), bytes.len());
        self.tracker.synchronize_native_watches();
        unsafe { memory::read_shared(pointer, &mut bytes) };
        Ok(u32::from_le_bytes(bytes))
    }

    fn transfer(
        &self,
        pc: u64,
        address: u64,
        bytes: usize,
        value: &mut [u8; 16],
        write: bool,
    ) -> Result<(), String> {
        let previous = self.poll.last_read();
        let access = if write { Access::Write } else { Access::Read };
        // Preflight both halves of a page-crossing access before committing a store.
        let first = bytes.min((0x1000 - (address & 0xfff)) as usize);
        let (physical, attribute) = self.resolve(address, access)?;
        if first != bytes {
            let second = self.physical(address.wrapping_add(first as u64), access)?;
            let (a, pa) = self.ram(physical, first, Some(access))?;
            let (b, pb) = self.ram(second, bytes - first, Some(access))?;
            unsafe {
                if write {
                    self.write_guest_ram(a, pa, &value[..first])?;
                    self.write_guest_ram(b, pb, &value[first..bytes])?;
                } else {
                    memory::read_shared(a, &mut value[..first]);
                    memory::read_shared(b, &mut value[first..bytes]);
                }
            }
            return Ok(());
        }
        let mmio = {
            let maps = self.maps.borrow();
            match &mapped(&maps, physical, bytes)?.1.region {
                Region::Mmio {
                    callbacks,
                    origin,
                    published,
                } => Some((*callbacks, *origin, published.clone())),
                Region::Ram { .. } => None,
            }
        };
        if let Some((callbacks, origin, published)) = mmio {
            if bytes > 8 {
                return Err(format!(
                    "unsupported {bytes}-byte A64 MMIO access at {physical:#x}"
                ));
            }
            let offset = physical - origin;
            unsafe {
                if write {
                    let word = u64::from_le_bytes(value[..8].try_into().unwrap());
                    (callbacks.write)(offset, bytes as u32, word, callbacks.data);
                } else {
                    let candidates = published.at(offset);
                    let published = if !candidates.is_empty() {
                        let tick = self
                            .clock
                            .get()
                            .map(|clock| clock.after(self.count.get()))
                            .transpose()?
                            .map(|clock| clock.now);
                        candidates.iter().find_map(|read| {
                            let (word, until) =
                                read.published_held_at(offset, bytes as u32, tick)?;
                            if let Some(port) = &published.shared
                                && let Some((tick, until)) = tick.zip(until)
                                && tick < until
                            {
                                self.poll.read(
                                    self,
                                    port,
                                    previous,
                                    poll::Load {
                                        pc,
                                        address,
                                        width: bytes as u32,
                                        value: word,
                                    },
                                    tick,
                                    until,
                                );
                            }
                            Some(word)
                        })
                    } else {
                        None
                    };
                    let word = published
                        .unwrap_or_else(|| (callbacks.read)(offset, bytes as u32, callbacks.data));
                    value[..8].copy_from_slice(&word.to_le_bytes());
                }
            }
            return Ok(());
        }
        let (pointer, canonical) = self.ram(physical, bytes, Some(access))?;
        unsafe {
            if write {
                self.write_guest_ram(pointer, canonical, &value[..bytes])?;
            } else {
                memory::read_shared(pointer, &mut value[..bytes]);
            }
        }
        if !write || !self.invalidations.borrow().pending() {
            self.cache_ram(address, physical, attribute, write);
        }
        Ok(())
    }

    fn monitors(&self) -> Result<exclusive::SpinGuard<'_, exclusive::Monitors>, String> {
        self.cluster
            .monitors
            .lock()
            .map_err(|_| "A64 exclusive monitors poisoned".into())
    }

    fn transfer_exclusive(
        &self,
        address: u64,
        bytes: &mut [u8],
        access: Access,
    ) -> Result<bool, String> {
        let width = bytes.len();
        if !address.is_multiple_of(width as u64) {
            return Err(format!("unaligned A64 exclusive transfer at {address:#x}"));
        }
        let resolved = self.physical(address, access)?;
        let (pointer, physical) = self.ram(resolved, width, Some(access))?;
        let mut monitors = self.monitors()?;
        if access == Access::Read {
            unsafe { memory::read_shared(pointer, bytes) };
            monitors.load(self.reservation, physical, width);
        } else {
            if !monitors.store(self.reservation, physical, width) {
                return Ok(false);
            }
            monitors.written(Some((physical, width)))?;
            unsafe { self.store(pointer, bytes) };
        }
        Ok(true)
    }

    unsafe fn write_ram(
        &self,
        pointer: *mut u8,
        physical: u64,
        bytes: &[u8],
    ) -> Result<(), String> {
        let mut monitors = self.monitors()?;
        monitors.written(Some((physical, bytes.len())))?;
        unsafe { self.store(pointer, bytes) };
        Ok(())
    }

    unsafe fn write_guest_ram(
        &self,
        pointer: *mut u8,
        physical: u64,
        bytes: &[u8],
    ) -> Result<(), String> {
        if self.outside_write_watches(physical, bytes.len()) {
            unsafe { self.store(pointer, bytes) };
            Ok(())
        } else {
            unsafe { self.write_ram(pointer, physical, bytes) }
        }
    }

    unsafe fn store(&self, pointer: *mut u8, bytes: &[u8]) {
        unsafe { memory::write_shared(pointer, bytes) };
        self.report_store(pointer, bytes.len());
    }

    fn report_store(&self, pointer: *mut u8, bytes: usize) {
        self.tracker.note_possible_write(pointer, bytes);
        if self.invalidations.borrow().pending() {
            // A store to a descriptor can affect another data access in the
            // current block. Drop pointer translations before resuming it.
            self.pages.clear();
        }
    }

    fn finish_transfer(&self, pc: u64, access: Access, result: Result<(), String>) -> bool {
        if let Err(message) = result {
            let fault = if access == Access::Write {
                Fault::WriteUnmapped
            } else {
                Fault::ReadUnmapped
            };
            self.fault
                .replace(Some((pc, ExecutionError::Memory { fault, message })));
            false
        } else {
            true
        }
    }
}

fn mapped(
    maps: &BTreeMap<u64, Mapping>,
    address: u64,
    bytes: usize,
) -> Result<(&u64, &Mapping), String> {
    maps.range(..=address)
        .next_back()
        .filter(|(_, map)| {
            address
                .checked_add(bytes as u64)
                .is_some_and(|end| end <= map.end && address < map.end)
        })
        .ok_or_else(|| format!("unmapped physical A64 span {address:#x}+{bytes:#x}"))
}

/// Shared A64 translation maintenance and physical reservation domain.
#[derive(Clone)]
pub struct Cluster {
    monitors: exclusive::Shared,
    tlb_epoch: Arc<AtomicU64>,
    tlb_exit_requests: Arc<Mutex<Vec<Weak<RunExitSignal>>>>,
}

impl Cluster {
    pub fn new(monitors: exclusive::Shared) -> Self {
        Self {
            monitors,
            tlb_epoch: Arc::default(),
            tlb_exit_requests: Arc::default(),
        }
    }

    fn invalidate_peer_tlbs(&self) -> Result<u64, String> {
        let epoch = self.tlb_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let mut workers = self
            .tlb_exit_requests
            .lock()
            .map_err(|_| "A64 TLB observers poisoned")?;
        workers.retain(|exit| {
            exit.upgrade().is_some_and(|exit| {
                exit.request();
                true
            })
        });
        Ok(epoch)
    }
}

/// Core and callbacks belong to the thread that constructs the engine.
pub struct Core {
    identity: Identity,
    state: Box<State>,
    pins: Arc<InterruptPins>,
    interrupt_port: RefCell<Option<Arc<dyn InterruptRegisterPort>>>,
    window_events: RefCell<Option<(Arc<events::WindowEvents>, usize)>>,
    pause: Arc<AtomicU32>,
    barrier: Cell<Option<(unsafe fn(*mut c_void), *mut c_void)>>,
    turn: RefCell<Option<RunTurn>>,
    local_sgi_instructions: Cell<u64>,
    /// Function entries to keep registers for in the next guest profile.
    profile_watch: RefCell<Vec<u64>>,
    profile_samples: RefCell<Vec<GuestEntrySample>>,
    profiling: Cell<bool>,
}

impl Core {
    /// Whether this host backend emits A64 guest profiling counters.
    pub fn supports_guest_profiling() -> bool {
        unsafe { ffi::dynarmic_a64_profile_supported() }
    }

    fn map_published_mmio(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        mut fast_reads: Vec<FastMmioRead>,
        shared: Option<Arc<dyn SharedMmio>>,
    ) -> Result<(), String> {
        fast_reads.sort_by_key(|read| read.register_offset);
        self.map(
            address,
            bytes,
            Region::Mmio {
                callbacks,
                origin: address,
                published: Rc::new(PublishedReads {
                    registers: fast_reads.into(),
                    shared,
                    last: Cell::new(None),
                }),
            },
        )
    }

    pub fn new(tracker: CodeTracker, pins: Arc<InterruptPins>) -> Result<Self, String> {
        Self::in_cluster(
            tracker,
            pins,
            Arc::default(),
            Cluster::new(exclusive::Shared::default()),
        )
    }

    pub fn in_cluster(
        tracker: CodeTracker,
        pins: Arc<InterruptPins>,
        pause: Arc<AtomicU32>,
        cluster: Cluster,
    ) -> Result<Self, String> {
        let pages = pages::Translations::new()?;
        let reservation = cluster
            .monitors
            .lock()
            .map_err(|_| "A64 exclusive monitors poisoned")?
            .register(64)?;
        let tlb_epoch = Cell::new(cluster.tlb_epoch.load(Ordering::Acquire));
        let run_exit = Arc::new(RunExitSignal::new(ffi::ASYNC_HALT_MASK));
        tracker.enable_native_writes();
        let state = Box::new(State {
            poll: poll::Poll::default(),
            jit: Cell::new(None),
            maps: RefCell::default(),
            controls: RefCell::new(BTreeMap::from([(0xe088, 1 << 31), (0xf088, 1 << 10)])),
            count: Cell::new(0),
            run_base: Cell::new(0),
            clock: Cell::new(None),
            fault: RefCell::new(None),
            invalidations: RefCell::new(tracker.subscribe_with_exit(Some(run_exit.clone()))),
            run_exit,
            tracker,
            cluster,
            reservation,
            tlb_epoch,
            pages,
            permission_state: Cell::new(4),
            code_descriptors: RefCell::default(),
            instruction_pages: pages::InstructionPages::default(),
            write_watches: RefCell::default(),
        });
        let callbacks = ffi::Callbacks {
            data: (&*state as *const State).cast_mut().cast(),
            halt_word: state.run_exit.halt_word().as_ptr(),
            read_pages: state.pages.table(),
            write_revision: state.pages.revision_word(),
            watch_revision: state.tracker.watch_revision_word(),
            fetch: Self::fetch,
            read: Self::read,
            write: Self::write,
            exclusive: Self::exclusive,
            observe_write: Self::observe_write,
        };
        let jit = unsafe { ffi::dynarmic_a64_create(&callbacks) };
        let Some(jit) = NonNull::new(jit) else {
            state.monitors()?.unregister(reservation);
            return Err("cannot create Dynarmic A64 engine".into());
        };
        state.jit.set(Some(jit));
        let core = Self {
            identity: Identity::allocate(),
            state,
            pins,
            interrupt_port: RefCell::default(),
            window_events: RefCell::default(),
            pause,
            barrier: Cell::new(None),
            turn: RefCell::default(),
            local_sgi_instructions: Cell::new(0),
            profile_watch: RefCell::default(),
            profile_samples: RefCell::default(),
            profiling: Cell::new(false),
        };
        core.pins.set_exit_signal(core.state.run_exit.clone())?;
        core.state
            .cluster
            .tlb_exit_requests
            .lock()
            .map_err(|_| "A64 TLB observers poisoned")?
            .push(Arc::downgrade(&core.state.run_exit));
        Ok(core)
    }

    unsafe extern "C" fn fetch(data: *mut c_void, address: u64, word: *mut u32) -> bool {
        let state = unsafe { &*data.cast::<State>() };
        let Ok(value) = state.fetch(address) else {
            return false;
        };
        unsafe { word.write(value) };
        true
    }

    unsafe extern "C" fn read(
        data: *mut c_void,
        address: u64,
        width: u32,
        pc: u64,
        retired: u64,
        result: *mut [u64; 2],
    ) -> bool {
        let state = unsafe { &*data.cast::<State>() };
        state.count.set(state.run_base.get() + retired);
        let mut bytes = [0; 16];
        if !state.finish_transfer(
            pc,
            Access::Read,
            state.transfer(pc, address, width as usize, &mut bytes, false),
        ) {
            return false;
        }
        let value = [
            u64::from_le_bytes(bytes[..8].try_into().unwrap()),
            u64::from_le_bytes(bytes[8..].try_into().unwrap()),
        ];
        unsafe { result.write(value) };
        true
    }

    unsafe extern "C" fn write(
        data: *mut c_void,
        address: u64,
        width: u32,
        pc: u64,
        retired: u64,
        value: *const [u64; 2],
    ) -> bool {
        let state = unsafe { &*data.cast::<State>() };
        state.count.set(state.run_base.get() + retired);
        let value = unsafe { *value };
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&value[0].to_le_bytes());
        bytes[8..].copy_from_slice(&value[1].to_le_bytes());
        state.finish_transfer(
            pc,
            Access::Write,
            state.transfer(pc, address, width as usize, &mut bytes, true),
        )
    }

    unsafe extern "C" fn observe_write(data: *mut c_void, address: u64, bytes: u32) {
        let state = unsafe { &*data.cast::<State>() };
        let pointer = state
            .pages
            .native_write_pointer(address)
            .unwrap_or_else(|| panic!("completed native write at {address:#x} ({bytes} bytes)"));
        // The native store has already committed to shared RAM.
        state.report_store(pointer, bytes as usize);
        state.pages.sync_write_revision(&state.tracker);
    }

    unsafe extern "C" fn exclusive(
        data: *mut c_void,
        address: u64,
        width: u32,
        pc: u64,
        retired: u64,
        value: *mut [u64; 2],
        write: bool,
    ) -> u32 {
        let state = unsafe { &*data.cast::<State>() };
        state.count.set(state.run_base.get() + retired);
        let access = if write { Access::Write } else { Access::Read };
        let mut bytes = [0; 16];
        if write {
            let words = unsafe { value.read() };
            bytes[..8].copy_from_slice(&words[0].to_le_bytes());
            bytes[8..].copy_from_slice(&words[1].to_le_bytes());
        }
        match state.transfer_exclusive(address, &mut bytes[..width as usize], access) {
            Ok(true) => {
                if !write {
                    let words = [
                        u64::from_le_bytes(bytes[..8].try_into().unwrap()),
                        u64::from_le_bytes(bytes[8..].try_into().unwrap()),
                    ];
                    unsafe { value.write(words) };
                }
                0
            }
            Ok(false) => ffi::EXCLUSIVE_FAILED,
            Err(message) => {
                state.finish_transfer(pc, access, Err(message));
                ffi::EXCLUSIVE_ABORT
            }
        }
    }

    fn map(&self, address: u64, bytes: usize, region: Region) -> Result<(), String> {
        let end = address
            .checked_add(bytes as u64)
            .filter(|end| *end > address)
            .ok_or("invalid A64 map range")?;
        let mut maps = self.state.maps.borrow_mut();
        if maps
            .range(..end)
            .next_back()
            .is_some_and(|(_, map)| map.end > address)
        {
            return Err(format!("overlapping A64 mapping at {address:#x}"));
        }
        maps.insert(address, Mapping { end, region });
        drop(maps);
        self.invalidate_translation()
    }

    fn system_read(&self, encoding: u16) -> Result<u64, String> {
        if encoding == 0xc000 {
            return Ok(0x410fd034); // MIDR_EL1
        }
        let mut value = 0;
        if unsafe { ffi::dynarmic_a64_get_system(self.state.jit(), encoding, &mut value) } {
            return Ok(value);
        }
        self.state
            .controls
            .borrow()
            .get(&encoding)
            .copied()
            .or_else(|| {
                (encoding == 0xc005 || arm64::checkpoint::SYSTEM.contains(&encoding)).then_some(0)
            })
            .ok_or_else(|| format!("unsupported Dynarmic A64 system register {encoding:#06x}"))
    }

    fn system_write(&self, encoding: u16, value: u64) -> Result<(), String> {
        if unsafe { ffi::dynarmic_a64_set_system(self.state.jit(), encoding, value) } {
            return Ok(());
        }
        self.state.controls.borrow_mut().insert(encoding, value);
        if matches!(encoding, SCTLR | TTBR0 | TTBR1 | TCR | MAIR) {
            self.invalidate_translation()?;
        }
        Ok(())
    }

    fn settle_invalidations(&self) -> Result<(), String> {
        let epoch = self.state.cluster.tlb_epoch.load(Ordering::Acquire);
        let tlb_changed = self.state.tlb_epoch.replace(epoch) != epoch;
        let mut code_changed = false;
        let mut invalidations = self.state.invalidations.borrow_mut();
        let invalidation = if invalidations.pending() {
            invalidations.drain(|word| {
                code_changed = code_changed
                    || self.state.instruction_pages.contains(word)
                    || self
                        .state
                        .code_descriptors
                        .borrow()
                        .range(word.saturating_sub(7)..word.saturating_add(4))
                        .next()
                        .is_some();
            })
        } else {
            None
        };
        if matches!(invalidation, Some(false)) || code_changed {
            return self.invalidate_translation();
        }
        if invalidation.is_some() && !tlb_changed {
            self.state.pages.clear();
        }
        if tlb_changed {
            self.invalidate_tlb()?;
        }
        Ok(())
    }

    fn invalidate_tlb(&self) -> Result<(), String> {
        self.state.pages.clear();
        // TTBR, ASID, permissions and map changes clear the code cache
        // directly. With those fixed, a TLBI only changes existing code
        // translations if an observed instruction descriptor changed.
        let changed = self
            .state
            .code_descriptors
            .borrow()
            .values()
            .any(|&(pointer, expected)| {
                let mut bytes = [0; 8];
                unsafe { memory::read_shared(pointer.as_ptr(), &mut bytes) };
                u64::from_le_bytes(bytes) != expected
            });
        if changed {
            self.invalidate_code(None)?;
        }
        Ok(())
    }

    fn invalidate_translation(&self) -> Result<(), String> {
        self.invalidate_code(None)
    }

    fn resize_mapping(
        &self,
        address: u64,
        bytes: usize,
        permissions: Option<u32>,
    ) -> Result<(), String> {
        let end = address
            .checked_add(bytes as u64)
            .filter(|end| *end > address)
            .ok_or("invalid A64 map edit")?;
        let mut maps = self.state.maps.borrow_mut();
        // Check complete coverage before changing the map.
        let mut cuts = Vec::new();
        let mut at = address;
        while at < end {
            let (&base, map) = mapped(&maps, at, 1)?;
            cuts.push((base, at, end.min(map.end), map.clone()));
            at = map.end;
        }
        for (base, lo, hi, map) in cuts {
            maps.remove(&base);
            if base < lo {
                maps.insert(
                    base,
                    Mapping {
                        end: lo,
                        region: map.region.clone(),
                    },
                );
            }
            let region_at = |address| match &map.region {
                Region::Ram {
                    pointer,
                    physical,
                    permissions,
                    _allocation,
                } => {
                    let offset = address - base;
                    Region::Ram {
                        pointer: unsafe {
                            NonNull::new_unchecked(pointer.as_ptr().add(offset as usize))
                        },
                        physical: physical + offset,
                        permissions: *permissions,
                        _allocation: _allocation.clone(),
                    }
                }
                region => region.clone(),
            };
            if let Some(permissions) = permissions {
                let mut region = region_at(lo);
                if let Region::Ram {
                    permissions: current,
                    ..
                } = &mut region
                {
                    *current = permissions;
                }
                maps.insert(lo, Mapping { end: hi, region });
            }
            if hi < map.end {
                maps.insert(
                    hi,
                    Mapping {
                        end: map.end,
                        region: region_at(hi),
                    },
                );
            }
        }
        drop(maps);
        self.invalidate_translation()
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        unsafe { ffi::dynarmic_a64_destroy(self.state.jit()) };
        if let Ok(mut monitors) = self.state.monitors() {
            monitors.unregister(self.state.reservation);
        }
    }
}

fn scalar(register: Register) -> Result<(u32, usize), String> {
    Ok(match register {
        Register::X(n @ 0..=30) => (u32::from(n), 8),
        Register::Sp => (31, 8),
        Register::Pc => (32, 8),
        Register::Pstate => (33, 8),
        Register::Fpcr => (34, 4),
        Register::Fpsr => (35, 4),
        _ => return Err(format!("invalid A64 register {register:?}")),
    })
}

impl Cpu for Core {
    fn start_guest_profile(&self) -> Result<(), String> {
        if !Self::supports_guest_profiling() {
            return Ok(());
        }
        let watch = self.profile_watch.borrow();
        self.profile_samples.borrow_mut().clear();
        unsafe { ffi::dynarmic_a64_profile_start(self.state.jit(), watch.as_ptr(), watch.len()) };
        self.profiling.set(true);
        Ok(())
    }
    fn guest_profile_phase(&self, phase: GuestProfilePhase) -> Result<(), String> {
        if self.profiling.get() {
            let phase = u32::from(phase == GuestProfilePhase::Key);
            unsafe { ffi::dynarmic_a64_profile_phase(self.state.jit(), phase) };
        }
        Ok(())
    }
    fn watch_guest_entries(&self, addresses: &[u64]) -> Result<(), String> {
        *self.profile_watch.borrow_mut() = addresses.to_vec();
        Ok(())
    }
    fn take_guest_entry_samples(&self) -> Result<Vec<GuestEntrySample>, String> {
        Ok(std::mem::take(&mut *self.profile_samples.borrow_mut()))
    }
    fn finish_guest_profile(&self) -> Result<Option<Vec<GuestBlockCount>>, String> {
        if !self.profiling.replace(false) {
            return Ok(None);
        }
        let jit = self.state.jit();
        let mut blocks = Vec::new();
        let mut watches = Vec::new();
        unsafe {
            blocks.resize(
                ffi::dynarmic_a64_profile_block_count(jit),
                ffi::ProfileBlock::default(),
            );
            let n = ffi::dynarmic_a64_profile_blocks(jit, blocks.as_mut_ptr(), blocks.len());
            blocks.truncate(n);
            let watch_count = self.profile_watch.borrow().len();
            watches.resize(
                watch_count,
                ffi::ProfileWatch {
                    address: 0,
                    entries: 0,
                    registers: [[0; 8]; ffi::PROFILE_SAMPLES],
                },
            );
            let n = ffi::dynarmic_a64_profile_watches(jit, watches.as_mut_ptr(), watches.len());
            watches.truncate(n);
            ffi::dynarmic_a64_profile_stop(jit);
        }
        let mut samples = self.profile_samples.borrow_mut();
        for watch in &watches {
            let kept = watch.entries.min(ffi::PROFILE_SAMPLES as u64) as usize;
            samples.extend(
                watch.registers[..kept]
                    .iter()
                    .map(|registers| GuestEntrySample {
                        address: watch.address,
                        registers: *registers,
                    }),
            );
        }
        Ok(Some(
            blocks
                .into_iter()
                .map(|block| GuestBlockCount {
                    address: block.address,
                    entries: block.entries,
                    idle_instructions: block.idle_instructions,
                    key_instructions: block.key_instructions,
                })
                .collect(),
        ))
    }
    fn identity(&self) -> Identity {
        self.identity
    }
    fn model(&self) -> Model {
        Model::ArmV8A
    }
    fn features(&self) -> Features {
        Features {
            architectural_exits: true,
            guest_clock: true,
            instruction_limit: true,
            instruction_progress: true,
            ..Features::default()
        }
    }
    fn set_execution_policy(&self, policy: ExecutionPolicy) -> Result<(), String> {
        if policy == ExecutionPolicy::Interactive {
            Ok(())
        } else {
            Err("Dynarmic A64 requires Interactive execution".into())
        }
    }
    fn stop_on_el3_transitions(&self) -> Result<(), String> {
        // This backend has no EL3 execution or transitions.
        Ok(())
    }
    fn set_guest_clock(&self, clock: Clock) -> Result<(), String> {
        self.state.clock.set(Some(clock));
        Ok(())
    }
    fn exclusive_domain(&self) -> Option<exclusive::Shared> {
        Some(self.state.cluster.monitors.clone())
    }
    fn set_interrupt_register_port(
        &self,
        port: Arc<dyn InterruptRegisterPort>,
    ) -> Result<(), String> {
        self.interrupt_port.replace(Some(port));
        Ok(())
    }
    fn set_window_events(
        &self,
        events: Arc<events::WindowEvents>,
        core: usize,
    ) -> Result<(), String> {
        self.window_events.replace(Some((events, core)));
        Ok(())
    }
    fn interrupt_pins(&self) -> Option<Arc<InterruptPins>> {
        Some(self.pins.clone())
    }
    fn set_interrupt(&self, line: Interrupt, asserted: bool) -> Result<(), String> {
        self.pins.set(line, asserted);
        Ok(())
    }

    fn read_register(&self, register: Register, out: &mut [u8]) -> Result<usize, String> {
        let jit = self.state.jit();
        if let Register::V(n @ 0..=31) = register {
            let dest = out.get_mut(..16).ok_or("A64 register buffer too small")?;
            let mut words = [0; 2];
            unsafe { ffi::dynarmic_a64_get_vector(jit, u32::from(n), &mut words) };
            dest[..8].copy_from_slice(&words[0].to_le_bytes());
            dest[8..].copy_from_slice(&words[1].to_le_bytes());
            return Ok(16);
        }
        let (value, width) = match register {
            Register::Arm64System(r) => (self.system_read(r.encoding()?)?, 8),
            Register::Diagnostic(Diagnostic::ExceptionSyndrome) => (self.system_read(0xc290)?, 8),
            _ => {
                let (id, width) = scalar(register)?;
                (unsafe { ffi::dynarmic_a64_get_reg(jit, id) }, width)
            }
        };
        out.get_mut(..width)
            .ok_or("A64 register buffer too small")?
            .copy_from_slice(&value.to_le_bytes()[..width]);
        Ok(width)
    }

    fn write_register(&self, register: Register, bytes: &[u8]) -> Result<(), String> {
        let jit = self.state.jit();
        if let Register::V(n @ 0..=31) = register {
            let bytes = bytes.get(..16).ok_or("A64 register buffer too small")?;
            let value = [
                u64::from_le_bytes(bytes[..8].try_into().unwrap()),
                u64::from_le_bytes(bytes[8..].try_into().unwrap()),
            ];
            unsafe { ffi::dynarmic_a64_set_vector(jit, u32::from(n), &value) };
            return Ok(());
        }
        let (value, width) = if let Ok(bytes) = <[u8; 8]>::try_from(bytes) {
            (u64::from_le_bytes(bytes), 8)
        } else if let Ok(bytes) = <[u8; 4]>::try_from(bytes) {
            (u64::from(u32::from_le_bytes(bytes)), 4)
        } else {
            return Err("invalid A64 scalar width".into());
        };
        if let Register::Arm64System(r) = register {
            return self.system_write(r.encoding()?, value);
        }
        let (id, expected) = scalar(register)?;
        if (width < expected && register != Register::Pstate)
            || !unsafe { ffi::dynarmic_a64_set_reg(jit, id, value) }
        {
            return Err(format!(
                "invalid A64 register value {register:?}={value:#x}"
            ));
        }
        Ok(())
    }

    fn coprocessor(&self, _: arm::Coprocessor, _: Option<u64>) -> Result<u64, String> {
        Err("Dynarmic A64 has no A32 coprocessor interface".into())
    }
    fn read_memory(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.state.read_phys(address, bytes)
    }
    fn translate(&self, address: u64, access: Access) -> Result<u64, String> {
        self.state
            .walk(address, access, false)
            .map(|(physical, _)| physical)
    }
    fn read_virtual(
        &self,
        mut address: u64,
        access: Access,
        mut bytes: &mut [u8],
    ) -> Result<(), String> {
        while !bytes.is_empty() {
            let width = bytes.len().min((0x1000 - (address & 0xfff)) as usize);
            let (ram, _) = self
                .state
                .ram(self.translate(address, access)?, width, Some(access))?;
            unsafe { memory::read_shared(ram, &mut bytes[..width]) };
            address = address
                .checked_add(width as u64)
                .ok_or("A64 virtual span wraps")?;
            bytes = &mut bytes[width..];
        }
        Ok(())
    }
    fn write_memory(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        let (pointer, physical) = self.state.ram(address, bytes.len(), None)?;
        unsafe { self.state.write_ram(pointer, physical, bytes) }
    }
    fn memory_written(&self, address: u64, bytes: usize) -> Result<(), String> {
        let (pointer, physical) = self.state.ram(address, bytes, None)?;
        self.state.monitors()?.written(Some((physical, bytes)))?;
        self.state.tracker.note_possible_write(pointer, bytes);
        Ok(())
    }
    unsafe fn backing_written(
        &self,
        _physical: u64,
        backing: NonNull<u8>,
        bytes: usize,
    ) -> Result<(), String> {
        self.state
            .tracker
            .note_possible_write(backing.as_ptr(), bytes);
        Ok(())
    }
    fn memory_regions(&self) -> Result<Vec<MemoryRegion>, String> {
        Ok(self
            .state
            .maps
            .borrow()
            .iter()
            .map(|(&begin, map)| MemoryRegion {
                begin,
                end: map.end - 1,
                permissions: match map.region {
                    Region::Ram { permissions, .. } => permissions,
                    Region::Mmio { .. } => 3,
                },
            })
            .collect())
    }
    fn backing_pointer(&self, address: u64, bytes: usize) -> Option<NonNull<u8>> {
        NonNull::new(self.state.ram(address, bytes, None).ok()?.0)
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
        physical
            .checked_add(bytes as u64)
            .ok_or("A64 physical range wraps")?;
        self.map(
            address,
            bytes,
            Region::Ram {
                pointer: backing,
                physical,
                permissions,
                _allocation: None,
            },
        )
    }
    fn map_zeroed(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        let allocation = Rc::new(Backing::zeros(bytes));
        let pointer =
            NonNull::new(allocation.as_ptr()).ok_or("A64 private RAM allocation failed")?;
        self.map(
            address,
            bytes,
            Region::Ram {
                pointer,
                physical: address,
                permissions,
                _allocation: Some(allocation),
            },
        )
    }
    unsafe fn map_mmio(&self, address: u64, bytes: usize, callbacks: Mmio) -> Result<(), String> {
        unsafe { self.map_mmio_fast(address, bytes, callbacks, Vec::new()) }
    }
    unsafe fn map_mmio_fast(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
    ) -> Result<(), String> {
        self.map_published_mmio(address, bytes, callbacks, fast_reads, None)
    }
    unsafe fn map_mmio_shared(
        &self,
        address: u64,
        bytes: usize,
        callbacks: Mmio,
        fast_reads: Vec<FastMmioRead>,
        shared: Arc<dyn SharedMmio>,
    ) -> Result<(), String> {
        self.map_published_mmio(address, bytes, callbacks, fast_reads, Some(shared))
    }
    fn unmap(&self, address: u64, bytes: usize) -> Result<(), String> {
        self.resize_mapping(address, bytes, None)
    }
    fn protect(&self, address: u64, bytes: usize, permissions: u32) -> Result<(), String> {
        self.resize_mapping(address, bytes, Some(permissions))
    }
    fn invalidate_code(&self, range: Option<(u64, u64)>) -> Result<(), String> {
        unsafe {
            if let Some((begin, end)) = range {
                ffi::dynarmic_a64_invalidate(
                    self.state.jit(),
                    begin,
                    end.saturating_sub(begin) as usize,
                );
            } else {
                self.state.code_descriptors.borrow_mut().clear();
                self.state.instruction_pages.clear();
                self.state.pages.clear();
                ffi::dynarmic_a64_clear_cache(self.state.jit());
            }
        }
        Ok(())
    }

    fn supports_isolated_clocked_polls(&self) -> bool {
        cfg!(target_os = "linux")
    }

    fn supports_instruction_grants(&self) -> bool {
        true
    }

    fn instruction_grant_hint(&self) -> Option<std::num::NonZeroU64> {
        // On Linux this amortizes a native grant handoff across linked blocks.
        #[cfg(target_os = "linux")]
        return std::num::NonZeroU64::new(1024);
        #[cfg(not(target_os = "linux"))]
        None
    }

    fn run_exit_signal(&self) -> Option<Arc<RunExitSignal>> {
        Some(self.state.run_exit.clone())
    }

    fn run_with_turn(&self, request: Run, turn: RunTurn) -> Result<Exit, ExecutionError> {
        turn.join();
        self.turn.replace(Some(turn));
        let result = self.run(request);
        self.turn.borrow_mut().take();
        result
    }

    fn run(&self, request: Run) -> Result<Exit, ExecutionError> {
        self.state.count.set(0);
        self.state.poll.begin();
        if request.instructions == Some(0) || request.until == Some(request.begin) {
            return Ok(Exit::Stopped);
        }
        if request.until.is_some() || request.watchdog_us > 0 {
            return Err("Dynarmic A64 currently requires an instruction-bounded run".into());
        }
        let budget = request
            .instructions
            .ok_or("missing Dynarmic A64 instruction budget")? as u64;
        self.state.refresh_write_watches()?;
        self.write_register(Register::Pc, &request.begin.to_le_bytes())?;
        // Keep chains short in case the peer hands over its grant mid-chain.
        const MAX_LOCAL_INSTRUCTIONS: u64 = 256;

        let mut require_counted = false;
        while self.state.count.get() < budget {
            let base = self.state.count.get();
            let paused = || self.pause.load(Ordering::Acquire) != 0;
            let mut local = false;
            let credit = if paused() {
                0
            } else if let Some(turn) = self.turn.borrow().as_ref() {
                let credit = turn.credit(base, 1);
                if credit == 0 && !require_counted {
                    let cost = unsafe { ffi::dynarmic_a64_local_instructions(self.state.jit()) };
                    local = (1..=(budget - base).min(MAX_LOCAL_INSTRUCTIONS)).contains(&cost);
                }
                // Retain the ready bit so a local block cannot change the
                // cohort's grant order.
                require_counted = false;
                if local {
                    (budget - base).min(MAX_LOCAL_INSTRUCTIONS)
                } else if credit != 0 {
                    credit
                } else {
                    turn.wait_for_credit(base, 1, paused)
                }
            } else {
                budget - base
            };
            if credit == 0 {
                if let Some((callback, data)) = self.barrier.get() {
                    unsafe { callback(data) };
                }
                break;
            }
            self.settle_invalidations()?;
            self.state.fault.replace(None);
            let (irq, fiq) = self.pins.levels();
            if (irq || fiq) && arm64::enter_interrupt(self, irq, fiq)? {
                self.clear_reservation()?;
            }
            let pstate = unsafe { ffi::dynarmic_a64_get_reg(self.state.jit(), 33) };
            if pstate & 0x1c != 4 {
                return Err(format!(
                    "Dynarmic A64 coherent-RAM execution requires EL1, PSTATE {pstate:#x}"
                )
                .into());
            }
            let permissions = pstate & ((1 << 22) | 0x1c);
            if self.state.permission_state.replace(permissions) != permissions {
                self.invalidate_translation()?;
            }
            self.state.run_base.set(base);
            if local {
                // Interrupt entry or an invalidation may have changed the
                // next block after admission. The JIT checks its proof again.
                let retired = unsafe { ffi::dynarmic_a64_run_local(self.state.jit(), credit) };
                self.state.count.set(base + retired);
                self.local_sgi_instructions
                    .set(self.local_sgi_instructions.get().saturating_add(retired));
                require_counted = retired == 0;
                continue;
            }
            let mut result = ffi::Run::default();
            // Asynchronous work wakes the native guard between blocks.
            // Instruction credit still bounds software-interrupt cohorts.
            let grant = (budget - base).min(credit).min(65_536);
            let fill_budget = grant == budget - base || grant < credit;
            unsafe { ffi::dynarmic_a64_run(self.state.jit(), grant, fill_budget, &mut result) };
            self.state.count.set(base + result.retired);
            if result.reason == ffi::POLL_BOUNDARY {
                self.state.poll.settle(self, budget)?;
                continue;
            }
            self.state.poll.discard_interrupted_probe(result.reason);
            match result.reason {
                ffi::STOPPED if result.retired == grant => (),
                ffi::ASYNC_BOUNDARY => (),
                ffi::CREDIT_BOUNDARY => {
                    self.turn
                        .borrow()
                        .as_ref()
                        .ok_or("Dynarmic ended instruction credit without a cohort")?
                        .finish_credit();
                }
                ffi::STOPPED => return Ok(Exit::Stopped),
                ffi::RECHECK_INTERRUPTS => {
                    if result.instruction == 0xd69f03e0 {
                        self.clear_reservation()?;
                        return Ok(Exit::Stopped);
                    }
                }
                ffi::SYSTEM => match self.execute_system(result.pc, result.instruction)? {
                    system::Effect::Retired => self.state.count.set(base + result.retired + 1),
                    system::Effect::Reschedule => {
                        self.state.count.set(base + result.retired + 1);
                        return Ok(Exit::Stopped);
                    }
                    system::Effect::Retry => return Ok(Exit::Stopped),
                    system::Effect::Framework => {
                        return Ok(Exit::BeforeInstruction(result.instruction));
                    }
                },
                ffi::WAIT_IRQ => return Ok(Exit::Hint(Hint::WaitForInterrupt)),
                ffi::WAIT_EVENT => return Ok(Exit::Hint(Hint::WaitForEvent)),
                ffi::SEND_EVENT | ffi::SEND_LOCAL_EVENT => {
                    let local = result.reason == ffi::SEND_LOCAL_EVENT;
                    let published =
                        self.window_events
                            .borrow()
                            .as_ref()
                            .is_some_and(|(events, core)| {
                                events.active() && events.try_send(local.then_some(*core))
                            });
                    if !published {
                        return Ok(Exit::Hint(if local {
                            Hint::SendEventLocal
                        } else {
                            Hint::SendEvent
                        }));
                    }
                }
                ffi::FETCH_ABORT | ffi::DATA_ABORT => {
                    if let Err(error) = arm64::enter_abort(self, result.reason == ffi::FETCH_ABORT)
                    {
                        if let Some((pc, fault)) =
                            self.state.fault.take().filter(|(pc, _)| *pc == result.pc)
                        {
                            return Err(ExecutionError::Backend(format!(
                                "Dynarmic A64 abort at {pc:#x}: {fault}: {error}"
                            )));
                        }
                        return Err(error.into());
                    }
                    self.clear_reservation()?;
                    return Ok(Exit::Stopped);
                }
                ffi::UNDEFINED | ffi::SVC => {
                    let exception = if result.reason == ffi::SVC {
                        arm64::Synchronous::SupervisorCall(result.instruction as u16)
                    } else {
                        arm64::Synchronous::Undefined
                    };
                    let preferred = if result.reason == ffi::SVC {
                        result.pc + 4
                    } else {
                        result.pc
                    };
                    arm64::enter_synchronous(self, exception, preferred)?;
                    self.clear_reservation()?;
                    return Ok(Exit::Stopped);
                }
                _ => {
                    let mut word = [0; 4];
                    let fetched = self.read_virtual(result.pc, Access::Fetch, &mut word);
                    // The decoder has no entry for the reserved encoding group
                    // (bit 31 clear, bits 28:25 zero, which holds UDF): the
                    // architecture leaves all of it unallocated.
                    if fetched.is_ok()
                        && result.reason == ffi::UNSUPPORTED
                        && u32::from_le_bytes(word) & 0x9e00_0000 == 0
                    {
                        arm64::enter_synchronous(self, arm64::Synchronous::Undefined, result.pc)?;
                        self.clear_reservation()?;
                        return Ok(Exit::Stopped);
                    }
                    let opcode = fetched
                        .ok()
                        .map(|()| format!("{:#010x}", u32::from_le_bytes(word)))
                        .unwrap_or_else(|| "unavailable opcode".into());
                    return Err(ExecutionError::InvalidInstruction(format!(
                        "unsupported Dynarmic A64 instruction at {:#x} ({opcode})",
                        result.pc
                    )));
                }
            }
        }
        Ok(Exit::Stopped)
    }

    fn instruction_progress(&self) -> Option<u64> {
        Some(self.state.count.get())
    }
    fn stop(&self) -> Result<(), String> {
        unsafe { ffi::dynarmic_a64_stop(self.state.jit()) };
        Ok(())
    }
    fn stop_after_current_block(&self) -> Result<(), String> {
        self.stop()
    }
    fn snapshot(&self, _: Option<&dyn Snapshot>) -> Result<Box<dyn Snapshot>, String> {
        checkpoint::Saved::capture(self)
    }
    fn import_snapshot(&self, bytes: &[u8]) -> Result<Box<dyn Snapshot>, String> {
        checkpoint::Saved::import(self, bytes)
    }
    fn restore(&self, snapshot: &dyn Snapshot) -> Result<(), String> {
        checkpoint::Saved::restore(self, snapshot)
    }
    fn checkpoint_backings(&self) -> Result<Vec<(NonNull<u8>, usize)>, String> {
        Ok(self
            .state
            .maps
            .borrow()
            .iter()
            .filter_map(|(&start, mapping)| match &mapping.region {
                Region::Ram { pointer, .. } => Some((*pointer, (mapping.end - start) as usize)),
                Region::Mmio { .. } => None,
            })
            .collect())
    }
    unsafe fn install_hook(&self, hook: Hook) -> Result<HookId, String> {
        if let Hook::Synchronization { callback, data } = hook
            && self.barrier.get().is_none()
        {
            self.barrier.set(Some((callback, data)));
            return Ok(HookId {
                owner: self.identity,
                key: 1,
            });
        }
        let kind = match hook {
            Hook::Instruction { range, .. } => format!("instruction {range:?}"),
            Hook::Block { range, .. } => format!("block {range:?}"),
            Hook::Exception { .. } => "exception".into(),
            Hook::Synchronization { .. } => "synchronization (duplicate)".into(),
            Hook::CompletedStore { range, .. } => format!("completed store {range:?}"),
            Hook::Memory {
                read, write, range, ..
            } => format!("memory read {read} write {write} {range:?}"),
            Hook::HostWrite { range, .. } => format!("host write {range:?}"),
            Hook::Fault { .. } => "fault".into(),
        };
        Err(format!(
            "unsupported or duplicate Dynarmic A64 hook: {kind}"
        ))
    }
    fn remove_hook(&self, hook: HookId) -> Result<(), String> {
        if hook.owner == self.identity && hook.key == 1 && self.barrier.take().is_some() {
            return Ok(());
        }
        Err("unknown Dynarmic A64 hook".into())
    }
    unsafe fn translation_hooks(&self, hooks: Option<TranslationHooks>) -> Result<(), String> {
        if hooks.is_none() {
            Ok(())
        } else {
            Err("Dynarmic A64 does not install translation hooks".into())
        }
    }

    fn retry_block(&self, _: u32) -> Result<(), String> {
        Err("Dynarmic A64 runs do not replay observed blocks".into())
    }

    fn request_restart(&self) -> Result<(), String> {
        self.stop()
    }

    fn accounting(&self) -> Option<NonNull<BlockAccounting>> {
        None
    }

    unsafe fn observe_backings(&self, ranges: &[BackingObserver]) -> Result<(), String> {
        // Direct native stores have no dirty-page callback. At the stopped
        // checkpoint boundary, scan conservatively and reuse equal pages.
        for range in ranges {
            unsafe { range.mark_all()? };
        }
        Ok(())
    }

    fn watch_stores(&self, _: u64, _: u64) -> Result<(), String> {
        Err("Dynarmic A64 does not install watched store hooks".into())
    }

    fn hook_watched(&self, _: HookId, _: bool) -> Result<(), String> {
        Err("unknown Dynarmic A64 hook".into())
    }

    fn precise_store_pc(&self, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn exit_counters(&self) -> Result<BTreeMap<&'static str, u64>, String> {
        Ok(BTreeMap::from([(
            "local_sgi_instructions",
            self.local_sgi_instructions.get(),
        )]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(core: &Core, register: Register, value: u64) {
        core.write_register(register, &value.to_le_bytes()).unwrap();
    }

    fn read(core: &Core, register: Register) -> u64 {
        let mut bytes = [0; 8];
        core.read_register(register, &mut bytes).unwrap();
        u64::from_le_bytes(bytes)
    }

    fn sys(encoding: u16) -> Register {
        Register::Arm64System(arm::SystemRegister::from_encoding(encoding))
    }

    fn code(core: &Core, address: u64, words: &[u32]) {
        let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        core.write_memory(address, &bytes).unwrap();
    }

    fn run(core: &Core, begin: u64, instructions: usize) -> Exit {
        core.run(Run {
            begin,
            instructions: Some(instructions),
            watchdog_us: 0,
            until: None,
        })
        .unwrap()
    }

    fn mapped_el1() -> Core {
        mapped_el1_with_ram(0x2000)
    }

    /// EL1 with the MMU on: virtual 0..2 MiB maps to physical 0x20_0000, and
    /// `size` bytes of RAM back the start of it.
    fn mapped_el1_with_ram(size: usize) -> Core {
        let core = Core::new(CodeTracker::default(), Arc::default()).unwrap();
        core.map_zeroed(0x8000, 0x2000, 3).unwrap();
        let ram = Rc::new(Backing::aligned_zeros(size, 0x1000).unwrap());
        core.map(
            0x20_0000,
            size,
            Region::Ram {
                pointer: NonNull::new(ram.as_ptr()).unwrap(),
                physical: 0x20_0000,
                permissions: 7,
                _allocation: Some(ram),
            },
        )
        .unwrap();
        core.write_memory(0x8000, &0x9003_u64.to_le_bytes())
            .unwrap();
        core.write_memory(0x9000, &0x20_0405_u64.to_le_bytes())
            .unwrap();
        write(&core, Register::Pstate, 4);
        write(&core, sys(TTBR0), 0x8000);
        write(&core, sys(TCR), 0x1a59c251c);
        write(&core, sys(MAIR), 0xff44);
        write(&core, sys(SCTLR), 1);
        assert_eq!(core.translate(0x400, Access::Fetch).unwrap(), 0x20_0400);
        core
    }

    /// Random SIMD and floating-point data-processing instructions on random
    /// register state give the same registers, flags and FPSR as Unicorn.
    /// Run `main` from EL1 with the vectors at virtual 0x800 and a handler
    /// that records ESR_EL1, ELR_EL1 and SPSR_EL1 at virtual 0x1000, then
    /// ERETs (to ELR_EL1 + 4 when `advance`). Returns the records and X0.
    fn synchronous_entry(from: u64, main: &[u32], advance: bool) -> [u64; 4] {
        let core = mapped_el1();
        code(&core, 0x20_0400, main);
        // MRS X10, ESR_EL1; MRS X11, ELR_EL1; MRS X12, SPSR_EL1; three STRs.
        let mut handler = vec![
            0xd538_520a,
            0xd538_402b,
            0xd538_400c,
            0xf900_002a,
            0xf900_042b,
            0xf900_082c,
        ];
        if advance {
            // ADD X11, X11, #4; MSR ELR_EL1, X11.
            handler.extend([0x9100_116b, 0xd518_402b]);
        }
        // ERET.
        handler.push(0xd69f_03e0);
        let vector = if from & 1 == 0 { 0x800 } else { 0xa00 };
        code(&core, 0x20_0000 + vector, &handler);
        write(&core, sys(0xc600), 0x800);
        write(&core, Register::X(1), 0x1000);
        write(&core, Register::Pstate, from);
        let mut begin = 0x400;
        for _ in 0..4 {
            if let Exit::Hint(Hint::WaitForInterrupt) = run(&core, begin, 16) {
                let mut recorded = [0; 4];
                for (i, slot) in recorded.iter_mut().take(3).enumerate() {
                    let mut bytes = [0; 8];
                    core.read_memory(0x20_1000 + 8 * i as u64, &mut bytes)
                        .unwrap();
                    *slot = u64::from_le_bytes(bytes);
                }
                recorded[3] = read(&core, Register::X(0));
                return recorded;
            }
            begin = read(&core, Register::Pc);
        }
        panic!("the guest never reached its WFI");
    }

    #[test]
    fn udf_enters_the_el1_vector_and_eret_resumes_after_it() {
        // UDF #0; MOV X0, #7; WFI.
        for from in [4, 5] {
            let got = synchronous_entry(from, &[0, 0xd280_00e0, 0xd503_207f], true);
            assert_eq!(got, [0x0200_0000, 0x400, from, 7], "from {from:#x}");
        }
    }

    #[test]
    fn svc_enters_the_el1_vector_with_its_immediate_and_returns_to_the_next_instruction() {
        // SVC #0x12; MOV X0, #7; WFI.
        for from in [4, 5] {
            let got = synchronous_entry(from, &[0xd400_0241, 0xd280_00e0, 0xd503_207f], false);
            assert_eq!(got, [0x5600_0012, 0x404, from, 7], "from {from:#x}");
        }
    }

    #[test]
    fn an_unaligned_store_across_a_page_boundary_writes_both_pages() {
        let core = mapped_el1_with_ram(0x4000);
        // STR W0, [X1]; STR S0, [X2]; WFI.
        code(&core, 0x20_0400, &[0xb900_0020, 0xbd00_0040, 0xd503_207f]);
        write(&core, Register::X(0), 0x1122_3344);
        write(&core, Register::X(1), 0x1ffe);
        write(&core, Register::X(2), 0x2ffd);
        core.write_register(Register::V(0), &0x5566_7788_u128.to_le_bytes())
            .unwrap();
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        let mut bytes = [0; 4];
        core.read_memory(0x20_1ffe, &mut bytes).unwrap();
        assert_eq!(u32::from_le_bytes(bytes), 0x1122_3344);
        core.read_memory(0x20_2ffd, &mut bytes).unwrap();
        assert_eq!(u32::from_le_bytes(bytes), 0x5566_7788);
    }

    /// Which instructions a differential run draws at random.
    #[derive(Clone, Copy)]
    enum Draw {
        /// SIMD and floating-point data processing.
        DataProcessing,
        /// SIMD and floating-point loads and stores.
        LoadsAndStores,
    }

    /// A run of instructions on Dynarmic and on Unicorn from the same state.
    struct Differential {
        seed: u64,
        count: u64,
        draw: Draw,
        /// Instruction words to run instead of random ones, each `repeat` times.
        words: Vec<u32>,
        repeat: u64,
        /// Point the general registers into a data window around a page
        /// boundary and compare the window afterwards.
        memory: bool,
        /// Compare FPSR. The engines differ on some cumulative exception flags.
        fpsr: bool,
        /// Report encodings that only one engine retires.
        one_sided: bool,
        limit: usize,
        /// Print each instruction word before it runs.
        trace: bool,
    }

    struct Outcome {
        executed: u64,
        one_sided: u64,
        mismatches: Vec<String>,
    }

    impl Differential {
        fn new(seed: u64, count: u64, draw: Draw) -> Self {
            Self {
                seed,
                count,
                draw,
                words: Vec::new(),
                repeat: 1,
                memory: matches!(draw, Draw::LoadsAndStores),
                fpsr: false,
                one_sided: false,
                limit: 400,
                trace: false,
            }
        }
    }

    #[test]
    fn simd_and_fp_data_processing_matches_unicorn() {
        let outcome = differential(&Differential::new(
            0x9e37_79b9_7f4a_7c15,
            20_000,
            Draw::DataProcessing,
        ));
        assert!(outcome.executed >= 1_500, "{} executed", outcome.executed);
        assert!(outcome.mismatches.is_empty(), "{:#?}", outcome.mismatches);
    }

    #[test]
    fn simd_and_fp_loads_and_stores_across_a_page_boundary_match_unicorn() {
        let outcome = differential(&Differential::new(
            0x2545_f491_4f6c_dd1d,
            2_000,
            Draw::LoadsAndStores,
        ));
        assert!(outcome.executed >= 500, "{} executed", outcome.executed);
        assert!(outcome.mismatches.is_empty(), "{:#?}", outcome.mismatches);
    }

    /// Explores further than the tests above and reports one-sided
    /// retirement too. To explore, edit the options here: the seed, count and
    /// draw, `words` to replay with `repeat`, `memory`, `fpsr`, `limit` and
    /// `trace`.
    #[test]
    #[ignore = "exploration"]
    fn simd_and_fp_instructions_match_unicorn() {
        let mut options = Differential::new(0x9e37_79b9_7f4a_7c15, 20_000, Draw::DataProcessing);
        options.one_sided = true;
        let outcome = differential(&options);
        eprintln!(
            "executed {}, one-sided {}",
            outcome.executed, outcome.one_sided
        );
        for m in &outcome.mismatches {
            eprintln!("{m}");
        }
        assert!(
            outcome.mismatches.is_empty(),
            "{} mismatches",
            outcome.mismatches.len()
        );
    }

    fn differential(options: &Differential) -> Outcome {
        const SLOTS: u64 = 0x1_0000;
        let core = Core::new(CodeTracker::default(), Arc::default()).unwrap();
        core.map_zeroed(0x8000, 0x2000, 3).unwrap();
        let ram = Rc::new(Backing::aligned_zeros(0x20_0000, 0x1000).unwrap());
        core.map(
            0x20_0000,
            0x20_0000,
            Region::Ram {
                pointer: NonNull::new(ram.as_ptr()).unwrap(),
                physical: 0x20_0000,
                permissions: 7,
                _allocation: Some(ram),
            },
        )
        .unwrap();
        core.write_memory(0x8000, &0x9003_u64.to_le_bytes())
            .unwrap();
        core.write_memory(0x9000, &0x20_0405_u64.to_le_bytes())
            .unwrap();
        write(&core, Register::Pstate, 4);
        write(&core, sys(TTBR0), 0x8000);
        write(&core, sys(TCR), 0x1a59c251c);
        write(&core, sys(MAIR), 0xff44);
        write(&core, sys(SCTLR), 1);
        write(&core, sys(0xc082), 3 << 20);
        write(&core, sys(0xc600), 0x1f_0000);

        let unicorn = fujimod_emulator_cpu_unicorn::Library::linked()
            .unwrap()
            .open(Model::ArmV8A, 1 << 24)
            .unwrap();
        unicorn.map_zeroed(0, 0x20_0000, 7).unwrap();
        let _ = unicorn.write_register(sys(0xc082), &(3u64 << 20).to_le_bytes());
        let _ = unicorn.write_register(sys(0xc600), &0x1f_0000u64.to_le_bytes());

        let mut seed = options.seed;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        const SPECIAL32: [u32; 12] = [
            0,
            0x8000_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x7f80_0000,
            0xff80_0000,
            0x7fc0_0000,
            0x7f80_0001,
            0x0000_0001,
            0x807f_ffff,
            0x3f00_0000,
            0x4b00_0000,
        ];
        const SPECIAL64: [u64; 8] = [
            0,
            0x8000_0000_0000_0000,
            0x3ff0_0000_0000_0000,
            0x7ff0_0000_0000_0000,
            0x7ff8_0000_0000_0000,
            0x7ff0_0000_0000_0001,
            0x0000_0000_0000_0001,
            0x4330_0000_0000_0000,
        ];
        let lane = |next: &mut dyn FnMut() -> u64| -> u64 {
            let r = next();
            match r % 6 {
                0 => {
                    let a = SPECIAL32[(r >> 8) as usize % 12] as u64;
                    let b = SPECIAL32[(r >> 16) as usize % 12] as u64;
                    a | b << 32
                }
                1 => SPECIAL64[(r >> 8) as usize % 8],
                2 => {
                    // Floats of moderate magnitude, as coordinates.
                    let f = ((r >> 8) % 4_000_000) as f32 / 1000.0 - 2000.0;
                    let g = ((r >> 32) % 4_000_000) as f32 / 1000.0 - 2000.0;
                    f.to_bits() as u64 | (g.to_bits() as u64) << 32
                }
                3 => (((r >> 8) % 4_000_000) as f64 / 997.0 - 2000.0).to_bits(),
                _ => next(),
            }
        };
        let listed = &options.words;
        let repeat = options.repeat;
        let count = if listed.is_empty() {
            options.count
        } else {
            listed.len() as u64 * repeat
        };
        let limit = options.limit;
        let memory = options.memory;
        const DATA: u64 = 0x10_0000;
        const DATA_SIZE: u64 = 0x1_0000;
        let mut mismatches = Vec::new();
        let mut executed = 0u64;
        let mut one_sided = 0u64;
        for i in 0..count {
            let mut word = next() as u32;
            word = match options.draw {
                // Bits 28:25 are x111.
                Draw::DataProcessing => {
                    (word & !(0xf << 25))
                        | if next() & 1 == 0 {
                            0x7 << 25
                        } else {
                            0xf << 25
                        }
                }
                // Bits 27:25 are 110: a load or store with V set.
                Draw::LoadsAndStores => (word & !(0x7 << 25)) | (0x6 << 25),
            };
            if !listed.is_empty() {
                word = listed[(i / repeat) as usize];
            }
            let slot = (i % (SLOTS / 2)) * 8;
            let address = 0x1000 + slot;
            let code_words = [word, 0xd503_207f];
            let bytes: Vec<u8> = code_words.iter().flat_map(|w| w.to_le_bytes()).collect();
            if i != 0 && slot == 0 {
                unsafe { ffi::dynarmic_a64_clear_cache(core.state.jit()) };
            }
            core.write_memory(0x20_0000 + address, &bytes).unwrap();
            unicorn.write_memory(address, &bytes).unwrap();
            let nzcv = (next() & 0xf) << 28;
            let fpcr = [
                0u64,
                1 << 24,
                1 << 25,
                3 << 24,
                1 << 22,
                2 << 22,
                3 << 22,
                1 << 19,
            ][(next() % 8) as usize];
            let mut state = Vec::new();
            for n in 0..32u8 {
                let v = [lane(&mut next), lane(&mut next)];
                let mut b = [0u8; 16];
                b[..8].copy_from_slice(&v[0].to_le_bytes());
                b[8..].copy_from_slice(&v[1].to_le_bytes());
                state.push((Register::V(n), b.to_vec()));
            }
            for n in 0..31u8 {
                let value = if memory {
                    // Addresses around a page boundary in the data window,
                    // mostly 16-byte aligned so MMU-off Unicorn accepts them.
                    let offset = (next() % 0x200) & if next() % 4 == 0 { !0 } else { !15 };
                    DATA + 0x8000 - 0x100 + offset
                } else {
                    lane(&mut next)
                };
                state.push((Register::X(n), value.to_le_bytes().to_vec()));
            }
            if memory {
                let fill: Vec<u8> = (0..DATA_SIZE / 8)
                    .flat_map(|_| next().to_le_bytes())
                    .collect();
                core.write_memory(0x20_0000 + DATA, &fill).unwrap();
                unicorn.write_memory(DATA, &fill).unwrap();
                state.push((Register::Sp, (DATA + 0x8000).to_le_bytes().to_vec()));
            }
            for (register, bytes) in &state {
                core.write_register(*register, bytes).unwrap();
                unicorn.write_register(*register, bytes).unwrap();
            }
            for cpu in [&core as &dyn Cpu, &unicorn as &dyn Cpu] {
                cpu.write_register(Register::Pstate, &(nzcv | 0x3c4).to_le_bytes())
                    .unwrap();
                cpu.write_register(Register::Fpcr, &fpcr.to_le_bytes())
                    .unwrap();
                cpu.write_register(Register::Fpsr, &0u64.to_le_bytes())
                    .unwrap();
                cpu.write_register(Register::Pc, &address.to_le_bytes())
                    .unwrap();
            }
            if options.trace {
                eprintln!("run {word:#010x}");
            }
            let dyn_exit = core.run(Run {
                begin: address,
                instructions: Some(4),
                watchdog_us: 0,
                until: None,
            });
            let dyn_ok = matches!(dyn_exit, Ok(Exit::Hint(Hint::WaitForInterrupt)))
                && matches!(read(&core, Register::Pc), pc if pc == address + 4 || pc == address + 8);
            let uc_exit = unicorn.run(Run {
                begin: address,
                instructions: Some(2),
                watchdog_us: 0,
                until: Some(address + 4),
            });
            let mut pc = [0u8; 8];
            unicorn.read_register(Register::Pc, &mut pc).unwrap();
            let uc_ok = uc_exit.is_ok() && u64::from_le_bytes(pc) == address + 4;
            if !dyn_ok || !uc_ok {
                if dyn_ok != uc_ok {
                    one_sided += 1;
                }
                if dyn_ok != uc_ok && options.one_sided && mismatches.len() < limit {
                    mismatches.push(format!(
                        "{word:#010x}: retired dynarmic {dyn_ok} unicorn {uc_ok} ({dyn_exit:?})"
                    ));
                }
                continue;
            }
            executed += 1;
            let mut differences = Vec::new();
            let mut registers: Vec<Register> = (0..32).map(Register::V).collect();
            registers.extend((0..31).map(Register::X));
            if options.fpsr {
                registers.push(Register::Fpsr);
            }
            registers.push(Register::Pstate);
            if memory {
                let mut a = vec![0u8; DATA_SIZE as usize];
                let mut b = vec![0u8; DATA_SIZE as usize];
                core.read_memory(0x20_0000 + DATA, &mut a).unwrap();
                unicorn.read_memory(DATA, &mut b).unwrap();
                if let Some(at) = (0..a.len()).find(|&i| a[i] != b[i]) {
                    differences.push(format!(
                        "memory {:#x} dynarmic {:02x} unicorn {:02x}",
                        DATA + at as u64,
                        a[at],
                        b[at]
                    ));
                }
            }
            for register in registers {
                let mut a = [0u8; 16];
                let mut b = [0u8; 16];
                let na = core.read_register(register, &mut a).unwrap();
                let nb = unicorn.read_register(register, &mut b).unwrap();
                let (mut a, mut b) = (a[..na].to_vec(), b[..nb].to_vec());
                if register == Register::Pstate {
                    a = vec![a[3] & 0xf0];
                    b = vec![b[3] & 0xf0];
                }
                if a != b {
                    let before = state
                        .iter()
                        .find(|(r, _)| *r == register)
                        .map(|(_, v)| hex(v));
                    differences.push(format!(
                        "{register:?} dynarmic {} unicorn {} before {before:?}",
                        hex(&a),
                        hex(&b)
                    ));
                }
            }
            if !differences.is_empty() && mismatches.len() < limit {
                let inputs: Vec<String> = state
                    .iter()
                    .take(4)
                    .map(|(r, v)| format!("{r:?}={}", hex(v)))
                    .collect();
                mismatches.push(format!(
                    "{word:#010x} fpcr {fpcr:#x} nzcv {:#x}: {} | inputs {}",
                    nzcv >> 28,
                    differences.join("; "),
                    inputs.join(" ")
                ));
            }
        }
        fn hex(bytes: &[u8]) -> String {
            bytes.iter().rev().map(|b| format!("{b:02x}")).collect()
        }
        Outcome {
            executed,
            one_sided,
            mismatches,
        }
    }

    #[test]
    fn portable_state_keeps_the_active_stack_pointer_over_a_stale_banked_register() {
        // At EL1t the active stack pointer is SP_EL0. An engine that holds it apart
        // from the banked registers can capture an old SP_EL0; the active value wins.
        let source = mapped_el1();
        write(&source, Register::Pstate, 0x3c4);
        write(&source, Register::Sp, 0x1800);
        let bytes = arm64::checkpoint::State::capture(&source)
            .unwrap()
            .encode_portable()
            .unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&bytes[8..]).unwrap();
        let index = arm64::checkpoint::SYSTEM
            .iter()
            .position(|&encoding| encoding == 0xc208)
            .unwrap();
        json["system"][index] = 0x1700.into();
        let mut stale = arm64::checkpoint::PORTABLE_MAGIC.to_vec();
        serde_json::to_writer(&mut stale, &json).unwrap();

        let target = mapped_el1();
        let imported = target.import_snapshot(&stale).unwrap();
        target.restore(imported.as_ref()).unwrap();
        assert_eq!(read(&target, Register::Sp), 0x1800);
    }

    #[test]
    fn portable_a64_checkpoint_restores_banked_and_vector_state() {
        let source = mapped_el1();
        write(&source, Register::Pstate, 0x3c5);
        write(&source, Register::Sp, 0x1800);
        write(&source, sys(0xc208), 0x1700);
        write(&source, sys(0xc200), 4);
        write(&source, sys(0xc201), 0x400);
        write(&source, sys(0xc005), 0x8000_0003);
        write(&source, Register::Pc, 0x500);
        source.write_register(Register::V(31), &[0x5a; 16]).unwrap();
        source.set_interrupt(Interrupt::Fiq, true).unwrap();
        let checkpoint = source.snapshot(None).unwrap();
        let bytes = checkpoint.export().unwrap();

        let target = mapped_el1();
        assert!(target.restore(checkpoint.as_ref()).is_err());
        assert!(target.import_snapshot(&bytes[..bytes.len() - 1]).is_err());
        let imported = target.import_snapshot(&bytes).unwrap();
        target.restore(imported.as_ref()).unwrap();
        assert_eq!(target.snapshot(None).unwrap().export().unwrap(), bytes);
        assert_eq!(read(&target, Register::Sp), 0x1800);
        assert_eq!(read(&target, sys(0xc208)), 0x1700);
        assert_eq!(read(&target, sys(0xc005)), 0x8000_0003);
        assert_eq!(target.pins.levels(), (false, true));
    }

    #[test]
    fn another_engines_portable_state_restores_through_import() {
        let source = mapped_el1();
        write(&source, Register::Pstate, 0x3c5);
        write(&source, Register::X(7), 0x1234_5678_9abc_def0);
        write(&source, Register::Sp, 0x1800);
        write(&source, sys(0xc208), 0x1700);
        write(&source, sys(0xc200), 4);
        write(&source, sys(0xc201), 0x400);
        write(&source, Register::Pc, 0x500);
        source.write_register(Register::V(3), &[0xa5; 16]).unwrap();
        let state = arm64::checkpoint::State::capture(&source).unwrap();
        let portable = state.encode_portable().unwrap();
        assert!(portable.starts_with(arm64::checkpoint::PORTABLE_MAGIC));

        let target = mapped_el1();
        let imported = target.import_snapshot(&portable).unwrap();
        target.restore(imported.as_ref()).unwrap();
        assert_eq!(read(&target, Register::Pstate), 0x3c5);
        assert_eq!(read(&target, Register::Pc), 0x500);
        assert_eq!(read(&target, Register::X(7)), 0x1234_5678_9abc_def0);
        assert_eq!(read(&target, Register::Sp), 0x1800);
        assert_eq!(read(&target, sys(0xc208)), 0x1700);
        assert_eq!(read(&target, sys(0xc200)), 4);
        assert_eq!(read(&target, sys(0xc201)), 0x400);
        let mut vector = [0; 16];
        target.read_register(Register::V(3), &mut vector).unwrap();
        assert_eq!(vector, [0xa5; 16]);

        // A portable body that does not parse is refused, not read as a document.
        let mut broken = portable.clone();
        broken.truncate(portable.len() - 1);
        assert!(target.import_snapshot(&broken).is_err());
    }

    #[test]
    fn checkpoint_captures_native_stores_without_store_callbacks() {
        let core = mapped_el1();
        let tracker = memory::pages::Tracker::new(0x2000);
        let pointer = core.backing_pointer(0x20_0000, 0x2000).unwrap();
        let observer = [tracker.observer(pointer).unwrap()];
        unsafe { core.observe_backings(&observer).unwrap() };
        tracker.assume_uniform(0);
        code(&core, 0x20_0400, &[0xb9000020, 0xd503207f]); // STR W0, [X1]; WFI
        write(&core, Register::X(1), 0x1400);
        core.state.monitors().unwrap().begin_write_watch_window();
        write(&core, Register::X(0), 42);
        run(&core, 0x400, 8);
        assert!(core.state.pages.native_write_pointer(0x1400).is_some());
        unsafe { core.observe_backings(&observer).unwrap() };
        let before = unsafe { tracker.capture(pointer.as_ptr()) };
        write(&core, Register::X(0), 57);
        run(&core, 0x400, 8);
        unsafe { core.observe_backings(&observer).unwrap() };
        let after = unsafe { tracker.capture(pointer.as_ptr()) };
        assert_eq!(before.page(1).unwrap()[0x400], 42);
        assert_eq!(after.page(1).unwrap()[0x400], 57);
        core.state.monitors().unwrap().end_write_watch_window();
    }

    #[test]
    #[cfg_attr(
        target_arch = "x86_64",
        ignore = "Dynarmic's x64 backend does not run local blocks yet"
    )]
    fn a_local_grant_stops_before_a_linked_shared_memory_access() {
        let core = mapped_el1();
        // ADD X0, X0, #1; B next; ADD X0, X0, #1; B next; STR W0, [X1]; WFI.
        code(
            &core,
            0x20_0400,
            &[
                0x9100_0400,
                0x1400_0001,
                0x9100_0400,
                0x1400_0001,
                0xb900_0020,
                0xd503_207f,
            ],
        );
        write(&core, Register::X(1), 0x1400);
        run(&core, 0x400, 6);
        write(&core, Register::Pc, 0x400);
        write(&core, Register::X(0), 20);
        let jit = core.state.jit();
        assert_eq!(unsafe { ffi::dynarmic_a64_local_instructions(jit) }, 2);
        assert_eq!(unsafe { ffi::dynarmic_a64_run_local(jit, 1) }, 0);
        assert_eq!(read(&core, Register::Pc), 0x400);
        core.state.run_exit.request();
        assert_eq!(unsafe { ffi::dynarmic_a64_run_local(jit, 8) }, 0);
        assert_eq!(read(&core, Register::Pc), 0x400);
        assert_eq!(unsafe { ffi::dynarmic_a64_run_local(jit, 3) }, 2);
        assert_eq!(read(&core, Register::X(0)), 21);
        assert_eq!(read(&core, Register::Pc), 0x408);
        write(&core, Register::Pc, 0x400);
        assert_eq!(unsafe { ffi::dynarmic_a64_run_local(jit, 8) }, 4);
        assert_eq!(read(&core, Register::X(0)), 23);
        assert_eq!(read(&core, Register::Pc), 0x410);
        assert_eq!(unsafe { ffi::dynarmic_a64_run_local(jit, 8) }, 0);
        let mut bytes = [0; 4];
        core.read_memory(0x20_1400, &mut bytes).unwrap();
        assert_eq!(u32::from_le_bytes(bytes), 2);

        write(&core, Register::Pc, 0x400);
        core.invalidate_code(None).unwrap();
        assert_eq!(unsafe { ffi::dynarmic_a64_run_local(jit, 2) }, 0);
    }

    #[test]
    fn el1_fetch_store_load_and_wait_use_stage_one() {
        let core = mapped_el1();
        // mov w0, #42; str w0, [x1]; ldr w2, [x1]; wfi
        code(
            &core,
            0x20_0400,
            &[0x52800540, 0xb9000020, 0xb9400022, 0xd503207f],
        );
        write(&core, Register::X(1), 0x1400);

        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(core.instruction_progress(), Some(4));
        assert_eq!(read(&core, Register::Pc), 0x410);
        assert_eq!(read(&core, Register::X(2)), 42);
        let mut bytes = [0; 4];
        core.read_memory(0x20_1400, &mut bytes).unwrap();
        assert_eq!(u32::from_le_bytes(bytes), 42);
    }

    #[test]
    fn native_ram_read_observes_stores_and_local_tlbi_discards_old_views() {
        let core = mapped_el1();
        core.map_zeroed(0x40_0000, 0x2000, 7).unwrap();
        for base in [0x20_0000, 0x40_0000] {
            // LDR W2, [X1]; STR W0, [X1]; LDR W3, [X1]; WFI.
            code(
                &core,
                base + 0x400,
                &[0xb9400022, 0xb9000020, 0xb9400023, 0xd503207f],
            );
            code(&core, base + 0x480, &[0xd508871f, 0xd503207f]);
        }
        write(&core, Register::X(0), 53);
        write(&core, Register::X(1), 0x1400);
        core.write_memory(0x20_1400, &11_u32.to_le_bytes()).unwrap();
        core.write_memory(0x40_1400, &29_u32.to_le_bytes()).unwrap();
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(2)), 11);
        assert_eq!(read(&core, Register::X(3)), 53);
        core.write_memory(0x9000, &0x40_0405_u64.to_le_bytes())
            .unwrap();
        // The descriptor write invalidates the native table before a TLBI.
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(2)), 29);
        assert!(matches!(
            run(&core, 0x480, 2),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(2)), 53);
        assert_eq!(read(&core, Register::X(3)), 53);
    }

    #[test]
    fn a_data_descriptor_update_retains_the_instruction_translations() {
        let core = mapped_el1();
        core.map_zeroed(0x40_0000, 0x1000, 3).unwrap();
        core.map_zeroed(0x60_0000, 0x1000, 3).unwrap();
        core.write_memory(0x9008, &0x40_0405_u64.to_le_bytes())
            .unwrap();
        core.write_memory(0x40_0000, &17_u32.to_le_bytes()).unwrap();
        core.write_memory(0x60_0000, &29_u32.to_le_bytes()).unwrap();
        // LDR W2, [X1]; WFI.
        code(&core, 0x20_0400, &[0xb9400022, 0xd503207f]);
        write(&core, Register::X(1), 0x20_0000);
        run(&core, 0x400, 8);
        assert_eq!(read(&core, Register::X(2)), 17);
        let instruction_descriptors = core.state.code_descriptors.borrow().len();
        assert!(instruction_descriptors > 0);

        core.write_memory(0x9008, &0x60_0405_u64.to_le_bytes())
            .unwrap();
        core.settle_invalidations().unwrap();
        assert_eq!(
            core.state.code_descriptors.borrow().len(),
            instruction_descriptors
        );
        run(&core, 0x400, 8);
        assert_eq!(read(&core, Register::X(2)), 29);
    }

    #[test]
    fn native_store_reports_a_page_watched_after_the_slot_was_installed() {
        let core = mapped_el1();
        let mut observer = core.state.tracker.subscribe();
        // STR W0, [X1]; WFI. The destination becomes executable after warming
        // the writable slot, so the next write must report its footprint.
        code(&core, 0x20_0400, &[0xb9000020, 0xd503207f]);
        code(&core, 0x20_1404, &[0xd503207f]);
        core.state.monitors().unwrap().begin_write_watch_window();
        write(&core, Register::X(1), 0x1400);
        write(&core, Register::X(0), 0x52800543); // MOV W3, #42
        run(&core, 0x400, 8);
        assert!(core.state.pages.native_write_pointer(0x1400).is_some());
        let unrelated = Backing::aligned_zeros(0x1000, 0x1000).unwrap();
        core.state.tracker.watch_bytes(unrelated.as_ptr(), &[0; 4]);
        run(&core, 0x400, 8);
        assert!(core.state.pages.native_write_pointer(0x1400).is_some());
        run(&core, 0x1400, 8);
        assert_eq!(read(&core, Register::X(3)), 42);

        write(&core, Register::X(0), 0x528006a3); // MOV W3, #53
        run(&core, 0x400, 8);
        assert!(observer.drain(|_| {}).is_some());
        assert!(core.state.pages.native_write_pointer(0x1400).is_none());
        run(&core, 0x1400, 8);
        assert_eq!(read(&core, Register::X(3)), 53);
        core.state.monitors().unwrap().end_write_watch_window();
    }

    #[test]
    fn native_store_rechecks_physical_reservations_at_the_window_boundary() {
        let core = mapped_el1();
        code(&core, 0x20_0400, &[0xb9000020, 0xd503207f]);
        core.state.monitors().unwrap().begin_write_watch_window();
        write(&core, Register::X(1), 0x1400);
        write(&core, Register::X(0), 42);
        run(&core, 0x400, 8);
        assert!(core.state.pages.native_write_pointer(0x1400).is_some());
        let peer = {
            let mut monitors = core.state.monitors().unwrap();
            monitors.end_write_watch_window();
            let peer = monitors.register(64).unwrap();
            monitors.load(peer, 0x20_1400, 4);
            monitors.begin_write_watch_window();
            peer
        };
        run(&core, 0x400, 8);
        assert!(core.state.pages.native_write_pointer(0x1400).is_none());
        let mut monitors = core.state.monitors().unwrap();
        assert!(monitors.reservation(peer).is_none());
        monitors.end_write_watch_window();
    }

    #[test]
    fn a_writable_native_page_still_accepts_unaligned_guest_stores() {
        let core = mapped_el1();
        // STR W0, [X1]; WFI.
        code(&core, 0x20_0400, &[0xb9000020, 0xd503207f]);
        core.state.monitors().unwrap().begin_write_watch_window();
        write(&core, Register::X(1), 0x1400);
        write(&core, Register::X(0), 0x0403_0201);
        run(&core, 0x400, 8);
        assert!(core.state.pages.native_write_pointer(0x1400).is_some());

        write(&core, Register::X(1), 0x1401);
        write(&core, Register::X(0), 0x0807_0605);
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        let mut bytes = [0; 5];
        core.read_memory(0x20_1400, &mut bytes).unwrap();
        assert_eq!(bytes, [1, 5, 6, 7, 8]);
        core.state.monitors().unwrap().end_write_watch_window();
    }

    #[test]
    fn fiq_entry_and_eret_switch_stacks_at_the_instruction_boundary() {
        let core = mapped_el1();
        write(&core, Register::Sp, 0x1300);
        write(&core, sys(0xe208), 0x1400);
        write(&core, sys(0xc600), 0x800);
        // FIQ from EL1t: mov x0, sp; eret.
        code(&core, 0x20_0900, &[0x910003e0, 0xd69f03e0]);
        code(&core, 0x20_0400, &[0xd503207f]);
        core.set_interrupt(Interrupt::Fiq, true).unwrap();

        assert!(matches!(run(&core, 0x400, 8), Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(2));
        assert_eq!(read(&core, Register::X(0)), 0x1400);
        assert_eq!(read(&core, sys(0xc201)), 0x400);
        assert_eq!(read(&core, sys(0xc200)), 4);
        assert_eq!(read(&core, Register::Pstate), 4);
        assert_eq!(read(&core, Register::Sp), 0x1300);
        assert_eq!(read(&core, Register::Pc), 0x400);
        core.set_interrupt(Interrupt::Fiq, false).unwrap();
        assert!(matches!(
            run(&core, 0x400, 1),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
    }

    #[test]
    fn data_abort_excludes_the_faulting_instruction_and_preserves_the_destination() {
        let core = mapped_el1();
        write(&core, sys(0xc600), 0x800);
        write(&core, Register::X(1), 0x20_0000);
        write(&core, Register::X(2), 29);
        code(
            &core,
            0x20_0400,
            &[0x52800540, 0xb9400022, 0x52800560, 0xd503207f],
        );
        assert!(matches!(run(&core, 0x400, 8), Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(1));
        assert_eq!(read(&core, Register::X(0)), 42);
        assert_eq!(read(&core, Register::X(2)), 29);
        assert_eq!(read(&core, sys(0xc201)), 0x404);
        assert_eq!(read(&core, sys(0xc300)), 0x20_0000);
        assert_eq!(read(&core, sys(0xc290)), 0x96000006);
        assert_eq!(read(&core, Register::Pc), 0x800);
    }

    #[test]
    fn a_load_to_the_zero_register_still_raises_a_translation_fault() {
        let core = mapped_el1();
        write(&core, sys(0xc600), 0x800);
        write(&core, Register::X(1), 0x20_0000);
        // LDR WZR, [X1]; WFI. The value is discarded and the access still traps.
        code(&core, 0x20_0400, &[0xb940003f, 0xd503207f]);
        assert!(matches!(run(&core, 0x400, 8), Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(0));
        assert_eq!(read(&core, sys(0xc300)), 0x20_0000);
        assert_eq!(read(&core, Register::Pc), 0x800);
    }

    #[test]
    fn physical_aliases_and_aba_stores_share_exclusive_reservations() {
        let backing = Backing::zeros(0x2000);
        let pointer = NonNull::new(backing.as_ptr()).unwrap();
        let tracker = CodeTracker::default();
        let cluster = Cluster::new(exclusive::Shared::default());
        let first = Core::in_cluster(
            tracker.clone(),
            Arc::default(),
            Arc::default(),
            cluster.clone(),
        )
        .unwrap();
        let peer = Core::in_cluster(tracker, Arc::default(), Arc::default(), cluster).unwrap();
        unsafe {
            first
                .map_physical(0x1000, 0x8000, 0x2000, 7, pointer)
                .unwrap();
            first
                .map_physical(0x5000, 0x8000, 0x2000, 7, pointer)
                .unwrap();
            peer.map_physical(0x7000, 0x8000, 0x2000, 7, pointer)
                .unwrap();
        }
        // LDXR W2, [X1]; STXR W5, W4, [X1]
        code(&first, 0x1000, &[0x885f7c22, 0x88057c24]);
        write(&first, Register::Pstate, 4);
        write(&first, Register::X(1), 0x2000);
        write(&first, Register::X(4), 42);

        assert!(matches!(run(&first, 0x1000, 1), Exit::Stopped));
        assert_eq!(first.instruction_progress(), Some(1));
        assert_eq!(read(&first, Register::X(2)), 0);
        peer.write_memory(0x8000, &7_u32.to_le_bytes()).unwrap();
        peer.write_memory(0x8000, &0_u32.to_le_bytes()).unwrap();
        write(&first, Register::X(1), 0x6000);
        assert!(matches!(run(&first, 0x1004, 1), Exit::Stopped));
        assert_eq!(read(&first, Register::X(5)), 1);

        assert!(matches!(run(&first, 0x1000, 1), Exit::Stopped));
        write(&first, Register::X(1), 0x2000);
        assert!(matches!(run(&first, 0x1004, 1), Exit::Stopped));
        assert_eq!(read(&first, Register::X(5)), 0);
        let mut value = [0; 4];
        peer.read_memory(0x8000, &mut value).unwrap();
        assert_eq!(u32::from_le_bytes(value), 42);
    }

    #[test]
    fn native_exclusive_pair_transfers_both_lanes_and_consumes_its_reservation() {
        let core = mapped_el1();
        // LDXP X2, X3, [X1]; STXP W5, X4, X6, [X1]; WFI.
        code(&core, 0x20_0400, &[0xc87f0c22, 0xc8251824, 0xd503207f]);
        core.write_memory(0x20_1400, &11_u64.to_le_bytes()).unwrap();
        core.write_memory(0x20_1408, &12_u64.to_le_bytes()).unwrap();
        write(&core, Register::X(1), 0x1400);
        write(&core, Register::X(4), 23);
        write(&core, Register::X(6), 24);
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(2)), 11);
        assert_eq!(read(&core, Register::X(3)), 12);
        assert_eq!(read(&core, Register::X(5)), 0);

        write(&core, Register::X(4), 35);
        write(&core, Register::X(6), 36);
        assert!(matches!(
            run(&core, 0x404, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(5)), 1);
        let mut bytes = [0; 16];
        core.read_memory(0x20_1400, &mut bytes).unwrap();
        assert_eq!(u128::from_le_bytes(bytes), 23 | (24 << 64));
    }

    #[test]
    fn coherent_cache_maintenance_retires_within_the_native_grant() {
        let core = mapped_el1();
        code(
            &core,
            0x20_0400,
            // DC CISW, DC CIVAC, DC CVAC, DC CVAU, DSB SY, WFI.
            &[
                0xd5087e4b, 0xd50b7e24, 0xd50b7a24, 0xd50b7b24, 0xd5033f9f, 0xd503207f,
            ],
        );
        assert!(matches!(
            run(&core, 0x400, 10),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(core.instruction_progress(), Some(6));
    }

    #[test]
    fn instruction_cache_invalidation_by_address_runs_rewritten_code() {
        let core = mapped_el1();
        // MOVZ X0, #1; RET.
        code(&core, 0x20_0600, &[0xd280_0020, 0xd65f_03c0]);
        code(
            &core,
            0x20_0400,
            &[
                0xd63f_0020, // BLR X1
                0xb900_0022, // STR W2, [X1]
                0xd50b_7b21, // DC CVAU, X1
                0xd503_3b9f, // DSB ISH
                0xd50b_7521, // IC IVAU, X1
                0xd503_3b9f, // DSB ISH
                0xd503_3fdf, // ISB
                0xaa00_03e3, // MOV X3, X0
                0xd63f_0020, // BLR X1
                0xd503_207f, // WFI
            ],
        );
        write(&core, Register::X(1), 0x600);
        // MOVZ X0, #7.
        write(&core, Register::X(2), 0xd280_00e0);
        assert!(matches!(
            run(&core, 0x400, 32),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(3)), 1);
        assert_eq!(read(&core, Register::X(0)), 7);
    }

    #[test]
    fn a_partial_linked_block_resumes_at_the_precise_budget() {
        let core = mapped_el1();
        // Two ADDs and a backward branch, with the budget ending inside a block.
        code(&core, 0x20_0400, &[0x11000400, 0x11000400, 0x17fffffe]);
        assert!(matches!(run(&core, 0x400, 131_075), Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(131_075));
        assert_eq!(read(&core, Register::X(0)), 87_384);
        assert_eq!(read(&core, Register::Pc), 0x408);
    }

    #[test]
    fn a_guest_profile_counts_block_entries_and_keeps_watched_registers() {
        if !Core::supports_guest_profiling() {
            eprintln!("skipped: Dynarmic's A64 guest profiling requires the x86-64 host backend");
            return;
        }
        let core = mapped_el1();
        // Two ADDs and a backward branch: a three-instruction block entered once per pass.
        code(&core, 0x20_0400, &[0x11000400, 0x11000400, 0x17fffffe]);
        core.watch_guest_entries(&[0x400]).unwrap();
        core.start_guest_profile().unwrap();
        assert!(matches!(run(&core, 0x400, 3_000), Exit::Stopped));
        core.guest_profile_phase(GuestProfilePhase::Key).unwrap();
        assert!(matches!(run(&core, 0x400, 300), Exit::Stopped));
        let blocks = core.finish_guest_profile().unwrap().unwrap();
        let block = blocks.iter().find(|b| b.address == 0x400).unwrap();
        assert_eq!(block.entries, 1_100);
        assert_eq!(block.idle_instructions, 3_000);
        assert_eq!(block.key_instructions, 300);
        let samples = core.take_guest_entry_samples().unwrap();
        assert_eq!(samples.len(), 64);
        assert_eq!(samples[0].address, 0x400);
        assert_eq!(samples[0].registers[0], 0);
        assert_eq!(samples[3].registers[0], 6);
        assert!(core.finish_guest_profile().unwrap().is_none());
    }

    #[test]
    fn an_async_pause_stops_before_the_linked_successor() {
        struct PauseOnRead {
            active: Cell<bool>,
            pause: Arc<AtomicU32>,
            exit: Arc<RunExitSignal>,
        }
        unsafe fn read_and_pause(_: u64, _: u32, data: *mut c_void) -> u64 {
            let probe = unsafe { &*data.cast::<PauseOnRead>() };
            if probe.active.get() {
                probe.pause.store(1, Ordering::Release);
                probe.exit.request();
            }
            0
        }
        unsafe fn write_unused(_: u64, _: u32, _: u64, _: *mut c_void) {}
        let core = mapped_el1();
        core.write_memory(0x9008, &0x40_0401_u64.to_le_bytes())
            .unwrap();
        let probe = PauseOnRead {
            active: Cell::new(false),
            pause: core.pause.clone(),
            exit: core.state.run_exit.clone(),
        };
        unsafe {
            core.map_mmio(
                0x40_0000,
                0x1000,
                Mmio {
                    read: read_and_pause,
                    write: write_unused,
                    data: (&raw const probe).cast_mut().cast(),
                },
            )
            .unwrap();
        }
        // LDR W2, [X1]; B 0x480. The successor increments W0.
        code(&core, 0x20_0400, &[0xb9400022, 0x1400001f]);
        code(&core, 0x20_0480, &[0x11000400, 0xd503207f]);
        write(&core, Register::X(1), 0x20_0000);
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(0)), 1);

        probe.active.set(true);
        assert!(matches!(run(&core, 0x400, 8), Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(2));
        assert_eq!(read(&core, Register::Pc), 0x480);
        assert_eq!(read(&core, Register::X(0)), 1);
    }

    #[test]
    fn a_counted_turn_preserves_the_guest_budget_across_credit_changes() {
        let core = mapped_el1();
        code(&core, 0x20_0400, &[0x11000400, 0x11000400, 0x17fffffe]);
        let cohort = Arc::new(RunCohort::default());
        let result = core
            .run_with_turn(
                Run {
                    begin: 0x400,
                    instructions: Some(1025),
                    watchdog_us: 0,
                    until: None,
                },
                cohort.turn(0, 53),
            )
            .unwrap();
        assert!(matches!(result, Exit::Stopped));
        assert_eq!(core.instruction_progress(), Some(1025));
        assert_eq!(read(&core, Register::X(0)), 684);
        assert_eq!(read(&core, Register::Pc), 0x408);
    }

    #[test]
    fn published_mmio_uses_the_accessing_instruction_clock() {
        unsafe fn read_unused(_: u64, _: u32, _: *mut c_void) -> u64 {
            0
        }
        unsafe fn write_unused(_: u64, _: u32, _: u64, _: *mut c_void) {}
        let core = mapped_el1();
        core.write_memory(0x9008, &0x40_0401_u64.to_le_bytes())
            .unwrap();
        let callbacks = Mmio {
            read: read_unused,
            write: write_unused,
            data: std::ptr::null_mut(),
        };
        unsafe {
            core.map_mmio_fast(
                0x40_0000,
                0x1000,
                callbacks,
                vec![FastMmioRead::clocked_u32(
                    4,
                    Arc::new(|tick| Some((tick as u32, tick + 1))),
                )],
            )
            .unwrap();
        }
        core.set_guest_clock(Clock {
            now: 100,
            phase: 0,
            ratio: timeline::Ratio::new(1, 1).unwrap(),
        })
        .unwrap();
        // nop; mrs x3, sctlr_el1; ldr w2, [x1, #4]; wfi
        code(
            &core,
            0x20_0400,
            &[0xd503201f, 0xd5381003, 0xb9400422, 0xd503207f],
        );
        write(&core, Register::X(1), 0x20_0000);
        assert!(matches!(
            run(&core, 0x400, 8),
            Exit::Hint(Hint::WaitForInterrupt)
        ));
        assert_eq!(read(&core, Register::X(2)), 102);
        assert_eq!(read(&core, Register::X(3)), 1);
        assert_eq!(core.instruction_progress(), Some(4));
    }

    #[test]
    fn isolated_clocked_poll_matches_native_execution_through_deadline() {
        struct Port(bool);
        impl SharedMmio for Port {
            fn access(
                &self,
                _: u64,
                _: u64,
                _: u32,
                _: Option<u64>,
            ) -> Option<Result<u64, String>> {
                None
            }
            fn clocked_polls_are_isolated(&self) -> bool {
                self.0
            }
        }
        unsafe fn read_unused(_: u64, _: u32, _: *mut c_void) -> u64 {
            2
        }
        unsafe fn write_unused(_: u64, _: u32, _: u64, _: *mut c_void) {}
        for isolated in [false, true] {
            let core = mapped_el1();
            core.write_memory(0x9008, &0x40_0401_u64.to_le_bytes())
                .unwrap();
            let callbacks = Mmio {
                read: read_unused,
                write: write_unused,
                data: std::ptr::null_mut(),
            };
            unsafe {
                core.map_mmio_shared(
                    0x40_0000,
                    0x1000,
                    callbacks,
                    vec![FastMmioRead::clocked_u32(
                        0,
                        Arc::new(|tick| {
                            if tick < 600 {
                                Some((0, 600))
                            } else {
                                Some((1, 1024))
                            }
                        }),
                    )],
                    Arc::new(Port(isolated)),
                )
                .unwrap();
            }
            core.set_guest_clock(Clock {
                now: 100,
                phase: 0,
                ratio: timeline::Ratio::new(1, 1).unwrap(),
            })
            .unwrap();
            // 0x400: BL 0x440; CBZ W0, 0x400; NOP; NOP; NOP; STR W0, [X3]; WFI.
            // 0x440: LDR W0, [X1]; RET. The load block ends back at 0x404.
            code(
                &core,
                0x20_0400,
                &[
                    0x94000010, 0x34ffffe0, 0xd503201f, 0xd503201f, 0xd503201f, 0xb9000060,
                    0xd503207f,
                ],
            );
            code(&core, 0x20_0440, &[0xb9400020, 0xd65f03c0]);
            write(&core, Register::X(1), 0x20_0000);
            write(&core, Register::X(3), 0x800);
            assert!(matches!(
                run(&core, 0x400, 1024),
                Exit::Hint(Hint::WaitForInterrupt)
            ));
            assert_eq!(core.instruction_progress(), Some(509));
            assert_eq!(read(&core, Register::Pc), 0x41c);
            assert_eq!(read(&core, Register::X(0)), 1);
            let mut saved = [0; 4];
            core.read_memory(0x20_0800, &mut saved).unwrap();
            assert_eq!(u32::from_le_bytes(saved), 1);
            assert_eq!(core.state.poll.skipped() > 0, isolated);
        }
    }
}
