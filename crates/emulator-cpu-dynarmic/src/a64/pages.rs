use super::*;

// Keep the native table sparse. Backing reserves zeroed virtual memory and
// pages are committed only where a checked guest access publishes a pointer.
const ADDRESS_BITS: u32 = 36;
const PAGE_BITS: u32 = 12;
const PAGE_MASK: u64 = (1 << PAGE_BITS) - 1;
const PAGE_COUNT: usize = 1 << (ADDRESS_BITS - PAGE_BITS);
const CACHE_ENTRIES: usize = 64;

#[derive(Default)]
pub(super) struct InstructionPages {
    recent: Cell<Option<usize>>,
    pages: RefCell<BTreeSet<usize>>,
}

impl InstructionPages {
    pub(super) fn record(&self, address: usize, bytes: usize) {
        let first = address & !(PAGE_MASK as usize);
        if self.recent.replace(Some(first)) != Some(first) {
            self.pages.borrow_mut().insert(first);
        }
        let last = (address + bytes - 1) & !(PAGE_MASK as usize);
        if last != first {
            self.pages.borrow_mut().insert(last);
        }
    }

    pub(super) fn contains(&self, address: usize) -> bool {
        self.pages
            .borrow()
            .contains(&(address & !(PAGE_MASK as usize)))
    }

    pub(super) fn clear(&self) {
        self.recent.set(None);
        self.pages.borrow_mut().clear();
    }
}

#[derive(Clone, Copy)]
struct Page {
    generation: u64,
    virtual_base: u64,
    physical_base: u64,
    attribute: Option<u8>,
}

pub(super) struct Translations {
    generation: Cell<u64>,
    cached: [[Cell<Option<Page>>; CACHE_ENTRIES]; 3],
    native: Backing,
    populated: RefCell<Vec<usize>>,
    writable: RefCell<Vec<usize>>,
    write_revision: Cell<u64>,
}

impl Translations {
    pub(super) fn new() -> Result<Self, String> {
        Ok(Self {
            generation: Cell::new(1),
            cached: std::array::from_fn(|_| std::array::from_fn(|_| Cell::new(None))),
            native: Backing::aligned_zeros(PAGE_COUNT * std::mem::size_of::<usize>(), 0x1000)?,
            populated: RefCell::default(),
            writable: RefCell::default(),
            write_revision: Cell::new(0),
        })
    }

    pub(super) fn table(&self) -> *mut *mut c_void {
        self.native.as_ptr().cast()
    }

    pub(super) fn translate(
        &self,
        address: u64,
        access: Access,
        walk: impl FnOnce() -> Result<(u64, Option<u8>), String>,
    ) -> Result<(u64, Option<u8>), String> {
        let kind = match access {
            Access::Read => 0,
            Access::Write => 1,
            Access::Fetch => 2,
        };
        let page = address & !PAGE_MASK;
        let index = ((page >> PAGE_BITS) as usize) % CACHE_ENTRIES;
        let generation = self.generation.get();
        let slot = &self.cached[kind][index];
        if let Some(entry) = slot
            .get()
            .filter(|entry| entry.virtual_base == page && entry.generation == generation)
        {
            return Ok((entry.physical_base | (address & PAGE_MASK), entry.attribute));
        }
        let (physical, attribute) = walk()?;
        slot.set(Some(Page {
            generation,
            virtual_base: page,
            physical_base: physical & !PAGE_MASK,
            attribute,
        }));
        Ok((physical, attribute))
    }

    pub(super) fn allow_native(&self, address: u64, pointer: *mut u8, write: bool) {
        if address >> ADDRESS_BITS != 0 || pointer.addr() & 1 != 0 {
            return;
        }
        let index = (address >> PAGE_BITS) as usize;
        // The stopped JIT and this callback run on the same host thread.
        // The low bit keeps checked writes on the tracked slow path.
        let slot = unsafe { self.native.as_ptr().cast::<usize>().add(index) };
        unsafe {
            let old = slot.read();
            if old == 0 {
                self.populated.borrow_mut().push(index);
            }
            if write && (old == 0 || old & 1 != 0) {
                self.writable.borrow_mut().push(index);
                slot.write(pointer.addr());
            } else if old == 0 {
                slot.write(pointer.addr() | 1);
            }
        }
    }

    pub(super) fn native_write_pointer(&self, address: u64) -> Option<*mut u8> {
        let index = (address >> PAGE_BITS) as usize;
        let base = unsafe { self.native.as_ptr().cast::<usize>().add(index).read() };
        (base != 0 && base & 1 == 0)
            .then(|| std::ptr::with_exposed_provenance_mut(base + (address & PAGE_MASK) as usize))
    }

    pub(super) fn revision_word(&self) -> *const u64 {
        self.write_revision.as_ptr()
    }

    pub(super) fn sync_write_revision(&self, tracker: &CodeTracker) {
        let revision = tracker.watch_revision();
        if self.write_revision.replace(revision) != revision {
            let table = self.native.as_ptr().cast::<usize>();
            self.writable.borrow_mut().retain(|&index| {
                let slot = unsafe { table.add(index) };
                let base = unsafe { slot.read() };
                if tracker.watched(std::ptr::without_provenance(base)) {
                    unsafe { slot.write(base | 1) };
                    false
                } else {
                    true
                }
            });
        }
    }

    pub(super) fn disable_writes(&self) {
        for index in self.writable.borrow_mut().drain(..) {
            let slot = unsafe { self.native.as_ptr().cast::<usize>().add(index) };
            unsafe { slot.write(slot.read() | 1) };
        }
    }

    pub(super) fn clear(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.writable.borrow_mut().clear();
        for index in self.populated.borrow_mut().drain(..) {
            unsafe { self.native.as_ptr().cast::<usize>().add(index).write(0) };
        }
    }
}
