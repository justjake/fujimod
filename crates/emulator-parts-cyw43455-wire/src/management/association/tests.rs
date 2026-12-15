use super::*;
use serde_json::json;

const AP: Ap<'static> = Ap {
    bssid: [2, 1, 2, 3, 4, 5],
    ssid: b"A\x00\xff",
    hidden: true,
    channel: 6,
    interval_tu: 100,
    dtim_period: 3,
};
const PHONE: [u8; 6] = [2, 6, 7, 8, 9, 10];
const OPEN: &[u8] = &[0, 0, 1, 0, 0, 0];
const JOIN: &[u8] = &[1, 0, 10, 0, 0, 3, 65, 0, 255, 1, 2, 2, 4, 50, 2, 11, 22];

fn request(subtype: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = vec![subtype, 0, 0, 0];
    frame.extend(AP.bssid);
    frame.extend(PHONE);
    frame.extend(AP.bssid);
    frame.extend([0x10, 0]);
    frame.extend(body);
    frame
}

fn send(peer: &mut Peer, frame: &[u8]) -> Vec<u8> {
    peer.respond(&AP, 6, frame, 0x123).unwrap().unwrap()
}

fn authenticated() -> Peer {
    let mut peer = Peer::default();
    let response = send(&mut peer, &request(0xb0, OPEN));
    assert_eq!(&response[..4], &[0xb0, 0, 0, 0]);
    assert_eq!(&response[4..10], &PHONE);
    assert_eq!(&response[10..16], &AP.bssid);
    assert_eq!(&response[16..22], &AP.bssid);
    assert_eq!(&response[22..], &[0x30, 0x12, 0, 0, 2, 0, 0, 0]);
    assert_eq!(peer.associated(), None);
    peer
}

#[test]
fn open_system_exchange_requires_authentication_and_preserves_aid_on_retry() {
    let mut peer = Peer::default();
    let mut join = request(0, JOIN);
    let reject = send(&mut peer, &join);
    assert_eq!(reject[0], 0xc0);
    assert_eq!(&reject[24..], &[6, 0]);
    assert_eq!(peer.associated(), None);
    let mut peer = authenticated();
    let response = send(&mut peer, &join);
    assert_eq!(response[0], 0x10);
    assert_eq!(&response[4..10], &PHONE);
    assert_eq!(&response[24..30], &[1, 0, 0, 0, 1, 0xc0]);
    assert_eq!(&response[30..], &[RATES, EXT_RATES].concat());
    assert_eq!(peer.associated(), Some(PHONE));
    join[1] = 8;
    assert_eq!(send(&mut peer, &join), response);
    let mut other = request(0xb0, OPEN);
    other[15] += 1;
    assert_eq!(send(&mut peer, &other)[28], 1);
    assert_eq!(peer.associated(), Some(PHONE));
    send(&mut peer, &request(0xb0, OPEN));
    assert_eq!(peer.associated(), None);
}

#[test]
fn rejects_protected_or_incompatible_requests_without_installing_a_peer() {
    let mut idle = Peer::default();
    let shared = request(0xb0, &[1, 0, 1, 0, 0, 0]);
    assert_eq!(&send(&mut idle, &shared)[24..], &[1, 0, 2, 0, 13, 0]);
    idle.validate(None).unwrap();
    let mut peer = authenticated();
    for (index, byte, status) in [(0, 0x11, 10), (0, 2, 10), (6, 1, 12), (16, 12, 18)] {
        let mut join = request(0, JOIN);
        join[24 + index] = byte;
        assert_eq!(&send(&mut peer, &join)[26..30], &[status, 0, 0, 0]);
    }
    for extension in [
        &[48, 2, 1, 0][..],
        &[221, 4, 0, 0x50, 0xf2, 1],
        &[244, 1, 0],
    ] {
        let mut join = request(0, JOIN);
        join.extend(extension);
        assert_eq!(send(&mut peer, &join)[26], 10);
    }
    assert_eq!(peer.associated(), None);
}

#[test]
fn filters_addresses_channel_and_malformed_frames_without_state_change() {
    let mut peer = Peer::default();
    let auth = request(0xb0, OPEN);
    assert!(peer.respond(&AP, 1, &auth, 0).unwrap().is_none());
    assert!(peer.respond(&AP, 6, &auth, 4096).is_err());
    for index in [4, 16] {
        let mut bad = auth.clone();
        bad[index] ^= 2;
        assert!(peer.respond(&AP, 6, &bad, 0).unwrap().is_none());
    }
    for (index, byte) in [
        (0, 0x20),
        (1, 0x40),
        (1, 1),
        (10, 1),
        (22, 1),
        (26, 2),
        (28, 1),
    ] {
        let mut bad = auth.clone();
        bad[index] = byte;
        assert!(peer.respond(&AP, 6, &bad, 0).is_err());
    }
    for end in 0..auth.len() {
        assert!(peer.respond(&AP, 6, &auth[..end], 0).is_err());
    }
    peer.validate(None).unwrap();
    let mut peer = authenticated();
    let join = request(0, JOIN);
    for end in 0..join.len() {
        if end != 24 + 13 {
            // a complete request missing two basic rates
            assert!(peer.respond(&AP, 6, &join[..end], 0).is_err());
        }
    }
    for suffix in [&[0, 1, 1][..], &[1, 1, 2], &[50, 1, 2], &[221, 2, 1]] {
        let mut bad = join.clone();
        bad.extend(suffix);
        assert!(peer.respond(&AP, 6, &bad, 0).is_err());
    }
    assert_eq!(peer.associated(), None);
}

#[test]
fn checkpoint_binds_joined_peer_to_its_active_primary_bss() {
    let mut peer = authenticated();
    let saved = serde_json::to_value(&peer).unwrap();
    peer = serde_json::from_value(saved).unwrap();
    peer.validate(Some(&AP)).unwrap();
    send(&mut peer, &request(0, JOIN));
    let saved = serde_json::to_value(&peer).unwrap();
    let restored: Peer = serde_json::from_value(saved.clone()).unwrap();
    restored.validate(Some(&AP)).unwrap();
    assert_eq!(restored.associated(), Some(PHONE));
    assert!(restored.validate(None).is_err());
    for other in [
        Ap { channel: 11, ..AP },
        Ap { ssid: b"A", ..AP },
        Ap {
            bssid: [2; 6],
            ..AP
        },
    ] {
        assert!(restored.validate(Some(&other)).is_err());
    }
    for value in [json!(null), json!({"mac": PHONE})] {
        let mut bad = saved.clone();
        bad["identity"] = value;
        if let Ok(peer) = serde_json::from_value::<Peer>(bad) {
            assert!(peer.validate(Some(&AP)).is_err());
        }
    }
    for mac in [[255; 6], [0; 6], AP.bssid] {
        let mut bad = saved.clone();
        bad["identity"]["mac"] = json!(mac);
        let peer: Peer = serde_json::from_value(bad).unwrap();
        assert!(peer.validate(Some(&AP)).is_err());
    }
}

#[test]
fn malformed_off_channel_and_unrelated_departures_leave_the_peer_joined() {
    for subtype in [0xa0, 0xc0] {
        let mut peer = authenticated();
        send(&mut peer, &request(0, JOIN));
        for bad in [&[][..], &[1], &[0, 0], &[3, 0, 1]] {
            assert!(peer.respond(&AP, 6, &request(subtype, bad), 0).is_err());
        }
        let frame = request(subtype, &[1, 0]);
        let mut protected = frame.clone();
        protected[1] |= 0x40;
        assert!(peer.respond(&AP, 6, &protected, 0).is_err());
        assert!(peer.respond(&AP, 1, &frame, 0).unwrap().is_none());
        for at in [9, 15, 21] {
            let mut other = frame.clone();
            other[at] ^= 1;
            assert!(peer.respond(&AP, 6, &other, 0).unwrap().is_none());
        }
        assert_eq!(peer.associated(), Some(PHONE));
    }
}

#[test]
fn protected_association_requires_matching_policy_through_restore() {
    let ap = Rsn::psk_ccmp();
    let mut peer = Peer::default();
    let send_rsn =
        |p: &mut Peer, frame: &[u8]| p.respond_with_rsn(&AP, 6, frame, 7, ap).unwrap().unwrap();
    let auth = send_rsn(&mut peer, &request(0xb0, OPEN));
    assert_eq!(&auth[24..], &[0, 0, 2, 0, 0, 0]);
    assert!(peer.respond(&AP, 6, &request(0, JOIN), 8).is_err());
    let mut join = request(0, JOIN);
    assert_eq!(send_rsn(&mut peer, &join)[26], 10);
    join[24] |= 0x10;
    assert_eq!(send_rsn(&mut peer, &join)[26], 40);
    let element = ap.encode();
    let offset = join.len();
    join.extend(&element);
    let mut duplicate = join.clone();
    duplicate.extend(&element);
    assert!(peer.respond_with_rsn(&AP, 6, &duplicate, 9, ap).is_err());
    for (pos, replacement, code) in [
        (2, 2, 44),
        (7, 2, 41),
        (13, 2, 42),
        (19, 1, 43),
        (20, 0x40, 31),
        (20, 1, 45),
    ] {
        let mut incompatible = join.clone();
        incompatible[offset + pos] = replacement;
        let reply = send_rsn(&mut peer, &incompatible);
        assert_eq!(&reply[24..30], &[0x11, 0, code, 0, 0, 0]);
        assert_eq!(peer.associated(), None);
    }
    let saved = serde_json::to_value(&peer).unwrap();
    let mut restored: Peer = serde_json::from_value(saved).unwrap();
    restored.validate_with_rsn(&AP, ap).unwrap();
    let reply = send_rsn(&mut restored, &join);
    assert_eq!(&reply[24..30], &[0x11, 0, 0, 0, 1, 0xc0]);
    assert_eq!(restored.associated(), Some(PHONE));
    let saved = serde_json::to_value(&restored).unwrap();
    let mut restored: Peer = serde_json::from_value(saved).unwrap();
    assert!(restored.validate(Some(&AP)).is_err());
    let mut other = element.clone();
    other[20] = 0x0c;
    assert!(
        restored
            .validate_with_rsn(&AP, Rsn::decode(&other).unwrap())
            .is_err()
    );
    join[1] = 8;
    assert_eq!(send_rsn(&mut restored, &join), reply);
    assert!(
        restored
            .respond_with_rsn(&AP, 6, &request(0xc0, &[3, 0]), 10, ap)
            .unwrap()
            .is_none()
    );
    assert_eq!(restored.associated(), None);
    assert!(
        authenticated()
            .respond_with_rsn(&AP, 6, &join, 11, ap)
            .is_err()
    );
}
