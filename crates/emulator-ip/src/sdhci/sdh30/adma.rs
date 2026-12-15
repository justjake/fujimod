//! SDHCI v3 ADMA2, 32-bit address mode.
//! Linux 4.9.92 drivers/mmc/host/sdhci.h (descriptor layout) and
//! sdhci.c (sdhci_adma_table_pre) use a final NOP or END on the last
//! transfer. Validate the chain at the DMA deadline before consuming a FIFO.
use fujimod_emulator_devices::Cx;
use std::collections::BTreeSet;

/// Bounded work per command. Linux uses up to two descriptors per segment
/// plus an optional terminator. Leave space for links and additional NOPs.
const LIMIT: usize = 1024;

pub(super) struct Segment {
    pub address: u64,
    pub range: std::ops::Range<usize>,
}

pub(super) fn decode(cx: &Cx<'_>, mut at: u32, expected: usize) -> Result<Vec<Segment>, String> {
    let mut seen = BTreeSet::new();
    let mut segments = Vec::new();
    let mut total = 0;
    for _ in 0..LIMIT {
        if at & 3 != 0 || at > u32::MAX - 7 || !seen.insert(at) {
            return Err("misaligned, wrapping or cyclic ADMA2 table".into());
        }
        let mut bytes = [0; 8];
        cx.ram_read(u64::from(at), &mut bytes)?;
        let flags = u16::from_le_bytes([bytes[0], bytes[1]]);
        let length = u16::from_le_bytes([bytes[2], bytes[3]]);
        let address = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let last = flags & 2 != 0;
        match flags & !2 {
            0x01 => {} // valid NOP
            0x21 => {
                let len = if length == 0 {
                    65536
                } else {
                    usize::from(length)
                };
                if address & 3 != 0
                    || address.checked_add((len - 1) as u32).is_none()
                    || len > expected - total
                {
                    return Err("invalid ADMA2 data range or excess length".into());
                }
                segments.push(Segment {
                    address: address.into(),
                    range: total..total + len,
                });
                total += len;
            }
            0x31 if !last => {
                at = address;
                continue;
            }
            _ => {
                return Err(format!(
                    "unsupported or invalid ADMA2 descriptor {flags:#06x}"
                ));
            }
        }
        if last {
            if total != expected {
                return Err("ADMA2 chain shorter than transfer".into());
            }
            return Ok(segments);
        }
        at = at
            .checked_add(8)
            .ok_or("ADMA2 descriptor address overflow")?;
    }
    Err("ADMA2 descriptor limit exceeded".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    fn chain(flags: u16, length: u16, address: u32, bytes: usize) -> Result<Vec<Segment>, String> {
        let mut bus = RecordingHost::default();
        bus.ram.extend(flags.to_le_bytes());
        bus.ram.extend(length.to_le_bytes());
        bus.ram.extend(address.to_le_bytes());
        decode(&Cx::new(&mut bus, 0, 0, 0), 0, bytes)
    }

    #[test]
    fn zero_length_transfer_encodes_64_kib() {
        let result = chain(0x23, 0, 0xffff0000, 65536).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].address, 0xffff0000);
        assert_eq!(result[0].range, 0..65536);
    }

    #[test]
    fn refuse_bad_geometry_cycles_and_unimplemented_attributes() {
        for (flags, length, address) in [
            (0x23, 3, 0),
            (0x23, 5, 0),
            (0x23, 4, 2),
            (0x23, 0, 0xffff0004),
            (0x31, 0, 0),
            (0x31, 0, 6),
            (0x31, 0, 0xffff_fffc),
            (0x22, 4, 0),
            (0x27, 4, 0),
            (0x13, 4, 0),
            (0x21, 4, 0),
        ] {
            assert!(chain(flags, length, address, 4).is_err());
        }
    }
}
