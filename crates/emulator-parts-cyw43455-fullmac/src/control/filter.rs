//! Ethernet destination filtering on a synthetic station. DHD sends a little-endian
//! multicast count, six bytes per address, then separate allmulti and PROMISC
//! words. The host decides whether to fall back to allmulti after an error.
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_linux.c#4200>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#581>

use serde::{Deserialize, Serialize};

pub const GET_PROMISC: u32 = 9;
pub const SET_PROMISC: u32 = 10;

// Model limit, not a claim about the hardware table. Fit the complete SET
// within DHD's 1518-byte CDC transfer including its header, name and count.
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_cdc.c#95>
const MAX_GROUPS: usize = (1518 - 16 - b"mcast_list\0".len() - 4) / 6;
const BROADCAST: [u8; 6] = [0xff; 6];

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    groups: Vec<[u8; 6]>,
    allmulti: bool,
    promiscuous: bool,
}

fn flag(bytes: &[u8]) -> Result<bool, String> {
    match bytes {
        [0, 0, 0, 0] => Ok(false),
        [1, 0, 0, 0] => Ok(true),
        _ => Err("expected a 32-bit receive filter boolean".into()),
    }
}

fn multicast(address: &[u8; 6]) -> bool {
    address[0] & 1 != 0 && *address != BROADCAST
}

fn list(bytes: &[u8]) -> Result<&[[u8; 6]], String> {
    let Some((count, rest)) = bytes.split_first_chunk::<4>() else {
        return Err("missing multicast count".into());
    };
    let (groups, trailing) = rest.as_chunks::<6>();
    if !trailing.is_empty()
        || groups.len() > MAX_GROUPS
        || u32::from_le_bytes(*count) != groups.len() as u32
        || !groups.iter().all(multicast)
    {
        return Err("invalid multicast list".into());
    }
    Ok(groups)
}

impl Filter {
    pub fn validate(&self) -> Result<(), String> {
        if self.groups.len() > MAX_GROUPS || !self.groups.iter().all(multicast) {
            return Err("invalid saved multicast list".into());
        }
        Ok(())
    }

    /// Only apply to Ethernet data, never to the control or event channels.
    pub fn accepts(&self, mac: [u8; 6], ethernet: &[u8]) -> bool {
        if !(14..=1514).contains(&ethernet.len()) {
            return false;
        }
        let destination: &[u8; 6] = ethernet.first_chunk().unwrap();
        self.promiscuous
            || *destination == mac
            || *destination == BROADCAST
            || (multicast(destination) && (self.allmulti || self.groups.contains(destination)))
    }

    pub fn promisc(&self) -> [u8; 4] {
        u32::from(self.promiscuous).to_le_bytes()
    }

    pub fn set_promisc(&mut self, input: &[u8]) -> Result<(), String> {
        self.promiscuous = flag(input)?;
        Ok(())
    }

    pub fn set(&mut self, name: &[u8], input: &[u8]) -> Result<(), String> {
        match name {
            b"allmulti" => self.allmulti = flag(input)?,
            // DHD can accumulate duplicate groups across interfaces. Retain
            // their order and multiplicity for readback.
            b"mcast_list" => self.groups = list(input)?.to_vec(),
            _ => return Err("unknown receive filter iovar".into()),
        }
        Ok(())
    }

    /// GET has no selector. Bytes after the name are shared output space.
    pub fn get(&self, name: &[u8], _input: &[u8]) -> Result<Vec<u8>, String> {
        match name {
            b"allmulti" => Ok(u32::from(self.allmulti).to_le_bytes().to_vec()),
            b"mcast_list" => {
                self.validate()?;
                let mut out = (self.groups.len() as u32).to_le_bytes().to_vec();
                out.extend_from_slice(self.groups.as_flattened());
                Ok(out)
            }
            _ => Err("unknown receive filter iovar".into()),
        }
    }
}

/// Saved GET_VAR replies have no iovar name. Short-buffer errors contain
/// only the required length. A successful reply must also match its count.
pub fn valid_reply(length: usize, data: Option<&[u8]>) -> bool {
    match data {
        Some(bytes) => bytes.len() == length && (flag(bytes).is_ok() || list(bytes).is_ok()),
        None => (4..=4 + 6 * MAX_GROUPS).contains(&length) && (length - 4).is_multiple_of(6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const OTHER: [u8; 6] = [2, 0, 0, 0, 0, 2];
    const IPV4: [u8; 6] = [1, 0, 0x5e, 0, 0, 0xfb];
    const IPV6: [u8; 6] = [0x33, 0x33, 0, 0, 0, 1];
    const ON: [u8; 4] = 1u32.to_le_bytes();

    fn groups(entries: &[[u8; 6]]) -> Vec<u8> {
        let mut out = (entries.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(entries.as_flattened());
        out
    }

    fn accepted(filter: &Filter) -> Vec<[u8; 6]> {
        [MAC, BROADCAST, IPV4, IPV6, OTHER]
            .into_iter()
            .filter(|dest| {
                let mut frame = [0; 14];
                frame[..6].copy_from_slice(dest);
                filter.accepts(MAC, &frame)
            })
            .collect()
    }

    #[test]
    fn mode_changes_preserve_explicit_membership() {
        let mut filter = Filter::default();
        assert_eq!(accepted(&filter), [MAC, BROADCAST]);
        filter.set(b"mcast_list", &groups(&[IPV6])).unwrap();
        assert_eq!(accepted(&filter), [MAC, BROADCAST, IPV6]);
        filter.set(b"allmulti", &ON).unwrap();
        assert_eq!(accepted(&filter), [MAC, BROADCAST, IPV4, IPV6]);
        filter.set_promisc(&ON).unwrap();
        assert_eq!(accepted(&filter), [MAC, BROADCAST, IPV4, IPV6, OTHER]);
        assert!(!filter.accepts(MAC, &[0; 13]));
        assert!(!filter.accepts(MAC, &[0; 1515]));
        filter.set(b"allmulti", &[0; 4]).unwrap();
        filter.set_promisc(&[0; 4]).unwrap();
        assert_eq!(accepted(&filter), [MAC, BROADCAST, IPV6]);
        filter.set(b"mcast_list", &[0; 4]).unwrap();
        assert_eq!(accepted(&filter), [MAC, BROADCAST]);
    }

    #[test]
    fn invalid_writes_never_change_readback() {
        let mut filter = Filter::default();
        let max = groups(&[IPV4; MAX_GROUPS]);
        filter.set(b"mcast_list", &max).unwrap();
        for bad in [
            vec![],
            vec![255; 4],
            groups(&[MAC]),
            groups(&[BROADCAST]),
            groups(&[IPV6; MAX_GROUPS + 1]),
            max[..max.len() - 1].to_vec(),
            [max.as_slice(), &IPV6].concat(),
        ] {
            assert!(filter.set(b"mcast_list", &bad).is_err());
            assert!(!valid_reply(bad.len(), Some(&bad)));
            assert_eq!(filter.get(b"mcast_list", &[]).unwrap(), max);
        }
        for bad in [&[1][..], &[2, 0, 0, 0], &[0, 0, 0, 1], &[1, 0, 0, 0, 0]] {
            assert!(filter.set_promisc(bad).is_err());
            assert!(filter.set(b"allmulti", bad).is_err());
        }
        assert_eq!(filter.promisc(), [0; 4]);
        assert_eq!(filter.get(b"allmulti", &[]).unwrap(), [0; 4]);
    }

    #[test]
    fn checkpoint_checks_values_counts_and_short_buffer_extents() {
        let mut filter = Filter::default();
        let wire = groups(&[IPV6, IPV4, IPV6]);
        filter.set(b"mcast_list", &wire).unwrap();
        let mut saved = serde_json::to_value(&filter).unwrap();
        let restored: Filter = serde_json::from_value(saved.clone()).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored.get(b"mcast_list", &[]).unwrap(), wire);
        for bad in [vec![OTHER], vec![BROADCAST], vec![IPV6; MAX_GROUPS + 1]] {
            saved["groups"] = serde_json::json!(bad);
            assert!(
                serde_json::from_value::<Filter>(saved.clone())
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
        for value in [ON.to_vec(), groups(&[]), wire, groups(&[IPV4; MAX_GROUPS])] {
            assert!(valid_reply(value.len(), Some(&value)));
            assert!(valid_reply(value.len(), None));
            assert!(!valid_reply(value.len() + 1, Some(&value)));
        }
        for invalid in [0, 3, 5, 4 + 6 * (MAX_GROUPS + 1), usize::MAX] {
            assert!(!valid_reply(invalid, None));
        }
    }
}
