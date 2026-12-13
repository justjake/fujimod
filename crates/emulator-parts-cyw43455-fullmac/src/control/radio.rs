//! Primary virtual BSS activation. DHD issues SET_SSID before waiting for
//! AP_CREATED and handles WLC_E_LINK asynchronously. See
//! <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#10954>
//! and <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#13372>.
//! One millisecond to change state is a model choice. The clock starts at
//! activation. Beacon intervals use 1024 µs units and never round cumulatively.
use super::ap::AccessPoint;
use crate::wire::{
    event,
    management::{
        Ap,
        association::{self, Peer},
    },
    rsn::Rsn,
};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Radio {
    #[default]
    Idle,
    Starting {
        at: u64,
    },
    Active {
        start: u64,
        next: u64,
        sequence: u16,
    },
    Stopping {
        at: u64,
    },
}

impl Radio {
    pub(super) fn online(&self) -> bool {
        matches!(self, Self::Active { .. })
    }

    pub(super) fn deadline(&self) -> Option<u64> {
        match *self {
            Self::Starting { at } | Self::Stopping { at } => Some(at),
            _ => None,
        }
    }

    pub(super) fn update(&mut self, running: bool, now: u64) {
        let at = now.saturating_add(1);
        match (&*self, running) {
            (Self::Idle, true) => *self = Self::Starting { at },
            (Self::Starting { .. }, false) => *self = Self::Idle,
            (Self::Active { .. }, false) => *self = Self::Stopping { at },
            // Preserve the pending down edge when the host restarts immediately.
            _ => {}
        }
    }

    pub(super) fn validate(&self, ap: &AccessPoint, now: u64) -> Result<(), String> {
        let valid = match *self {
            Self::Idle => !ap.active(),
            Self::Starting { at } => ap.active() && at > 0 && at <= now.saturating_add(1),
            Self::Stopping { at } => at > 0 && at <= now.saturating_add(1),
            Self::Active {
                start,
                next,
                sequence,
            } => {
                ap.active()
                    && start <= now
                    && sequence < 4096
                    && u128::from(next) <= slot(now - start, ap.beacon_period()) + 1
            }
        };
        if !valid {
            return Err("inconsistent virtual BSS clock".into());
        }
        Ok(())
    }

    pub(super) fn advance(
        &mut self,
        now: u64,
        mac: [u8; 6],
        subscribed: bool,
        restart: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let Some(at) = self.deadline().filter(|&at| at <= now) else {
            return Ok(None);
        };
        let up = matches!(self, Self::Starting { .. });
        let frame = if subscribed {
            let mut bytes = vec![0; event::OVERHEAD];
            event::encode(&link(mac, up), &mut bytes)?;
            Some(bytes)
        } else {
            None
        };
        *self = if up {
            Self::Active {
                start: at,
                next: 0,
                sequence: 0,
            }
        } else {
            Self::Idle
        };
        if !up && restart {
            self.update(true, now);
        }
        Ok(frame)
    }

    pub(super) fn next_beacon_ms(&self, period: u16) -> Option<u64> {
        let Self::Active { start, next, .. } = *self else {
            return None;
        };
        let offset = (u128::from(next) * u128::from(period) * 1024).div_ceil(1000);
        start.checked_add(offset.try_into().ok()?)
    }

    /// Elapsed slots represent missed transmissions. Return only the latest
    /// opportunity to the simulated receiver, with its actual scheduled TSF.
    pub(super) fn beacon(
        &mut self,
        ap: &Ap<'_>,
        now: u64,
        rsn: Option<Rsn>,
    ) -> Result<Option<Vec<u8>>, String> {
        let Self::Active {
            start,
            next,
            sequence,
        } = self
        else {
            return Ok(None);
        };
        let index = slot(now - *start, ap.interval_tu);
        if index < u128::from(*next) {
            return Ok(None);
        }
        let index = u64::try_from(index).map_err(|_| "beacon index overflow")?;
        let tsf = (u128::from(index) * u128::from(ap.interval_tu) * 1024) as u64;
        let dtim = u64::from(ap.dtim_period);
        let count = ((dtim - index % dtim) % dtim) as u8;
        let seq = sequence.wrapping_add((index - *next) as u16) & 4095;
        let bytes = match rsn {
            Some(profile) => ap.beacon_with_rsn(tsf, seq, count, profile)?,
            None => ap.beacon(tsf, seq, count)?,
        };
        *next = index + 1;
        *sequence = (seq + 1) & 4095;
        Ok(Some(bytes))
    }

    pub(super) fn probe(
        &mut self,
        ap: &Ap<'_>,
        now: u64,
        request: &[u8],
        rsn: Option<Rsn>,
    ) -> Result<Option<Vec<u8>>, String> {
        let Self::Active { start, .. } = *self else {
            return Ok(None);
        };
        let tsf = (now - start).wrapping_mul(1000);
        self.respond(|seq| match rsn {
            Some(profile) => ap.probe_response_with_rsn(request, tsf, seq, profile),
            None => ap.probe_response(request, tsf, seq),
        })
    }

    pub(super) fn respond(
        &mut self,
        encode: impl FnOnce(u16) -> Result<Option<Vec<u8>>, String>,
    ) -> Result<Option<Vec<u8>>, String> {
        let Self::Active { sequence, .. } = self else {
            return Ok(None);
        };
        let answer = encode(*sequence)?;
        if answer.is_some() {
            *sequence = (*sequence + 1) & 4095;
        }
        Ok(answer)
    }
}

fn slot(elapsed_ms: u64, period: u16) -> u128 {
    u128::from(elapsed_ms) * 1000 / (u128::from(period) * 1024)
}

fn link(mac: [u8; 6], up: bool) -> event::Event<'static> {
    let mut source = mac;
    source[0] ^= 2;
    event::Event {
        destination: mac,
        source,
        address: mac,
        flags: u16::from(up),
        event_type: event::LINK,
        status: 0,
        // bcmevent.h: WLC_E_REASON_INITIAL_ASSOC or WLC_E_LINK_BSSCFG_DIS.
        reason: if up { 0 } else { 4 },
        auth_type: 0,
        ifname: *b"wl0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        ifidx: 0,
        bsscfgidx: 0,
        data: &[],
    }
}

// DHD and brcmfmac pass event.addr and the association request IEs to
// cfg80211_new_sta on reason=success. The 24-byte management header and
// four bytes of capability and listen interval are not part of the IEs.
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/include/bcmevent.h#125>
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#13493>
// <https://github.com/torvalds/linux/blob/v6.12/drivers/net/wireless/broadcom/brcm80211/brcmfmac/cfg80211.c#L6480-L6495>
fn associated(mac: [u8; 6], peer: [u8; 6], ies: &[u8]) -> event::Event<'_> {
    event::Event {
        event_type: event::ASSOC_IND,
        flags: 0,
        address: peer,
        data: ies,
        ..link(mac, true)
    }
}

// DHD takes the peer from event.addr and the reason from event.reason.
// Keep the original little-endian body for its legacy management frame path.
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#13385>
// <https://android.googlesource.com/kernel/amlogic-tv-modules/dhd-driver/+/refs/tags/android-tv-10.0.0_r0.1/bcmdhd.100.10.315.x/wl_cfg80211.c#13515>
fn departed(
    mac: [u8; 6],
    peer: [u8; 6],
    event_type: u32,
    body: &[u8],
) -> Result<event::Event<'_>, String> {
    Ok(event::Event {
        event_type,
        reason: association::reason_code(body)?.into(),
        ..associated(mac, peer, body)
    })
}

/// Only actual state changes produce an indication. A fresh authentication
/// also clears association but is not a disassociation notification.
pub(super) fn indication<'a>(
    mac: [u8; 6],
    old: &Peer,
    next: &Peer,
    request: &'a [u8],
) -> Result<Option<event::Event<'a>>, String> {
    if old.associated().is_none()
        && let Some(peer) = next.associated()
    {
        let ies = request.get(28..).ok_or("short association request")?;
        return Ok(Some(associated(mac, peer, ies)));
    }
    let kind = match request.first() {
        Some(0xa0) if old.associated().is_some() && next.associated().is_none() => {
            event::DISASSOC_IND
        }
        Some(0xc0) if old.authenticated().is_some() && next.authenticated().is_none() => {
            event::DEAUTH_IND
        }
        _ => return Ok(None),
    };
    let peer = old.authenticated().ok_or("missing departing peer")?;
    let body = request.get(24..).ok_or("short departure notification")?;
    departed(mac, peer, kind, body).map(Some)
}

pub(crate) fn validate_event(frame: &[u8], mac: [u8; 6]) -> Result<(), String> {
    let message = event::decode(frame)?;
    if matches!(
        message.event_type,
        event::ASSOC_IND | event::DISASSOC_IND | event::DEAUTH_IND
    ) {
        if !association::valid_peer(mac, message.address) {
            return Err("invalid saved event peer".into());
        }
        let expected = if message.event_type == event::ASSOC_IND {
            if !association::valid_elements(message.data) {
                return Err("invalid saved association elements".into());
            }
            associated(mac, message.address, message.data)
        } else {
            departed(mac, message.address, message.event_type, message.data)?
        };
        if message != expected {
            return Err("invalid saved peer indication".into());
        }
        Ok(())
    } else if message.event_type == event::LINK {
        if message != link(mac, message.flags == 1) {
            return Err("invalid saved BSS link event".into());
        }
        Ok(())
    } else {
        super::scan::validate_event(frame, mac)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_association_indications_require_a_peer_and_supported_request_elements() {
        let mac = [2, 0, 0, 0, 0, 1];
        let peer = [2, 0, 0, 0, 0, 2];
        let ies = [0, 1, b'a', 1, 4, 2, 4, 11, 22];
        let mut bytes = vec![0; event::OVERHEAD + ies.len()];
        event::encode(&associated(mac, peer, &ies), &mut bytes).unwrap();
        validate_event(&bytes, mac).unwrap();
        // Reject altered addresses, flags, status, reason, interface, SSID
        // lengths, a malformed RSN IE and a missing basic rate.
        for (at, value) in [
            (0, 3),
            (27, 1),
            (35, 1),
            (39, 1),
            (48, 3),
            (53, 1),
            (70, 1),
            (73, 0),
            (75, 48),
            (80, 12),
        ] {
            let mut bad = bytes.clone();
            bad[at] = value;
            assert!(validate_event(&bad, mac).is_err(), "byte {at}");
        }
    }

    #[test]
    fn saved_association_indication_retains_the_original_rsn_policy() {
        let mac = [2, 0, 0, 0, 0, 1];
        let peer = [2, 0, 0, 0, 0, 2];
        let mut ies = vec![0, 1, b'a', 1, 4, 2, 4, 11, 22];
        let offset = event::OVERHEAD + ies.len();
        ies.extend(Rsn::psk_ccmp().encode());
        let mut bytes = vec![0; event::OVERHEAD + ies.len()];
        event::encode(&associated(mac, peer, &ies), &mut bytes).unwrap();
        validate_event(&bytes, mac).unwrap();
        for index in [1, 7, 13, 19] {
            let mut bad = bytes.clone();
            bad[offset + index] ^= 1;
            assert!(validate_event(&bad, mac).is_err());
        }
    }

    #[test]
    fn saved_departure_requires_a_valid_peer_and_matching_reason() {
        let mac = [2, 0, 0, 0, 0, 1];
        let peer = [2, 0, 0, 0, 0, 2];
        let mut bytes = vec![0; event::OVERHEAD + 2];
        let msg = departed(mac, peer, event::DEAUTH_IND, &[3, 0]).unwrap();
        event::encode(&msg, &mut bytes).unwrap();
        validate_event(&bytes, mac).unwrap();
        for (at, value) in [(27, 1), (39, 8), (48, 1), (53, 1), (72, 0), (73, 1)] {
            let mut bad = bytes.clone();
            bad[at] = value;
            assert!(validate_event(&bad, mac).is_err());
        }
    }
}
