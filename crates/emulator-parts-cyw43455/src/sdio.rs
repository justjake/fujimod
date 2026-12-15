//! SDIO command arguments at the selected-device boundary.
//!
//! [CYW43455 §9.1](https://www.infineon.com/assets/row/public/documents/30/49/infineon-cyw43455-datasheet-en.pdf#page=43)
//! specifies the three function limits. See also the
//! [CCCR and FBR registers](https://github.com/torvalds/linux/blob/v6.18/include/linux/mmc/sdio.h)
//! and [WLAN FIFO transfers](https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L511-L626).
//!
//! Call at the host transfer deadline. The host owns selection, SDIO response
//! framing and DMA. Configuration bytes outside the modeled registers require
//! explicit input. Function enable is immediate in this running-device model.

use crate::{backplane::Backplane, station::Station};
use std::collections::BTreeMap;

const MASK: u32 = 0x1ffff;
const LIMITS: [usize; 3] = [32, 64, 512];

fn block_register(address: u32) -> Option<(usize, usize)> {
    match address {
        0x10 | 0x11 | 0x110 | 0x111 | 0x210 | 0x211 => {
            Some(((address >> 8) as usize, (address & 1) as usize))
        }
        _ => None,
    }
}

pub struct Sdio {
    backplane: Backplane,
    station: Station,
    fifo_address: u32,
    read_only: BTreeMap<u32, u8>,
    enabled: u8,
    interrupts: u8,
    width: u8,
    block: [[u8; 2]; 3],
}

impl Sdio {
    /// The caller declares the F2 FIFO address and read-only F0 bytes,
    /// including any card information structure (CIS) tuples to expose.
    pub fn new(
        backplane: Backplane,
        station: Station,
        fifo_address: u32,
        read_only: BTreeMap<u32, u8>,
    ) -> Result<Self, String> {
        if fifo_address > MASK
            || read_only
                .keys()
                .any(|&a| a > MASK || matches!(a, 2..=7) || block_register(a).is_some())
        {
            return Err("invalid FIFO address or overlapping F0 registers".into());
        }
        Ok(Self {
            backplane,
            station,
            fifo_address,
            read_only,
            enabled: 0,
            interrupts: 0,
            width: 0,
            block: [[0; 2]; 3],
        })
    }

    fn pending(&self) -> u8 {
        // F2 owns the FIFO, while the in-band WLAN handler runs on F1.
        // https://github.com/torvalds/linux/blob/v6.18/drivers/net/wireless/broadcom/brcm80211/brcmfmac/bcmsdh.c#L76-L160
        if self.enabled & 6 == 6 && self.station.pending() {
            2
        } else {
            0
        }
    }

    /// In-band SDIO interrupt. Out-of-band GPIO routing belongs to the board.
    pub fn irq(&self) -> bool {
        self.interrupts & 1 != 0 && self.interrupts & self.pending() != 0
    }

    pub fn dropped(&self) -> u64 {
        self.station.dropped()
    }

    pub fn poll(&mut self, now_ms: u64) -> Result<(), String> {
        self.station.poll(now_ms)
    }

    pub fn next_poll_ms(&self) -> Option<u64> {
        self.station.next_poll_ms()
    }

    fn common(&self, address: u32) -> Result<u8, String> {
        if let Some((n, i)) = block_register(address) {
            return Ok(self.block[n][i]);
        }
        match address {
            2 | 3 => Ok(self.enabled),
            4 => Ok(self.interrupts),
            5 => Ok(self.pending()),
            7 => Ok(self.width),
            _ => self
                .read_only
                .get(&address)
                .copied()
                .ok_or_else(|| format!("unmodeled F0 read {address:#x}")),
        }
    }

    fn configure(&mut self, address: u32, value: u8) -> Result<(), String> {
        if let Some((n, i)) = block_register(address) {
            // The host may write either byte first. Check the combined value
            // when CMD53 actually uses it, including during reconfiguration.
            self.block[n][i] = value;
            return Ok(());
        }
        match address {
            2 if value & !6 == 0 => self.enabled = value,
            4 if value & !7 == 0 => self.interrupts = value,
            7 if matches!(value, 0 | 2) => self.width = value,
            _ => return Err(format!("unmodeled F0 write {address:#x}")),
        }
        Ok(())
    }

    /// CMD52, returning the low byte of R5. Read-after-write is explicit.
    pub fn direct(&mut self, arg: u32) -> Result<u8, String> {
        let write = arg >> 31 != 0;
        let raw = arg & (1 << 27) != 0;
        let function = (arg >> 28) & 7;
        let address = (arg >> 9) & MASK;
        let byte = arg as u8;
        if arg & ((1 << 26) | (1 << 8)) != 0 || (!write && (raw || byte != 0)) {
            return Err("invalid CMD52 argument".into());
        }
        match function {
            0 => {
                if write {
                    self.configure(address, byte)?;
                }
                if !write || raw {
                    self.common(address)
                } else {
                    Ok(byte)
                }
            }
            1 if self.enabled & 2 != 0 => {
                if write {
                    self.backplane.write(address, &[byte])?;
                    if !raw {
                        return Ok(byte);
                    }
                }
                let mut result = [0];
                self.backplane.read(address, &mut result)?;
                Ok(result[0])
            }
            _ => Err("disabled or unsupported CMD52 function".into()),
        }
    }

    /// CMD53, with the exact byte extent transferred by the SDIO host.
    /// Reject a bad transfer before touching RAM, the FIFO or the caller buffer.
    pub fn extended(&mut self, arg: u32, bytes: &mut [u8], now_ms: u64) -> Result<(), String> {
        let write = arg >> 31 != 0;
        let function = ((arg >> 28) & 7) as usize;
        let blocks = arg & (1 << 27) != 0;
        let increment = arg & (1 << 26) != 0;
        let address = (arg >> 9) & MASK;
        let count = (arg & 511) as usize;
        let Some(&limit) = LIMITS.get(function) else {
            return Err("unsupported CMD53 function".into());
        };
        if function != 0 && self.enabled & (1 << function) == 0 {
            return Err("disabled CMD53 function".into());
        }
        let size = if blocks {
            let block_size = usize::from(u16::from_le_bytes(self.block[function]));
            if count == 0 || !(1..=limit).contains(&block_size) {
                return Err("unsupported CMD53 block size or infinite transfer".into());
            }
            count * block_size
        } else {
            let size = if count == 0 { 512 } else { count };
            if size > limit {
                return Err("CMD53 byte count exceeds function limit".into());
            }
            size
        };
        if size != bytes.len() {
            return Err("CMD53 host length mismatch".into());
        }
        match (function, increment, write) {
            (0, true, false) => {
                let data = (address..address + size as u32)
                    .map(|a| self.common(a))
                    .collect::<Result<Vec<_>, _>>()?;
                bytes.copy_from_slice(&data);
                Ok(())
            }
            (1, true, true) => self.backplane.write(address, bytes),
            (1, true, false) => self.backplane.read(address, bytes),
            (2, false, true) if address == self.fifo_address => self.station.write(bytes, now_ms),
            (2, false, false) if address == self.fifo_address => self.station.read(bytes),
            _ => Err("unsupported CMD53 direction, address or addressing mode".into()),
        }
    }
}
