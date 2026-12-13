//! One legacy open-system peer on the primary BSS. The caller owns the AP
//! sequence counter and clears the peer when stopping the BSS. The RSN path
//! checks suite compatibility only. It does not establish keys, open the
//! controlled port or authorize any protected data.
//!
//! IEEE 802.11-2016 §9.4.1.8 (AID) and public Linux v6.18 wire definitions:
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L65-L75>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L1407-L1437>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L3210-L3223>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L3448-L3455>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L3536-L3546>
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L3607-L3615>
//! <https://github.com/torvalds/linux/blob/v6.18/net/mac80211/mlme.c#L6422-L6438>
//!
//! Disassociation removes the association but preserves authentication.
//! Deauthentication removes both. The virtual open BSS accepts only directed
//! unprotected notifications with the fixed two-byte reason field.
//! <https://android.googlesource.com/platform/external/wpa_supplicant_8/+/refs/tags/android-14.0.0_r1/src/ap/ieee802_11.c#5089>
//! <https://github.com/torvalds/linux/blob/v6.12/include/linux/ieee80211.h#L73-L75>
//! <https://github.com/torvalds/linux/blob/v6.12/net/mac80211/mlme.c#L4440-L4513>

use super::{Ap, EXT_RATES, RATES, unicast};
use crate::rsn::{self, Rsn};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    mac: [u8; 6],
    bssid: [u8; 6],
    channel: u8,
    ssid_len: u8,
    ssid: [u8; 32],
    // Bind the authentication to the exact advertised policy across restore.
    #[serde(default)]
    rsn: Vec<u8>,
}

impl Identity {
    fn new(ap: &Ap<'_>, mac: [u8; 6], rsn: Option<Rsn>) -> Self {
        let mut ssid = [0; 32];
        ssid[..ap.ssid.len()].copy_from_slice(ap.ssid);
        Self {
            mac,
            bssid: ap.bssid,
            channel: ap.channel,
            ssid_len: ap.ssid.len() as u8,
            ssid,
            rsn: rsn.map(Rsn::encode).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Peer {
    identity: Option<Identity>,
    joined: bool,
}

impl Peer {
    pub fn authenticated(&self) -> Option<[u8; 6]> {
        self.identity.as_ref().map(|id| id.mac)
    }

    pub fn associated(&self) -> Option<[u8; 6]> {
        self.authenticated().filter(|_| self.joined)
    }

    /// Validate after deserialization, before installing the checkpoint.
    /// An inactive AP cannot have an authenticated or associated peer.
    pub fn validate(&self, ap: Option<&Ap<'_>>) -> Result<(), String> {
        self.validate_policy(ap, None)
    }

    /// Validate a peer saved under the advertised protected BSS policy.
    pub fn validate_with_rsn(&self, ap: &Ap<'_>, rsn: Rsn) -> Result<(), String> {
        self.validate_policy(Some(ap), Some(rsn))
    }

    fn validate_policy(&self, ap: Option<&Ap<'_>>, rsn: Option<Rsn>) -> Result<(), String> {
        if let Some(ap) = ap {
            ap.validate(0)?;
        }
        match (&self.identity, ap) {
            (None, _) if !self.joined => Ok(()),
            (Some(id), Some(ap))
                if valid_peer(ap.bssid, id.mac) && *id == Identity::new(ap, id.mac, rsn) =>
            {
                Ok(())
            }
            _ => Err("inconsistent primary AP peer checkpoint".into()),
        }
    }

    /// Accept one management MPDU without FCS. A frame for another receiver
    /// or channel is ignored. Only a returned response consumes an AP sequence
    /// number. Malformed and unsupported frames leave the peer unchanged.
    pub fn respond(
        &mut self,
        ap: &Ap<'_>,
        channel: u8,
        request: &[u8],
        sequence: u16,
    ) -> Result<Option<Vec<u8>>, String> {
        self.respond_policy(ap, channel, request, sequence, None)
    }

    /// Use the same RSN element as the beacon, starting with open-system
    /// authentication. A successful association still needs a key exchange.
    pub fn respond_with_rsn(
        &mut self,
        ap: &Ap<'_>,
        channel: u8,
        request: &[u8],
        sequence: u16,
        rsn: Rsn,
    ) -> Result<Option<Vec<u8>>, String> {
        self.respond_policy(ap, channel, request, sequence, Some(rsn))
    }

    fn respond_policy(
        &mut self,
        ap: &Ap<'_>,
        channel: u8,
        request: &[u8],
        sequence: u16,
        rsn: Option<Rsn>,
    ) -> Result<Option<Vec<u8>>, String> {
        self.validate_policy(Some(ap), rsn)?;
        if sequence > 4095 || !(1..=11).contains(&channel) {
            return Err("invalid management channel or sequence".into());
        }
        if channel != ap.channel {
            return Ok(None);
        }
        let (header, body) = request
            .split_at_checked(24)
            .ok_or("short management header")?;
        if header[4..10] != ap.bssid || header[16..22] != ap.bssid {
            return Ok(None);
        }
        let source = header[10..16].try_into().unwrap();
        // Only Retry and Power Management may be set. In particular, never
        // treat a protected body as a plaintext open-system request.
        if !valid_peer(ap.bssid, source) || header[1] & !0x18 != 0 || header[22] & 15 != 0 {
            return Err("invalid legacy management header".into());
        }
        let reply = |subtype| {
            let mut frame = vec![subtype, 0, 0, 0];
            frame.extend(source);
            frame.extend(ap.bssid);
            frame.extend(ap.bssid);
            frame.extend((sequence << 4).to_le_bytes());
            frame
        };
        let current = self.authenticated();
        match header[0] {
            0xa0 | 0xc0 => {
                if current != Some(source) {
                    return Ok(None);
                }
                reason_code(body)?;
                self.joined = false;
                if header[0] == 0xc0 {
                    self.identity = None;
                }
                // There is no management response to either notification.
                Ok(None)
            }
            0xb0 => {
                let [lo, hi, 1, 0, 0, 0] = body else {
                    return Err("expected authentication transaction one without extensions".into());
                };
                let status = if [*lo, *hi] != [0, 0] {
                    13 // unsupported authentication algorithm
                } else if current.is_some_and(|mac| mac != source) {
                    1 // single-peer policy
                } else {
                    if current.is_none() {
                        self.identity = Some(Identity::new(ap, source, rsn));
                    } else if header[1] & 8 == 0 {
                        self.joined = false;
                    }
                    0
                };
                let mut out = reply(0xb0);
                out.extend([*lo, *hi, 2, 0, status, 0]);
                Ok(Some(out))
            }
            0 => {
                let status = association_status(ap, body, rsn)?;
                if current != Some(source) {
                    let mut out = reply(0xc0);
                    out.extend([6, 0]); // class 2 frame from unauthenticated STA
                    return Ok(Some(out));
                }
                let mut out = reply(0x10);
                out.extend([capabilities(rsn), 0, status, 0]);
                // Single AID 1 with bits 14 and 15 set on success.
                if status == 0 {
                    self.joined = true;
                    out.extend([1, 0xc0]);
                } else {
                    out.extend([0, 0]);
                }
                out.extend_from_slice(RATES);
                out.extend_from_slice(EXT_RATES);
                Ok(Some(out))
            }
            _ => Err("unsupported primary AP management subtype".into()),
        }
    }
}

pub fn reason_code(body: &[u8]) -> Result<u16, String> {
    let [lo, hi] = body else {
        return Err("expected a two-byte teardown reason".into());
    };
    let reason = u16::from_le_bytes([*lo, *hi]);
    if reason == 0 {
        return Err("reserved teardown reason".into());
    }
    Ok(reason)
}

fn capabilities(rsn: Option<Rsn>) -> u8 {
    1 | if rsn.is_some() { 0x10 } else { 0 } // ESS and Privacy
}

// IEEE 802.11 status values as named by Linux:
// <https://github.com/torvalds/linux/blob/v6.12/include/linux/ieee80211.h#L3447-L3455>
fn rejection(error: rsn::Error) -> u8 {
    use rsn::Error::*;
    match error {
        ManagementProtectionRequired => 31,
        WrongElement | InvalidLength | UnsupportedPmkids => 40,
        UnsupportedGroupCipher => 41,
        UnsupportedPairwiseCipher => 42,
        UnsupportedAkm => 43,
        UnsupportedVersion => 44,
        UnsupportedCapabilities | UnsupportedManagementCipher => 45,
    }
}

fn association_status(ap: &Ap<'_>, body: &[u8], rsn: Option<Rsn>) -> Result<u8, String> {
    let (fixed, ies) = body
        .split_at_checked(4)
        .ok_or("short association request")?;
    // Require ESS and the advertised privacy bit, reject IBSS.
    element_status(
        ies,
        Some(ap.ssid),
        fixed[0] & 0x13 == capabilities(rsn),
        rsn,
    )
}

// The host can stop or reconfigure the BSS before draining a queued
// indication. Validate its original peer and IE shape independently.
pub fn valid_peer(mac: [u8; 6], peer: [u8; 6]) -> bool {
    unicast(&peer) && peer != mac
}

pub fn valid_elements(ies: &[u8]) -> bool {
    // The indication can remain queued after a change of BSS. Validate
    // against the two admitted policies without consulting the new AP.
    [None, Some(Rsn::psk_ccmp())]
        .into_iter()
        .any(|policy| matches!(element_status(ies, None, true, policy), Ok(0)))
}

fn element_status(
    mut ies: &[u8],
    expected_ssid: Option<&[u8]>,
    mut supported: bool,
    advertised: Option<Rsn>,
) -> Result<u8, String> {
    let mut ssid = None;
    let mut rates = None;
    let mut extended = None;
    let mut requested = None;
    while !ies.is_empty() {
        let [id, len, rest @ ..] = ies else {
            return Err("short association element header".into());
        };
        let (value, next) = rest
            .split_at_checked(usize::from(*len))
            .ok_or("short association element")?;
        match *id {
            0 if ssid.is_none() && (1..=32).contains(&value.len()) => ssid = Some(value),
            1 if rates.is_none() && (1..=8).contains(&value.len()) => rates = Some(value),
            50 if extended.is_none() && !value.is_empty() => extended = Some(value),
            0 | 1 | 50 => return Err("invalid or duplicate association element".into()),
            48 if advertised.is_some() => {
                if requested.is_some() {
                    return Err("duplicate association RSN element".into());
                }
                requested = Some(&ies[..2 + value.len()]);
            }
            // Other optional modes, including WPA vendor IEs, are unsupported.
            _ => supported = false,
        }
        ies = next;
    }
    let name = ssid.ok_or("missing association SSID")?;
    let rates = rates.ok_or("missing association rates")?;
    if !supported {
        return Ok(10);
    }
    if expected_ssid.is_some_and(|ssid| name != ssid) {
        return Ok(12);
    }
    if let Some(ap) = advertised {
        let Some(element) = requested else {
            return Ok(40);
        };
        if let Err(error) = Rsn::decode(element).and_then(|sta| rsn::negotiate(ap, sta)) {
            return Ok(rejection(error));
        }
    }
    let mut basic = RATES[2..]
        .iter()
        .chain(&EXT_RATES[2..])
        .filter(|r| **r & 128 != 0);
    if basic.any(|required| {
        !rates
            .iter()
            .chain(extended.unwrap_or_default())
            .any(|rate| rate & 127 == required & 127)
    }) {
        return Ok(18);
    }
    Ok(0)
}

#[cfg(test)]
mod tests;
