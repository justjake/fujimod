//! Per-device roaming preferences for the single 2.4 GHz band. Configuration
//! alone cannot initiate scans, choose a peer, or produce association events.
//!
//! DHD command pairs, band selectors, environment and trigger semantics:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#629>
//! (also lines 999, 1172 and 1975). Initialization and GET consumer:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd_linux.c#11963>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#6540>
//! Linux also supplies two little-endian words for trigger and delta:
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L6856-L6875>

use super::{Request, SET, word};
use serde::{Deserialize, Serialize};

const GET_VAR: u32 = 262;
const SET_VAR: u32 = 263;
const BAD_ARGUMENT: i32 = -2;
const BAD_BAND: i32 = -13;
const TOO_SHORT: i32 = -14;
const UNSUPPORTED: i32 = -23;
const DEFAULT_TRIGGER: i32 = -75;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Roaming {
    trigger: i32,
    delta: i32,
    scan_period: i32,
    full_period: i32,
    off: i32,
    beacon_loss_off: i32,
    environment: i32,
}

impl Default for Roaming {
    fn default() -> Self {
        // Virtual initial values from the ROAM_ENABLE host profile, not
        // inferred hardware reset values. See dhd_linux.c:11563 and
        // <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/dhd.h#2274>
        Self {
            trigger: DEFAULT_TRIGGER,
            delta: 10,
            scan_period: 10,
            full_period: 120,
            off: 0,
            beacon_loss_off: 0,
            environment: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Trigger,
    Delta,
    ScanPeriod,
    FullPeriod,
    Off,
    BeaconLossOff,
    Environment,
}

impl Field {
    fn command(command: u32) -> Option<Self> {
        Some(match command {
            54 | 55 => Self::Trigger,
            56 | 57 => Self::Delta,
            58 | 59 => Self::ScanPeriod,
            _ => return None,
        })
    }

    fn iovar(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"roam_off" => Self::Off,
            b"roam_bcnloss_off" => Self::BeaconLossOff,
            b"fullroamperiod" => Self::FullPeriod,
            b"roam_env_detection" => Self::Environment,
            _ => return None,
        })
    }

    // Use the profile's signed RSSI delta and unsigned period widths as
    // virtual limits. No inference about the limits of a specific module.
    // <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl.h#14348>
    fn valid(self, value: i32) -> bool {
        match self {
            Self::Trigger => (-100..=-1).contains(&value),
            Self::Delta => (0..=i8::MAX as i32).contains(&value),
            Self::ScanPeriod | Self::FullPeriod => u16::try_from(value).is_ok(),
            Self::Off | Self::BeaconLossOff => matches!(value, 0 | 1),
            Self::Environment => (0..=3).contains(&value),
        }
    }
}

impl Roaming {
    pub(super) fn validate(&self) -> Result<(), String> {
        for (field, value) in [
            (Field::Trigger, self.trigger),
            (Field::Delta, self.delta),
            (Field::ScanPeriod, self.scan_period),
            (Field::FullPeriod, self.full_period),
            (Field::Off, self.off),
            (Field::BeaconLossOff, self.beacon_loss_off),
            (Field::Environment, self.environment),
        ] {
            if !field.valid(value) {
                return Err("invalid saved roaming preference".into());
            }
        }
        Ok(())
    }

    pub(super) fn handle(&mut self, request: &Request<'_>) -> Option<Result<Vec<u8>, String>> {
        let (field, set, input, banded) = if matches!(request.command, GET_VAR | SET_VAR) {
            let name = request.name().ok()?;
            (
                Field::iovar(name)?,
                request.command == SET_VAR,
                &request.input[name.len() + 1..],
                false,
            )
        } else {
            (
                Field::command(request.command)?,
                request.command % 2 == 1,
                request.input,
                true,
            )
        };
        if set != (request.flags & SET != 0) {
            return Some(Err("wrong BCDC direction for roaming configuration".into()));
        }
        let fail = |code| Some(Ok(request.encode(code, 0, &[])));
        // The virtual current band, AUTO, explicit 2G and ALL resolve to
        // the same profile. The second word selects the band on reads too.
        if banded && input.len() == 8 {
            if !matches!(word(input, 4), 0 | 2 | 3) {
                return fail(BAD_BAND);
            }
        } else if (set && input.len() != 4) || (banded && input.len() > 4) {
            return fail(BAD_ARGUMENT);
        }
        let slot = match field {
            Field::Trigger => &mut self.trigger,
            Field::Delta => &mut self.delta,
            Field::ScanPeriod => &mut self.scan_period,
            Field::FullPeriod => &mut self.full_period,
            Field::Off => &mut self.off,
            Field::BeaconLossOff => &mut self.beacon_loss_off,
            Field::Environment => &mut self.environment,
        };
        if set {
            let mut value = word(input, 0) as i32;
            if field == Field::Trigger {
                // Logical settings must resolve to a dBm reading. Only
                // DEFAULT has a defined mapping in this profile.
                match value {
                    0 => value = DEFAULT_TRIGGER,
                    1..=3 => return fail(UNSUPPORTED),
                    _ => {}
                }
            }
            if !field.valid(value) {
                return fail(BAD_ARGUMENT);
            }
            *slot = value;
            return Some(Ok(request.encode(0, 0, &[])));
        }
        Some(Ok(if request.output_len < 4 {
            request.encode(TOO_SHORT, 4, &[])
        } else {
            request.encode(0, 4, &slot.to_le_bytes())
        }))
    }
}

pub(super) fn valid_reply(
    command: u32,
    flags: u32,
    status: i32,
    length: usize,
    data: &[u8],
) -> Option<bool> {
    let write =
        length == 0 && data.is_empty() && matches!((flags, status), (SET, 0) | (3, BAD_ARGUMENT));
    let read = |field: Field| {
        length == 4
            && match (flags, status) {
                (0, 0) => data.len() == 4 && field.valid(word(data, 0) as i32),
                (1, TOO_SHORT) => data.is_empty(),
                _ => false,
            }
    };
    // GET_VAR omits the name. FullPeriod spans the other iovars' domains.
    // Leave unrelated shapes for the remaining validators.
    if command == GET_VAR {
        return read(Field::FullPeriod).then_some(true);
    }
    if command == SET_VAR {
        return write.then_some(true);
    }
    let field = Field::command(command)?;
    let error = |bits| flags == bits && length == 0 && data.is_empty();
    Some(if command % 2 == 1 {
        write
            || (error(SET | 1)
                && (status == BAD_BAND || (field == Field::Trigger && status == UNSUPPORTED)))
    } else {
        read(field) || (error(1) && matches!(status, BAD_BAND | BAD_ARGUMENT))
    })
}

#[cfg(test)]
mod tests;
