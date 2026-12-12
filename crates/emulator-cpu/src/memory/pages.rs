//! Immutable page versions with conservative engine/DMA dirty tracking.
//! Keyframes never alias mutable guest backing. Only flagged pages are read
//! after an initial capture; equal or uniform candidates retain shared pages.
use crate::BackingObserver;
mod checkpoint;
use std::{
    cell::RefCell,
    ptr::NonNull,
    sync::atomic::{AtomicU64, Ordering},
    sync::{Arc, OnceLock},
};

impl BackingObserver {
    /// Conservatively include the whole backing in the next stopped capture.
    ///
    /// # Safety
    /// The observer's bitmap and optional summary must cover the backing.
    pub unsafe fn mark_all(&self) -> Result<(), String> {
        let page = 1usize
            .checked_shl(self.page_shift)
            .ok_or("backing observer page shift exceeds target")?;
        let words = self.bytes.div_ceil(page).div_ceil(64);
        for index in 0..words {
            unsafe { &*self.bitmap.as_ptr().add(index) }.fetch_or(u64::MAX, Ordering::Relaxed);
        }
        if let Some(summary) = self.summary {
            for index in 0..words.div_ceil(64) {
                unsafe { &*summary.as_ptr().add(index) }.fetch_or(u64::MAX, Ordering::Relaxed);
            }
        }
        Ok(())
    }
}

pub const PAGE_BYTES: usize = 4096;
type Page = [u8; PAGE_BYTES];
#[derive(Clone, Debug)]
pub struct Image {
    len: usize,
    pages: Arc<[Arc<Page>]>,
}
impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self.pages.len() == other.pages.len()
            && self
                .pages
                .iter()
                .zip(other.pages.iter())
                .all(|(left, right)| Arc::ptr_eq(left, right) || left == right)
    }
}
/// Stable bitmap allocation retained until every observing processor is gone.
/// Native processor threads and the owner may flag pages concurrently.
pub struct Tracker {
    len: usize,
    dirty: Box<[AtomicU64]>,
    base: RefCell<Option<Image>>,
}
/// The shared page holding `byte` in every cell. Untouched RAM keeps its
/// power-on fill, so most pages of a fresh machine are one of these.
fn uniform(byte: u8) -> &'static Arc<Page> {
    static PAGES: [OnceLock<Arc<Page>>; 256] = [const { OnceLock::new() }; 256];
    PAGES[byte as usize].get_or_init(|| Arc::new([byte; PAGE_BYTES]))
}
/// The byte every cell of `bytes` holds, if they are all equal.
fn uniform_byte(bytes: &[u8]) -> Option<u8> {
    let &first = bytes.first()?;
    // All cells are equal exactly when the slice equals itself shifted by
    // one: a single vectorised memcmp instead of a byte loop.
    (bytes[1..] == bytes[..bytes.len() - 1]).then_some(first)
}
/// Like [uniform_byte], but answers a shared uniform page by identity.
fn page_uniform_byte(page: &Arc<Page>, bytes: &[u8]) -> Option<u8> {
    let &first = bytes.first()?;
    if bytes.len() == PAGE_BYTES && Arc::ptr_eq(page, uniform(first)) {
        return Some(first);
    }
    uniform_byte(bytes)
}
/// A retained copy of one page: the previous version when unchanged, a
/// shared uniform page, or a new copy.
fn retain(old: Option<&Arc<Page>>, bytes: &[u8]) -> Arc<Page> {
    if let Some(old) = old.filter(|p| p[..bytes.len()] == *bytes) {
        return old.clone();
    }
    if let Some(byte) = uniform_byte(bytes) {
        return uniform(byte).clone();
    }
    let mut page = [0; PAGE_BYTES];
    page[..bytes.len()].copy_from_slice(bytes);
    fujimod_perf::add_bytes(
        fujimod_perf::ByteCounter::CheckpointPagesCopied,
        bytes.len() as u64,
    );
    Arc::new(page)
}
impl Image {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn pages(&self) -> usize {
        self.pages.len()
    }
    pub fn shared_pages(&self, other: &Self) -> usize {
        self.pages
            .iter()
            .zip(other.pages.iter())
            .filter(|(a, b)| Arc::ptr_eq(a, b))
            .count()
    }
    /// One page's retained bytes, trimmed to the image's final partial page.
    pub fn page(&self, index: usize) -> Option<&[u8]> {
        let page = self.pages.get(index)?;
        let offset = index.checked_mul(PAGE_BYTES)?;
        Some(&page[..(self.len.saturating_sub(offset)).min(PAGE_BYTES)])
    }
}
impl Tracker {
    pub fn new(len: usize) -> Self {
        Self {
            len,
            dirty: (0..len.div_ceil(PAGE_BYTES * 64))
                .map(|_| AtomicU64::new(0))
                .collect(),
            base: RefCell::new(None),
        }
    }
    pub fn observer(&self, backing: NonNull<u8>) -> Option<BackingObserver> {
        (self.len != 0).then(|| BackingObserver {
            backing,
            bytes: self.len,
            bitmap: NonNull::new(self.dirty.as_ptr() as *mut AtomicU64).unwrap(),
            page_shift: 12,
            summary: None,
        })
    }
    pub fn mark(&self, offset: usize, bytes: usize) -> Result<(), String> {
        if offset.checked_add(bytes).is_none_or(|end| end > self.len) {
            return Err("dirty range escapes backing".into());
        }
        if bytes != 0 {
            for page in offset / PAGE_BYTES..=(offset + bytes - 1) / PAGE_BYTES {
                self.dirty[page / 64].fetch_or(1 << (page % 64), Ordering::Relaxed);
            }
        }
        Ok(())
    }
    fn dirty(&self, page: usize) -> bool {
        self.dirty[page / 64].load(Ordering::Relaxed) & (1 << (page % 64)) != 0
    }
    /// Take a backing that holds `byte` in every cell as the first keyframe,
    /// so the next capture reads only flagged pages. Untouched pages stay
    /// unread: on Apple systems even reading a fresh page makes it resident.
    /// Every write since the backing was filled must have been flagged.
    pub fn assume_uniform(&self, byte: u8) {
        let page = uniform(byte);
        self.set_base(&Image {
            len: self.len,
            pages: (0..self.len.div_ceil(PAGE_BYTES))
                .map(|_| page.clone())
                .collect(),
        });
    }
    fn set_base(&self, image: &Image) {
        for flag in self.dirty.iter() {
            flag.store(0, Ordering::Relaxed);
        }
        *self.base.borrow_mut() = Some(image.clone());
    }
    /// # Safety
    /// Every candidate (dirty or initial) page is readable at `pointer`;
    /// clean pages are never accessed. All CPUs are stopped. Before any
    /// processor resumes, re-arm its backing observers to flush cached TLBs.
    /// Every host/DMA write must call `mark` in the same physical domain.
    pub unsafe fn capture(&self, pointer: *const u8) -> Image {
        unsafe { self.capture_with(true, |offset| Ok(pointer.add(offset))) }
    }

    /// # Safety
    /// Every page is readable at `pointer`; all CPUs are stopped.
    pub unsafe fn capture_all(&self, pointer: *const u8) -> Image {
        unsafe { self.capture_with(false, |offset| Ok(pointer.add(offset))) }
    }

    /// Paged blocks may appear between keyframes without an observer. Scan
    /// resident blocks at every stopped boundary and share untouched pages.
    /// # Safety
    /// Same stopped CPU and DMA contract as `capture`.
    pub unsafe fn capture_backing(&self, backing: &super::Backing, full: bool) -> Image {
        assert_eq!(self.len, backing.len());
        unsafe {
            self.capture_with(!full && !backing.is_paged(), |offset| {
                backing.resident(offset).map(|p| p.cast_const())
            })
        }
    }

    unsafe fn capture_with(
        &self,
        tracked: bool,
        page_at: impl Fn(usize) -> Result<*const u8, u8>,
    ) -> Image {
        let previous = self.base.borrow();
        let mut pages = Vec::with_capacity(self.len.div_ceil(PAGE_BYTES));
        for offset in (0..self.len).step_by(PAGE_BYTES) {
            let index = offset / PAGE_BYTES;
            let size = PAGE_BYTES.min(self.len - offset);
            let old = previous.as_ref().and_then(|p| p.pages.get(index));
            if let Some(old) = old.filter(|_| tracked && !self.dirty(index)) {
                pages.push(old.clone());
                continue;
            }
            pages.push(match page_at(offset) {
                Ok(pointer) => retain(old, unsafe { std::slice::from_raw_parts(pointer, size) }),
                Err(fill) => uniform(fill).clone(),
            });
        }
        let image = Image {
            len: self.len,
            pages: pages.into(),
        };
        drop(previous);
        self.set_base(&image);
        image
    }

    /// # Safety
    /// Exclusive paused access to writable backing. Notify code caches and
    /// monitors of the returned ranges, then re-arm all engine observers.
    pub unsafe fn restore(
        &self,
        image: &Image,
        pointer: *mut u8,
    ) -> Result<Vec<(usize, usize)>, String> {
        unsafe { self.restore_with(image, None, pointer) }
    }

    /// # Safety
    /// As for `restore`, all processors and devices must be stopped.
    pub unsafe fn restore_backing(
        &self,
        image: &Image,
        backing: &super::Backing,
    ) -> Result<Vec<(usize, usize)>, String> {
        if self.len != backing.len() {
            return Err("keyframe backing extent differs".into());
        }
        if backing.is_paged() {
            unsafe { self.restore_with(image, Some(backing), std::ptr::null_mut()) }
        } else {
            unsafe { self.restore(image, backing.as_ptr()) }
        }
    }
    unsafe fn restore_with(
        &self,
        image: &Image,
        paged: Option<&super::Backing>,
        pointer: *mut u8,
    ) -> Result<Vec<(usize, usize)>, String> {
        if self.len != image.len {
            return Err("keyframe memory extent differs".into());
        }
        let previous = self.base.borrow();
        let mut changed: Vec<(usize, usize)> = Vec::new();
        for (index, page) in image.pages.iter().enumerate() {
            let old = previous.as_ref().and_then(|p| p.pages.get(index));
            if paged.is_none()
                && !self.dirty(index)
                && old.is_some_and(|old| Arc::ptr_eq(old, page))
            {
                continue;
            }
            let offset = index * PAGE_BYTES;
            let size = PAGE_BYTES.min(self.len - offset);
            let destination = if let Some(backing) = paged {
                match backing.resident(offset) {
                    Ok(pointer) => pointer,
                    Err(fill)
                        if Arc::ptr_eq(page, uniform(fill))
                            || page[..size].iter().all(|&b| b == fill) =>
                    {
                        continue;
                    }
                    Err(_) => backing.chunk(offset)?.0.as_ptr(),
                }
            } else {
                unsafe { pointer.add(offset) }
            };
            let current = unsafe { std::slice::from_raw_parts(destination, size) };
            if current == &page[..size] {
                continue;
            }
            unsafe { std::ptr::copy_nonoverlapping(page.as_ptr(), destination, size) };
            fujimod_perf::add_bytes(
                fujimod_perf::ByteCounter::CheckpointPagesCopied,
                size as u64,
            );
            if let Some((start, bytes)) = changed.last_mut()
                && *start + *bytes == offset
                && paged.is_none_or(|b| b.chunk_start(offset) != offset)
            {
                *bytes += size;
            } else {
                changed.push((offset, size));
            }
        }
        drop(previous);
        self.set_base(image);
        Ok(changed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_uniform_backing_reads_only_flagged_pages_at_its_first_capture() {
        let mut ram = vec![0xff; PAGE_BYTES * 2 + 7];
        let tracker = Tracker::new(ram.len());
        tracker.assume_uniform(0xff);
        ram[1] = 1;
        ram[PAGE_BYTES * 2 + 6] = 2;
        tracker.mark(PAGE_BYTES * 2 + 6, 1).unwrap();
        let image = unsafe { tracker.capture(ram.as_ptr()) };
        // The unflagged first page was never read.
        assert!(Arc::ptr_eq(&image.pages[0], uniform(0xff)));
        assert!(Arc::ptr_eq(&image.pages[1], uniform(0xff)));
        assert_eq!(image.page(2).unwrap()[6], 2);
        assert_eq!(image.page(2).unwrap().len(), 7);
    }
    #[test]
    fn dirty_versions_share_pages_restore_branches_and_track_partial_pages() {
        let mut ram = vec![0; PAGE_BYTES * 3 + 7];
        ram[PAGE_BYTES] = 42;
        let tracker = Tracker::new(ram.len());
        let first = unsafe { tracker.capture(ram.as_ptr()) };
        let same = unsafe { tracker.capture(ram.as_ptr()) };
        assert_eq!(first.shared_pages(&same), 4);
        assert!(Arc::ptr_eq(&first.pages[0], &first.pages[3]));
        ram[PAGE_BYTES * 2] = 99;
        ram[PAGE_BYTES * 3 + 6] = 11;
        tracker.mark(PAGE_BYTES * 2, PAGE_BYTES + 7).unwrap();
        let next = unsafe { tracker.capture(ram.as_ptr()) };
        assert_eq!(first.shared_pages(&next), 2);
        assert_eq!(
            unsafe { tracker.restore(&first, ram.as_mut_ptr()) }.unwrap(),
            [(PAGE_BYTES * 2, PAGE_BYTES + 7)]
        );
        ram[PAGE_BYTES] = 8;
        tracker.mark(PAGE_BYTES, 1).unwrap();
        assert_eq!(
            unsafe { tracker.restore(&next, ram.as_mut_ptr()) }.unwrap(),
            [(PAGE_BYTES, PAGE_BYTES * 2 + 7)]
        );
        assert_eq!(ram[PAGE_BYTES], 42);
        assert_eq!(ram[PAGE_BYTES * 2], 99);
        assert_eq!(ram.last(), Some(&11));
        assert!(
            unsafe { tracker.restore(&next, ram.as_mut_ptr()) }
                .unwrap()
                .is_empty()
        );
        assert!(tracker.mark(ram.len(), 1).is_err());
        let empty = Tracker::new(0);
        let image = unsafe { empty.capture(std::ptr::null()) };
        assert!(
            unsafe { empty.restore(&image, std::ptr::null_mut()) }
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn clean_pages_are_not_read_when_capturing_the_next_version() {
        let mut ram = vec![0; PAGE_BYTES * 2];
        ram[0] = 1;
        let tracker = Tracker::new(ram.len());
        let first = unsafe { tracker.capture(ram.as_ptr()) };
        // A sentinel pointer proves a completely clean capture never reads
        // backing: no candidate page requires a readable pointer in this case.
        let same = unsafe { tracker.capture(std::ptr::NonNull::<u8>::dangling().as_ptr()) };
        assert_eq!(first.shared_pages(&same), 2);
    }
}
