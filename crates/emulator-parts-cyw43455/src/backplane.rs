//! Bounded function 1 backplane RAM aperture with optional discovery and AI wrappers.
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
mod discovery;

use fujimod_emulator_devices::checkpoint::Checkpoint;
use serde::{Deserialize, Serialize};
use std::{fmt, ops::Range};

const WINDOW_LOW: u32 = 0x1000a;
const WINDOW_MID: u32 = 0x1000b;
const WINDOW_HIGH: u32 = 0x1000c;
const WINDOW_SIZE: usize = 0x8000;
/// Resource ceiling for this model, not a claim about installed chip RAM.
const MAX_RAM: usize = 16 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backplane {
    base: u32,
    window: u32,
    #[serde(default)]
    erom_base: Option<u32>,
    #[serde(default)]
    wrappers: discovery::wrapper::Wrappers,
    #[serde(default)]
    cr4_bank: u8,
    #[serde(default)]
    chip_control: u8,
    #[serde(default)]
    reset_on_res: bool,
    #[serde(default)]
    sdiod: discovery::HostRegisters,
    #[serde(default)]
    reset_vector: Option<u32>,
    #[serde(default)]
    shared_base: Option<u32>,
    #[serde(default)]
    image_started: bool,
    #[serde(with = "fujimod_emulator_devices::checkpoint::bytes")]
    ram: Vec<u8>,
}

impl fmt::Debug for Backplane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Backplane")
            .field("base", &self.base)
            .field("window", &self.window)
            .field("erom_base", &self.erom_base)
            .field("wrappers", &self.wrappers)
            .field("cr4_bank", &self.cr4_bank)
            .field("reset_on_res", &self.reset_on_res)
            .field("ram_bytes", &self.ram.len())
            .finish()
    }
}

impl Backplane {
    pub(crate) fn compatible(&self, other: &Self) -> Result<(), String> {
        if self.base != other.base
            || self.ram.len() != other.ram.len()
            || self.erom_base != other.erom_base
            || self.shared_base != other.shared_base
            || other.window & 0x7fff != 0
            || !other.valid_bank()
            || !other.valid_discovery_state()
        {
            return Err("backplane checkpoint configuration or window differs".into());
        }
        other.wrappers.validate(self.erom_base.is_some())
    }
    pub fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode("cyw43455-backplane-v1", self)
    }
    fn decode(&self, saved: &Checkpoint) -> Result<Self, String> {
        if !saved.children().is_empty() || !saved.blobs().is_empty() {
            return Err("unexpected backplane checkpoint attachments".into());
        }
        let other = saved.decode("cyw43455-backplane-v1")?;
        self.compatible(&other)?;
        Ok(other)
    }
    pub fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.decode(saved).map(drop)
    }
    pub fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        *self = self.decode(saved)?;
        Ok(())
    }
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
            erom_base: None,
            wrappers: Default::default(),
            cr4_bank: 0,
            chip_control: 0,
            reset_on_res: false,
            sdiod: Default::default(),
            reset_vector: None,
            shared_base: None,
            image_started: false,
            ram,
        })
    }

    /// Reads a window register byte, a discovery or wrapper word or an incrementing RAM transfer.
    /// A rejected request leaves the destination unchanged.
    pub fn read(&self, address: u32, out: &mut [u8]) -> Result<(), String> {
        if let Some(shift) = register_shift(address) {
            if out.len() != 1 {
                return Err("window registers require one-byte access".into());
            }
            out[0] = (self.window >> shift) as u8;
            return Ok(());
        }
        if out.len() == 4
            && let Some(absolute) = self.word_address(address)
            && let Some(word) = self.discovery_word(absolute)
        {
            out.copy_from_slice(&word.to_le_bytes());
            return Ok(());
        }
        let range = self.range(address, out.len())?;
        out.copy_from_slice(&self.ram[range]);
        Ok(())
    }

    /// Writes a window byte, an AI wrapper word or an incrementing RAM transfer.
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
        if let Ok(word) = <[u8; 4]>::try_from(bytes)
            && let Some(absolute) = self.word_address(address)
            && self.write_discovery(absolute, u32::from_le_bytes(word))?
        {
            return Ok(());
        }
        let range = self.range(address, bytes.len())?;
        if let Some(page) = self.shared_base {
            let offset = (page - self.base) as usize;
            if range.start < offset + 4096 && offset < range.end {
                return Err("host download overlaps the virtual FullMAC shared page".into());
            }
            if range.start == 0 && bytes.len() >= 4 {
                self.image_started = true;
            }
        }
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
            return Err(format!(
                "unmapped backplane transfer at {start:#010x} ({len} bytes, window {:#010x}, F1 {address:#x})",
                self.window
            ));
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
    fn checkpoint_preserves_ram_and_rejects_invalid_window() {
        let mut b = Backplane::new(0x8000, 32).unwrap();
        select(&mut b, 0x8000);
        b.write(0x8003, &[7, 8]).unwrap();
        let saved = b.checkpoint().unwrap();
        let mut restored = Backplane::new(0x8000, 32).unwrap();
        restored.restore_checkpoint(&saved).unwrap();
        assert_eq!(restored, b);
        let mut invalid = b.clone();
        invalid.window |= 1;
        let bad = Checkpoint::encode("cyw43455-backplane-v1", &invalid).unwrap();
        assert!(restored.restore_checkpoint(&bad).is_err());
        assert_eq!(restored, b);
        assert!(
            Backplane::new(0x8000, 31)
                .unwrap()
                .restore_checkpoint(&saved)
                .is_err()
        );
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
    fn rejected_sdio_word_reports_the_selected_window_and_absolute_address() {
        let mut b = Backplane::new(0x198000, 0x1000).unwrap();
        let mut out = [0xaa; 4];
        for (window, absolute) in [(0x18000000, "0x1800002c"), (0x18108000, "0x1810802c")] {
            select(&mut b, window);
            let error = b.read(0x802c, &mut out).unwrap_err();
            assert!(error.contains(absolute));
            assert!(error.contains("F1 0x802c"));
            assert_eq!(out, [0xaa; 4]);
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
