//! Primary AP configuration. The AP role, interface power and running
//! BSS are separate. APSTA records the driver's choice but grants no second
//! interface. Power management is a preference only. This layer creates no
//! peers, events, packets or host network interfaces.
//!
//! DHD command IDs, open authentication and power modes:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#593>
//! DHD wl_validate_opensecurity and primary AP setup:
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#9772>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#10562>
//! Linux brcmf_configure_opensecurity, AP start/stop and join parameters:
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L4478-L4509>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L5174-L5404>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/fwil_types.h#L482-L512>
//! Protected configuration mirrors DHD and brcmfmac AP RSN setup. The
//! optional SES flag is retained on readback. Configuring AES and PSK
//! does not install keys or enable WPS.
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/wlioctl_defs.h#460>
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#9941>
//! <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L4649-L4750>
//! Beacon interval bounds follow cfg80211_validate_beacon_int:
//! <https://github.com/torvalds/linux/blob/v6.12/net/wireless/util.c>

use super::{Request, SET, bands, word};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

const GET_VAR: u32 = 262;
const SET_VAR: u32 = 263;

// DHD bcmutils.h BCME status codes.
const BAD_ARGUMENT: i32 = -2;
const NOT_UP: i32 = -4;
const NOT_DOWN: i32 = -5;
const NOT_AP: i32 = -6;
const RADIO_OFF: i32 = -9;
const TOO_SHORT: i32 = -14;
const BUSY: i32 = -16;
const UNSUPPORTED: i32 = -23;
const AUTH: u8 = 1;
const WSEC: u8 = 2;
const WPA_AUTH: u8 = 4;
const CONFIRMED: u8 = AUTH | WSEC | WPA_AUTH;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SecurityMode {
    Open,
    Wpa2PskCcmp,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[repr(u32)]
enum Cipher {
    #[default]
    None = 0,
    Aes = 4,
    AesWithSes = 0x44,
}

impl Cipher {
    fn parse(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            4 => Some(Self::Aes),
            0x44 => Some(Self::AesWithSes),
            _ => None,
        }
    }
}

const WPA2_AUTH_PSK: u32 = 0x80;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Protection {
    cipher: Cipher,
    psk: bool,
    mfp_rejected: bool,
    wme_bss_disabled: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct AccessPoint {
    role: bool,
    apsta: bool,
    hidden: bool,
    config: Config,
    // Require explicit auth, cipher and key-management writes. Never
    // interpret a checkpoint missing protection settings as an open BSS.
    confirmed: u8,
    protection: Protection,
    ssid: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    chanspec: u16,
    beacon: u16,
    dtim: u8,
    pm: u8,
}

impl Default for Config {
    fn default() -> Self {
        // Virtual defaults for the first channel in the scan inventory.
        Self {
            chanspec: 0x1001,
            beacon: 100,
            dtim: 1,
            pm: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Role,
    Apsta,
    Channel,
    Beacon,
    Dtim,
    Hidden,
    Pm,
    Security(u8),
    Mfp,
    WmeDisabled,
    Ssid,
}

impl Field {
    fn command(command: u32) -> Option<(Self, bool)> {
        let (field, get) = match command {
            21 | 22 => (Self::Security(AUTH), 21),
            25 | 26 => (Self::Ssid, 25),
            75 | 76 => (Self::Beacon, 75),
            77 | 78 => (Self::Dtim, 77),
            85 | 86 => (Self::Pm, 85),
            117 | 118 => (Self::Role, 117),
            133 | 134 => (Self::Security(WSEC), 133),
            164 | 165 => (Self::Security(WPA_AUTH), 164),
            _ => return None,
        };
        Some((field, command != get))
    }

    fn iovar(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"apsta" => Self::Apsta,
            b"chanspec" => Self::Channel,
            b"closednet" => Self::Hidden,
            b"mfp" => Self::Mfp,
            b"wme_bss_disable" => Self::WmeDisabled,
            b"auth" => Self::Security(AUTH),
            b"wsec" => Self::Security(WSEC),
            b"wpa_auth" => Self::Security(WPA_AUTH),
            _ => return None,
        })
    }

    fn valid(self, value: u32) -> bool {
        match self {
            Self::Role | Self::Apsta | Self::Hidden | Self::WmeDisabled => value <= 1,
            Self::Channel => u16::try_from(value).is_ok_and(bands::valid_chanspec),
            Self::Beacon => (10..=10000).contains(&value),
            Self::Dtim => (1..=255).contains(&value),
            Self::Pm => value <= 2,
            Self::Security(WSEC) => Cipher::parse(value).is_some(),
            Self::Security(WPA_AUTH) => matches!(value, 0 | WPA2_AUTH_PSK),
            Self::Security(_) | Self::Mfp => value == 0,
            Self::Ssid => false,
        }
    }
}

impl AccessPoint {
    pub(super) fn active(&self) -> bool {
        !self.ssid.is_empty()
    }
    pub(super) fn role(&self) -> bool {
        self.role
    }
    pub(super) fn ssid(&self) -> &[u8] {
        &self.ssid
    }
    pub(super) fn chanspec(&self) -> u16 {
        self.config.chanspec
    }
    pub(super) fn beacon_period(&self) -> u16 {
        self.config.beacon
    }
    pub(super) fn dtim_period(&self) -> u8 {
        self.config.dtim
    }
    pub(super) fn hidden(&self) -> bool {
        self.hidden
    }

    pub(super) fn wme_bss_disabled(&self) -> bool {
        self.protection.wme_bss_disabled
    }

    /// Partial writes are allowed during configuration. Only complete,
    /// mutually consistent selections can describe a BSS.
    pub(super) fn security(&self) -> Option<SecurityMode> {
        if self.confirmed != CONFIRMED || self.protection.mfp_rejected {
            return None;
        }
        match (self.protection.cipher, self.protection.psk) {
            (Cipher::None, false) => Some(SecurityMode::Open),
            (Cipher::Aes | Cipher::AesWithSes, true) => Some(SecurityMode::Wpa2PskCcmp),
            _ => None,
        }
    }

    /// DOWN retains configuration because DHD can set it before switching roles.
    pub(super) fn stop(&mut self) {
        self.ssid.clear();
    }

    pub(super) fn validate(&self, up: bool, disabled: bool, scanning: bool) -> Result<(), String> {
        if self.ssid.len() > 32
            || self.confirmed & !CONFIRMED != 0
            || self.active()
                && (!self.role || !up || disabled || scanning || self.security().is_none())
            || !bands::valid_chanspec(self.chanspec())
            || !Field::Beacon.valid(self.beacon_period().into())
            || self.dtim_period() == 0
            || self.config.pm > 2
        {
            return Err("inconsistent primary AP state".into());
        }
        Ok(())
    }

    fn scalar(&self, field: Field) -> u32 {
        match field {
            Field::Role => self.role().into(),
            Field::Apsta => self.apsta.into(),
            Field::Channel => self.chanspec().into(),
            Field::Beacon => self.beacon_period().into(),
            Field::Dtim => self.dtim_period().into(),
            Field::Hidden => self.hidden().into(),
            Field::Pm => self.config.pm.into(),
            Field::Security(WSEC) => self.protection.cipher as u32,
            Field::Security(WPA_AUTH) if self.protection.psk => WPA2_AUTH_PSK,
            Field::Security(_) | Field::Mfp => 0,
            Field::WmeDisabled => self.wme_bss_disabled().into(),
            Field::Ssid => unreachable!("SSID is not a scalar"),
        }
    }

    fn set_scalar(&mut self, field: Field, input: &[u8], up: bool) -> i32 {
        if matches!(field, Field::Security(_) | Field::Mfp) {
            let value = (input.len() == 4).then(|| word(input, 0));
            let Some(value) = value.filter(|&v| field.valid(v)) else {
                // Keep the previous readback but never start a new BSS on
                // an unsupported security request until explicitly corrected.
                if !self.active() {
                    if let Field::Security(bit) = field {
                        self.confirmed &= !bit;
                    } else {
                        self.protection.mfp_rejected = true;
                    }
                }
                return if input.len() == 4 {
                    UNSUPPORTED
                } else {
                    BAD_ARGUMENT
                };
            };
            if self.active() && self.scalar(field) != value {
                return BUSY;
            }
            if let Field::Security(bit) = field {
                self.confirmed |= bit;
                match bit {
                    WSEC => {
                        self.protection.cipher = Cipher::parse(value).expect("validated cipher")
                    }
                    WPA_AUTH => self.protection.psk = value == WPA2_AUTH_PSK,
                    _ => {}
                }
            } else {
                self.protection.mfp_rejected = false;
            }
            return 0;
        }
        if input.len() != 4 {
            return BAD_ARGUMENT;
        }
        let value = word(input, 0);
        if !field.valid(value) {
            return BAD_ARGUMENT;
        }
        if self.scalar(field) == value {
            return 0;
        }
        match field {
            Field::Role if value == 0 => {
                self.stop();
                self.role = false;
            }
            Field::Role | Field::Apsta if up => return NOT_DOWN,
            Field::Role => self.role = true,
            Field::Apsta => self.apsta = value != 0,
            Field::Channel | Field::Beacon | Field::Dtim | Field::WmeDisabled if self.active() => {
                return BUSY;
            }
            Field::Channel => self.config.chanspec = value as u16,
            Field::Beacon => self.config.beacon = value as u16,
            Field::Dtim => self.config.dtim = value as u8,
            Field::Hidden => self.hidden = value != 0,
            Field::Pm => self.config.pm = value as u8,
            Field::WmeDisabled => self.protection.wme_bss_disabled = value != 0,
            Field::Security(_) | Field::Mfp | Field::Ssid => unreachable!(),
        }
        0
    }

    /// DHD changes the primary role before GET_AP, even with the interface up.
    /// Its short form controls an existing BSS. Neither form supplies an SSID.
    /// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#4418>
    /// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#10700>
    pub(super) fn set_bss(&mut self, input: &[u8], mac: [u8; 6]) -> i32 {
        if !matches!(input.len(), 8 | 16) {
            return BAD_ARGUMENT;
        }
        if word(input, 0) != 0 {
            return UNSUPPORTED;
        }
        let operation = word(input, 4);
        match (input.len(), operation) {
            (16, 2 | 3) => {
                // Optional ether_addr followed by two bytes of C struct padding.
                if input[8..14] != [0; 6] && input[8..14] != mac {
                    return UNSUPPORTED;
                }
                self.role = operation == 2;
                if !self.role {
                    self.stop();
                }
            }
            (8, 0) => self.stop(),
            (8, 1) if self.active() => {}
            (8, 1) => return NOT_UP,
            _ => return UNSUPPORTED,
        }
        0
    }

    fn set_ssid(&mut self, input: &[u8], up: bool, disabled: bool, scanning: bool) -> i32 {
        // wl_ssid_t or Linux's zero-initialized brcmf_join_params. No BSSID,
        // channel list, padding extensions or station association parameters.
        if !matches!(input.len(), 36 | 52)
            || word(input, 0) > 32
            || input[36..].iter().any(|&x| x != 0)
        {
            return BAD_ARGUMENT;
        }
        let name = &input[4..4 + word(input, 0) as usize];
        if !self.role {
            return NOT_AP;
        }
        if name.is_empty() {
            self.stop();
        } else if !up && !self.apsta {
            return NOT_UP;
        } else if disabled {
            return RADIO_OFF;
        } else if scanning || self.active() && self.ssid() != name {
            return BUSY;
        } else if self.security().is_none() {
            return UNSUPPORTED;
        } else if !self.active() {
            self.ssid.extend_from_slice(name);
        }
        0
    }

    pub(super) fn handle(
        &mut self,
        request: &Request<'_>,
        up: bool,
        disabled: bool,
        scanning: bool,
    ) -> Option<Result<Vec<u8>, String>> {
        let (field, set, input) = if matches!(request.command, GET_VAR | SET_VAR) {
            // The main iovar dispatcher handles malformed names and other iovars.
            let name = request.name().ok()?;
            (
                Field::iovar(name)?,
                request.command == SET_VAR,
                &request.input[name.len() + 1..],
            )
        } else {
            let (field, set) = Field::command(request.command)?;
            (field, set, request.input)
        };
        if set != (request.flags & SET != 0) {
            return Some(Err("wrong BCDC direction for AP operation".into()));
        }
        if set {
            let status = if field == Field::Ssid {
                self.set_ssid(input, up, disabled, scanning)
            } else {
                self.set_scalar(field, input, up)
            };
            return Some(Ok(request.encode(status, 0, &[])));
        }
        let mut answer = [0; 36];
        let len = if field == Field::Ssid {
            answer[..4].copy_from_slice(&(self.ssid.len() as u32).to_le_bytes());
            answer[4..4 + self.ssid.len()].copy_from_slice(self.ssid());
            36
        } else {
            answer[..4].copy_from_slice(&self.scalar(field).to_le_bytes());
            4
        };
        Some(Ok(if request.output_len < len {
            request.encode(TOO_SHORT, len, &[])
        } else {
            request.encode(0, len, &answer[..len])
        }))
    }
}

/// Command replies are unambiguous. Iovar replies omit the variable name,
/// so only claim a match for values this module can actually produce.
pub(super) fn valid_reply(
    command: u32,
    flags: u32,
    status: i32,
    length: usize,
    data: &[u8],
) -> Option<bool> {
    let write = |extra: bool| {
        length == 0
            && data.is_empty()
            && match (flags, status) {
                (SET, 0) | (3, BAD_ARGUMENT) => true,
                (3, _) => extra,
                _ => false,
            }
    };
    let read = |field: Field| {
        let expected = if field == Field::Ssid { 36 } else { 4 };
        if length != expected {
            return false;
        }
        match (flags, status) {
            (1, TOO_SHORT) => data.is_empty(),
            (0, 0) if data.len() == expected => {
                let value = word(data, 0);
                if field == Field::Ssid {
                    value <= 32 && data[4 + value as usize..].iter().all(|&x| x == 0)
                } else {
                    field.valid(value)
                }
            }
            _ => false,
        }
    };
    if command == GET_VAR {
        return (read(Field::Apsta)
            || read(Field::Channel)
            || read(Field::Security(WSEC))
            || read(Field::Security(WPA_AUTH)))
        .then_some(true);
    }
    if command == SET_VAR {
        return write(matches!(status, NOT_DOWN | BUSY | UNSUPPORTED)).then_some(true);
    }
    let (field, set) = Field::command(command)?;
    Some(if set {
        write(match field {
            Field::Role => status == NOT_DOWN,
            Field::Beacon | Field::Dtim => status == BUSY,
            Field::Security(WSEC | WPA_AUTH) => matches!(status, UNSUPPORTED | BUSY),
            Field::Security(_) => status == UNSUPPORTED,
            Field::Ssid => matches!(status, NOT_AP | NOT_UP | RADIO_OFF | BUSY | UNSUPPORTED),
            _ => false,
        })
    } else {
        read(field)
    })
}
