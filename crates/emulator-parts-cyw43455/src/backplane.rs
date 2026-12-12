//! Bounded function 1 backplane RAM aperture, without startup or chip registers.
//!
//! Independently implemented protocol facts from Linux v6.18:
//! <https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/sdio.h#L74-L128>
//! <https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L231-L280>
//! <https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L670-L739>
//!
//! Addresses passed here are SDIO function 1 addresses. Each RAM operation is
//! one incrementing transfer confined to the selected 32 KiB window. The caller
//! must explicitly program another window before crossing that boundary.
//! Linux uses the 0x8000 access flag for arbitrary byte-count RAM transfers, so
//! it does not imply four-byte alignment in this byte-transfer API. Both flagged
//! and unflagged aperture addresses select the same declared RAM bytes.
use std::{fmt, ops::Range};

const WINDOW_LOW: u32 = 0x1000a;
const WINDOW_MID: u32 = 0x1000b;
const WINDOW_HIGH: u32 = 0x1000c;
const WINDOW_SIZE: usize = 0x8000;
/// Resource ceiling for this model, not a claim about installed chip RAM.
const MAX_RAM: usize = 16 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
pub struct Backplane {
    base: u32,
    window: u32,
    ram: Vec<u8>,
}

impl fmt::Debug for Backplane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Backplane")
            .field("base", &self.base)
            .field("window", &self.window)
            .field("ram_bytes", &self.ram.len())
            .finish()
    }
}

impl Backplane {
    /// Declares zero-initialized RAM only. No MMIO registers are synthesized.
    /// The nonempty region may end exactly at the end of the u32 address space.
    pub fn new(base: u32, size: usize) -> Result<Self, String> {
        if size == 0 || size > MAX_RAM || u64::from(base) + size as u64 > 1u64 << 32 {
            return Err("invalid backplane RAM region".into());
        }
        let mut ram = Vec::new();
        ram.try_reserve_exact(size)
            .map_err(|_| "backplane RAM allocation failed".to_string())?;
        ram.resize(size, 0);
        Ok(Self {
            base,
            window: 0,
            ram,
        })
    }

    /// Reads one window register byte or one incrementing RAM transfer.
    /// A rejected request leaves the destination unchanged.
    pub fn read(&self, address: u32, out: &mut [u8]) -> Result<(), String> {
        if let Some(shift) = register_shift(address) {
            if out.len() != 1 {
                return Err("window registers require one-byte access".into());
            }
            out[0] = (self.window >> shift) as u8;
            return Ok(());
        }
        let range = self.range(address, out.len())?;
        out.copy_from_slice(&self.ram[range]);
        Ok(())
    }

    /// Writes one window register byte or one incrementing RAM transfer.
    /// All bounds and register values are checked before any state changes.
    pub fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), String> {
        if let Some(shift) = register_shift(address) {
            if bytes.len() != 1 {
                return Err("window registers require one-byte access".into());
            }
            if address == WINDOW_LOW && bytes[0] & 0x7f != 0 {
                return Err("unsupported backplane window low reserved bits".into());
            }
            self.window = (self.window & !(0xff << shift)) | (u32::from(bytes[0]) << shift);
            return Ok(());
        }
        let range = self.range(address, bytes.len())?;
        self.ram[range].copy_from_slice(bytes);
        Ok(())
    }

    fn range(&self, address: u32, len: usize) -> Result<Range<usize>, String> {
        if address > 0xffff {
            return Err("unsupported function 1 register".into());
        }
        let offset = (address & 0x7fff) as usize;
        if len == 0 || len > WINDOW_SIZE - offset {
            return Err("empty or window-crossing backplane transfer".into());
        }
        let start = u64::from(self.window) + offset as u64;
        let end = start + len as u64;
        let region_start = u64::from(self.base);
        let region_end = region_start + self.ram.len() as u64;
        if start < region_start || end > region_end {
            return Err("backplane transfer outside declared RAM".into());
        }
        let start = (start - region_start) as usize;
        Ok(start..start + len)
    }
}

fn register_shift(address: u32) -> Option<u32> {
    match address {
        WINDOW_LOW => Some(8),
        WINDOW_MID => Some(16),
        WINDOW_HIGH => Some(24),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select(b: &mut Backplane, address: u32) {
        let window = address & 0xffff8000;
        for (register, shift) in [(WINDOW_LOW, 8), (WINDOW_MID, 16), (WINDOW_HIGH, 24)] {
            let byte = (window >> shift) as u8;
            b.write(register, &[byte]).unwrap();
            let mut result = [0];
            b.read(register, &mut result).unwrap();
            assert_eq!(result, [byte]);
        }
    }

    #[test]
    fn window_bytes_and_flag_alias_preserve_ram() {
        let mut b = Backplane::new(0x12348000, 0x10000).unwrap();
        select(&mut b, 0x12348000);
        b.write(0x8001, &[1, 2, 3]).unwrap();
        let mut data = [0; 3];
        b.read(1, &mut data).unwrap();
        assert_eq!(data, [1, 2, 3]);
        select(&mut b, 0x12350000);
        b.read(0x8001, &mut data).unwrap();
        assert_eq!(data, [0; 3]);
        b.write(1, &[4, 5, 6]).unwrap();
        select(&mut b, 0x12348000);
        b.read(1, &mut data).unwrap();
        assert_eq!(data, [1, 2, 3]);
    }

    #[test]
    fn rejected_writes_are_atomic() {
        let mut b = Backplane::new(0x8000, 0x8000).unwrap();
        select(&mut b, 0x8000);
        for (address, data) in [
            (WINDOW_LOW, vec![1]),
            (WINDOW_MID, vec![1, 2]),
            (0x1000d, vec![0]),
            (0x20000, vec![0]),
            (0xffff, vec![1, 2]),
            (0, vec![]),
        ] {
            let before = b.clone();
            assert!(b.write(address, &data).is_err());
            assert_eq!(b, before);
        }
        select(&mut b, 0);
        let before = b.clone();
        assert!(b.write(0, &[1]).is_err());
        assert_eq!(b, before);
    }

    #[test]
    fn read_failures_preserve_output() {
        let b = Backplane::new(0, 16).unwrap();
        for address in [15, 0xffff, 0x1000d, WINDOW_LOW] {
            let mut out = [0xaa; 2];
            assert!(b.read(address, &mut out).is_err());
            assert_eq!(out, [0xaa; 2]);
        }
    }

    #[test]
    fn explicit_region_and_window_boundaries() {
        assert!(Backplane::new(0, 0).is_err());
        assert!(Backplane::new(0, MAX_RAM + 1).is_err());
        assert!(Backplane::new(u32::MAX, 2).is_err());
        let mut b = Backplane::new(u32::MAX, 1).unwrap();
        select(&mut b, u32::MAX);
        b.write(0xffff, &[9]).unwrap();
        let mut out = [0];
        b.read(0x7fff, &mut out).unwrap();
        assert_eq!(out, [9]);
        assert!(b.write(0xfffe, &[1]).is_err());
        let mut b = Backplane::new(0, 0x10000).unwrap();
        assert!(b.write(0x7fff, &[1, 2]).is_err());
        b.write(0x7fff, &[1]).unwrap();
        select(&mut b, 0x8000);
        b.write(0x8000, &[2]).unwrap();
        b.read(0, &mut out).unwrap();
        assert_eq!(out, [2]);
    }
}
