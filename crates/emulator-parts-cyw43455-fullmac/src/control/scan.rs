//! Interface-zero escan v1 on a virtual band without access points.
//! Wire definitions: wl_escan_params_t, wl_scan_params_t and wl_escan_result_v109_t
//! in [wlioctl.h](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl.h#723).
//! [Actions and flags](https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#279).
//! The default channel set, dwell times and virtual interface name are model
//! choices. No host radio is accessed and no probe results are manufactured.
use super::{
    Request, SET,
    bands::{CHANNELS, valid_chanspec},
    word,
};
use crate::wire::event;
use serde::{Deserialize, Serialize};

const FIXED: usize = 72;
const MAX_DWELL: u32 = 1000;
const START: u16 = 1;
const PASSIVE: u8 = 1;
const RESULT_BYTES: usize = 12;
const VERSION: u32 = 109;

// DHD distinguishes the associated and unassociated active times. Its
// preinit values are the virtual power-on defaults. Linux can override both.
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd.h#354>
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_linux.c#12500>
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#760>
// <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/common.c#L437-L452>
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Dwell {
    associated: u32,
    unassociated: u32,
    passive: u32,
}

impl Default for Dwell {
    fn default() -> Self {
        Self {
            associated: 40,
            unassociated: 80,
            passive: 130,
        }
    }
}

impl Dwell {
    pub(super) fn validate(&self) -> Result<(), String> {
        if [self.associated, self.unassociated, self.passive]
            .iter()
            .all(|ms| (1..=MAX_DWELL).contains(ms))
        {
            Ok(())
        } else {
            Err("invalid saved scan dwell time".into())
        }
    }

    pub(super) fn handle(&mut self, request: &Request<'_>) -> Option<Result<Vec<u8>, String>> {
        let (setting, get) = match request.command {
            184 | 185 => (&mut self.associated, 184),
            186 | 187 => (&mut self.unassociated, 186),
            257 | 258 => (&mut self.passive, 257),
            _ => return None,
        };
        let set = request.command != get;
        if set != (request.flags & SET != 0) {
            return Some(Err("wrong BCDC direction for scan dwell command".into()));
        }
        Some(Ok(if set {
            // The -1 sentinel belongs to wl_scan_params, not these setters.
            if let Some(ms) = dwell_value(request.input) {
                *setting = ms;
                request.encode(0, 0, &[])
            } else {
                request.encode(BAD_ARGUMENT, 0, &[])
            }
        } else if request.output_len < 4 {
            request.encode(TOO_SHORT, 4, &[])
        } else {
            request.encode(0, 4, &setting.to_le_bytes())
        }))
    }

    pub(super) fn valid_reply(
        command: u32,
        flags: u32,
        status: i32,
        length: usize,
        data: &[u8],
    ) -> Option<bool> {
        Some(match command {
            184 | 186 | 257 => {
                length == 4
                    && match (flags, status) {
                        (0, 0) => dwell_value(data).is_some(),
                        (1, TOO_SHORT) => data.is_empty(),
                        _ => false,
                    }
            }
            185 | 187 | 258 => {
                length == 0
                    && data.is_empty()
                    && matches!((flags, status), (SET, 0) | (3, BAD_ARGUMENT))
            }
            _ => return None,
        })
    }
}

const BAD_ARGUMENT: i32 = -2;
const TOO_SHORT: i32 = -14;

fn dwell_value(input: &[u8]) -> Option<u32> {
    let value = u32::from_le_bytes(input.try_into().ok()?);
    (1..=MAX_DWELL).contains(&value).then_some(value)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scan {
    sync: u16,
    deadline_ms: u64,
}

impl Scan {
    pub(super) fn start(input: &[u8], now_ms: u64, defaults: &Dwell) -> Result<Self, String> {
        if input.len() < FIXED || word(input, 0) != 1 || input[4..6] != START.to_le_bytes() {
            return Err("unsupported escan header".into());
        }
        // Only broadcast probes with a wildcard or one fixed SSID. Support
        // infrastructure and any BSS, default probes, no home-channel dwell.
        if word(input, 8) > 32
            || input[44..50] != [0xff; 6]
            || !matches!(input[50], 0 | 2)
            || input[51] & !PASSIVE != 0
            || word(input, 52) != u32::MAX
            || !matches!(word(input, 64), 0 | u32::MAX)
        {
            return Err("unsupported escan parameters".into());
        }
        let count = word(input, 68) as usize;
        if count > CHANNELS || input.len() != FIXED + 2 * count {
            return Err("unsupported escan channel or SSID list".into());
        }
        for channel in input[FIXED..].as_chunks::<2>().0 {
            // D11AC 2.4 GHz, 20 MHz, no control sideband.
            if !valid_chanspec(u16::from_le_bytes(*channel)) {
                return Err("unsupported escan chanspec".into());
            }
        }
        let dwell = |offset, default| match word(input, offset) {
            u32::MAX => Ok(default),
            ms @ 1..=MAX_DWELL => Ok(ms),
            _ => Err("unsupported escan dwell time"),
        };
        // This endpoint scans only while unassociated. Capture the timing
        // once so writes during the sweep apply only to subsequent scans.
        let active = dwell(56, defaults.unassociated)?;
        let passive = dwell(60, defaults.passive)?;
        let ms = if input[51] == PASSIVE {
            passive
        } else {
            active
        };
        let channels = if count == 0 { CHANNELS } else { count };
        let deadline_ms = now_ms
            .checked_add(channels as u64 * u64::from(ms))
            .ok_or("escan deadline overflow")?;
        Ok(Self {
            sync: u16::from_le_bytes([input[6], input[7]]),
            deadline_ms,
        })
    }

    pub(super) fn validate(self, now_ms: u64) -> Result<(), String> {
        if self.deadline_ms == 0
            || self.deadline_ms.saturating_sub(now_ms) > CHANNELS as u64 * u64::from(MAX_DWELL)
        {
            return Err("invalid escan deadline".into());
        }
        Ok(())
    }

    pub(super) fn deadline(self) -> u64 {
        self.deadline_ms
    }

    pub(super) fn completion(self, mac: [u8; 6]) -> Result<Vec<u8>, String> {
        let mut result = [0; RESULT_BYTES];
        result[..4].copy_from_slice(&(RESULT_BYTES as u32).to_le_bytes());
        result[4..8].copy_from_slice(&VERSION.to_le_bytes());
        result[8..10].copy_from_slice(&self.sync.to_le_bytes());
        let mut frame = vec![0; event::OVERHEAD + RESULT_BYTES];
        event::encode(&completion(mac, &result), &mut frame)?;
        Ok(frame)
    }
}

fn completion(mac: [u8; 6], data: &[u8]) -> event::Event<'_> {
    let mut source = mac;
    source[0] ^= 2;
    event::Event {
        destination: mac,
        source,
        address: [0; 6],
        flags: 0,
        event_type: event::ESCAN_RESULT,
        status: 0,
        reason: 0,
        auth_type: 0,
        ifname: *b"wl0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        ifidx: 0,
        bsscfgidx: 0,
        data,
    }
}

pub(crate) fn validate_event(frame: &[u8], mac: [u8; 6]) -> Result<(), String> {
    let received = event::decode(frame)?;
    let data = received.data;
    if data.len() != RESULT_BYTES
        || word(data, 0) != RESULT_BYTES as u32
        || word(data, 4) != VERSION
        || data[10..] != [0; 2]
        || received != completion(mac, data)
    {
        return Err("invalid saved escan completion".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_dwell_state_and_saved_bcdc_shapes() {
        for invalid in [0, MAX_DWELL + 1, u32::MAX] {
            let dwell = Dwell {
                passive: invalid,
                ..Dwell::default()
            };
            assert!(dwell.validate().is_err());
            assert_eq!(
                Dwell::valid_reply(257, 0, 0, 4, &invalid.to_le_bytes()),
                Some(false)
            );
        }
        for command in [184, 186, 257] {
            let mut dwell = Dwell::default();
            let mut request = Request {
                command,
                flags: 0,
                input: &[0; 2],
                output_len: 2,
            };
            let response = dwell.handle(&request).unwrap().unwrap();
            assert_eq!(response.len(), 16);
            assert_eq!(word(&response, 4), 4);
            assert_eq!(word(&response, 12) as i32, TOO_SHORT);
            assert_eq!(
                Dwell::valid_reply(command, 1, TOO_SHORT, 4, &[]),
                Some(true)
            );
            assert_eq!(
                Dwell::valid_reply(command, 1, TOO_SHORT, 2, &[]),
                Some(false)
            );
            request.flags = SET;
            assert!(dwell.handle(&request).unwrap().is_err());
            request.command += 1;
            request.flags = 0;
            assert!(dwell.handle(&request).unwrap().is_err());
            assert_eq!(Dwell::valid_reply(command + 1, SET, 0, 0, &[]), Some(true));
            assert_eq!(
                Dwell::valid_reply(command + 1, 3, BAD_ARGUMENT, 0, &[]),
                Some(true)
            );
            assert_eq!(
                Dwell::valid_reply(command + 1, 3, TOO_SHORT, 0, &[]),
                Some(false)
            );
        }
    }
}
