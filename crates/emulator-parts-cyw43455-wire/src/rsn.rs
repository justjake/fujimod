//! IEEE 802.11 RSN information element (ID 48), restricted to an explicit
//! single CCMP-128 group/pairwise cipher and PSK AKM. No key material,
//! four-way handshake, protected management frames or association state.
//!
//! [Linux selectors](https://github.com/torvalds/linux/blob/v6.12/include/linux/ieee80211.h#L4284-L4298),
//! [DHD RSN reader](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#9883),
//! [AP writer](https://android.googlesource.com/platform/external/wpa_supplicant_8/+/refs/tags/android-14.0.0_r1/src/ap/wpa_auth_ie.c#121),
//! [station writer](https://android.googlesource.com/platform/external/wpa_supplicant_8/+/refs/tags/android-14.0.0_r1/src/rsn_supp/wpa_ie.c#125)
//! and [capability bits](https://android.googlesource.com/platform/external/wpa_supplicant_8/+/refs/tags/android-14.0.0_r1/src/common/wpa_common.h#167).

const ID: u8 = 48;
const CCMP: [u8; 4] = [0, 15, 172, 4];
const PSK: [u8; 4] = [0, 15, 172, 2];
const BIP_CMAC: [u8; 4] = [0, 15, 172, 6];
const REPLAY_COUNTERS: u16 = 0x3c;
const MFPR: u16 = 1 << 6;
const MFPC: u16 = 1 << 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    WrongElement,
    InvalidLength,
    UnsupportedVersion,
    UnsupportedGroupCipher,
    UnsupportedPairwiseCipher,
    UnsupportedAkm,
    UnsupportedCapabilities,
    UnsupportedPmkids,
    UnsupportedManagementCipher,
    ManagementProtectionRequired,
}

/// Preserve the presence of optional fields when re-encoding an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tail {
    Absent,
    Capabilities,
    EmptyPmkids,
    BipCmac,
}

/// A validated AP advertisement or station association request element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rsn {
    capabilities: u16,
    tail: Tail,
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], Error> {
    let (value, rest) = bytes.split_first_chunk().ok_or(Error::InvalidLength)?;
    *bytes = rest;
    Ok(*value)
}

fn suite(bytes: &mut &[u8], expected: [u8; 4], unsupported: Error) -> Result<(), Error> {
    let count = usize::from(u16::from_le_bytes(take(bytes)?));
    if count == 0 || count > bytes.len() / 4 {
        return Err(Error::InvalidLength);
    }
    if count != 1 || take::<4>(bytes)? != expected {
        return Err(unsupported);
    }
    Ok(())
}

impl Rsn {
    /// Local WPA2-Personal profile with no optional capabilities.
    pub fn psk_ccmp() -> Self {
        Self {
            capabilities: 0,
            tail: Tail::Capabilities,
        }
    }

    /// Consume one complete element including ID and length. Do not search
    /// arbitrary frames for selectors or silently choose from mixed suites.
    pub fn decode(mut bytes: &[u8]) -> Result<Self, Error> {
        let [id, len] = take(&mut bytes)?;
        if id != ID {
            return Err(Error::WrongElement);
        }
        if usize::from(len) != bytes.len() {
            return Err(Error::InvalidLength);
        }
        if u16::from_le_bytes(take(&mut bytes)?) != 1 {
            return Err(Error::UnsupportedVersion);
        }
        if take::<4>(&mut bytes)? != CCMP {
            return Err(Error::UnsupportedGroupCipher);
        }
        suite(&mut bytes, CCMP, Error::UnsupportedPairwiseCipher)?;
        suite(&mut bytes, PSK, Error::UnsupportedAkm)?;
        if bytes.is_empty() {
            return Ok(Self {
                capabilities: 0,
                tail: Tail::Absent,
            });
        }
        let capabilities = u16::from_le_bytes(take(&mut bytes)?);
        if capabilities & MFPR != 0 {
            return Err(Error::ManagementProtectionRequired);
        }
        if capabilities & !(REPLAY_COUNTERS | MFPC) != 0 {
            return Err(Error::UnsupportedCapabilities);
        }
        let tail = if bytes.is_empty() {
            Tail::Capabilities
        } else {
            let count = usize::from(u16::from_le_bytes(take(&mut bytes)?));
            if count > bytes.len() / 16 {
                return Err(Error::InvalidLength);
            }
            if count != 0 {
                return Err(Error::UnsupportedPmkids);
            }
            if bytes.is_empty() {
                Tail::EmptyPmkids
            } else {
                let cipher = take::<4>(&mut bytes)?;
                if !bytes.is_empty() {
                    return Err(Error::InvalidLength);
                }
                if capabilities & MFPC == 0 || cipher != BIP_CMAC {
                    return Err(Error::UnsupportedManagementCipher);
                }
                Tail::BipCmac
            }
        };
        Ok(Self { capabilities, tail })
    }

    pub fn encode(self) -> Vec<u8> {
        let mut bytes = vec![ID, 0, 1, 0];
        bytes.extend(CCMP);
        for suite in [CCMP, PSK] {
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(suite);
        }
        if self.tail != Tail::Absent {
            bytes.extend(self.capabilities.to_le_bytes());
        }
        if matches!(self.tail, Tail::EmptyPmkids | Tail::BipCmac) {
            bytes.extend([0, 0]);
        }
        if self.tail == Tail::BipCmac {
            bytes.extend(BIP_CMAC);
        }
        bytes[1] = (bytes.len() - 2) as u8;
        bytes
    }
}

/// Suite compatibility only. The peer must still prove possession of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    PskCcmp,
}

/// Two PMF-capable endpoints would negotiate protected management frames.
/// Refuse that pairing instead of downgrading to unprotected management.
pub fn negotiate(ap: Rsn, station: Rsn) -> Result<Selection, Error> {
    if ap.capabilities & station.capabilities & MFPC != 0 {
        return Err(Error::ManagementProtectionRequired);
    }
    Ok(Selection::PskCcmp)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Explicit wire vectors following hostapd's WMM AP (16 PTK replay
    // counters) and wpa_supplicant's ordinary non-PMF PSK request.
    const AP: [u8; 22] = [
        0x30, 20, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 2, 0x0c, 0,
    ];
    const STA: [u8; 22] = [
        0x30, 20, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 2, 0, 0,
    ];

    fn with_tail(tail: &[u8]) -> Vec<u8> {
        let mut bytes = STA[..20].to_vec();
        bytes.extend(tail);
        bytes[1] = (bytes.len() - 2) as u8;
        bytes
    }

    #[test]
    fn advertisement_and_request_preserve_their_distinct_capabilities() {
        let ap = Rsn::decode(&AP).unwrap();
        let station = Rsn::decode(&STA).unwrap();
        assert_eq!(station, Rsn::psk_ccmp());
        assert_eq!(ap.encode(), AP);
        assert_eq!(station.encode(), STA);
        assert_eq!(negotiate(ap, station), Ok(Selection::PskCcmp));
        for ie in [with_tail(&[]), with_tail(&[0, 0, 0, 0])] {
            assert_eq!(Rsn::decode(&ie).unwrap().encode(), ie);
        }
    }

    #[test]
    fn no_downgrade_or_implicit_mixed_mode() {
        for (offset, value, error) in [
            (0, 221, Error::WrongElement),
            (2, 2, Error::UnsupportedVersion),
            (7, 2, Error::UnsupportedGroupCipher),
            (13, 2, Error::UnsupportedPairwiseCipher),
            (10, 1, Error::UnsupportedPairwiseCipher),
            (19, 8, Error::UnsupportedAkm),
            (20, 2, Error::UnsupportedCapabilities),
            (20, 0xc0, Error::ManagementProtectionRequired),
        ] {
            let mut ie = AP;
            ie[offset] = value;
            assert_eq!(Rsn::decode(&ie), Err(error));
        }
        let mut mixed = AP.to_vec();
        mixed[14] = 2;
        mixed.splice(20..20, [0, 15, 172, 8]);
        mixed[1] += 4;
        assert_eq!(Rsn::decode(&mixed), Err(Error::UnsupportedAkm));
        let optional = with_tail(&[0x80, 0, 0, 0, 0, 15, 172, 6]);
        let capable = Rsn::decode(&optional).unwrap();
        assert_eq!(capable.encode(), optional);
        assert_eq!(negotiate(capable, Rsn::psk_ccmp()), Ok(Selection::PskCcmp));
        assert_eq!(
            negotiate(capable, capable),
            Err(Error::ManagementProtectionRequired)
        );
        assert_eq!(
            Rsn::decode(&with_tail(&[0x80, 0, 0, 0, 0, 15, 172, 11])),
            Err(Error::UnsupportedManagementCipher)
        );
        let mut cached = [0; 20];
        cached[2] = 1;
        assert_eq!(
            Rsn::decode(&with_tail(&cached)),
            Err(Error::UnsupportedPmkids)
        );
    }

    #[test]
    fn lengths_and_counts_never_read_past_the_element() {
        for end in 0..AP.len() {
            assert_eq!(Rsn::decode(&AP[..end]), Err(Error::InvalidLength));
        }
        for offset in [8, 14] {
            for count in [0u16, u16::MAX] {
                let mut ie = STA;
                ie[offset..offset + 2].copy_from_slice(&count.to_le_bytes());
                assert_eq!(Rsn::decode(&ie), Err(Error::InvalidLength));
            }
        }
        for tail in [
            &[0][..],
            &[0, 0, 0],
            &[0, 0, 1, 0],
            &[0, 0, 0, 0, 1],
            &[0x80, 0, 0, 0, 0, 15, 172, 6, 0],
        ] {
            assert_eq!(Rsn::decode(&with_tail(tail)), Err(Error::InvalidLength));
        }
    }
}
