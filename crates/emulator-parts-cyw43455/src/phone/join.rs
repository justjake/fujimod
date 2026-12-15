//! One bounded active scan of the virtual 2.4 GHz band followed by open
//! system authentication and WPA2-Personal association. No key exchange.
//! Frame layouts and profile limits follow crate::wire::management.
use crate::{sdio::CommandPort, wire::rsn::Rsn};

type Mac = [u8; 6];
const BROADCAST: Mac = [255; 6];
const BASIC: &[u8] = &[1, 4, 2, 4, 11, 22];

fn request(subtype: u8, ap: Mac, peer: Mac, sequence: u16, body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![subtype, 0, 0, 0];
    bytes.extend(ap);
    bytes.extend(peer);
    bytes.extend(ap);
    bytes.extend((sequence << 4).to_le_bytes());
    bytes.extend(body);
    bytes
}

fn response(frame: &[u8], subtype: u8, peer: Mac) -> Result<(Mac, &[u8]), String> {
    let (hdr, body) = frame
        .split_at_checked(24)
        .ok_or("short AP management response")?;
    let ap: Mac = hdr[10..16].try_into().unwrap();
    if hdr[0] != subtype
        || hdr[1] & !8 != 0
        || hdr[22] & 15 != 0
        || hdr[4..10] != peer
        || hdr[16..22] != ap
        || ap == peer
        || ap == [0; 6]
        || ap[0] & 1 != 0
    {
        return Err("unexpected AP management response".into());
    }
    Ok((ap, body))
}

// Consume the virtual AP's exact IE order. Extra selectors, duplicate IEs,
// malformed lengths and trailing elements cannot override the chosen BSS.
fn element<'a>(ies: &mut &'a [u8], id: u8) -> Result<&'a [u8], String> {
    let [kind, len, rest @ ..] = *ies else {
        return Err("missing AP element".into());
    };
    if *kind != id {
        return Err("unexpected AP element".into());
    }
    let (value, tail) = rest
        .split_at_checked(usize::from(*len))
        .ok_or("short AP element")?;
    *ies = tail;
    Ok(value)
}

fn rates(ies: &mut &[u8]) -> Result<(), String> {
    let rates = element(ies, 1)?;
    if !(4..=8).contains(&rates.len())
        || rates[..4] != [0x82, 0x84, 0x8b, 0x96]
        || rates[4..].iter().any(|rate| rate & 128 != 0)
    {
        return Err("incompatible AP basic rates".into());
    }
    Ok(())
}

fn extended(ies: &mut &[u8]) -> Result<(), String> {
    let rates = element(ies, 50)?;
    if rates.is_empty() || rates.iter().any(|rate| rate & 128 != 0) {
        return Err("incompatible extended AP rates".into());
    }
    Ok(())
}

fn vendor_tail(mut ies: &[u8]) -> Result<(), String> {
    while !ies.is_empty() {
        if element(&mut ies, 221)?.len() < 3 {
            return Err("vendor element missing complete OUI".into());
        }
    }
    Ok(())
}

fn discover(frame: &[u8], peer: Mac, channel: u8, ssid: &[u8]) -> Result<Mac, String> {
    let (ap, body) = response(frame, 0x50, peer)?;
    let (fixed, mut ies) = body.split_at_checked(12).ok_or("short probe response")?;
    if fixed[8..10] == [0, 0] || fixed[10..] != [17, 0] || element(&mut ies, 0)? != ssid {
        return Err("expected the requested protected infrastructure BSS".into());
    }
    rates(&mut ies)?;
    if element(&mut ies, 3)? != [channel] || element(&mut ies, 42)? != [0] {
        return Err("unexpected AP channel or ERP information".into());
    }
    extended(&mut ies)?;
    let rsn = ies;
    let len = element(&mut ies, 48)?.len() + 2;
    if Rsn::decode(&rsn[..len]) != Ok(Rsn::psk_ccmp()) {
        return Err("expected the virtual WPA2-Personal CCMP profile".into());
    }
    vendor_tail(ies)?;
    Ok(ap)
}

pub(super) fn join(
    port: &mut CommandPort,
    peer: Mac,
    ssid: &[u8],
) -> Result<Option<(Mac, u8)>, String> {
    scan(peer, ssid, |channel, frame| match frame[0] {
        0x40 => port.probe_response(channel, frame),
        _ => port.association_response(channel, frame),
    })
}

fn scan(
    peer: Mac,
    ssid: &[u8],
    mut exchange: impl FnMut(u8, &[u8]) -> Result<Option<Vec<u8>>, String>,
) -> Result<Option<(Mac, u8)>, String> {
    if !(1..=32).contains(&ssid.len()) || peer == [0; 6] || peer[0] & 1 != 0 {
        return Err("invalid simulated phone or SSID".into());
    }
    let mut ies = vec![0, ssid.len() as u8];
    ies.extend(ssid);
    ies.extend(BASIC);
    for channel in 1..=11u8 {
        let mut probe = request(0x40, BROADCAST, peer, u16::from(channel - 1), &ies);
        probe.extend([3, 1, channel]);
        let Some(reply) = exchange(channel, &probe)? else {
            continue;
        };
        let ap = discover(&reply, peer, channel, ssid)?;
        let auth = request(0xb0, ap, peer, 11, &[0, 0, 1, 0, 0, 0]);
        let reply = exchange(channel, &auth)?.ok_or("no authentication response")?;
        let (source, body) = response(&reply, 0xb0, peer)?;
        if source != ap || !body.starts_with(&[0, 0, 2, 0, 0, 0]) {
            return Err("AP authentication failed".into());
        }
        vendor_tail(&body[6..])?;
        let mut assoc = request(0, ap, peer, 12, &[17, 0, 10, 0]);
        assoc.extend(ies);
        assoc.extend(Rsn::psk_ccmp().encode());
        let reply = exchange(channel, &assoc)?.ok_or("no association response")?;
        let (source, body) = response(&reply, 0x10, peer)?;
        let (fixed, mut ies) = body
            .split_at_checked(6)
            .ok_or("short association response")?;
        if source != ap || fixed != [17, 0, 0, 0, 1, 0xc0] {
            return Err("AP association failed".into());
        }
        rates(&mut ies)?;
        extended(&mut ies)?;
        vendor_tail(ies)?;
        return Ok(Some((ap, channel)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::management::{Ap, association::Peer};

    const PHONE: Mac = [2, 0, 0, 0, 0, 2];
    const AP: Ap<'static> = Ap {
        bssid: [2, 0, 0, 0, 0, 1],
        ssid: b"a\0\xff",
        hidden: true,
        channel: 11,
        interval_tu: 100,
        dtim_period: 2,
    };

    #[test]
    fn bounded_scan_joins_hidden_binary_ssid_via_real_management_frames() {
        let mut peer = Peer::default();
        let mut count = 0;
        let found = scan(PHONE, AP.ssid, |channel, request| {
            count += 1;
            if channel != AP.channel {
                return Ok(None);
            }
            if request[0] == 0x40 {
                AP.probe_response_with_rsn(request, 1000, 0, Rsn::psk_ccmp())
            } else {
                peer.respond_with_rsn(&AP, channel, request, count, Rsn::psk_ccmp())
            }
        })
        .unwrap();
        assert_eq!(count, 13);
        assert_eq!(found, Some((AP.bssid, 11)));
        assert_eq!(peer.associated(), Some(PHONE));
        let mut attempts = 0;
        assert_eq!(
            scan(PHONE, b"other", |_, _| {
                attempts += 1;
                Ok(None)
            })
            .unwrap(),
            None
        );
        assert_eq!(attempts, 11);
        assert!(scan(PHONE, b"", |_, _| unreachable!()).is_err());
    }

    #[test]
    fn rejects_open_wrong_channel_wrong_ssid_and_damaged_responses() {
        let mut ies = vec![0, 3];
        ies.extend(AP.ssid);
        ies.extend(BASIC);
        let probe = request(0x40, BROADCAST, PHONE, 0, &ies);
        let open = AP.probe_response(&probe, 1, 1).unwrap().unwrap();
        assert!(discover(&open, PHONE, 11, AP.ssid).is_err());
        let good = AP
            .probe_response_with_rsn(&probe, 1, 1, Rsn::psk_ccmp())
            .unwrap()
            .unwrap();
        assert!(discover(&good, PHONE, 10, AP.ssid).is_err());
        assert!(discover(&good, PHONE, 11, b"a").is_err());
        for end in 0..good.len() {
            assert!(discover(&good[..end], PHONE, 11, AP.ssid).is_err());
        }
        for index in [0, 1, 4, 10, 16, 22, 34, good.len() - 3] {
            let mut bad = good.clone();
            bad[index] ^= 1;
            assert!(discover(&bad, PHONE, 11, AP.ssid).is_err());
        }
    }

    #[test]
    fn only_complete_vendor_elements_may_follow_management_responses() {
        for kind in [0x50, 0xb0, 0x10] {
            let attempt = |tail: &[u8]| {
                let mut peer = Peer::default();
                scan(PHONE, AP.ssid, |channel, req| {
                    if channel != AP.channel {
                        return Ok(None);
                    }
                    let mut reply = if req[0] == 0x40 {
                        AP.probe_response_with_rsn(req, 1, 1, Rsn::psk_ccmp())?
                    } else {
                        peer.respond_with_rsn(&AP, channel, req, 2, Rsn::psk_ccmp())?
                    }
                    .unwrap();
                    if reply[0] == kind {
                        reply.extend(tail);
                    }
                    Ok(Some(reply))
                })
            };
            let valid = [221, 3, 0, 1, 2, 221, 4, 3, 4, 5, 6];
            assert_eq!(attempt(&valid).unwrap(), Some((AP.bssid, AP.channel)));
            for bad in [
                &[221][..],
                &[221, 2, 0, 1],
                &[221, 4, 0, 1, 2],
                &[1, 1, 2],
                &Rsn::psk_ccmp().encode(),
            ] {
                assert!(attempt(&[valid.as_slice(), bad].concat()).is_err());
            }
        }
    }

    #[test]
    fn refusal_or_changed_bssid_never_reports_a_join() {
        for (kind, index) in [(0xb0, 28), (0xb0, 26), (0x10, 26), (0x10, 28), (0x10, 15)] {
            let mut peer = Peer::default();
            assert!(
                scan(PHONE, AP.ssid, |channel, req| {
                    if channel != AP.channel {
                        return Ok(None);
                    }
                    let mut reply = if req[0] == 0x40 {
                        AP.probe_response_with_rsn(req, 1, 1, Rsn::psk_ccmp())?
                    } else {
                        peer.respond_with_rsn(&AP, channel, req, 2, Rsn::psk_ccmp())?
                    }
                    .unwrap();
                    if reply[0] == kind {
                        reply[index] ^= 1;
                        if index == 15 {
                            reply[21] ^= 1;
                        }
                    }
                    Ok(Some(reply))
                })
                .is_err()
            );
        }
    }
}
