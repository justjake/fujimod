//! Packed vndr_ie batches. DHD concatenates individual deletes and adds.
//! [Layout](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl.h#7895),
//! [encoder](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfgp2p.c#1196),
//! [limits](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfgp2p.h#62)
//! and [batch construction](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#21594).

use serde::{Deserialize, Serialize};

const FRAMES: [u32; 4] = [1, 2, 4, 8]; // Beacon, probe, association and authentication responses.
const MAX_COUNT: usize = 10;
const MAX_BYTES: usize = 1400;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    flags: u32,
    ie: Vec<u8>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VendorIes {
    entries: Vec<Entry>,
}

impl VendorIes {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.entries.len() > FRAMES.len() * MAX_COUNT {
            return Err("too many vendor elements".into());
        }
        for entry in &self.entries {
            // DHD excludes WPA/WME elements here (wl_cfg80211.c:21323).
            // A vendor payload includes an OUI and at least one type byte.
            if !(1..=15).contains(&entry.flags)
                || !matches!(entry.ie.as_slice(), [221, len, _, _, _, _, ..]
                    if usize::from(*len) + 2 == entry.ie.len())
                || matches!(entry.ie.as_slice(), [_, _, 0, 0x50, 0xf2, 1 | 2, ..])
            {
                return Err("invalid vendor element or frame mask".into());
            }
        }
        for flag in FRAMES {
            let mut size = 0;
            for (index, ie) in self.selected(flag).enumerate() {
                size += ie.len();
                if index >= MAX_COUNT || size > MAX_BYTES {
                    return Err("vendor elements exceed frame limit".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn set(&mut self, mut input: &[u8]) -> Result<(), String> {
        if !(1..=2048).contains(&input.len()) {
            return Err("invalid vendor command size".into());
        }
        let mut next = self.clone();
        while !input.is_empty() {
            let (header, rest) = input
                .split_first_chunk::<8>()
                .ok_or("short vendor command")?;
            let add = match &header[..4] {
                b"add\0" => true,
                b"del\0" => false,
                _ => return Err("unknown vendor command".into()),
            };
            let count = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
            if !(1..=FRAMES.len() * MAX_COUNT).contains(&count) {
                return Err("invalid vendor element count".into());
            }
            input = rest;
            for _ in 0..count {
                let (mask, body) = input.split_first_chunk::<4>().ok_or("short vendor mask")?;
                let flags = u32::from_le_bytes(*mask);
                let size = 2 + usize::from(*body.get(1).ok_or("short vendor element")?);
                let (ie, rest) = body
                    .split_at_checked(size)
                    .ok_or("truncated vendor element")?;
                if add {
                    next.entries.push(Entry {
                        flags,
                        ie: ie.to_vec(),
                    });
                    next.validate()?;
                } else {
                    let index = next
                        .entries
                        .iter()
                        .position(|entry| entry.flags == flags && entry.ie == ie)
                        .ok_or("vendor element not installed")?;
                    next.entries.remove(index);
                }
                input = rest;
            }
        }
        *self = next;
        Ok(())
    }

    fn selected(&self, flag: u32) -> impl Iterator<Item = &[u8]> {
        self.entries
            .iter()
            .filter(move |entry| entry.flags & flag != 0)
            .map(|entry| entry.ie.as_slice())
    }

    pub(super) fn append(&self, flag: u32, frame: &mut Vec<u8>) {
        for ie in self.selected(flag) {
            frame.extend_from_slice(ie);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &[u8] = &[221, 4, 0, 0x50, 0xf2, 4];
    const B: &[u8] = &[221, 5, 0x50, 0x6f, 0x9a, 9, 7];

    fn command(op: &[u8; 4], entries: &[(u32, &[u8])]) -> Vec<u8> {
        let mut bytes = op.to_vec();
        bytes.extend((entries.len() as u32).to_le_bytes());
        for (flags, ie) in entries {
            bytes.extend(flags.to_le_bytes());
            bytes.extend(*ie);
        }
        bytes
    }

    fn output(ies: &VendorIes, flag: u32) -> Vec<u8> {
        let mut out = vec![];
        ies.append(flag, &mut out);
        out
    }

    #[test]
    fn packed_entries_and_concatenated_commands_preserve_order() {
        let mut ies = VendorIes::default();
        ies.set(&command(b"add\0", &[(3, A), (1, B), (12, A)]))
            .unwrap();
        assert_eq!(output(&ies, 1), [A, B].concat());
        for flag in [2, 4, 8] {
            assert_eq!(output(&ies, flag), A);
        }
        ies.set(&[command(b"del\0", &[(3, A)]), command(b"add\0", &[(2, B)])].concat())
            .unwrap();
        assert_eq!(output(&ies, 1), B);
        assert_eq!(output(&ies, 2), B);
        assert_eq!(output(&ies, 4), A);
        let mut saved = serde_json::to_value(&ies).unwrap();
        saved["entries"][0]["ie"][1] = serde_json::json!(255);
        assert!(
            serde_json::from_value::<VendorIes>(saved)
                .unwrap()
                .validate()
                .is_err()
        );
    }

    #[test]
    fn malformed_replacements_and_overflow_are_atomic() {
        let mut ies = VendorIes::default();
        ies.set(&command(b"add\0", &[(1, A)])).unwrap();
        let delete = command(b"del\0", &[(1, A)]);
        let add = command(b"add\0", &[(1, B)]);
        for n in 1..add.len() {
            assert!(ies.set(&[&delete[..], &add[..n]].concat()).is_err());
        }
        for bad in [
            command(b"del\0", &[(2, A)]),
            command(b"add\0", &[]),
            command(b"add\0", &[(0, A)]),
            command(b"add\0", &[(16, A)]),
            command(b"add\0", &[(1, &[48, 4, 0, 0, 0, 0])]),
            command(b"add\0", &[(1, &[221, 3, 1, 2, 3])]),
            command(b"add\0", &[(1, &[221, 4, 0, 0x50, 0xf2, 1])]),
            command(b"add\0", &[(1, B); 11]),
        ] {
            assert!(ies.set(&[delete.clone(), bad].concat()).is_err());
            assert_eq!(output(&ies, 1), A);
        }
        let mut large = [0; 257];
        large[..2].copy_from_slice(&[221, 255]);
        assert!(ies.set(&command(b"add\0", &[(1, &large[..]); 6])).is_err());
        assert_eq!(output(&ies, 1), A);
    }
}
