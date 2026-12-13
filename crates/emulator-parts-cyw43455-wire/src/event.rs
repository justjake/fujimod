//! Broadcom Ethernet events for the firmware-to-host path. The codec models
//! the DHD v2 envelope only. Event selection, payload formats, interface
//! policy, BDC and SDPCM belong to their respective callers.
//!
//! DHD specifies network byte order, two bytes of trailing padding, and
//! measures the vendor extent from its version byte through the padding.
//! Unlike the tolerant driver, this codec requires a correct vendor length.
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/bcmeth.h#46>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/bcmevent.h#51>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/bcmevent.c#267>
//! Linux event codes, header fields and BRCMF_DCMD_MAXLEN payload limit:
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fweh.h#L198-L245>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fweh.c#L471-L506>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/core.h#L32>

use std::fmt;

pub const DEAUTH_IND: u32 = 6;
pub const ASSOC_IND: u32 = 8;
pub const DISASSOC_IND: u32 = 12;
pub const LINK: u32 = 16;
pub const ESCAN_RESULT: u32 = 69;
const HEADER: usize = 72;
const PAD: usize = 2;
pub const OVERHEAD: usize = HEADER + PAD;
const MAX_DATA: usize = 8192;
const VENDOR_VERSION_OFFSET: usize = 18;
const TYPE_AND_SUBTYPE: [u8; 4] = [0x88, 0x6c, 0x80, 0x01];
// Vendor version, Broadcom OUI, event user subtype, event message version.
const EVENT_TAG: [u8; 8] = [0, 0, 0x10, 0x18, 0, 1, 0, 2];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Event<'a> {
    pub destination: [u8; 6],
    pub source: [u8; 6],
    pub flags: u16,
    pub event_type: u32,
    pub status: u32,
    pub reason: u32,
    pub auth_type: u32,
    /// Station address in the event message, independent of Ethernet addresses.
    pub address: [u8; 6],
    pub ifname: [u8; 16],
    pub ifidx: u8,
    pub bsscfgidx: u8,
    pub data: &'a [u8],
}

impl fmt::Debug for Event<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Event")
            .field("event_type", &self.event_type)
            .field("status", &self.status)
            .field("flags", &self.flags)
            .field("ifidx", &self.ifidx)
            .field("data_bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

/// Write one complete Ethernet frame. Failure leaves the output untouched.
pub fn encode(event: &Event<'_>, out: &mut [u8]) -> Result<usize, String> {
    if event.data.len() > MAX_DATA {
        return Err("oversized Broadcom event payload".into());
    }
    let size = OVERHEAD + event.data.len();
    let frame = out.get_mut(..size).ok_or("short Broadcom event buffer")?;
    let extent = (size - VENDOR_VERSION_OFFSET) as u16;
    frame[..6].copy_from_slice(&event.destination);
    frame[6..12].copy_from_slice(&event.source);
    frame[12..16].copy_from_slice(&TYPE_AND_SUBTYPE);
    frame[16..18].copy_from_slice(&extent.to_be_bytes());
    frame[18..26].copy_from_slice(&EVENT_TAG);
    frame[26..28].copy_from_slice(&event.flags.to_be_bytes());
    frame[28..32].copy_from_slice(&event.event_type.to_be_bytes());
    frame[32..36].copy_from_slice(&event.status.to_be_bytes());
    frame[36..40].copy_from_slice(&event.reason.to_be_bytes());
    frame[40..44].copy_from_slice(&event.auth_type.to_be_bytes());
    frame[44..48].copy_from_slice(&(event.data.len() as u32).to_be_bytes());
    frame[48..54].copy_from_slice(&event.address);
    frame[54..70].copy_from_slice(&event.ifname);
    frame[70] = event.ifidx;
    frame[71] = event.bsscfgidx;
    frame[HEADER..size - PAD].copy_from_slice(event.data);
    frame[size - PAD..].fill(0);
    Ok(size)
}

/// Borrow the data in one exact frame. DHD checks the presence of the two
/// trailer bytes but does not interpret their contents.
pub fn decode(frame: &[u8]) -> Result<Event<'_>, String> {
    if !(OVERHEAD..=OVERHEAD + MAX_DATA).contains(&frame.len()) {
        return Err("invalid Broadcom event frame length".into());
    }
    if frame[12..16] != TYPE_AND_SUBTYPE || frame[18..26] != EVENT_TAG {
        return Err("unsupported Broadcom event type or version".into());
    }
    let field = |offset: usize| {
        u32::from_be_bytes(
            frame[offset..offset + 4]
                .try_into()
                .expect("fixed event field"),
        )
    };
    let extent = u16::from_be_bytes([frame[16], frame[17]]);
    if usize::from(extent) != frame.len() - VENDOR_VERSION_OFFSET
        || field(44) != (frame.len() - OVERHEAD) as u32
    {
        return Err("inconsistent Broadcom event lengths".into());
    }
    Ok(Event {
        destination: frame[..6].try_into().expect("destination"),
        source: frame[6..12].try_into().expect("source"),
        flags: u16::from_be_bytes([frame[26], frame[27]]),
        event_type: field(28),
        status: field(32),
        reason: field(36),
        auth_type: field(40),
        address: frame[48..54].try_into().expect("station address"),
        ifname: frame[54..70].try_into().expect("interface name"),
        ifidx: frame[70],
        bsscfgidx: frame[71],
        data: &frame[HEADER..frame.len() - PAD],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(data: &[u8]) -> Event<'_> {
        Event {
            destination: [2, 1, 2, 3, 4, 5],
            source: [2, 6, 7, 8, 9, 10],
            flags: 1,
            event_type: LINK,
            status: 0,
            reason: 0,
            auth_type: 0,
            address: [2, 11, 12, 13, 14, 15],
            ifname: *b"wlan0\0\0\0\0\0\0\0\0\0\0\0",
            ifidx: 3,
            bsscfgidx: 4,
            data,
        }
    }

    #[test]
    fn link_wire_fields_and_trailer() {
        let event = sample(&[]);
        let mut out = [0xaa; 75];
        assert_eq!(encode(&event, &mut out).unwrap(), 74);
        assert_eq!(&out[..12], &[2, 1, 2, 3, 4, 5, 2, 6, 7, 8, 9, 10]);
        assert_eq!(
            &out[12..32],
            &[
                0x88, 0x6c, 0x80, 1, 0, 56, 0, 0, 16, 24, 0, 1, 0, 2, 0, 1, 0, 0, 0, 16
            ]
        );
        assert_eq!(&out[32..48], &[0; 16]);
        assert_eq!(&out[48..54], &[2, 11, 12, 13, 14, 15]);
        assert_eq!(&out[54..70], &event.ifname);
        assert_eq!(&out[70..], &[3, 4, 0, 0, 0xaa]);
        assert_eq!(decode(&out[..74]).unwrap(), event);
    }

    #[test]
    fn escan_preserves_opaque_data_and_network_order() {
        let event = Event {
            event_type: ESCAN_RESULT,
            flags: 0x1234,
            status: 8,
            reason: 0x0123_4567,
            auth_type: 0x89ab_cdef,
            ..sample(&[0xaa, 0xbb, 0xcc])
        };
        let mut out = [0; 77];
        encode(&event, &mut out).unwrap();
        assert_eq!(&out[16..18], &[0, 59]);
        assert_eq!(
            &out[26..48],
            &[
                0x12, 0x34, 0, 0, 0, 69, 0, 0, 0, 8, 1, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef,
                0, 0, 0, 3
            ]
        );
        assert_eq!(&out[72..], &[0xaa, 0xbb, 0xcc, 0, 0]);
        out[76] = 1;
        assert_eq!(decode(&out).unwrap(), event);
    }

    #[test]
    fn rejects_truncation_bad_tags_lengths_and_extra_data() {
        let mut out = [0; 80];
        let n = encode(&sample(&[1, 2, 3, 4]), &mut out).unwrap();
        for i in 0..n {
            assert!(decode(&out[..i]).is_err());
        }
        assert!(decode(&out).is_err());
        for i in (12..26).chain(44..48) {
            let mut bad = out;
            bad[i] ^= 1;
            assert!(decode(&bad[..n]).is_err());
        }
    }

    #[test]
    fn encoding_checks_limits_before_writing() {
        let data = vec![1; MAX_DATA + 1];
        let mut out = vec![0xaa; OVERHEAD + data.len()];
        assert!(encode(&sample(&data), &mut out).is_err());
        assert!(encode(&sample(&[]), &mut out[..OVERHEAD - 1]).is_err());
        assert!(out.iter().all(|&byte| byte == 0xaa));
        let event = sample(&data[..MAX_DATA]);
        let n = encode(&event, &mut out).unwrap();
        assert_eq!(decode(&out[..n]).unwrap(), event);
    }
}
