//! VM-wide stage-2 mappings. All CPUs must be stopped during map/host writes.
use super::ffi;
use fujimod_emulator_cpu::exclusive::{Monitors, Owner, Saved, Shared};
use fujimod_emulator_cpu::{Identity, MemoryRegion, Trap, code::CodeTracker};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::sync::{
    Arc, Mutex, RwLock, Weak,
    atomic::{AtomicBool, Ordering},
};

pub const PAGE: usize = 0x4000;
static LIVE: Mutex<Weak<Machine>> = Mutex::new(Weak::new());
unsafe extern "C" {
    fn mmap(
        address: *mut c_void,
        size: usize,
        protection: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(address: *mut c_void, size: usize) -> i32;
}
struct Allocation {
    pointer: usize,
    size: usize,
}
impl Drop for Allocation {
    fn drop(&mut self) {
        unsafe {
            munmap(self.pointer as *mut c_void, self.size);
        }
    }
}
#[derive(Clone)]
struct Mapping {
    end: u64,
    pointer: usize,
    permissions: u32,
    _allocation: Option<Arc<Allocation>>,
}
#[derive(Default)]
struct CodeWatches {
    revision: Option<u64>,
    /// Guest IPA page to its declared permissions, including write.
    protected: BTreeMap<u64, u32>,
}
#[derive(Default)]
struct IcacheDeferral {
    depth: usize,
    ranges: Vec<(usize, usize)>,
}
impl IcacheDeferral {
    fn merge(&mut self) -> usize {
        self.ranges.sort_unstable_by_key(|&(start, _)| start);
        let mut merged = 0;
        for read in 0..self.ranges.len() {
            let (start, end) = self.ranges[read];
            if start >= end {
                continue;
            }
            if merged != 0 && start <= self.ranges[merged - 1].1 {
                self.ranges[merged - 1].1 = self.ranges[merged - 1].1.max(end);
                continue;
            }
            self.ranges[merged] = (start, end);
            merged += 1;
        }
        merged
    }
    fn flush(&mut self) {
        let merged = self.merge();
        for &(start, end) in &self.ranges[..merged] {
            unsafe { ffi::sys_icache_invalidate((start as *mut u8).cast(), end - start) };
        }
        self.ranges.clear();
    }
}
pub struct Machine {
    maps: Mutex<BTreeMap<u64, Mapping>>,
    devices: Mutex<BTreeMap<Identity, Vec<(u64, u64)>>>,
    pub(super) monitors: Shared,
    code_watches: Mutex<CodeWatches>,
    icache_deferral: Mutex<IcacheDeferral>,
    icache_deferring: AtomicBool,
    pub(super) native_execution: RwLock<()>,
}
impl Machine {
    pub fn create() -> Result<Arc<Self>, String> {
        let mut live = LIVE.lock().map_err(|_| "HVF VM ownership lock poisoned")?;
        if live.strong_count() != 0 {
            return Err(
                "HVF permits one VM per process; create processors on the existing Vm".into(),
            );
        }
        unsafe {
            ffi::check(ffi::hv_vm_create(std::ptr::null()), "create VM")?;
        }
        let vm = Arc::new(Self {
            maps: Mutex::new(BTreeMap::new()),
            devices: Mutex::new(BTreeMap::new()),
            monitors: Arc::new(Mutex::new(Monitors::default())),
            code_watches: Mutex::new(CodeWatches::default()),
            icache_deferral: Mutex::new(IcacheDeferral::default()),
            icache_deferring: AtomicBool::new(false),
            native_execution: RwLock::new(()),
        });
        *live = Arc::downgrade(&vm);
        Ok(vm)
    }
    pub fn devices(&self, owner: Identity, ranges: Vec<(u64, u64)>) {
        let mut devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        if ranges.is_empty() {
            devices.remove(&owner);
        } else {
            devices.insert(owner, ranges);
        }
    }
    fn device_overlap(&self, address: u64, end: u64) -> bool {
        self.devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .flatten()
            .any(|&(a, b)| a < end && b > address)
    }
    pub fn range(address: u64, size: usize) -> Result<u64, String> {
        if size == 0 || !address.is_multiple_of(PAGE as u64) || !size.is_multiple_of(PAGE) {
            return Err(format!(
                "HVF mappings require nonempty {PAGE:#x}-aligned ranges"
            ));
        }
        address
            .checked_add(size as u64)
            .ok_or_else(|| "HVF mapping range overflow".into())
    }
    pub fn permissions(permissions: u32) -> Result<(), String> {
        if permissions & !7 != 0 {
            Err("unknown memory permission bits".into())
        } else {
            Ok(())
        }
    }
    pub fn map(
        &self,
        address: u64,
        size: usize,
        permissions: u32,
        pointer: usize,
    ) -> Result<(), String> {
        self.map_owned(address, size, permissions, pointer, None)
    }
    fn map_owned(
        &self,
        address: u64,
        size: usize,
        permissions: u32,
        pointer: usize,
        allocation: Option<Arc<Allocation>>,
    ) -> Result<(), String> {
        let end = Self::range(address, size)?;
        Self::permissions(permissions)?;
        if self.device_overlap(address, end) {
            return Err("RAM mapping overlaps a device on another CPU".into());
        }
        if pointer == 0 || !pointer.is_multiple_of(PAGE) {
            return Err("HVF backing must be 16 KiB aligned".into());
        }
        let mut maps = self.maps.lock().map_err(|_| "HVF maps poisoned")?;
        if let Some(m) = maps.get(&address)
            && m.end == end
            && m.pointer == pointer
            && m.permissions == permissions
        {
            return Ok(());
        }
        if maps
            .range(..end)
            .any(|(&base, m)| base < end && m.end > address)
        {
            return Err("HVF physical mapping overlaps an existing range".into());
        }
        unsafe {
            ffi::check(
                ffi::hv_vm_map(pointer as *mut c_void, address, size, permissions as u64),
                "map",
            )?;
        }
        maps.insert(
            address,
            Mapping {
                end,
                pointer,
                permissions,
                _allocation: allocation,
            },
        );
        self.code_watches
            .lock()
            .map_err(|_| "HVF code watches poisoned")?
            .revision = None;
        Ok(())
    }
    fn protect(address: u64, size: usize, permissions: u32) -> Result<(), String> {
        unsafe {
            ffi::check(
                ffi::hv_vm_protect(address, size, permissions as u64),
                "protect mapping",
            )
        }
    }

    /// Install stage-2 protections before entering a native run. Every guest
    /// mapping of a watched backing page must fault, including writable aliases.
    pub(super) fn sync_code_watches(&self, tracker: &CodeTracker) -> Result<(), String> {
        let revision = tracker.watch_revision();
        if revision == 0 {
            return Ok(());
        }
        let maps = self.maps.lock().map_err(|_| "HVF maps poisoned")?;
        let mut watches = self
            .code_watches
            .lock()
            .map_err(|_| "HVF code watches poisoned")?;
        if watches.revision == Some(revision) {
            return Ok(());
        }
        let _parked = self
            .native_execution
            .try_write()
            .map_err(|_| "HVF code watches require parked vCPUs")?;
        let mut backing_pages = BTreeSet::new();
        tracker.watched_pages(|page| {
            backing_pages.insert(page & !(PAGE - 1));
        });
        for (&base, mapping) in maps
            .iter()
            .filter(|(_, mapping)| mapping.permissions & 2 != 0)
        {
            let end = mapping.pointer + (mapping.end - base) as usize;
            for &pointer in backing_pages.range(mapping.pointer..end) {
                let ipa = base + (pointer - mapping.pointer) as u64;
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    watches.protected.entry(ipa)
                {
                    Self::protect(ipa, PAGE, mapping.permissions & !2)?;
                    entry.insert(mapping.permissions);
                }
            }
        }
        watches.revision = Some(revision);
        Ok(())
    }

    /// Whether the installed protections match the tracker, so a run can
    /// start without parking every vCPU.
    pub(super) fn code_watches_current(&self, tracker: &CodeTracker) -> bool {
        let revision = tracker.watch_revision();
        revision == 0
            || self
                .code_watches
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .revision
                == Some(revision)
    }

    pub(super) fn is_code_page(&self, address: u64) -> bool {
        self.code_watches
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .protected
            .contains_key(&(address & !(PAGE as u64 - 1)))
    }

    pub(super) fn is_code_write(&self, trap: Trap) -> bool {
        let esr = trap.syndrome;
        // Hypervisor can report a write blocked by hv_vm_protect as a
        // stage-2 translation fault (DFSC 0x07). The IPA must be one of
        // the writable RAM pages we explicitly protected.
        matches!(esr >> 26, 0x24 | 0x25)
            && esr & 0x40 != 0
            && matches!(esr & 0x3f, 0x04..=0x07 | 0x0c..=0x0f)
            && self.is_code_page(trap.physical_address)
    }

    /// Retries one store with only the faulting pages made writable. The
    /// processor may hit another protected page during a split transfer.
    /// Always rearm protections and report bytes, even if the retry faults.
    pub(super) fn complete_code_write(
        &self,
        tracker: &CodeTracker,
        mut trap: Trap,
        mut step: impl FnMut() -> Result<Option<Trap>, String>,
    ) -> Result<(), String> {
        let _parked = self
            .native_execution
            .try_write()
            .map_err(|_| "HVF code writes require parked vCPUs")?;
        let mut opened = Vec::new();
        let result = (|| {
            loop {
                let ipa = trap.physical_address & !(PAGE as u64 - 1);
                if !self.is_code_write(trap) || opened.iter().any(|&(page, _)| page == ipa) {
                    return Err(format!("HVF code store retry faulted: {trap:?}"));
                }
                let permissions = self
                    .code_watches
                    .lock()
                    .map_err(|_| "HVF code watches poisoned")?
                    .protected[&ipa];
                Self::protect(ipa, PAGE, permissions)?;
                opened.push((ipa, permissions));
                let Some(next) = step()? else {
                    return Ok(());
                };
                trap = next;
            }
        })();
        let mut restored = Ok(());
        for (ipa, permissions) in opened {
            let protection = Self::protect(ipa, PAGE, permissions & !2);
            if protection.is_err() {
                let mut watches = self
                    .code_watches
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                watches.protected.remove(&ipa);
                watches.revision = None;
            }
            let result = protection.and(self.note_code_write(tracker, ipa, PAGE));
            if restored.is_ok() {
                restored = result;
            }
        }
        restored.and(result)
    }

    pub(super) fn note_code_write(
        &self,
        tracker: &CodeTracker,
        address: u64,
        size: usize,
    ) -> Result<(), String> {
        if tracker.watch_revision() != 0 {
            for (pointer, n) in self.segments(address, size)? {
                // The owner reports completed writes while all vCPUs are parked.
                unsafe { tracker.note_write(pointer as *const u8, n) };
            }
        }
        Ok(())
    }
    pub fn zeroed(&self, address: u64, size: usize, permissions: u32) -> Result<(), String> {
        Self::range(address, size)?;
        let pointer = unsafe { mmap(std::ptr::null_mut(), size, 3, 0x1002, -1, 0) };
        if pointer as isize == -1 {
            return Err("HVF guest backing allocation failed".into());
        }
        let allocation = Arc::new(Allocation {
            pointer: pointer as usize,
            size,
        });
        self.map_owned(
            address,
            size,
            permissions,
            pointer as usize,
            Some(allocation),
        )
    }
    pub fn alias_owned(
        &self,
        address: u64,
        source: u64,
        bytes: usize,
        permissions: u32,
    ) -> Result<(), String> {
        let source_end = Self::range(source, bytes)?;
        let (pointer, allocation) = {
            let maps = self.maps.lock().map_err(|_| "HVF maps poisoned")?;
            let (&base, mapping) = maps
                .range(..=source)
                .next_back()
                .filter(|(_, mapping)| source_end <= mapping.end)
                .ok_or("alias requires one contiguous mapped source range")?;
            let allocation = mapping
                ._allocation
                .clone()
                .ok_or("alias requires VM-owned backing")?;
            (mapping.pointer + (source - base) as usize, allocation)
        };
        self.map_owned(address, bytes, permissions, pointer, Some(allocation))
    }
    pub fn regions(&self) -> Result<Vec<MemoryRegion>, String> {
        Ok(self
            .maps
            .lock()
            .map_err(|_| "HVF maps poisoned")?
            .iter()
            .map(|(&base, m)| MemoryRegion {
                begin: base,
                end: m.end - 1,
                permissions: m.permissions,
            })
            .collect())
    }
    pub fn checkpoint_backings(&self) -> Result<Vec<(std::ptr::NonNull<u8>, usize)>, String> {
        self.maps
            .lock()
            .map_err(|_| "HVF maps poisoned")?
            .iter()
            .map(|(&base, mapping)| {
                let pointer = std::ptr::NonNull::new(mapping.pointer as *mut u8)
                    .ok_or("HVF map has a null backing")?;
                Ok((pointer, (mapping.end - base) as usize))
            })
            .collect()
    }
    pub fn overlaps(&self, address: u64, end: u64) -> Result<bool, String> {
        // Disjoint mappings are ordered by base and by end.
        Ok(self
            .maps
            .lock()
            .map_err(|_| "HVF maps poisoned")?
            .range(..end)
            .next_back()
            .is_some_and(|(_, m)| m.end > address))
    }
    fn segments(&self, address: u64, size: usize) -> Result<Vec<(usize, usize)>, String> {
        let end = address
            .checked_add(size as u64)
            .ok_or("HVF host access range overflow")?;
        let maps = self.maps.lock().map_err(|_| "HVF maps poisoned")?;
        let mut at = address;
        let mut pieces = Vec::new();
        while at < end {
            let (&base, m) = maps
                .range(..=at)
                .next_back()
                .filter(|(_, m)| at < m.end)
                .ok_or_else(|| {
                    format!("HVF host access at {at:#x} is not RAM; device inspection is refused")
                })?;
            let n = (end.min(m.end) - at) as usize;
            pieces.push((m.pointer + (at - base) as usize, n));
            at += n as u64;
        }
        Ok(pieces)
    }
    pub fn read(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        let pieces = self.segments(address, bytes.len())?;
        let mut offset = 0;
        for (pointer, n) in pieces {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    pointer as *const u8,
                    bytes.as_mut_ptr().add(offset),
                    n,
                );
            }
            offset += n;
        }
        Ok(())
    }
    pub fn check_access(&self, address: u64, size: usize, permission: u32) -> Result<(), String> {
        let end = address
            .checked_add(size as u64)
            .ok_or("physical access range overflow")?;
        let maps = self.maps.lock().map_err(|_| "HVF maps poisoned")?;
        let mut at = address;
        while at < end {
            let (_, m) = maps
                .range(..=at)
                .next_back()
                .filter(|(_, m)| at < m.end)
                .ok_or("physical access is not RAM")?;
            if m.permissions & permission == 0 {
                return Err("physical mapping denies access".into());
            }
            at = end.min(m.end);
        }
        Ok(())
    }
    pub fn write(&self, address: u64, bytes: &[u8]) -> Result<(), String> {
        let pieces = self.segments(address, bytes.len())?;
        self.written(Some((address, bytes.len())))?;
        let mut offset = 0;
        for (pointer, n) in pieces {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), pointer as *mut u8, n);
                ffi::sys_icache_invalidate(pointer as *mut c_void, n);
            }
            offset += n;
        }
        Ok(())
    }
    pub fn written(&self, range: Option<(u64, usize)>) -> Result<(), String> {
        self.monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .written(range)
    }
    pub(super) fn begin_deferred_icache(&self) {
        let mut deferral = self
            .icache_deferral
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        deferral.depth = deferral.depth.saturating_add(1);
        self.icache_deferring.store(true, Ordering::Relaxed);
    }
    pub(super) fn deferring_icache(&self) -> bool {
        self.icache_deferring.load(Ordering::Relaxed)
    }
    pub(super) fn flush_deferred_icache(&self) -> Result<(), String> {
        let mut deferral = self
            .icache_deferral
            .lock()
            .map_err(|_| "HVF icache deferral poisoned")?;
        if deferral.depth == 0 {
            return Err("HVF icache deferral is not active".into());
        }
        deferral.depth -= 1;
        if deferral.depth == 0 {
            deferral.flush();
            self.icache_deferring.store(false, Ordering::Relaxed);
        }
        Ok(())
    }
    pub(super) fn icache_written(&self, start: usize, bytes: usize) -> Result<(), String> {
        let mut deferral = self
            .icache_deferral
            .lock()
            .map_err(|_| "HVF icache deferral poisoned")?;
        if deferral.depth == 0 {
            drop(deferral);
            unsafe { ffi::sys_icache_invalidate((start as *mut u8).cast(), bytes) };
        } else if let Some(end) = start.checked_add(bytes) {
            deferral.ranges.push((start, end));
        } else {
            drop(deferral);
            unsafe { ffi::sys_icache_invalidate((start as *mut u8).cast(), bytes) };
        }
        Ok(())
    }
    pub fn has_exclusive(&self) -> bool {
        self.monitors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active()
    }
    pub fn exclusive_load(
        &self,
        core: Owner,
        address: u64,
        bytes: &mut [u8],
    ) -> Result<(), String> {
        let mut monitors = self
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?;
        self.read(address, bytes)?;
        monitors.load(core, address, bytes.len());
        Ok(())
    }
    pub fn exclusive_store(&self, core: Owner, address: u64, bytes: &[u8]) -> Result<bool, String> {
        let success = self
            .monitors
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .store(core, address, bytes.len());
        if success {
            self.write(address, bytes)?;
        }
        Ok(success)
    }
    pub fn clear_exclusive(&self, core: Owner) {
        self.monitors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear(core);
    }
    pub fn save_exclusive(&self, core: Owner) -> Saved {
        self.monitors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .save(core)
    }
    pub fn restore_exclusive(&self, core: Owner, saved: Saved) {
        self.monitors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .restore(core, saved);
    }
    pub fn change(
        &self,
        address: u64,
        size: usize,
        permissions: Option<u32>,
    ) -> Result<(), String> {
        let end = Self::range(address, size)?;
        if let Some(p) = permissions {
            Self::permissions(p)?;
        }
        // Validate the entire operation before touching native mappings.
        self.segments(address, size)?;
        self.written(None)?;
        let mut maps = self.maps.lock().map_err(|_| "HVF maps poisoned")?;
        match permissions {
            Some(p) => Self::protect(address, size, p)?,
            None => unsafe { ffi::check(ffi::hv_vm_unmap(address, size), "unmap")? },
        }
        let mut watches = self
            .code_watches
            .lock()
            .map_err(|_| "HVF code watches poisoned")?;
        watches
            .protected
            .retain(|&page, _| page < address || page >= end);
        watches.revision = None;
        let keys: Vec<_> = maps
            .range(..end)
            .filter(|(_, m)| m.end > address)
            .map(|(&base, _)| base)
            .collect();
        for base in keys {
            let m = maps.remove(&base).unwrap();
            if base < address {
                maps.insert(
                    base,
                    Mapping {
                        end: address,
                        ..m.clone()
                    },
                );
            }
            if m.end > end {
                maps.insert(
                    end,
                    Mapping {
                        pointer: m.pointer + (end - base) as usize,
                        ..m.clone()
                    },
                );
            }
            if let Some(p) = permissions {
                maps.insert(
                    base.max(address),
                    Mapping {
                        end: m.end.min(end),
                        pointer: m.pointer + (address.saturating_sub(base)) as usize,
                        permissions: p,
                        ..m
                    },
                );
            }
        }
        Ok(())
    }
    pub fn invalidate(&self, range: Option<(u64, u64)>) -> Result<(), String> {
        match range {
            Some((start, end)) => {
                let size = usize::try_from(end.checked_sub(start).ok_or("inverted code range")?)
                    .map_err(|_| "code range too large")?;
                for (pointer, n) in self.segments(start, size)? {
                    unsafe {
                        ffi::sys_icache_invalidate(pointer as *mut c_void, n);
                    }
                }
            }
            None => {
                let maps = self.maps.lock().map_err(|_| "HVF maps poisoned")?;
                for (&base, m) in maps.iter() {
                    unsafe {
                        ffi::sys_icache_invalidate(
                            m.pointer as *mut c_void,
                            (m.end - base) as usize,
                        );
                    }
                }
            }
        }
        Ok(())
    }
}
impl Drop for Machine {
    fn drop(&mut self) {
        // Destruction precedes dropping owned backing; every vCPU retains an Arc.
        let _guard = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            let _ = ffi::hv_vm_destroy();
        }
    }
}
#[cfg(test)]
mod icache_deferral_tests {
    use super::IcacheDeferral;
    #[test]
    fn adjacent_and_overlapping_ranges_merge_without_bridging_gaps() {
        let mut deferral = IcacheDeferral::default();
        deferral.ranges = vec![
            (0x300, 0x310),
            (0x100, 0x108),
            (0x108, 0x110),
            (0x10c, 0x120),
            (0x200, 0x204),
        ];
        let merged = deferral.merge();
        assert_eq!(
            &deferral.ranges[..merged],
            &[(0x100, 0x120), (0x200, 0x204), (0x300, 0x310)]
        );
    }
}
