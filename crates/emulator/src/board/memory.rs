//! Physical bus decoding and backing, independent of CPU-private mappings.
mod checkpoint;
use fujimod_emulator_cpu::{Cpu, exclusive, memory::Backing};
use fujimod_emulator_cpu_unicorn::aprofile::CoherenceDomain;
use std::{
    cell::{Ref, RefCell},
    ptr::NonNull,
    rc::Rc,
    sync::Arc,
};

/// Notify each private address space and the board's shared VM once.
/// The caller must hold the backing allocation live and serialize execution
/// as required by `Cpu::backing_written`.
unsafe fn notify_backing_write<'a>(
    cpus: impl IntoIterator<Item = &'a Rc<dyn Cpu>>,
    physical: u64,
    pointer: NonNull<u8>,
    bytes: usize,
) -> Result<(), String> {
    let mut notified_vm = false;
    for cpu in cpus {
        if cpu.features().shared_physical_maps && std::mem::replace(&mut notified_vm, true) {
            continue;
        }
        unsafe { cpu.backing_written(physical, pointer, bytes)? };
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusMapping {
    pub address: u64,
    pub physical: u64,
    pub size: usize,
    /// Read=1, write=2. Privileged host loading bypasses these bus permissions.
    pub permissions: u32,
}
impl BusMapping {
    pub fn ram(address: u64, size: usize) -> Self {
        Self {
            address,
            physical: address,
            size,
            permissions: 3,
        }
    }
    fn end(self) -> u64 {
        self.address + self.size as u64
    }
}
fn containing_region(
    regions: impl Iterator<Item = (u64, u64)>,
    address: u64,
) -> Option<(u64, u64)> {
    regions
        .into_iter()
        .find(|&(base, end)| base <= address && address < end)
}
pub(super) fn validate_mappings(
    mappings: &[BusMapping],
    regions: &[(u64, u64)],
) -> Result<(), String> {
    for (i, map) in mappings.iter().enumerate() {
        if map.size == 0
            || map.address.checked_add(map.size as u64).is_none()
            || map.physical.checked_add(map.size as u64).is_none()
            || map.permissions & !3 != 0
        {
            return Err("invalid physical bus memory mapping".into());
        }
        if mappings[..i]
            .iter()
            .any(|p| p.address < map.end() && map.address < p.end())
        {
            return Err("overlapping physical bus memory mappings".into());
        }
        let end = map.physical + map.size as u64;
        let mut cursor = map.physical;
        while cursor < end {
            let (_, next) = containing_region(regions.iter().copied(), cursor)
                .ok_or("physical bus mapping has no complete backing")?;
            cursor = end.min(next);
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
enum Access {
    Host,
    Read,
    Write,
}
#[derive(Default)]
pub struct Memory {
    pub(super) continuation:
        RefCell<Option<std::sync::Weak<std::sync::Mutex<super::continuation::Stops>>>>,
    regions: Vec<(u64, Arc<Backing>)>,
    mappings: RefCell<Vec<BusMapping>>,
    trackers: Vec<fujimod_emulator_cpu::memory::pages::Tracker>,
    pub(super) checkpoint_all_pages: bool,
    coherence: Option<CoherenceDomain>,
    pub(super) code_tracker: fujimod_emulator_cpu::code::CodeTracker,
    pub(super) all_code_writers_report: bool,
    pub(super) window_dma_tracking: bool,
    pub(super) observation: RefCell<Option<std::rc::Weak<RefCell<super::observation::Records>>>>,
    pub(super) preservation:
        RefCell<Option<std::rc::Weak<RefCell<super::preservation::PreservationRecords>>>>,
    /// Passive `--watch-writes` ranges and notes; outside checkpoints and board state.
    pub(super) write_watch: RefCell<Option<super::write_watch::Watch>>,
    /// DMA and host writes into RAM a held processor spins on; host-only.
    pub(super) spin_watch: super::spin_wait::DmaWatch,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Checkpoint {
    regions: Vec<(u64, fujimod_emulator_cpu::memory::pages::Image)>,
    mappings: Vec<BusMapping>,
}
impl Checkpoint {
    pub(super) fn diff(&self, other: &Self) -> Option<String> {
        Memory::checkpoint_diff(self, other)
    }
    pub(super) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "regions":self.regions.iter().map(|(base, image)| {
                serde_json::json!({
                    "base":base,
                    "length":image.len(),
                    "pages":(0..image.len().div_ceil(fujimod_emulator_cpu::memory::pages::PAGE_BYTES))
                        .map(|page| image.page(page).map(fujimod_emulator_devices::state::bytes))
                        .collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
            "mappings":self.mappings,
        })
    }
}
impl Memory {
    pub(super) fn checkpoint_diff(left: &Checkpoint, right: &Checkpoint) -> Option<String> {
        if left.regions.len() != right.regions.len() {
            return Some(format!(
                "regions: count {} differs from {}",
                left.regions.len(),
                right.regions.len()
            ));
        }
        for (index, ((a_base, a), (b_base, b))) in
            left.regions.iter().zip(&right.regions).enumerate()
        {
            if a_base != b_base || a.len() != b.len() {
                return Some(format!("regions[{index}]: base or length differs"));
            }
            for page in 0..a
                .len()
                .div_ceil(fujimod_emulator_cpu::memory::pages::PAGE_BYTES)
            {
                let (Some(x), Some(y)) = (a.page(page), b.page(page)) else {
                    return Some(format!("regions[{index}]: page {page} is missing"));
                };
                if let Some(offset) = first_difference(x, y) {
                    return Some(format!(
                        "regions[{index}] at {:#x}: page {page} differs at byte {offset}",
                        a_base + (page * fujimod_emulator_cpu::memory::pages::PAGE_BYTES) as u64
                    ));
                }
            }
        }
        if left.mappings != right.mappings {
            return Some("bus mappings differ".into());
        }
        None
    }
    pub(super) fn physical_ranges(
        &self,
        address: u64,
        bytes: usize,
    ) -> Result<Vec<(u64, u64)>, String> {
        self.chunks(address, bytes, Access::Host)?
            .map(|chunk| chunk.map(|(physical, _, len)| (physical, physical + len as u64)))
            .collect()
    }
    fn observe_transfer(&self, source: &str, address: u64, bytes: usize) {
        let Some(observer) = self
            .observation
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
        else {
            return;
        };
        let Ok(chunks) = self.chunks(address, bytes, Access::Host) else {
            return;
        };
        let mut offset = 0u64;
        for chunk in chunks {
            let Ok((physical, _, len)) = chunk else {
                continue;
            };
            observer
                .borrow_mut()
                .transfer(source, physical, address + offset, len);
            offset += len as u64;
        }
    }
    fn observe_preservation_write(
        &self,
        source: super::preservation::PreservationBusSource,
        address: u64,
        bytes: usize,
    ) {
        if bytes == 0 {
            return;
        }
        let Some(observer) = self
            .preservation
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
        else {
            return;
        };
        let Ok(chunks) = self.chunks(address, bytes, Access::Host) else {
            observer.borrow_mut().unresolved();
            return;
        };
        let mut offset = 0u64;
        for chunk in chunks {
            let Ok((physical, _, len)) = chunk else {
                observer.borrow_mut().unresolved();
                return;
            };
            let Ok(physical) = super::preservation::PhysicalAddress::new(physical) else {
                observer.borrow_mut().unresolved();
                return;
            };
            let Ok(logical) = super::preservation::CpuAddress::new(address + offset) else {
                observer.borrow_mut().unresolved();
                return;
            };
            let Ok(chunk_size) = super::preservation::WriteSize::new(len) else {
                observer
                    .borrow_mut()
                    .fault(super::preservation::PreservationFault::UnsupportedAccess);
                return;
            };
            if observer.borrow().overlaps(physical, chunk_size) {
                observer
                    .borrow_mut()
                    .bus_write(source, physical, logical, chunk_size);
                return;
            }
            offset += len as u64;
        }
    }

    pub(super) fn rearm(&self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        for cpu in cpus {
            for (pointer, bytes) in cpu.checkpoint_backings()? {
                let start = pointer.as_ptr() as usize;
                let end = start
                    .checked_add(bytes)
                    .ok_or("keyframe backing overflow")?;
                if !self.regions.iter().any(|(_, b)| {
                    b.as_ptr() as usize <= start && end <= b.as_ptr() as usize + b.len()
                }) {
                    return Err("processor has RAM outside whole-board keyframe ownership".into());
                }
            }
        }
        let ranges = self
            .regions
            .iter()
            .zip(&self.trackers)
            .filter_map(|((_, b), t)| t.observer(NonNull::new(b.as_ptr()).unwrap()))
            .collect::<Vec<_>>();
        if self.checkpoint_all_pages {
            // Native stores leave the bitmap untouched. Scan at the stopped
            // boundary, so peers also avoid recording writes into this bitmap.
            for range in &ranges {
                unsafe { range.mark_all()? };
            }
        } else {
            for cpu in cpus {
                unsafe { cpu.observe_backings(&ranges)? };
            }
        }
        Ok(())
    }
    /// Flag processor writes from the first instruction on RAM that holds
    /// `fill` everywhere, so keyframes never read pages the guest left
    /// untouched. Boards whose processors cannot be observed keep reading
    /// every page at their first keyframe.
    pub(super) fn track_from_fill(&self, cpus: &[Rc<dyn Cpu>], fill: u8) {
        if !self.checkpoint_all_pages && self.rearm(cpus).is_ok() {
            for tracker in &self.trackers {
                tracker.assume_uniform(fill);
            }
        }
    }
    pub(super) fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            regions: self
                .regions
                .iter()
                .zip(&self.trackers)
                .map(|((base, b), t)| (*base, unsafe { t.capture(b.as_ptr()) }))
                .collect(),
            mappings: self.mappings.borrow().clone(),
        }
    }
    pub(super) fn checkpoint_full(&self) -> Checkpoint {
        Checkpoint {
            regions: self
                .regions
                .iter()
                .zip(&self.trackers)
                .map(|((base, b), t)| (*base, unsafe { t.capture_all(b.as_ptr()) }))
                .collect(),
            mappings: self.mappings.borrow().clone(),
        }
    }
    pub(super) fn memory_state(&self) -> serde_json::Value {
        self.regions
            .iter()
            .map(|(base, backing)| {
                let bytes = unsafe { std::slice::from_raw_parts(backing.as_ptr(), backing.len()) };
                serde_json::json!({"base":base,"contents":fujimod_emulator_devices::state::bytes(bytes)})
            })
            .collect()
    }
    pub(super) fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        if self.regions.len() != saved.regions.len()
            || self
                .regions
                .iter()
                .zip(&saved.regions)
                .any(|((base, b), (old, image))| base != old || b.len() != image.len())
        {
            return Err("keyframe physical memory geometry differs".into());
        }
        validate_mappings(
            &saved.mappings,
            &self
                .regions
                .iter()
                .map(|(base, b)| (*base, *base + b.len() as u64))
                .collect::<Vec<_>>(),
        )
    }
    pub(super) fn restore_checkpoint(
        &self,
        saved: &Checkpoint,
        cpus: &[Rc<dyn Cpu>],
        domain: &exclusive::Shared,
    ) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let preservation = self
            .preservation
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade);
        for (((base, b), t), (_, image)) in
            self.regions.iter().zip(&self.trackers).zip(&saved.regions)
        {
            let changed = unsafe { t.restore(image, b.as_ptr()) }?;
            for (offset, bytes) in changed {
                let pointer = unsafe { NonNull::new_unchecked(b.as_ptr().add(offset)) };
                let physical = *base + offset as u64;
                if let Some(observer) = &preservation {
                    let typed = (|| {
                        Ok::<_, String>((
                            super::preservation::PhysicalAddress::new(physical)?,
                            super::preservation::CpuAddress::new(physical)?,
                            super::preservation::WriteSize::new(bytes)?,
                        ))
                    })();
                    match typed {
                        Ok((physical, address, size)) => observer.borrow_mut().bus_write(
                            super::preservation::PreservationBusSource::HostWrite,
                            physical,
                            address,
                            size,
                        ),
                        Err(_) => observer
                            .borrow_mut()
                            .fault(super::preservation::PreservationFault::UnsupportedAccess),
                    }
                }
                unsafe {
                    self.code_tracker.note_write(pointer.as_ptr(), bytes);
                    notify_backing_write(cpus, physical, pointer, bytes)?;
                }
                domain
                    .lock()
                    .map_err(|_| "exclusive monitors poisoned")?
                    .written(Some((physical, bytes)))?;
            }
        }
        self.mappings.borrow_mut().clone_from(&saved.mappings);
        Ok(())
    }
    fn mark(&self, pointer: NonNull<u8>, bytes: usize) -> Result<(), String> {
        let start = pointer.as_ptr() as usize;
        for ((_, b), t) in self.regions.iter().zip(&self.trackers) {
            let base = b.as_ptr() as usize;
            if base <= start && start - base <= b.len() && bytes <= b.len() - (start - base) {
                return t.mark(start - base, bytes);
            }
        }
        Err("dirty write has no physical backing".into())
    }

    pub fn new(regions: Vec<(u64, Backing)>, mappings: Vec<BusMapping>) -> Result<Self, String> {
        Self::new_shared(
            regions
                .into_iter()
                .map(|(base, backing)| (base, std::sync::Arc::new(backing)))
                .collect(),
            mappings,
        )
    }

    /// The same memory, with regions the processor threads can share.
    pub fn new_shared(
        mut regions: Vec<(u64, std::sync::Arc<Backing>)>,
        mut mappings: Vec<BusMapping>,
    ) -> Result<Self, String> {
        regions.sort_by_key(|r| r.0);
        let mut previous_end = 0;
        let mut spans = Vec::with_capacity(regions.len());
        for (base, backing) in &regions {
            let end = base
                .checked_add(backing.len() as u64)
                .ok_or("physical memory range overflow")?;
            if backing.is_empty() || *base < previous_end {
                return Err("empty or overlapping physical memory".into());
            }
            previous_end = end;
            spans.push((*base, end));
        }
        validate_mappings(&mappings, &spans)?;
        mappings.sort_by_key(|m| m.address);
        let trackers = regions
            .iter()
            .map(|(_, b)| fujimod_emulator_cpu::memory::pages::Tracker::new(b.len()))
            .collect();
        Ok(Self {
            regions,
            mappings: RefCell::new(mappings),
            trackers,
            coherence: None,
            ..Default::default()
        })
    }
    pub(super) fn with_coherence(mut self, coherence: Option<CoherenceDomain>) -> Self {
        self.coherence = coherence;
        self
    }
    pub(super) fn models_data_cache(&self) -> bool {
        self.coherence.is_some()
    }
    fn restore_processor_view(&self) -> Result<(), String> {
        if let Some(coherence) = &self.coherence {
            coherence.restore_processor_view(|address, bytes| {
                let mut offset = 0;
                for (_, pointer, len) in self.backing_chunks(address, bytes.len())? {
                    // Undo a temporary load overlay without recording a guest write.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            bytes.as_ptr().add(offset),
                            pointer.as_ptr(),
                            len,
                        );
                    }
                    offset += len;
                }
                Ok(())
            })?;
        }
        Ok(())
    }
    pub(super) fn clear_preservation(
        &self,
        records: &Rc<RefCell<super::preservation::PreservationRecords>>,
    ) {
        let mut slot = self.preservation.borrow_mut();
        let active = slot
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
            .is_some_and(|current| Rc::ptr_eq(&current, records));
        if active {
            *slot = None;
        }
    }
    #[cfg(not(target_os = "emscripten"))]
    pub(super) fn dma_view(&self) -> DmaView {
        DmaView {
            regions: self.regions.clone(),
            mappings: self.mappings.borrow().clone(),
        }
    }
    pub(super) fn regions(&self) -> &[(u64, Arc<Backing>)] {
        &self.regions
    }

    /// The physical DMA windows, as a processor thread sees them.
    pub(super) fn bus_mappings(&self) -> Vec<BusMapping> {
        self.mappings.borrow().clone()
    }

    /// Apply page and cache notifications for RAM a domain thread wrote.
    ///
    /// The domain thread already notified its code tracker and the exclusive
    /// monitors. Bring the owner's page tracking and the other processors'
    /// backing notifications up to date.
    pub(super) fn note_domain_write(
        &self,
        cpus: &[Rc<dyn Cpu>],
        owner: usize,
        physical: u64,
        bytes: usize,
    ) -> Result<(), String> {
        let (base, backing) = self
            .regions
            .iter()
            .find(|(base, backing)| {
                *base <= physical && physical + bytes as u64 <= *base + backing.len() as u64
            })
            .ok_or("domain write has no physical backing")?;
        let pointer = NonNull::new(unsafe { backing.as_ptr().add((physical - base) as usize) })
            .ok_or("domain write has a null backing pointer")?;
        self.mark(pointer, bytes)?;
        let peers = cpus
            .iter()
            .enumerate()
            .filter_map(|(core, cpu)| (core != owner).then_some(cpu));
        unsafe {
            notify_backing_write(peers, physical, pointer, bytes)?;
        }
        Ok(())
    }
    pub(super) fn backing_chunks(
        &self,
        address: u64,
        size: usize,
    ) -> Result<Vec<(u64, NonNull<u8>, usize)>, String> {
        let end = address
            .checked_add(size as u64)
            .ok_or("physical backing access overflow")?;
        let mut cursor = address;
        let mut chunks = Vec::new();
        while cursor < end {
            let (base, region_end) = containing_region(
                self.regions
                    .iter()
                    .map(|(base, backing)| (*base, *base + backing.len() as u64)),
                cursor,
            )
            .ok_or("physical backing range is unavailable")?;
            let backing = &self
                .regions
                .iter()
                .find(|(start, _)| *start == base)
                .unwrap()
                .1;
            let len = (end.min(region_end) - cursor) as usize;
            let pointer =
                NonNull::new(unsafe { backing.as_ptr().add((cursor - base) as usize) }).unwrap();
            chunks.push((cursor, pointer, len));
            cursor += len as u64;
        }
        Ok(chunks)
    }
    pub(super) fn read_backing(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        let mut offset = 0;
        for (_, pointer, len) in self.backing_chunks(address, bytes.len())? {
            unsafe {
                std::ptr::copy_nonoverlapping(pointer.as_ptr(), bytes.as_mut_ptr().add(offset), len)
            };
            offset += len;
        }
        Ok(())
    }
    pub(super) fn write_backing(
        &self,
        cpus: &[Rc<dyn Cpu>],
        domain: &exclusive::Shared,
        address: u64,
        bytes: &[u8],
    ) -> Result<(), String> {
        let mut offset = 0;
        for (physical, pointer, len) in self.backing_chunks(address, bytes.len())? {
            self.mark(pointer, len)?;
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), pointer.as_ptr(), len);
                self.code_tracker.note_write(pointer.as_ptr(), len);
                notify_backing_write(cpus, physical, pointer, len)?;
            }
            domain
                .lock()
                .map_err(|_| "exclusive monitors poisoned")?
                .written(Some((physical, len)))?;
            offset += len;
        }
        Ok(())
    }
    pub(super) fn replace_views(&self, replacements: &[BusMapping]) -> Result<(), String> {
        let mut mappings = self.mappings.borrow_mut();
        // Geometry and backing were validated for every choice before execution.
        // Check all targets before changing any view.
        for replacement in replacements {
            if !mappings
                .iter()
                .any(|m| m.address == replacement.address && m.size == replacement.size)
            {
                return Err("decoder physical bus window disappeared".into());
            }
        }
        for replacement in replacements {
            *mappings
                .iter_mut()
                .find(|m| m.address == replacement.address)
                .unwrap() = *replacement;
        }
        Ok(())
    }
    pub(super) fn state(&self) -> serde_json::Value {
        self.mappings.borrow().iter().map(|m| serde_json::json!({
            "address":m.address,"physical":m.physical,"size":m.size,"permissions":m.permissions
        })).collect()
    }
    fn chunks(&self, address: u64, bytes: usize, access: Access) -> Result<Chunks<'_>, String> {
        let end = address
            .checked_add(bytes as u64)
            .ok_or("physical memory access overflow")?;
        let chunks = Chunks {
            memory: self,
            mappings: self.mappings.borrow(),
            address,
            end,
            access,
        };
        // Reject the complete range before any copy or monitor notification.
        for chunk in chunks.clone() {
            chunk?;
        }
        Ok(chunks)
    }
    fn read(&self, address: u64, bytes: &mut [u8], access: Access) -> Result<(), String> {
        let mut offset = 0;
        for chunk in self.chunks(address, bytes.len(), access)? {
            let (physical, pointer, len) = chunk?;
            unsafe {
                std::ptr::copy_nonoverlapping(
                    pointer.as_ptr(),
                    bytes.as_mut_ptr().add(offset),
                    len,
                );
            }
            if matches!(access, Access::Read)
                && let Some(coherence) = &self.coherence
            {
                coherence.device_read(physical, &mut bytes[offset..offset + len]);
            }
            offset += len;
        }
        Ok(())
    }
    pub fn read_host(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.read(address, bytes, Access::Host)?;
        self.observe_transfer("host-read", address, bytes.len());
        Ok(())
    }
    pub(super) fn host_bytes_equal(&self, address: u64, expected: &[u8]) -> Result<bool, String> {
        let equal = self.bytes_equal(address, expected, Access::Host)?;
        self.observe_transfer("host-read", address, expected.len());
        Ok(equal)
    }
    fn bytes_equal(&self, address: u64, expected: &[u8], access: Access) -> Result<bool, String> {
        let mut offset = 0;
        for chunk in self.chunks(address, expected.len(), access)? {
            let (_, pointer, len) = chunk?;
            // The caller has exclusive execution. The validated physical
            // backing stays readable for the duration of the comparison.
            let actual = unsafe { std::slice::from_raw_parts(pointer.as_ptr(), len) };
            if actual != &expected[offset..offset + len] {
                return Ok(false);
            }
            offset += len;
        }
        Ok(true)
    }
    /// Compare a DMA input while processors execute serially. Coherent
    /// backings require the ordinary DMA read to assemble the device view.
    pub(super) fn dma_bytes_equal(
        &self,
        address: u64,
        expected: &[u8],
    ) -> Result<Option<bool>, String> {
        if self.coherence.is_some() {
            return Ok(None);
        }
        let equal = self.bytes_equal(address, expected, Access::Read)?;
        if equal {
            self.observe_transfer("model-bus-read", address, expected.len());
        }
        Ok(Some(equal))
    }
    /// The physical (address, bytes) pieces of a bus range; an unmapped piece ends the list.
    pub(super) fn physical_spans(&self, address: u64, bytes: usize) -> Vec<(u64, usize)> {
        match self.chunks(address, bytes, Access::Host) {
            Ok(chunks) => chunks
                .map_while(Result::ok)
                .map(|(physical, _, len)| (physical, len))
                .collect(),
            Err(_) => vec![],
        }
    }
    pub(super) fn read_dma(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        self.restore_processor_view()?;
        self.read(address, bytes, Access::Read)?;
        self.observe_transfer("model-bus-read", address, bytes.len());
        Ok(())
    }
    /// Read the live backing during a hosted window. Device reads never
    /// write a cached snapshot back into shared RAM.
    pub(super) fn read_dma_concurrent(&self, address: u64, bytes: &mut [u8]) -> Result<(), String> {
        let mut offset = 0;
        for chunk in self.chunks(address, bytes.len(), Access::Read)? {
            let (_, pointer, count) = chunk?;
            unsafe {
                fujimod_emulator_cpu::memory::read_shared(
                    pointer.as_ptr(),
                    &mut bytes[offset..offset + count],
                );
            }
            offset += count;
        }
        self.observe_transfer("model-bus-read", address, bytes.len());
        Ok(())
    }
    #[cfg(not(target_os = "emscripten"))]
    pub(super) fn check_dma_write(&self, address: u64, bytes: usize) -> Result<(), String> {
        for chunk in self.chunks(address, bytes, Access::Write)? {
            chunk?;
        }
        Ok(())
    }
    fn write(
        &self,
        cpus: &[Rc<dyn Cpu>],
        domain: &exclusive::Shared,
        address: u64,
        bytes: &[u8],
        access: Access,
    ) -> Result<(), String> {
        self.write_with_ranges(cpus, domain, address, bytes, access, |_, _| {})
    }
    fn write_with_ranges(
        &self,
        cpus: &[Rc<dyn Cpu>],
        domain: &exclusive::Shared,
        address: u64,
        bytes: &[u8],
        access: Access,
        mut on_range: impl FnMut(u64, usize),
    ) -> Result<(), String> {
        let mut offset = 0;
        for chunk in self.chunks(address, bytes.len(), access)? {
            let (physical, pointer, len) = chunk?;
            on_range(physical, len);
            self.mark(pointer, len)?;
            let changes_code = self.code_tracker.overlaps(pointer.as_ptr(), len);
            unsafe {
                if matches!(access, Access::Write)
                    && let Some(coherence) = &self.coherence
                {
                    // The decoded transfer has exclusive access to this backing during DMA.
                    let before = std::slice::from_raw_parts(pointer.as_ptr(), len);
                    coherence.device_write(physical, &bytes[offset..offset + len], before);
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), pointer.as_ptr(), len);
                self.code_tracker.note_write(pointer.as_ptr(), len);
                let affected = cpus
                    .iter()
                    .filter(|cpu| changes_code || !cpu.owns_domain_thread());
                notify_backing_write(affected, physical, pointer, len)?;
            }
            domain
                .lock()
                .map_err(|_| "exclusive monitors poisoned")?
                .written(Some((physical, len)))?;
            offset += len;
        }
        Ok(())
    }
    pub(super) fn write_host(
        &self,
        cpus: &[Rc<dyn Cpu>],
        domain: &exclusive::Shared,
        address: u64,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.observe_preservation_write(
            super::preservation::PreservationBusSource::HostWrite,
            address,
            bytes.len(),
        );
        self.write(cpus, domain, address, bytes, Access::Host)?;
        self.observe_transfer("host-write", address, bytes.len());
        Ok(())
    }
    pub(super) fn write_dma(
        &self,
        cpus: &[Rc<dyn Cpu>],
        domain: &exclusive::Shared,
        address: u64,
        bytes: &[u8],
        on_range: impl FnMut(u64, usize),
    ) -> Result<(), String> {
        self.restore_processor_view()?;
        self.observe_preservation_write(
            super::preservation::PreservationBusSource::ModelBusWrite,
            address,
            bytes.len(),
        );
        self.write_with_ranges(cpus, domain, address, bytes, Access::Write, on_range)?;
        self.observe_transfer("model-bus-write", address, bytes.len());
        if let Some(stops) = self
            .continuation
            .borrow()
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        {
            let mut offset = 0;
            for (physical, _, len) in self.chunks(address, bytes.len(), Access::Host)?.flatten() {
                super::continuation::lock(&stops).store(
                    None,
                    physical,
                    &bytes[offset..offset + len],
                );
                offset += len;
            }
        }
        Ok(())
    }
}
struct Chunks<'a> {
    memory: &'a Memory,
    mappings: Ref<'a, Vec<BusMapping>>,
    address: u64,
    end: u64,
    access: Access,
}
impl Clone for Chunks<'_> {
    fn clone(&self) -> Self {
        Self {
            memory: self.memory,
            mappings: Ref::clone(&self.mappings),
            address: self.address,
            end: self.end,
            access: self.access,
        }
    }
}
impl Iterator for Chunks<'_> {
    type Item = Result<(u64, NonNull<u8>, usize), String>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.address == self.end {
            return None;
        }
        let result = bus_chunk(
            &self.memory.regions,
            &self.mappings,
            self.address,
            self.end,
            self.access,
        );
        self.address = result
            .as_ref()
            .map_or(self.end, |(_, _, len)| self.address + *len as u64);
        Some(result)
    }
}

fn bus_chunk(
    regions: &[(u64, Arc<Backing>)],
    mappings: &[BusMapping],
    address: u64,
    end: u64,
    access: Access,
) -> Result<(u64, NonNull<u8>, usize), String> {
    let map = mappings
        .iter()
        .find(|m| m.address <= address && address < m.end())
        .ok_or_else(|| format!("no physical bus memory at {address:#x}"))?;
    let bit = match access {
        Access::Host => 0,
        Access::Read => 1,
        Access::Write => 2,
    };
    if map.permissions & bit != bit {
        return Err(format!(
            "physical bus memory denies DMA access at {address:#x}"
        ));
    }
    let physical = map.physical + (address - map.address);
    let (base, backing) = regions
        .iter()
        .find(|(base, b)| *base <= physical && physical < *base + b.len() as u64)
        .expect("validated physical bus backing");
    let len = (end.min(map.end()) - address).min(*base + backing.len() as u64 - physical) as usize;
    let pointer =
        NonNull::new(unsafe { backing.as_ptr().add((physical - base) as usize) }).unwrap();
    Ok((physical, pointer, len))
}

/// A window's immutable memory decode, keeping the backings alive on workers.
#[cfg(not(target_os = "emscripten"))]
pub(super) struct DmaView {
    regions: Vec<(u64, Arc<Backing>)>,
    mappings: Vec<BusMapping>,
}
#[cfg(not(target_os = "emscripten"))]
impl DmaView {
    pub(super) fn read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
        let end = address
            .checked_add(out.len() as u64)
            .ok_or("DMA address overflow")?;
        let mut cursor = address;
        while cursor < end {
            let (_, pointer, len) =
                bus_chunk(&self.regions, &self.mappings, cursor, end, Access::Read)?;
            let offset = (cursor - address) as usize;
            unsafe {
                fujimod_emulator_cpu::memory::read_shared(
                    pointer.as_ptr(),
                    &mut out[offset..offset + len],
                )
            };
            cursor += len as u64;
        }
        Ok(())
    }
    pub(super) fn check_write(&self, address: u64, len: usize) -> Result<(), String> {
        let end = address
            .checked_add(len as u64)
            .ok_or("DMA address overflow")?;
        let mut cursor = address;
        while cursor < end {
            let (_, _, len) = bus_chunk(&self.regions, &self.mappings, cursor, end, Access::Write)?;
            cursor += len as u64;
        }
        Ok(())
    }
}
fn first_difference(left: &[u8], right: &[u8]) -> Option<usize> {
    left.iter()
        .zip(right)
        .position(|(a, b)| a != b)
        .or_else(|| (left.len() != right.len()).then_some(left.len().min(right.len())))
}
