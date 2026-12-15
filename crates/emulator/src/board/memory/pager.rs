//! Resolve faults in one processor's declared RAM views. Device DMA and
//! processor aliases use the exact same blocks and canonical addresses.
use super::super::factory::MemoryMap;
use fujimod_emulator_cpu::{RamMapping, RamPager, memory::Backing};
use std::{cell::Cell, sync::Arc};

struct View {
    map: MemoryMap,
    base: u64,
    backing: Arc<Backing>,
    seen: Cell<usize>,
}

#[derive(Default)]
pub(crate) struct Pager(Vec<View>);

impl Pager {
    pub fn add(&mut self, map: MemoryMap, base: u64, backing: Arc<Backing>) {
        self.0.push(View {
            map,
            base,
            backing,
            seen: Cell::new(0),
        });
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl RamPager for Pager {
    fn resolve(&self, address: u64) -> Result<Option<RamMapping>, String> {
        for view in &self.0 {
            let map = &view.map;
            if address < map.address || address >= map.address + map.size as u64 {
                continue;
            }
            let offset = (map.physical - view.base + (address - map.address)) as usize;
            let first = view
                .backing
                .chunk_start(offset)
                .max((map.physical - view.base) as usize);
            let physical = view.base + first as u64;
            let delta = physical - map.physical;
            let (backing, available) = view.backing.chunk(first)?;
            return Ok(Some(RamMapping {
                address: map.address + delta,
                physical,
                bytes: available.min(map.size - delta as usize),
                permissions: map.permissions,
                backing,
            }));
        }
        Ok(None)
    }

    fn next_resident(&self) -> Option<u64> {
        // CPU table walks can bypass the ordinary data fault hook. Publish
        // blocks initialized by peers and DMA before the next walk.
        for view in &self.0 {
            let map = &view.map;
            while let Some(block) = view.backing.resident_range(view.seen.get()) {
                view.seen.set(view.seen.get() + 1);
                let first = (view.base + block.start as u64).max(map.physical);
                let end = (view.base + block.end as u64).min(map.physical + map.size as u64);
                if first < end {
                    return Some(map.address + (first - map.physical));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::{BusMapping, Memory};
    use super::*;
    use fujimod_emulator_cpu::exclusive;

    #[test]
    fn shared_high_ram_faults_only_inside_each_view_and_round_trips() {
        let base = 0x1_0000_0000;
        let size = 0x301000;
        let ram = Arc::new(Backing::paged(size, 0xa5).unwrap());
        let memory =
            Memory::new_shared(vec![(base, ram.clone())], vec![BusMapping::ram(base, size)])
                .unwrap();
        let make = |address| {
            let mut pager = Pager::default();
            pager.add(
                MemoryMap {
                    core: 0,
                    address,
                    physical: base + 0x4000,
                    size: 0x100000,
                    permissions: 5,
                },
                base,
                ram.clone(),
            );
            pager
        };
        let primary = make(base);
        let alias = make(0);
        let blank = memory.checkpoint_full();
        assert!(primary.resolve(base - 1).unwrap().is_none());
        assert!(alias.resolve(0x100000).unwrap().is_none());
        assert!(ram.resident_range(0).is_none());

        let domain = exclusive::Shared::default();
        let across = base + 0xffffe;
        memory
            .write_dma(&[], &domain, across, &[1, 2, 3, 4], |_, _| {})
            .unwrap();
        assert_eq!(alias.next_resident(), Some(0));
        assert_eq!(alias.next_resident(), Some(0xfc000));
        assert_eq!(alias.next_resident(), None);
        assert_eq!(primary.next_resident(), Some(base));
        let first = primary.resolve(base + 1).unwrap().unwrap();
        let last = alias.resolve(0xfffff).unwrap().unwrap();
        assert_eq!(
            (
                first.physical,
                first.address,
                first.bytes,
                first.permissions
            ),
            (base + 0x4000, base, 0xfc000, 5)
        );
        assert_eq!(
            (last.physical, last.address, last.bytes),
            (base + 0x100000, 0xfc000, 0x4000)
        );
        assert_eq!(first.backing, alias.resolve(0).unwrap().unwrap().backing);
        assert_eq!(ram.offset_of(last.backing, last.bytes), Some(0x100000));

        // A CPU store after a stopped capture must be seen without an observer.
        let saved = memory.checkpoint();
        unsafe {
            last.backing.as_ptr().write(0x77);
        }
        assert_ne!(memory.checkpoint(), saved);
        let mut bytes = [0; 4];
        memory.restore_checkpoint(&blank, &[], &domain).unwrap();
        memory.read_dma(across, &mut bytes).unwrap();
        assert_eq!(bytes, [0xa5; 4]);
        memory.restore_checkpoint(&saved, &[], &domain).unwrap();
        memory.read_backing(across, &mut bytes).unwrap();
        assert_eq!(bytes, [1, 2, 3, 4]);
        assert!(ram.resident_range(2).is_none());
        assert!(memory.read_dma(base + size as u64, &mut bytes).is_err());
    }
}
