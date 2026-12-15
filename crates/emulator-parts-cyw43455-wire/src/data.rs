//! Three-address, legacy infrastructure Data MPDUs carrying Ethernet II via
//! RFC 1042 LLC/SNAP. Neither side includes an FCS. The caller handles
//! association, timing, sequence allocation and duplicate suppression.
//! No QoS, encryption, fragmentation, aggregation or power saving.
//!
//! IEEE 802.11 address mapping and frame/sequence control masks:
//! <https://github.com/torvalds/linux/blob/v6.18/include/linux/ieee80211.h#L31-L61>
//! Linux v6.18 encapsulation, including the bridge-tunnel exceptions:
//! <https://github.com/torvalds/linux/blob/v6.18/net/mac80211/tx.c#L2896-L2908>
//! <https://github.com/torvalds/linux/blob/v6.18/net/wireless/util.c#L2700-L2706>
//! <https://github.com/torvalds/linux/blob/v6.18/include/uapi/linux/if_ether.h#L32-L37>
//! <https://github.com/torvalds/linux/blob/v6.18/include/uapi/linux/if_ether.h#L123-L125>

const SNAP: [u8; 6] = [0xaa, 0xaa, 3, 0, 0, 0];
const MAX_PAYLOAD: usize = 1500;

#[derive(Clone, Copy)]
enum Direction {
    ToAp = 1,
    FromAp = 2,
}

fn unicast(mac: [u8; 6]) -> bool {
    mac != [0; 6] && mac[0] & 1 == 0
}

fn endpoints(ap: [u8; 6], peer: [u8; 6]) -> Result<(), String> {
    if ap == peer || !unicast(ap) || !unicast(peer) {
        return Err("invalid AP or peer address".into());
    }
    Ok(())
}

fn ethernet_fields(da: [u8; 6], sa: [u8; 6], protocol: &[u8]) -> Result<(), String> {
    if da == [0; 6] || !unicast(sa) {
        return Err("invalid Ethernet addresses".into());
    }
    match u16::from_be_bytes([protocol[0], protocol[1]]) {
        0..=0x05ff => Err("expected Ethernet II EtherType".into()),
        0x80f3 | 0x8137 => Err("bridge-tunnel encapsulation unsupported".into()),
        _ => Ok(()),
    }
}

fn addressed_to(peer: [u8; 6], da: [u8; 6]) -> bool {
    da == peer || da[0] & 1 != 0
}

impl Direction {
    fn encode(
        self,
        ap: [u8; 6],
        peer: [u8; 6],
        ethernet: &[u8],
        sequence: u16,
    ) -> Result<Vec<u8>, String> {
        endpoints(ap, peer)?;
        if !(14..=14 + MAX_PAYLOAD).contains(&ethernet.len()) || sequence > 4095 {
            return Err("invalid Ethernet length or 12-bit sequence".into());
        }
        let da = ethernet[..6].try_into().unwrap();
        let sa = ethernet[6..12].try_into().unwrap();
        ethernet_fields(da, sa, &ethernet[12..])?;
        let addresses = match self {
            Self::ToAp if sa == peer => [ap, peer, da],
            Self::FromAp if addressed_to(peer, da) => [da, ap, sa],
            _ => return Err("Ethernet frame outside the associated link".into()),
        };
        let mut frame = Vec::with_capacity(ethernet.len() + 18);
        frame.extend([8, self as u8, 0, 0]);
        for address in addresses {
            frame.extend(address);
        }
        frame.extend((sequence << 4).to_le_bytes());
        frame.extend(SNAP);
        frame.extend_from_slice(&ethernet[12..]);
        Ok(frame)
    }

    fn decode(self, ap: [u8; 6], peer: [u8; 6], mpdu: &[u8]) -> Result<Option<Vec<u8>>, String> {
        endpoints(ap, peer)?;
        if !(32..=32 + MAX_PAYLOAD).contains(&mpdu.len()) {
            return Err("invalid legacy data MPDU length".into());
        }
        // Retry does not change the wire layout. All other flags beyond
        // the selected DS direction are outside this profile.
        if mpdu[0] != 8 || mpdu[1] & !8 != self as u8 || mpdu[22] & 15 != 0 {
            return Err("unsupported data frame control or fragment".into());
        }
        let receiver = mpdu[4..10].try_into().unwrap();
        let transmitter: [u8; 6] = mpdu[10..16].try_into().unwrap();
        let third = mpdu[16..22].try_into().unwrap();
        let (da, sa) = match self {
            Self::ToAp if receiver == ap && transmitter == peer => (third, peer),
            Self::FromAp if transmitter == ap && addressed_to(peer, receiver) => (receiver, third),
            _ => return Ok(None),
        };
        if mpdu[24..30] != SNAP {
            return Err("expected RFC 1042 LLC/SNAP".into());
        }
        ethernet_fields(da, sa, &mpdu[30..])?;
        let mut ethernet = Vec::with_capacity(mpdu.len() - 18);
        ethernet.extend(da);
        ethernet.extend(sa);
        ethernet.extend_from_slice(&mpdu[30..]);
        Ok(Some(ethernet))
    }
}

/// Encode an AP transmission to the associated peer or a group address.
pub fn from_ap(
    ap: [u8; 6],
    peer: [u8; 6],
    ethernet: &[u8],
    sequence: u16,
) -> Result<Vec<u8>, String> {
    Direction::FromAp.encode(ap, peer, ethernet, sequence)
}

/// Receive one peer transmission at the AP. Ignore other links.
pub fn to_ap(ap: [u8; 6], peer: [u8; 6], mpdu: &[u8]) -> Result<Option<Vec<u8>>, String> {
    Direction::ToAp.decode(ap, peer, mpdu)
}

/// Encode a peer transmission. Three-address uplinks require the peer's own source MAC.
pub fn from_peer(
    ap: [u8; 6],
    peer: [u8; 6],
    ethernet: &[u8],
    sequence: u16,
) -> Result<Vec<u8>, String> {
    Direction::ToAp.encode(ap, peer, ethernet, sequence)
}

/// Receive an AP transmission at the peer. Ignore other BSSIDs and unrelated unicasts.
pub fn to_peer(ap: [u8; 6], peer: [u8; 6], mpdu: &[u8]) -> Result<Option<Vec<u8>>, String> {
    Direction::FromAp.decode(ap, peer, mpdu)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AP: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const PEER: [u8; 6] = [2, 0, 0, 0, 0, 2];
    const HOST: [u8; 6] = [2, 0, 0, 0, 0, 3];

    fn frame(da: [u8; 6], sa: [u8; 6]) -> Vec<u8> {
        [da.as_slice(), &sa, &[8, 6, 1, 2, 3, 4]].concat()
    }

    #[test]
    fn uplink_and_downlink_have_distinct_address_tables() {
        let up = frame(HOST, PEER);
        let down = frame(PEER, HOST);
        let uplink = from_peer(AP, PEER, &up, 0x123).unwrap();
        let downlink = from_ap(AP, PEER, &down, 0xfff).unwrap();
        assert_eq!(&uplink[..4], &[8, 1, 0, 0]);
        assert_eq!(&uplink[4..22], &[AP, PEER, HOST].concat());
        assert_eq!(
            &uplink[22..],
            &[0x30, 0x12, 170, 170, 3, 0, 0, 0, 8, 6, 1, 2, 3, 4]
        );
        assert_eq!(&downlink[..4], &[8, 2, 0, 0]);
        assert_eq!(&downlink[4..22], &[PEER, AP, HOST].concat());
        assert_eq!(&downlink[22..24], &[0xf0, 0xff]);
        assert_eq!(to_ap(AP, PEER, &uplink).unwrap(), Some(up));
        assert_eq!(to_peer(AP, PEER, &downlink).unwrap(), Some(down));
        assert!(to_ap(AP, PEER, &downlink).is_err());
        assert!(to_peer(AP, PEER, &uplink).is_err());
    }

    #[test]
    fn group_frames_preserve_payload_and_retry_is_decodable() {
        for group in [[255; 6], [1, 0, 94, 0, 0, 1]] {
            let mut up = frame(group, PEER);
            up.resize(1514, 42);
            let mut bytes = from_peer(AP, PEER, &up, 0).unwrap();
            bytes[1] |= 8;
            assert_eq!(to_ap(AP, PEER, &bytes).unwrap(), Some(up));
            let down = frame(group, AP);
            let bytes = from_ap(AP, PEER, &down, 1).unwrap();
            assert_eq!(to_peer(AP, PEER, &bytes).unwrap(), Some(down));
        }
    }

    #[test]
    fn filters_other_links_and_rejects_spoofed_peer_source() {
        assert!(from_peer(AP, PEER, &frame(AP, HOST), 1).is_err());
        assert!(from_ap(AP, PEER, &frame(HOST, AP), 1).is_err());
        let up = from_peer(AP, PEER, &frame(AP, PEER), 1).unwrap();
        let down = from_ap(AP, PEER, &frame(PEER, AP), 1).unwrap();
        for (ap, peer) in [(HOST, PEER), (AP, HOST)] {
            assert_eq!(to_ap(ap, peer, &up).unwrap(), None);
            assert_eq!(to_peer(ap, peer, &down).unwrap(), None);
        }
        for bad in [[0; 6], [1; 6], PEER] {
            assert!(to_ap(bad, PEER, &up).is_err());
        }
        assert!(from_ap(AP, PEER, &frame(PEER, [255; 6]), 1).is_err());
    }

    #[test]
    fn rejects_bad_sizes_control_snap_and_unsupported_protocols() {
        let mut ethernet = frame(AP, PEER);
        let bytes = from_peer(AP, PEER, &ethernet, 0).unwrap();
        for end in 0..14 {
            assert!(from_peer(AP, PEER, &ethernet[..end], 0).is_err());
        }
        for end in 0..32 {
            assert!(to_ap(AP, PEER, &bytes[..end]).is_err());
        }
        assert!(from_peer(AP, PEER, &ethernet, 4096).is_err());
        for (index, value) in [
            (0, 0x88),
            (0, 0x48),
            (1, 3),
            (1, 5),
            (1, 0x41),
            (1, 0x11),
            (22, 1),
            (24, 0),
            (26, 0),
            (29, 0xf8),
        ] {
            let mut bad = bytes.clone();
            bad[index] = value;
            assert!(to_ap(AP, PEER, &bad).is_err());
        }
        for protocol in [1500u16, 0x05ff, 0x80f3, 0x8137] {
            ethernet[12..14].copy_from_slice(&protocol.to_be_bytes());
            let mut bad = bytes.clone();
            bad[30..32].copy_from_slice(&protocol.to_be_bytes());
            assert!(from_peer(AP, PEER, &ethernet, 0).is_err());
            assert!(to_ap(AP, PEER, &bad).is_err());
        }
        let mut large = bytes;
        large.resize(1533, 0);
        assert!(to_ap(AP, PEER, &large).is_err());
        let mut large = frame(AP, PEER);
        large.resize(1515, 0);
        assert!(from_peer(AP, PEER, &large, 0).is_err());
    }
}
