//! FullMAC event subscriptions. Both iovars address the same little-bit-first
//! mask. A shorter write updates only its prefix, preserving newer events.
//!
//! DHD reads, modifies and writes the legacy mask, then the extended v1 mask.
//! WL_EVENTING_MASK_LEN is 20 and WLC_E_LAST is 181 (23 rounded bytes).
//! See include/{wlioctl_defs.h,bcmevent.h} in the same source tree.
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_linux.c#12307>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl.h#7068>
//! Older DHD defines the legacy width as 16:
//! <https://android.googlesource.com/kernel/common/+/f02fac63308349b1dbde468adfd084fdb560eeae/drivers/net/wireless/bcmdhd/include/wlioctl.h>
//! Linux brcmfmac uses event_msgs with ceil(event count / 8) bytes. Counts
//! are 139 in v6.1 and 197 for the Cypress backend in v6.12.
//! <https://github.com/torvalds/linux/blob/v6.1/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fweh.h>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cyw/core.c#L14>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fweh.c#L437-L454>

use serde::{Deserialize, Serialize};

const DHD: usize = 20;
const CYPRESS: usize = 25;
// The controller stores 197 events. Older hosts update a shorter prefix.
// X-E5 1.12 dhd_preinit_ioctls requests 25 bytes at .text+0x28620.
const EXT: u8 = CYPRESS as u8;
const VERSION: u8 = 1;
const GET: u8 = 0;
const SET_BIT: u8 = 1;
const RESET_BIT: u8 = 2;
const SET_MASK: u8 = 3;

fn legacy(len: usize) -> bool {
    matches!(len, 16 | 18 | DHD | CYPRESS)
}

/// A virtual station starts with no subscribed events. Mask storage includes
/// the unused bits in the last byte so whole-byte writes round-trip.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventMask {
    bits: [u8; CYPRESS],
}

impl EventMask {
    pub fn enabled(&self, event: u32) -> bool {
        event < 197 && self.bits[event as usize / 8] & (1 << (event % 8)) != 0
    }

    /// Input is the bytes after the iovar name and NUL. DHD can send a shared
    /// GET scratch buffer, whereas brcmfmac supplies the exact legacy width.
    pub fn get(&self, name: &[u8], input: &[u8]) -> Result<Vec<u8>, String> {
        match name {
            b"event_msgs" => {
                let len = match input.len() {
                    n if legacy(n) => n,
                    // DHD dhd_iovar can pass all 28 bytes of the shared
                    // buffer (11-byte name incl. NUL, 16-byte mask, spare byte).
                    17 => 16,
                    0 => DHD,
                    n if n > CYPRESS => DHD,
                    _ => return Err("unsupported event_msgs width".into()),
                };
                Ok(self.bits[..len].to_vec())
            }
            b"event_msgs_ext" => {
                let [VERSION, GET, len, max, ..] = *input else {
                    return Err("invalid event_msgs_ext query".into());
                };
                // DHD sets len with maxgetsize zero. Explicit maxgetsize
                // limits the returned bytes, while len reports the full size.
                let limit = if max == 0 { len } else { max };
                if limit == 0 {
                    return Err("missing event_msgs_ext query size".into());
                }
                let mut reply = vec![VERSION, GET, EXT, max];
                reply.extend_from_slice(&self.bits[..EXT.min(limit) as usize]);
                Ok(reply)
            }
            _ => Err("unknown event mask iovar".into()),
        }
    }

    /// Extended bit operations apply the supplied mask to the selected prefix.
    pub fn set(&mut self, name: &[u8], input: &[u8]) -> Result<(), String> {
        let (command, mask) = match (name, input) {
            (b"event_msgs", mask) if legacy(mask.len()) => (SET_MASK, mask),
            (b"event_msgs_ext", [VERSION, command, len, _, mask @ ..])
                if (1..=EXT).contains(len) && usize::from(*len) == mask.len() =>
            {
                (*command, mask)
            }
            _ => return Err("invalid event mask format".into()),
        };
        let prefix = &mut self.bits[..mask.len()];
        match command {
            SET_MASK => prefix.copy_from_slice(mask),
            SET_BIT | RESET_BIT => {
                for (byte, &bits) in prefix.iter_mut().zip(mask) {
                    if command == SET_BIT {
                        *byte |= bits;
                    } else {
                        *byte &= !bits;
                    }
                }
            }
            _ => return Err("invalid event_msgs_ext command".into()),
        }
        Ok(())
    }
}

/// Validate a saved response without the original iovar name. A short-buffer
/// error retains only the required length. Legacy payloads are arbitrary bits.
pub fn valid_reply(length: usize, data: Option<&[u8]>) -> bool {
    let Some(data) = data else {
        return legacy(length) || (5..=4 + EXT as usize).contains(&length);
    };
    if data.len() != length {
        return false;
    }
    if legacy(length) {
        return true;
    }
    match data {
        [VERSION, GET, EXT, max, mask @ ..] => {
            if *max == 0 {
                (1..=EXT as usize).contains(&mask.len())
            } else {
                mask.len() == EXT.min(*max) as usize
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &[u8] = b"event_msgs";
    const NEW: &[u8] = b"event_msgs_ext";

    #[test]
    fn driver_widths_share_bits_and_preserve_upper_events() {
        let mut events = EventMask::default();
        assert_eq!(events.get(OLD, &[0; 244]).unwrap(), [0; DHD]);
        assert_eq!(events.get(OLD, &[0; 17]).unwrap(), [0; 16]);
        for width in [CYPRESS, DHD, 18, 16] {
            let mut mask = vec![0; width];
            mask[0] = 0x81;
            mask[width - 1] = 1;
            events.set(OLD, &mask).unwrap();
            assert_eq!(events.get(OLD, &mask).unwrap(), mask);
            assert!(valid_reply(width, Some(&mask)));
        }
        for code in [0, 7, 120, 136, 152, 192] {
            assert!(events.enabled(code));
        }
        for code in [1, 8, 119, 197, u32::MAX] {
            assert!(!events.enabled(code));
        }
        let mut query = [0; 241];
        query[..4].copy_from_slice(&[1, 0, 23, 0]);
        let mut answer = events.get(NEW, &query).unwrap();
        assert!(valid_reply(27, Some(&answer)));
        assert_eq!(&answer[4..24], events.get(OLD, &[]).unwrap());
        // DHD writes its own mask length after copying the GET response.
        assert_eq!(answer[2], 25);
        answer[1] = SET_MASK;
        answer[2] = 23;
        answer[4] = 2;
        answer[26] = 16;
        events.set(NEW, &answer).unwrap();
        assert_eq!(events.get(OLD, &[0; 16]).unwrap()[0], 2);
        assert!(events.enabled(180));
        assert!(events.enabled(192));
    }

    #[test]
    fn extended_mask_round_trips_the_last_cypress_event() {
        let mut events = EventMask::default();
        let mut mask = events.get(NEW, &[1, 0, 25, 0]).unwrap();
        assert_eq!(mask.len(), 29);
        assert!(valid_reply(29, Some(&mask)));
        mask[1] = SET_MASK;
        mask[28] = 1 << 4;
        events.set(NEW, &mask).unwrap();
        assert!(events.enabled(196));
        assert_eq!(events.get(NEW, &[1, 0, 25, 0]).unwrap()[28], 16);
    }

    #[test]
    fn extended_bit_operations_and_limits() {
        let mut events = EventMask::default();
        events.set(NEW, &[1, 1, 2, 0, 5, 128]).unwrap();
        events.set(NEW, &[1, 1, 1, 0, 2]).unwrap();
        events.set(NEW, &[1, 2, 1, 0, 4]).unwrap();
        let answer = events.get(NEW, &[1, 0, 0, 2]).unwrap();
        assert_eq!(answer, [1, 0, 25, 2, 3, 128]);
        assert!(valid_reply(6, Some(&answer)));
        assert!(valid_reply(6, None));
        assert!(!valid_reply(5, Some(&answer[..5])));
        assert!(!valid_reply(30, None));
        assert!(!valid_reply(27, Some(&[0; 27])));
    }

    #[test]
    fn malformed_writes_are_atomic() {
        let mut events = EventMask::default();
        events.set(OLD, &[0x42; 25]).unwrap();
        for bad in [
            &[1, 3, 1][..],
            &[2, 3, 1, 0, 0],
            &[1, 0, 1, 0, 0],
            &[1, 1, 2, 0, 0],
            &[1, 2, 1, 0, 0, 0],
            &[1, 3, 0, 0],
            &[1, 3, 24, 0],
        ] {
            assert!(events.set(NEW, bad).is_err());
        }
        assert!(events.set(OLD, &[0; 17]).is_err());
        assert!(events.get(NEW, &[1, 0, 0, 0]).is_err());
        assert!(events.get(NEW, &[1, 1, 23, 0]).is_err());
        assert_eq!(events.get(OLD, &[0; 25]).unwrap(), [0x42; 25]);
    }
}
