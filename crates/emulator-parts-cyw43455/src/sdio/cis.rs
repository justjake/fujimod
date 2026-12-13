//! Read-only SDIO enumeration data for a virtual full-speed device.
//!
//! SDIO Simplified Specification 3.00, Tables 6-2, 6-4, 6-5, 11-1 and
//! 16-3 through 16-9. Compare the Linux 4.9.92
//! [register reads](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/core/sdio.c#L36-L151)
//! and [CIS decoder](https://github.com/gregkh/linux/blob/v4.9.92/drivers/mmc/core/sdio_cis.c#L71-L318).
//! The caller supplies identity, layout, supply, currents and timeouts.
//! The profile describes emulated capabilities without assuming a physical CIS.

use super::LIMITS;
use std::collections::BTreeMap;

/// Per-function declarations for the standard-power profile.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Function {
    /// Minimum, average and peak operating current, in mA.
    pub operating_current_ma: [u8; 3],
    /// Host timeout in units of 10 ms. Zero indicates immediate readiness.
    pub enable_timeout_10ms: u16,
}

/// SDIO 2.00, 25 MHz, multi-block transfers and two vendor-defined functions.
/// No UHS, high speed, master power control, standby or code storage area.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FullSpeed {
    pub manufacturer: u16,
    pub product: u16,
    /// One 2.7–3.6 V OCR bit. Use this same value for CommandPort::new.
    pub voltage: u32,
    /// F0 addresses of the common, F1 and F2 tuple chains, respectively.
    pub cis_addresses: [u32; 3],
    /// F1 and F2, in order.
    pub functions: [Function; 2],
}

impl FullSpeed {
    /// Build the read-only input for Sdio::new or Sdio::unassociated.
    /// Mutable function registers and unimplemented addresses stay unmapped.
    pub fn read_only(&self) -> Result<BTreeMap<u32, u8>, String> {
        if !self.voltage.is_power_of_two() || self.voltage & 0x00ff_8000 == 0 {
            return Err("expected one standard-voltage SDIO OCR bit".into());
        }
        let mut peak_ma = 0u16;
        for function in self.functions {
            let [min, avg, max] = function.operating_current_ma;
            if min == 0 || min > avg || avg > max {
                return Err("invalid SDIO operating current range".into());
            }
            peak_ma += u16::from(max);
        }
        if peak_ma > 200 {
            return Err("combined SDIO peak exceeds standard power".into());
        }

        // SDIO revision 3 (2.00), CCCR format 2, physical layer 2.00.
        // Linux names format 2 SDIO_CCCR_REV_1_20 and reads both POWER and SPEED.
        let mut bytes = BTreeMap::from([
            (0, 0x32),
            (1, 2),
            (8, 2),
            (0x12, 0),
            (0x13, 0),
            (0x100, 0),
            (0x200, 0),
        ]);
        for (index, address) in self.cis_addresses.into_iter().enumerate() {
            let pointer = (index as u32) * 0x100 + 9;
            for (offset, &byte) in address.to_le_bytes()[..3].iter().enumerate() {
                bytes.insert(pointer + offset as u32, byte);
            }
            let chain = self.chain(index);
            if !(0x1000..0x18000).contains(&address) || address + chain.len() as u32 > 0x18000 {
                return Err("SDIO tuple chain outside CIS space".into());
            }
            for (offset, byte) in chain.into_iter().enumerate() {
                if bytes.insert(address + offset as u32, byte).is_some() {
                    return Err("overlapping SDIO tuple chains".into());
                }
            }
        }
        Ok(bytes)
    }

    fn chain(&self, index: usize) -> Vec<u8> {
        let mut data = vec![0x20, 4]; // MANFID
        data.extend(self.manufacturer.to_le_bytes());
        data.extend(self.product.to_le_bytes());
        data.extend([0x21, 2, 0x0c, 0]); // FUNCID, SDIO
        let block = (LIMITS[index] as u16).to_le_bytes();
        if index == 0 {
            data.extend([0x22, 4, 0, block[0], block[1], 0x32]); // common FUNCE
        } else {
            let function = self.functions[index - 1];
            // FUNCE type 1. Offsets are relative to the body after code/link.
            let mut body = [0u8; 42];
            body[0] = 1;
            body[12..14].copy_from_slice(&block);
            body[14..18].copy_from_slice(&self.voltage.to_le_bytes());
            body[18..21].copy_from_slice(&function.operating_current_ma);
            body[28..30].copy_from_slice(&function.enable_timeout_10ms.to_le_bytes());
            body[30] = function.operating_current_ma[1];
            body[32] = function.operating_current_ma[2];
            data.extend([0x22, body.len() as u8]);
            data.extend(body);
        }
        data.push(0xff);
        data
    }
}
