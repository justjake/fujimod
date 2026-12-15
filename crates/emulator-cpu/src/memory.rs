//! Retained guest-memory backing, independent of the CPU execution backend.
use std::cell::UnsafeCell;
#[cfg(not(target_os = "emscripten"))]
mod native;
mod paged;
pub mod pages;
const ZERO_MAP_THRESHOLD: usize = 1 << 20;

enum Storage {
    Paged(paged::Blocks),
    Boxed(Box<[UnsafeCell<u8>]>),
    // Anonymous zero-filled pages, faulted in on first touch. A freshly mapped
    // 512 MiB DRAM costs microseconds; a recycled calloc block is re-cleared.
    #[cfg(not(target_os = "emscripten"))]
    Mapped(*mut u8, usize),
    #[cfg(not(target_os = "emscripten"))]
    AlignedMap {
        allocation: *mut u8,
        allocation_size: usize,
        pointer: *mut u8,
        size: usize,
    },
    #[cfg(target_os = "emscripten")]
    Wasm(*mut u8, usize),
}

pub struct Backing {
    storage: Storage,
}

// The ownership and extent are immutable. Access to bytes from a raw pointer
// is unsafe and follows the caller's CPU/host synchronization contract.
#[cfg(not(target_os = "emscripten"))]
unsafe impl Send for Backing {}
#[cfg(not(target_os = "emscripten"))]
unsafe impl Sync for Backing {}
impl Backing {
    /// Sparse, zero-filled backing with explicit alignment for physical maps
    /// shared by different CPU backends. Allocation failure never falls back
    /// to an insufficiently aligned buffer.
    #[cfg(not(target_os = "emscripten"))]
    pub fn aligned_zeros(size: usize, alignment: usize) -> Result<Self, String> {
        if size == 0
            || !alignment.is_power_of_two()
            || alignment < 0x1000
            || !size.is_multiple_of(0x1000)
        {
            return Err("invalid aligned guest backing size/alignment".into());
        }
        let allocation_size = size
            .checked_add(alignment)
            .ok_or("aligned backing size overflow")?;
        let allocation = native::allocate(allocation_size);
        if allocation.is_null() {
            return Err("aligned guest backing allocation failed".into());
        }
        let pointer = ((allocation as usize + alignment - 1) & !(alignment - 1)) as *mut u8;
        Ok(Self {
            storage: Storage::AlignedMap {
                allocation: allocation.cast(),
                allocation_size,
                pointer,
                size,
            },
        })
    }
    #[cfg(target_os = "emscripten")]
    pub fn aligned_zeros(size: usize, alignment: usize) -> Result<Self, String> {
        if size == 0
            || !alignment.is_power_of_two()
            || !(0x1000..=0x10000).contains(&alignment)
            || !size.is_multiple_of(0x1000)
        {
            return Err("invalid aligned guest backing size/alignment".into());
        }
        let pointer =
            crate::wasm_backing::zeros(size).ok_or("aligned guest backing allocation failed")?;
        Ok(Self {
            storage: Storage::Wasm(pointer, size),
        })
    }
    pub fn from_bytes(bytes: Box<[u8]>) -> Self {
        // UnsafeCell<u8> is repr(transparent). Ownership/allocation layout and
        // slice metadata are unchanged. FFI guest writes then have explicit
        // interior mutability; no shared &[u8] aliases a writable guest buffer.
        let raw = Box::into_raw(bytes) as *mut [UnsafeCell<u8>];
        Self {
            storage: Storage::Boxed(unsafe { Box::from_raw(raw) }),
        }
    }
    pub fn zeros(size: usize) -> Self {
        #[cfg(target_os = "emscripten")]
        if size >= ZERO_MAP_THRESHOLD {
            if let Some(pointer) = crate::wasm_backing::zeros(size) {
                return Self {
                    storage: Storage::Wasm(pointer, size),
                };
            }
        }
        #[cfg(not(target_os = "emscripten"))]
        if size >= ZERO_MAP_THRESHOLD {
            let pointer = native::allocate(size);
            if !pointer.is_null() {
                return Self {
                    storage: Storage::Mapped(pointer.cast(), size),
                };
            }
        }
        Self::from_bytes(vec![0; size].into_boxed_slice())
    }
    pub fn as_ptr(&self) -> *mut u8 {
        match &self.storage {
            Storage::Paged(_) => panic!("paged guest RAM requires chunk access"),
            Storage::Boxed(cells) => cells.as_ptr().cast::<u8>().cast_mut(),
            #[cfg(not(target_os = "emscripten"))]
            Storage::Mapped(pointer, _) => *pointer,
            #[cfg(not(target_os = "emscripten"))]
            Storage::AlignedMap { pointer, .. } => *pointer,
            #[cfg(target_os = "emscripten")]
            Storage::Wasm(pointer, _) => *pointer,
        }
    }
    pub fn len(&self) -> usize {
        match &self.storage {
            Storage::Paged(blocks) => blocks.size,
            Storage::Boxed(cells) => cells.len(),
            #[cfg(not(target_os = "emscripten"))]
            Storage::Mapped(_, size) => *size,
            #[cfg(not(target_os = "emscripten"))]
            Storage::AlignedMap { size, .. } => *size,
            #[cfg(target_os = "emscripten")]
            Storage::Wasm(_, size) => *size,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
impl Drop for Backing {
    fn drop(&mut self) {
        #[cfg(target_os = "emscripten")]
        if let Storage::Wasm(pointer, size) = self.storage {
            crate::wasm_backing::release(pointer, size);
        }
        #[cfg(not(target_os = "emscripten"))]
        if let Storage::Mapped(pointer, size) = self.storage {
            unsafe {
                native::release(pointer, size);
            }
        }
        #[cfg(not(target_os = "emscripten"))]
        if let Storage::AlignedMap {
            allocation,
            allocation_size,
            ..
        } = self.storage
        {
            unsafe {
                native::release(allocation, allocation_size);
            }
        }
    }
}

// Native CPUs can issue differently sized overlapping guest accesses. Keep
// those transfers in host instructions so they never create overlapping
// typed Rust borrows or atomics. The compiler sees side effects on RAM.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod guest_transfers {
    use std::arch::asm;

    #[inline]
    pub unsafe fn load(pointer: *const u8, width: usize) -> u64 {
        let value: u64;
        #[cfg(target_arch = "aarch64")]
        unsafe {
            match width {
                1 => {
                    asm!("ldrb {value:w}, [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                2 => {
                    asm!("ldrh {value:w}, [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                4 => {
                    asm!("ldr {value:w}, [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                _ => {
                    asm!("ldr {value:x}, [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
            }
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            match width {
                1 => {
                    asm!("movzx {value:e}, byte ptr [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                2 => {
                    asm!("movzx {value:e}, word ptr [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                4 => {
                    asm!("mov {value:e}, dword ptr [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                _ => {
                    asm!("mov {value}, qword ptr [{pointer}]", value = out(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
            }
        }
        value
    }

    #[inline]
    pub unsafe fn store(pointer: *mut u8, width: usize, value: u64) {
        #[cfg(target_arch = "aarch64")]
        unsafe {
            match width {
                1 => {
                    asm!("strb {value:w}, [{pointer}]", value = in(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                2 => {
                    asm!("strh {value:w}, [{pointer}]", value = in(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                4 => {
                    asm!("str {value:w}, [{pointer}]", value = in(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                _ => {
                    asm!("str {value:x}, [{pointer}]", value = in(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
            }
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            match width {
                1 => {
                    asm!("mov byte ptr [{pointer}], {value}", value = in(reg_byte) value as u8, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                2 => {
                    asm!("mov word ptr [{pointer}], {value:x}", value = in(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                4 => {
                    asm!("mov dword ptr [{pointer}], {value:e}", value = in(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
                _ => {
                    asm!("mov qword ptr [{pointer}], {value}", value = in(reg) value, pointer = in(reg) pointer, options(nostack, preserves_flags))
                }
            }
        }
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
mod guest_transfers {
    pub unsafe fn load(_: *const u8, _: usize) -> u64 {
        unreachable!("this host does not support concurrent guest RAM")
    }
    pub unsafe fn store(_: *mut u8, _: usize, _: u64) {
        unreachable!("this host does not support concurrent guest RAM")
    }
}

/// Load bytes from the live backing shared by native CPU workers. Aligned
/// scalar transfers retain their width. A bulk read is not a snapshot.
///
/// # Safety
/// The pointer must cover the given initialized RAM range and remain mapped
/// until the access completes.
pub unsafe fn read_shared(pointer: *const u8, out: &mut [u8]) {
    let width = out.len();
    if matches!(width, 1 | 2 | 4 | 8) && pointer.addr().is_multiple_of(width) {
        let value = unsafe { guest_transfers::load(pointer, width) };
        out.copy_from_slice(&value.to_le_bytes()[..width]);
    } else {
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = unsafe { guest_transfers::load(pointer.add(index), 1) } as u8;
        }
    }
}

/// Compare-and-swap an aligned 1/2/4/8-byte guest value in shared RAM.
///
/// # Safety
/// The pointer must be aligned to `width` and cover writable RAM, as for
/// [write_shared].
pub unsafe fn cas_shared(pointer: *mut u8, width: usize, expected: u64, new: u64) -> bool {
    use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering::SeqCst};
    unsafe {
        match width {
            1 => AtomicU8::from_ptr(pointer)
                .compare_exchange(expected as u8, new as u8, SeqCst, SeqCst)
                .is_ok(),
            2 => AtomicU16::from_ptr(pointer.cast())
                .compare_exchange(expected as u16, new as u16, SeqCst, SeqCst)
                .is_ok(),
            4 => AtomicU32::from_ptr(pointer.cast())
                .compare_exchange(expected as u32, new as u32, SeqCst, SeqCst)
                .is_ok(),
            _ => AtomicU64::from_ptr(pointer.cast())
                .compare_exchange(expected, new, SeqCst, SeqCst)
                .is_ok(),
        }
    }
}

/// Write a guest transfer directly to its shared backing.
///
/// # Safety
/// The pointer must cover writable RAM and satisfy the same lifetime and
/// access requirements as [read_shared].
pub unsafe fn write_shared(pointer: *mut u8, bytes: &[u8]) {
    let width = bytes.len();
    if matches!(width, 1 | 2 | 4 | 8) && pointer.addr().is_multiple_of(width) {
        let mut value = [0; 8];
        value[..width].copy_from_slice(bytes);
        unsafe { guest_transfers::store(pointer, width, u64::from_le_bytes(value)) };
    } else {
        for (index, &byte) in bytes.iter().enumerate() {
            unsafe { guest_transfers::store(pointer.add(index), 1, u64::from(byte)) };
        }
    }
}
