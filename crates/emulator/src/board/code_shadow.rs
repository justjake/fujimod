//! Host-only proof that a private-engine processor's translations still match
//! guest memory after a peer ran.
//!
//! An M-profile processor translates code from RAM it shares with peers whose
//! stores its engine cannot observe. Discarding every translation whenever a
//! peer ran is always correct and costs a retranslation of the hot path on
//! every interleaved slice. This shadow keeps the translations when the bytes
//! they were made from are provably unchanged.
//!
//! The owner touches the pages of each instruction before that instruction is
//! entered, and the pages of the stop PC when a slice ends, so every page that
//! can hold a live translation has been touched. The shadow copies a page
//! when it first sees it and refreshes the copy at the end of any slice that
//! wrote to the page. The first touch after a peer ran, or after the host
//! or a device wrote RAM, compares the copy with guest memory; a difference
//! means code changed behind the engine and the owner must discard the
//! translations before the instruction is entered.
//!
//! Nothing here is modeled state. It never changes which instructions run,
//! only whether the engine retranslates them.
use fujimod_emulator_cpu::Cpu;
use std::collections::HashMap;
use std::ptr::NonNull;

const PAGE: u64 = 4096;
type Bytes = [u8; PAGE as usize];
const FILTER_WORDS: usize = 16;
fn filter_bit(page: u64) -> (usize, u64) {
    let index = (page / PAGE) as usize % (FILTER_WORDS * 64);
    (index / 64, 1 << (index % 64))
}

struct Page {
    /// Bytes from when the page was first seen or last written.
    bytes: Box<Bytes>,
    /// The page in host memory, when the processor maps it from external
    /// backing. Valid until the processor's maps change, which discards.
    host: Option<NonNull<u8>>,
    /// Peer epoch in which the bytes were last known equal to guest memory.
    verified: u64,
    /// An observed store queued this page for a copy.
    dirty: bool,
}
impl Page {
    /// Copy the page's present guest bytes; false when they cannot be read.
    fn read(cpu: &dyn Cpu, address: u64, host: Option<NonNull<u8>>, out: &mut Bytes) -> bool {
        match host {
            Some(host) => {
                // SAFETY: `host` addresses a whole mapped page of external
                // backing that outlives the processor, and execution is
                // serialized with this read.
                unsafe {
                    std::ptr::copy_nonoverlapping(host.as_ptr(), out.as_mut_ptr(), out.len())
                };
                true
            }
            None => cpu.read_memory(address, &mut out[..]).is_ok(),
        }
    }
    fn differs(&self, cpu: &dyn Cpu, address: u64, scratch: &mut Bytes) -> bool {
        match self.host {
            // SAFETY: as in `read`.
            Some(host) => unsafe {
                std::slice::from_raw_parts(host.as_ptr(), self.bytes.len()) != &self.bytes[..]
            },
            None => !Self::read(cpu, address, None, scratch) || scratch[..] != self.bytes[..],
        }
    }
}

pub(super) struct CodeShadow {
    pages: HashMap<u64, Page>,
    /// One bit per low page number that some copied page has, to dismiss
    /// most stores without a lookup.
    filter: [u64; FILTER_WORDS],
    /// Pages to copy when the current slice ends.
    dirty_pages: Vec<u64>,
    /// The page of the previous instruction, with its host address; its touch
    /// already covered the next page too.
    last: Option<(u64, Option<NonNull<u8>>)>,
    epoch: u64,
    /// Executed code lies outside checked RAM: translations made since the
    /// last discard cannot be proven, so the next entry after a peer ran must
    /// discard them, as an owner without this shadow always does.
    unproven: bool,
    /// Code changed behind the engine: translations must be discarded before
    /// this processor enters another instruction.
    changed: bool,
    /// The running slice must stop, discard translations and resume.
    resync: bool,
    /// The single page that changed, when no other cause requires a full discard.
    resync_page: Option<u64>,
    /// Entries after a peer ran that kept the translations, discards of the
    /// translations, and discards because code changed behind the engine.
    retained: u64,
    discards: u64,
    changes: u64,
    /// Code-store notifications seen, and the ones that rewrote bytes.
    calls: u64,
    rewrites: u64,
    /// Pages found changed behind the engine, with how often.
    changed_pages: HashMap<u64, u64>,
    scratch: Option<Box<Bytes>>,
}

impl Default for CodeShadow {
    fn default() -> Self {
        Self {
            pages: HashMap::new(),
            filter: [0; FILTER_WORDS],
            dirty_pages: Vec::new(),
            last: None,
            epoch: 0,
            unproven: false,
            changed: false,
            resync: false,
            resync_page: None,
            retained: 0,
            discards: 0,
            changes: 0,
            calls: 0,
            rewrites: 0,
            changed_pages: HashMap::new(),
            scratch: None,
            part: None,
        }
    }
}

/// What a touch found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Touch {
    /// The instruction's pages match the bytes its translations were made from.
    Proven,
    /// A touched page changed behind the engine: translations must go before
    /// execution.
    Changed(u64),
    /// The page is not readable checked RAM: fall back to always discarding.
    Unchecked,
}

impl CodeShadow {
    /// Whether an entry after a peer ran must discard translations.
    pub(super) fn unproven(&self) -> bool {
        self.unproven
    }
    /// Whether the next entry must discard translations even when no peer ran.
    pub(super) fn changed(&self) -> bool {
        self.changed
    }
    #[cfg(test)]
    pub(super) fn retained(&self) -> u64 {
        self.retained
    }
    /// Host-only counters for a run report.
    pub(super) fn counters(&self) -> String {
        let mut changed: Vec<_> = self.changed_pages.iter().collect();
        changed.sort_by_key(|&(page, count)| (std::cmp::Reverse(*count), *page));
        format!(
            "kept={} discarded={} changed-behind-engine={} pages={} changed-pages={} code-stores={} code-rewrites={}",
            self.retained,
            self.discards,
            self.changes,
            self.pages.len(),
            changed
                .iter()
                .take(8)
                .map(|(page, count)| format!("{page:#x}:{count}"))
                .collect::<Vec<_>>()
                .join(","),
            self.calls,
            self.rewrites,
        )
    }
    /// The engine's translations were discarded.
    pub(super) fn discarded(&mut self) {
        self.discards += 1;
        self.changes += u64::from(self.changed);
        self.pages.clear();
        self.filter = [0; FILTER_WORDS];
        self.dirty_pages.clear();
        self.last = None;
        self.unproven = false;
        self.changed = false;
        self.resync = false;
        self.resync_page = None;
    }
    /// A peer ran, or the host or a device wrote RAM, since this processor's
    /// last slice: every copy needs a new comparison before its code is
    /// entered.
    pub(super) fn peer_ran(&mut self) {
        self.epoch += 1;
        self.retained += 1;
        self.last = None;
    }
    /// A store covered bytes a translation was made from: a peer, the host or
    /// a device wrote code, and the engine retired the translations covering
    /// it already. The copy of each stored page can no longer be trusted, so
    /// drop it. The next entry copies the page again from guest memory and
    /// compares against nothing, which keeps this processor from reporting a
    /// change of its own writing and from discarding every translation. A
    /// program that streams data through a page that holds code costs one
    /// notification per store, but no copy, no comparison and no discard.
    pub(super) fn code_stored(&mut self, cpu: &dyn Cpu, address: u64, bytes: usize) {
        let _ = cpu;
        let end = match address.checked_add(bytes as u64) {
            Some(end) if bytes != 0 => end,
            _ => return self.invalidate(),
        };
        let first = address & !(PAGE - 1);
        let last = (end - 1) & !(PAGE - 1);
        let (word, bit) = filter_bit(first);
        let (last_word, last_bit) = filter_bit(last);
        if self.filter[word] & bit == 0 && self.filter[last_word] & last_bit == 0 {
            return;
        }
        self.calls += 1;
        for page_address in [Some(first), (last != first).then_some(last)]
            .into_iter()
            .flatten()
        {
            if self.pages.remove(&page_address).is_some() {
                self.rewrites += 1;
                let (word, bit) = filter_bit(page_address);
                self.filter[word] &= !bit;
                self.dirty_pages.retain(|&address| address != page_address);
            }
        }
        self.last = None;
    }
    /// A slice begins.
    pub(super) fn begin_slice(&mut self) {
        self.last = None;
    }
    pub(super) fn request_resync(&mut self, page: Option<u64>) {
        self.resync_page =
            page.filter(|&address| !self.changed && address <= u64::from(u32::MAX) - PAGE);
        self.changed = true;
        self.resync = true;
    }

    /// Invalidate only the proven changed page when no other cause made the
    /// engine's translations uncertain. Unicorn invalidates every block that
    /// overlaps this range, including blocks starting in the preceding page.
    pub(super) fn resync(&mut self, cpu: &dyn Cpu) -> Result<bool, String> {
        if !self.resync {
            return Ok(false);
        }
        if let Some(page) = self.resync_page {
            self.discard_page(cpu, page)?;
            self.changed = false;
            self.resync = false;
            self.resync_page = None;
        } else {
            cpu.invalidate_code(None)?;
            self.discarded();
            self.begin_slice();
        }
        Ok(true)
    }
    fn discard_page(&mut self, cpu: &dyn Cpu, page: u64) -> Result<(), String> {
        cpu.invalidate_code(Some((page, page + PAGE)))?;
        self.pages.remove(&page);
        self.dirty_pages.retain(|&address| address != page);
        self.last = None;
        self.changes += 1;
        Ok(())
    }
    /// Something other than a peer's or the host's write to RAM may have
    /// outdated the translations: a store this processor made through an
    /// alias, a write that landed during its own slice, a changed memory
    /// decoding or a reset. Only a discard resynchronizes those.
    pub(super) fn invalidate(&mut self) {
        self.changed = true;
        self.resync_page = None;
    }
    /// Code outside checked RAM was entered.
    pub(super) fn entered_unchecked(&mut self) {
        self.unproven = true;
    }
    /// The 16-bit word at `pc`, read from host memory, when the page of the
    /// instruction just touched is mapped from external backing. It is the
    /// word the processor's own memory read returns.
    #[inline]
    pub(super) fn fetch(&self, pc: u64) -> Option<u16> {
        let (page, host) = self.last?;
        let offset = pc.wrapping_sub(page);
        if offset > PAGE - 2 {
            return None;
        }
        // SAFETY: `host` addresses a whole mapped page of external backing
        // and `offset + 2` stays inside it; execution is serialized with
        // this read.
        Some(u16::from_le(unsafe {
            host?
                .as_ptr()
                .add(offset as usize)
                .cast::<u16>()
                .read_unaligned()
        }))
    }
    /// `len` bytes of code at `address`, read from host memory, when they lie
    /// in the page just touched and that page is mapped from external
    /// backing. They are the bytes the processor's own memory read returns.
    #[inline]
    pub(super) fn code(&self, address: u64, len: usize) -> Option<&[u8]> {
        let (page, host) = self.last?;
        let offset = address.checked_sub(page)?;
        if offset.checked_add(len as u64)? > PAGE {
            return None;
        }
        // SAFETY: `host` addresses a whole mapped page of external backing
        // and the range stays inside it; execution is serialized with the
        // read, and the slice is used before the processor runs again.
        Some(unsafe { std::slice::from_raw_parts(host?.as_ptr().add(offset as usize), len) })
    }
    /// The 1 KiB pages whose copied bytes are known equal to guest memory now,
    /// limited to the low 1 MiB the translated guard's bitmap addresses. A
    /// proven 4 KiB page proves each of its four 1 KiB sub-pages, and the
    /// guard arms sub-pages. Each page is compared first when something else
    /// may have written since its copy, so a page that changed behind the
    /// engine is absent rather than armed.
    pub(super) fn proven_pages(&mut self, cpu: &dyn Cpu) -> Vec<u64> {
        if self.unproven || self.changed {
            return Vec::new();
        }
        let epoch = self.epoch;
        let mut proven = Vec::new();
        for (&address, page) in self.pages.iter_mut() {
            if address >= 1 << 20 {
                continue;
            }
            if page.verified != epoch {
                let scratch = self
                    .scratch
                    .get_or_insert_with(|| Box::new([0; PAGE as usize]));
                if page.differs(cpu, address, scratch) {
                    continue;
                }
                page.verified = epoch;
            }
            for offset in [0, 0x400, 0x800, 0xc00] {
                let sub = address + offset;
                if sub < 1 << 20 {
                    proven.push(sub);
                }
            }
        }
        proven
    }
    /// Touch the pages an instruction at `pc` can occupy, and the page after
    /// its own: a translation that starts in one page ends within the next.
    /// `checked` reports whether a whole page is ordinary RAM of this
    /// processor, so host reads never reach a device.
    #[inline]
    pub(super) fn touch(&mut self, cpu: &dyn Cpu, pc: u64, checked: impl Fn(u64) -> bool) -> Touch {
        let page = pc & !(PAGE - 1);
        if self.last.is_some_and(|(last, _)| last == page) {
            return Touch::Proven;
        }
        self.touch_slow(cpu, page, &checked)
    }
    #[cold]
    fn touch_slow(&mut self, cpu: &dyn Cpu, page: u64, checked: &dyn Fn(u64) -> bool) -> Touch {
        self.last = None;
        if self.unproven {
            return Touch::Unchecked;
        }
        let mut host = None;
        for (index, address) in [Some(page), page.checked_add(PAGE)].into_iter().enumerate() {
            let Some(address) = address else { continue };
            match self.touch_page(cpu, address, checked) {
                (Touch::Proven, pointer) => {
                    if index == 0 {
                        host = pointer;
                    }
                }
                // Nothing readable follows this page, so no instruction
                // extends past it.
                (Touch::Unchecked, _)
                    if index == 1 && cpu.read_memory(address, &mut [0; 2]).is_err() => {}
                (other, _) => return other,
            }
        }
        self.last = Some((page, host));
        Touch::Proven
    }
    fn touch_page(
        &mut self,
        cpu: &dyn Cpu,
        address: u64,
        checked: &dyn Fn(u64) -> bool,
    ) -> (Touch, Option<NonNull<u8>>) {
        let epoch = self.epoch;
        if let Some(page) = self.pages.get_mut(&address) {
            if page.verified != epoch {
                let scratch = self
                    .scratch
                    .get_or_insert_with(|| Box::new([0; PAGE as usize]));
                if page.differs(cpu, address, scratch) {
                    *self.changed_pages.entry(address).or_default() += 1;
                    return (Touch::Changed(address), None);
                }
                page.verified = epoch;
            }
            return (Touch::Proven, page.host);
        }
        if !checked(address) {
            return (Touch::Unchecked, None);
        }
        let host = cpu.backing_pointer(address, PAGE as usize);
        let mut bytes = Box::new([0; PAGE as usize]);
        if !Page::read(cpu, address, host, &mut bytes) {
            return (Touch::Unchecked, None);
        }
        self.pages.insert(
            address,
            Page {
                bytes,
                host,
                verified: epoch,
                dirty: false,
            },
        );
        let (word, bit) = filter_bit(address);
        self.filter[word] |= bit;
        (Touch::Proven, host)
    }
    /// This processor is about to store `bytes` at `address`; the bytes are
    /// not written yet. A copied page it stores into is touched like a page
    /// it executes from: compared if anything else may have written since
    /// its copy, then copied again when the slice ends. Without this, a
    /// store made in a slice that does not execute from the page would leave
    /// the copy behind and a later comparison would report a change that
    /// only this processor made.
    #[inline]
    pub(super) fn stored(&mut self, cpu: &dyn Cpu, address: u64, bytes: usize) {
        if bytes == 0 || self.unproven || self.changed {
            return;
        }
        let first = address & !(PAGE - 1);
        let last = address.saturating_add(bytes as u64 - 1) & !(PAGE - 1);
        let (word, bit) = filter_bit(first);
        let (last_word, last_bit) = filter_bit(last);
        if self.filter[word] & bit == 0 && self.filter[last_word] & last_bit == 0 {
            return;
        }
        self.stored_slow(cpu, first, last);
    }
    #[cold]
    fn stored_slow(&mut self, cpu: &dyn Cpu, first: u64, last: u64) {
        let epoch = self.epoch;
        for address in [Some(first), (last != first).then_some(last)]
            .into_iter()
            .flatten()
        {
            let Some(page) = self.pages.get_mut(&address) else {
                continue;
            };
            if page.verified != epoch {
                let scratch = self
                    .scratch
                    .get_or_insert_with(|| Box::new([0; PAGE as usize]));
                if page.differs(cpu, address, scratch) {
                    *self.changed_pages.entry(address).or_default() += 1;
                    self.invalidate();
                    return;
                }
                page.verified = epoch;
            }
            if !page.dirty {
                page.dirty = true;
                self.dirty_pages.push(address);
            }
        }
    }
    /// A slice ended with the processor stopped before `pc`. The engine may
    /// already hold a translation for it. Refresh copies of pages written
    /// during this slice.
    pub(super) fn end_slice(
        &mut self,
        cpu: &dyn Cpu,
        pc: Option<u64>,
        checked: impl Fn(u64) -> bool,
    ) {
        match pc.map(|pc| self.touch(cpu, pc, checked)) {
            Some(Touch::Proven) => (),
            Some(Touch::Unchecked) => self.unproven = true,
            // The processor is parked, so overlapping translations can be
            // removed immediately, just as when its entry observer stops it.
            // Keep any wider invalidation already requested during the slice.
            Some(Touch::Changed(page)) if !self.changed && page <= u64::from(u32::MAX) - PAGE => {
                if self.discard_page(cpu, page).is_err() {
                    self.invalidate();
                }
            }
            Some(Touch::Changed(_)) | None => self.invalidate(),
        }
        for address in self.dirty_pages.drain(..) {
            let Some(page) = self.pages.get_mut(&address) else {
                continue;
            };
            page.dirty = false;
            if !Page::read(cpu, address, page.host, &mut page.bytes) {
                self.changed = true;
                self.resync_page = None;
            }
        }
        self.last = None;
    }
}
