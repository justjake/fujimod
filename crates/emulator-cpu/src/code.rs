//! Code tracking by host backing address, shared by CPU backends.

use crate::RunExitSignal;
use std::ptr;
use std::sync::{
    Arc, OnceLock, Weak,
    atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU64, AtomicUsize, Ordering::*},
};

const PAGE: usize = 4096;
const WORD: usize = 4;
const BUCKETS: usize = 4096;
const QUEUE_SIZE: usize = 4096;
// Each atomic word stores four byte values, four watched bits, and four bits
// indicating whether the saved values are still known.
const WATCHED_SHIFT: usize = 32;
const KNOWN_SHIFT: usize = WATCHED_SHIFT + WORD;

struct Node<T> {
    value: T,
    next: *mut Node<T>,
}

/// Nodes are published once and never removed while the list is shared.
struct List<T>(AtomicPtr<Node<T>>);

// A published node is immutable and its lifetime is tied to the list.
unsafe impl<T: Send> Send for List<T> {}
unsafe impl<T: Send + Sync> Sync for List<T> {}

impl<T> Default for List<T> {
    fn default() -> Self {
        Self(AtomicPtr::new(ptr::null_mut()))
    }
}

impl<T> List<T> {
    fn iter(&self, head: *mut Node<T>) -> impl Iterator<Item = &T> {
        std::iter::successors(self.node(head), |node| self.node(node.next)).map(|node| &node.value)
    }

    fn node(&self, node: *mut Node<T>) -> Option<&Node<T>> {
        // All non-null links are owned by this list and live as long as it does.
        unsafe { node.as_ref() }
    }

    fn insert(&self, value: T, matches: impl Fn(&T) -> bool) -> (&T, bool) {
        let mut node = Box::new(Node {
            value,
            next: ptr::null_mut(),
        });
        let mut head = self.0.load(Acquire);
        loop {
            if let Some(existing) = self.iter(head).find(|value| matches(value)) {
                return (existing, false);
            }
            node.next = head;
            let raw = Box::into_raw(node);
            match self.0.compare_exchange(head, raw, AcqRel, Acquire) {
                Ok(_) => return (&self.node(raw).unwrap().value, true),
                Err(current) => {
                    // A failed CAS leaves the allocation private.
                    node = unsafe { Box::from_raw(raw) };
                    head = current;
                }
            }
        }
    }
}

impl<T> Drop for List<T> {
    fn drop(&mut self) {
        let mut node = *self.0.get_mut();
        while !node.is_null() {
            let owned = unsafe { Box::from_raw(node) };
            node = owned.next;
        }
    }
}

struct WatchedPage {
    address: usize,
    native_watch_published: AtomicBool,
    /// One bit per backing word, with an exact byte mask and byte values in
    /// each marked word. Publishing a mask and its values is one atomic update.
    watched: [AtomicU64; PAGE / WORD / 64],
    words: [AtomicU64; PAGE / WORD],
}

fn word_spans(first: usize, end: usize) -> impl Iterator<Item = (usize, usize, usize)> {
    (first / WORD..end.div_ceil(WORD)).map(move |word| {
        let base = word * WORD;
        (word, first.saturating_sub(base), (end - base).min(WORD))
    })
}

fn byte_mask(first: usize, end: usize) -> u64 {
    ((1 << end) - 1) ^ ((1 << first) - 1)
}

impl WatchedPage {
    /// Returns whether a word became watched.
    fn watch(&self, first: usize, bytes: &[u8]) -> bool {
        let mut newly = false;
        for (word, lo, hi) in word_spans(first, first + bytes.len()) {
            let mask = byte_mask(lo, hi);
            let mut values = [0; WORD];
            let offset = word * WORD + lo - first;
            values[lo..hi].copy_from_slice(&bytes[offset..offset + hi - lo]);
            let values = u64::from(u32::from_le_bytes(values));
            let value_mask = u64::from(u32::MAX >> (32 - (hi - lo) * 8)) << (lo * 8);
            let entry = &self.words[word];
            let update = |old| {
                (old & !value_mask) | values | (mask << WATCHED_SHIFT) | (mask << KNOWN_SHIFT)
            };
            let mut old = entry.load(Relaxed);
            while update(old) != old {
                match entry.compare_exchange_weak(old, update(old), AcqRel, Acquire) {
                    Ok(_) => break,
                    Err(current) => old = current,
                }
            }
            let bit = 1 << (word % 64);
            let bitmap = &self.watched[word / 64];
            if bitmap.load(Acquire) & bit == 0 {
                newly |= bitmap.fetch_or(bit, SeqCst) & bit == 0;
            }
        }
        newly
    }

    fn marked(&self, first: usize, end: usize) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        word_spans(first, end)
            .filter(|&(word, _, _)| self.watched[word / 64].load(Acquire) & (1 << (word % 64)) != 0)
    }
}

struct Queue {
    slots: Box<[AtomicUsize]>,
    ready: [AtomicU64; QUEUE_SIZE / 64],
    next: AtomicUsize,
    pending: AtomicBool,
    overflow: AtomicBool,
    exit: Option<Arc<RunExitSignal>>,
}

impl Queue {
    fn push(&self, word: usize) {
        let index = self.next.fetch_add(1, Relaxed) % QUEUE_SIZE;
        // Store word+1 so zero can denote an empty slot.
        if self.slots[index]
            .compare_exchange(0, word + 1, AcqRel, Relaxed)
            .is_ok()
        {
            self.ready[index / 64].fetch_or(1 << (index % 64), Release);
        } else {
            self.overflow.store(true, Release);
        }
        if let Some(exit) = &self.exit {
            if !self.pending.swap(true, Release) {
                exit.request();
            }
        } else {
            self.pending.store(true, Release);
        }
    }
}

/// A CPU's single-consumer inbox. Producers never wait for any consumer.
/// A collision requests a full flush instead of discarding a live slot.
pub struct Invalidations(Arc<Queue>);

impl Invalidations {
    /// Whether this CPU has work to take. Cheaper than draining, and it leaves
    /// the work queued for the next entry.
    pub fn pending(&self) -> bool {
        self.0.pending.load(Acquire)
    }

    /// Take this CPU's pending backing-word addresses. Returns `None` if
    /// there is no work, or `Some(false)` if a full cache flush is required.
    pub fn drain(&mut self, mut visit: impl FnMut(usize)) -> Option<bool> {
        if !self.0.pending.swap(false, AcqRel) {
            return None;
        }
        for (group, ready) in self.0.ready.iter().enumerate() {
            let mut bits = ready.swap(0, AcqRel);
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let word = self.0.slots[group * 64 + bit].swap(0, AcqRel);
                debug_assert_ne!(word, 0);
                visit(word - 1);
            }
        }
        Some(!self.0.overflow.swap(false, AcqRel))
    }
}

struct WatchedPages {
    pages: Box<[List<WatchedPage>]>,
    watch_revision: AtomicU64,
    native_writes: AtomicBool,
    /// A barrier every thread of the process has passed when it returns. Set
    /// when a native writer leaves out its own fence between a store and its
    /// watch check (an asymmetric fence).
    asymmetric_fence: OnceLock<fn()>,
    /// Watch changes made, and the count every asymmetric fence has covered.
    watch_changes: AtomicU64,
    fenced_changes: AtomicU64,
    subscribers: List<Weak<Queue>>,
    watch_guards: List<Weak<AtomicU8>>,
}

impl Default for WatchedPages {
    fn default() -> Self {
        Self {
            pages: (0..BUCKETS).map(|_| List::default()).collect(),
            watch_revision: AtomicU64::new(0),
            native_writes: AtomicBool::new(false),
            asymmetric_fence: OnceLock::new(),
            watch_changes: AtomicU64::new(0),
            fenced_changes: AtomicU64::new(0),
            subscribers: List::default(),
            watch_guards: List::default(),
        }
    }
}

/// Shared tracking of translated code and translation metadata in host backing memory.
/// Aliased guest mappings share the same watched bytes.
#[derive(Clone, Default)]
pub struct CodeTracker(Arc<WatchedPages>);

impl CodeTracker {
    pub fn subscribe(&self) -> Invalidations {
        self.subscribe_with_exit(None)
    }

    pub fn subscribe_with_exit(&self, exit: Option<Arc<RunExitSignal>>) -> Invalidations {
        let queue = Arc::new(Queue {
            slots: (0..QUEUE_SIZE).map(|_| AtomicUsize::new(0)).collect(),
            ready: [const { AtomicU64::new(0) }; QUEUE_SIZE / 64],
            next: AtomicUsize::new(0),
            pending: AtomicBool::new(false),
            overflow: AtomicBool::new(false),
            exit,
        });
        self.0.subscribers.insert(Arc::downgrade(&queue), |_| false);
        Invalidations(queue)
    }

    fn bucket(&self, page: usize) -> &List<WatchedPage> {
        let index = page / PAGE;
        &self.0.pages[(index ^ (index >> 12)) % BUCKETS]
    }

    fn page(&self, page: usize) -> Option<&WatchedPage> {
        let bucket = self.bucket(page);
        bucket
            .iter(bucket.0.load(Acquire))
            .find(|p| p.address == page)
    }

    /// Record the bytes used by a translation. Return the new watch revision
    /// if this call publishes any backing page to native writers.
    pub fn watch_bytes(&self, pointer: *const u8, bytes: &[u8]) -> Option<u64> {
        let start = pointer.addr();
        let mut revision = None;
        for (page, first, end) in spans(start, bytes.len()) {
            let watched = if let Some(watched) = self.page(page) {
                watched
            } else {
                self.bucket(page)
                    .insert(
                        WatchedPage {
                            address: page,
                            native_watch_published: AtomicBool::new(false),
                            watched: [const { AtomicU64::new(0) }; PAGE / WORD / 64],
                            words: [const { AtomicU64::new(0) }; PAGE / WORD],
                        },
                        |p| p.address == page,
                    )
                    .0
            };
            let offset = page + first - start;
            if watched.watch(first, &bytes[offset..offset + end - first]) {
                self.0.watch_changes.fetch_add(1, SeqCst);
            }
            // An overlapping registration must also publish the revision
            // before returning, even if the thread that inserted the page
            // has not reached this point yet.
            if !watched.native_watch_published.load(Acquire) {
                revision = Some(self.0.watch_revision.fetch_add(1, Release).wrapping_add(1));
                watched.native_watch_published.store(true, Release);
                let head = self.0.watch_guards.0.load(Acquire);
                for weak in self.0.watch_guards.iter(head) {
                    if let Some(guard) = weak.upgrade() {
                        guard.store(1, SeqCst);
                    }
                }
                self.0.watch_changes.fetch_add(1, SeqCst);
            }
        }
        revision
    }

    /// Changes when a previously unwatched page is registered.
    pub fn watch_revision(&self) -> u64 {
        self.0.watch_revision.load(Acquire)
    }

    /// The revision word for generated code. It remains live while this
    /// tracker is held, and readers must use an atomic acquire load.
    pub fn watch_revision_word(&self) -> *const AtomicU64 {
        &self.0.watch_revision
    }

    pub fn enable_native_writes(&self) {
        self.0.native_writes.store(true, Release);
    }

    /// A native writer that checks its watch without fencing after its store
    /// relies on `fence`, which every thread of the process must have passed
    /// when it returns. Watchers then call it after each watch change.
    pub fn require_asymmetric_fence(&self, fence: fn()) {
        self.enable_native_writes();
        let _ = self.0.asymmetric_fence.set(fence);
    }

    /// Register a per-core atomic guard that is raised (`1`) whenever a new
    /// backing page becomes watched by any core.
    pub fn add_watch_guard(&self, guard: &Arc<AtomicU8>) {
        self.0
            .watch_guards
            .insert(Arc::downgrade(guard), |existing| {
                existing
                    .upgrade()
                    .is_some_and(|other| Arc::ptr_eq(&other, guard))
            });
    }

    /// Pair watch publication with a native writer's post-store check before
    /// the caller rereads backing bytes for a translation.
    pub fn synchronize_native_watches(&self) -> bool {
        let enabled = self.0.native_writes.load(Acquire);
        if enabled {
            std::sync::atomic::fence(SeqCst);
            if let Some(fence) = self.0.asymmetric_fence.get() {
                // Only a change the last completed fence did not cover needs
                // one: an unchanged watch was already visible to every writer.
                let changes = self.0.watch_changes.load(SeqCst);
                if self.0.fenced_changes.load(SeqCst) < changes {
                    fence();
                    self.0.fenced_changes.fetch_max(changes, SeqCst);
                }
            }
        }
        enabled
    }

    /// Visit the host address of every watched 4 KiB backing page.
    ///
    /// Page lists only gain nodes, so a walk is safe beside concurrent
    /// registration and write reporting. The stage-2 owner uses this to
    /// protect every guest alias of a page that holds translated code.
    pub fn watched_pages(&self, mut visit: impl FnMut(usize)) {
        for bucket in self.0.pages.iter() {
            for page in bucket.iter(bucket.0.load(Acquire)) {
                visit(page.address);
            }
        }
    }

    pub fn watched(&self, pointer: *const u8) -> bool {
        self.page(pointer.addr() & !(PAGE - 1)).is_some()
    }

    /// The live bitmap of watched words in the backing page containing
    /// `pointer`. Bit i covers bytes 4*i through 4*i+3. Pages remain alive
    /// while a clone of this tracker is held.
    pub fn watched_words(&self, pointer: *const u8) -> Option<&[AtomicU64]> {
        self.page(pointer.addr() & !(PAGE - 1))
            .map(|page| page.watched.as_slice())
    }

    pub fn watches_pages(&self, pointer: *const u8, count: usize) -> bool {
        spans(pointer.addr(), count).any(|(page, _, _)| self.page(page).is_some())
    }

    pub fn overlaps(&self, pointer: *const u8, count: usize) -> bool {
        spans(pointer.addr(), count).any(|(page, first, end)| {
            self.page(page).is_some_and(|watched| {
                watched.marked(first, end).any(|(word, lo, hi)| {
                    (watched.words[word].load(Acquire) >> WATCHED_SHIFT) & byte_mask(lo, hi) != 0
                })
            })
        })
    }

    /// Record a completed write and compare its watched bytes with the saved ones.
    ///
    /// # Safety
    /// The span must be valid for reading `count` initialized bytes without
    /// concurrent writes for the duration of this call.
    pub unsafe fn note_write(&self, pointer: *const u8, count: usize) {
        self.record_write(pointer, count, |word, entry, lo, hi| {
            let mut old = entry.load(Acquire);
            let mut changed = false;
            loop {
                let mut new = old;
                let mask = (old >> WATCHED_SHIFT) & byte_mask(lo, hi);
                for byte in lo..hi {
                    if mask & (1 << byte) == 0 {
                        continue;
                    }
                    let offset = word + byte - pointer.addr();
                    let value = unsafe { pointer.add(offset).read() };
                    new = (new & !(0xff << (byte * 8))) | (u64::from(value) << (byte * 8));
                }
                new |= mask << KNOWN_SHIFT;
                changed |= old != new;
                if old == new {
                    return changed;
                }
                match entry.compare_exchange_weak(old, new, AcqRel, Acquire) {
                    Ok(_) => return changed,
                    Err(current) => old = current,
                }
            }
        });
    }

    /// Invalidate watched bytes in a footprint which can write, such as a
    /// conditional atomic read-modify-write. This does not read backing RAM.
    pub fn note_possible_write(&self, pointer: *const u8, count: usize) {
        self.record_write(pointer, count, |_, entry, lo, hi| {
            let mask = byte_mask(lo, hi);
            (entry.fetch_and(!(mask << KNOWN_SHIFT), AcqRel) >> WATCHED_SHIFT) & mask != 0
        });
    }

    fn record_write(
        &self,
        pointer: *const u8,
        count: usize,
        mut changed: impl FnMut(usize, &AtomicU64, usize, usize) -> bool,
    ) {
        for (page, first, end) in spans(pointer.addr(), count) {
            let Some(watched) = self.page(page) else {
                continue;
            };
            for (word, lo, hi) in watched.marked(first, end) {
                let address = page + word * WORD;
                if changed(address, &watched.words[word], lo, hi) {
                    let subscribers = &self.0.subscribers;
                    for inbox in subscribers.iter(subscribers.0.load(Acquire)) {
                        if let Some(queue) = inbox.upgrade() {
                            queue.push(address);
                        }
                    }
                }
            }
        }
    }
}

fn spans(start: usize, count: usize) -> impl Iterator<Item = (usize, usize, usize)> {
    let end = start + count;
    ((start & !(PAGE - 1))..if count == 0 { 0 } else { end })
        .step_by(PAGE)
        .map(move |page| (page, start.saturating_sub(page), (end - page).min(PAGE)))
}

#[cfg(test)]
mod tests {
    use super::*;

    static FENCES: AtomicUsize = AtomicUsize::new(0);

    fn count_fence() {
        FENCES.fetch_add(1, SeqCst);
    }

    #[test]
    fn asymmetric_fences_follow_only_watch_changes() {
        let tracker = CodeTracker::default();
        tracker.require_asymmetric_fence(count_fence);
        let first = ptr::without_provenance(0x2000);
        let second = ptr::without_provenance(0x2004);
        let _ = tracker.watch_bytes(first, &[0; WORD]);
        assert!(tracker.synchronize_native_watches());
        assert_eq!(FENCES.load(SeqCst), 1);
        assert!(tracker.synchronize_native_watches());
        let _ = tracker.watch_bytes(first, &[1; WORD]);
        assert!(tracker.synchronize_native_watches());
        assert_eq!(FENCES.load(SeqCst), 1, "a watched word needs no fence");
        let _ = tracker.watch_bytes(second, &[0; WORD]);
        assert!(tracker.synchronize_native_watches());
        assert_eq!(FENCES.load(SeqCst), 2);
    }

    #[test]
    fn concurrent_publishers_deliver_each_word_to_each_core() {
        let tracker = CodeTracker::default();
        let mut first = tracker.subscribe();
        let mut second = tracker.subscribe();
        let base = 0x1000;
        let workers = 8;
        let words = 64;
        std::thread::scope(|scope| {
            for worker in 0..workers {
                let tracker = tracker.clone();
                scope.spawn(move || {
                    let address = base + worker * words * WORD;
                    let backing = ptr::without_provenance(address);
                    let _ = tracker.watch_bytes(backing, &[0; 64 * WORD]);
                    tracker.note_possible_write(backing, words * WORD);
                });
            }
        });
        for queue in [&mut first, &mut second] {
            let mut addresses = Vec::new();
            assert_eq!(queue.drain(|address| addresses.push(address)), Some(true));
            addresses.sort_unstable();
            assert!(
                addresses
                    .into_iter()
                    .eq((base..base + workers * words * WORD).step_by(WORD))
            );
        }
    }

    #[test]
    fn slow_consumer_flushes_without_overflowing_another_core() {
        let tracker = CodeTracker::default();
        let mut slow = tracker.subscribe();
        let mut fast = tracker.subscribe();
        let backing = ptr::without_provenance(0x1000);
        let _ = tracker.watch_bytes(backing, &[0; WORD]);
        for _ in 0..=QUEUE_SIZE {
            tracker.note_possible_write(backing, WORD);
            assert_eq!(
                fast.drain(|word| assert_eq!(word, backing.addr())),
                Some(true)
            );
        }
        assert_eq!(slow.drain(|_| {}), Some(false));
        assert_eq!(slow.drain(|_| unreachable!()), None);
        tracker.note_possible_write(backing, WORD);
        assert_eq!(
            slow.drain(|word| assert_eq!(word, backing.addr())),
            Some(true)
        );
    }

    #[test]
    fn a_tracker_is_shared_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<CodeTracker>();
        assert_send_sync::<Invalidations>();
        let tracker = CodeTracker::default();
        let reader = tracker.clone();
        assert_eq!(
            std::thread::spawn(move || (reader.watch_revision(), reader.watched_pages(|_| {})))
                .join()
                .unwrap(),
            (0, ())
        );
    }

    #[test]
    fn two_threads_mark_and_query_pages_concurrently() {
        use std::sync::atomic::AtomicUsize;

        let tracker = CodeTracker::default();
        let mut observer = tracker.subscribe();
        let pages = crate::memory::Backing::aligned_zeros(2 * PAGE, PAGE).unwrap();
        let first = pages.as_ptr().addr();
        let second = first + PAGE;
        let registered = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for (index, &page) in [first, second].iter().enumerate() {
                let tracker = tracker.clone();
                let registered = &registered;
                scope.spawn(move || {
                    let backing = ptr::without_provenance(page);
                    assert!(
                        tracker
                            .watch_bytes(backing, &[index as u8 + 1; 16])
                            .is_some()
                    );
                    registered.fetch_add(1, Release);
                    // Query beside the peer's registration and reports.
                    for _ in 0..1000 {
                        let _ = tracker.watch_revision();
                        tracker.watched_pages(|_| {});
                    }
                    while registered.load(Acquire) != 2 {
                        std::hint::spin_loop();
                    }
                    for &page in [first, second].iter() {
                        let page = ptr::without_provenance(page);
                        assert!(tracker.watched(page));
                        assert!(tracker.watches_pages(page, PAGE));
                        assert!(tracker.overlaps(page, 16));
                    }
                    let backing = ptr::without_provenance(page);
                    for _ in 0..100 {
                        tracker.note_possible_write(backing, 16);
                    }
                });
            }
        });
        let mut words = Vec::new();
        assert_eq!(observer.drain(|word| words.push(word)), Some(true));
        words.sort_unstable();
        words.dedup();
        assert_eq!(
            words,
            [
                first,
                first + WORD,
                first + 2 * WORD,
                first + 3 * WORD,
                second,
                second + WORD,
                second + 2 * WORD,
                second + 3 * WORD,
            ]
        );
    }
}
