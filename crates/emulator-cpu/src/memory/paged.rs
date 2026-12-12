//! Linear WebAssembly memory can be smaller than a guest's physical RAM.
//! Keep the declared geometry and allocate stable aligned blocks on access.
//! A block is never evicted while a CPU or device might retain its address.
use super::{Backing, Storage};
use std::{ptr::NonNull, sync::OnceLock};

const BLOCK: usize = 1 << 20;

pub(super) struct Blocks {
    pub size: usize,
    fill: u8,
    resident: std::sync::Mutex<Vec<usize>>,
    slots: Box<[OnceLock<Backing>]>,
}

impl Backing {
    pub fn paged(size: usize, fill: u8) -> Result<Self, String> {
        if size == 0 || !size.is_multiple_of(0x1000) {
            return Err("invalid paged guest RAM size".into());
        }
        Ok(Self {
            storage: Storage::Paged(Blocks {
                size,
                fill,
                resident: Default::default(),
                slots: (0..size.div_ceil(BLOCK)).map(|_| OnceLock::new()).collect(),
            }),
        })
    }

    pub fn is_paged(&self) -> bool {
        matches!(self.storage, Storage::Paged(_))
    }

    /// First offset that shares the allocation containing this byte.
    pub fn chunk_start(&self, offset: usize) -> usize {
        if self.is_paged() {
            offset & !(BLOCK - 1)
        } else {
            0
        }
    }

    /// Pointer at the requested offset and remaining bytes in this allocation.
    pub fn chunk(&self, offset: usize) -> Result<(NonNull<u8>, usize), String> {
        if offset >= self.len() {
            return Err("guest RAM offset outside backing".into());
        }
        let (block, local) = if let Storage::Paged(blocks) = &self.storage {
            let slot = &blocks.slots[offset / BLOCK];
            let local = offset % BLOCK;
            if slot.get().is_none() {
                let len = BLOCK.min(blocks.size - (offset - local));
                let allocation = Self::aligned_zeros(len, 0x4000)?;
                if blocks.fill != 0 {
                    // The allocation has not yet been published.
                    unsafe { allocation.as_ptr().write_bytes(blocks.fill, len) };
                }
                // Concurrent first access can only win with an equivalent block.
                if slot.set(allocation).is_ok() {
                    blocks.resident.lock().unwrap().push(offset - local);
                }
            }
            (slot.get().unwrap(), local)
        } else {
            (self, offset)
        };
        let pointer = unsafe { NonNull::new_unchecked(block.as_ptr().add(local)) };
        Ok((pointer, block.len() - local))
    }

    /// Iterate newly committed allocations in publication order, independently
    /// for each processor view (including aliases).
    pub fn resident_range(&self, index: usize) -> Option<std::ops::Range<usize>> {
        let Storage::Paged(blocks) = &self.storage else {
            return None;
        };
        let start = *blocks.resident.lock().unwrap().get(index)?;
        Some(start..start + BLOCK.min(blocks.size - start))
    }

    /// Reverse lookup for stopped CPU ownership checks and DMA dirty tracking.
    pub fn offset_of(&self, pointer: NonNull<u8>, bytes: usize) -> Option<usize> {
        let within = |allocation: &Backing| {
            let pos = (pointer.as_ptr() as usize).checked_sub(allocation.as_ptr() as usize)?;
            (bytes <= allocation.len().checked_sub(pos)?).then_some(pos)
        };
        match &self.storage {
            Storage::Paged(blocks) => blocks
                .slots
                .iter()
                .enumerate()
                .find_map(|(index, slot)| within(slot.get()?).map(|pos| index * BLOCK + pos)),
            _ => within(self),
        }
    }

    /// Read the stopped machine without faulting in untouched memory.
    pub(super) fn resident(&self, offset: usize) -> Result<*mut u8, u8> {
        let (block, local) = match &self.storage {
            Storage::Paged(blocks) => (
                blocks.slots[offset / BLOCK].get().ok_or(blocks.fill)?,
                offset % BLOCK,
            ),
            _ => (self, offset),
        };
        Ok(block.as_ptr().wrapping_add(local))
    }
}
