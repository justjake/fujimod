//! Raw function-two transfers for a virtual primary AP. The one
//! millisecond transition is a model deadline, independent of host time.
use super::*;

const STATUS: u32 = 0x18004020;
const FRAME: u32 = 0x40;

fn port() -> CommandPort {
    let mut radio = fullmac_port(0x248000, MAC);
    prepare_fullmac(&mut radio);
    write_backplane_word(&mut radio, 0x18102408, 1);
    write_backplane_word(&mut radio, 0x18004024, FRAME);
    radio
}

fn acknowledge(radio: &mut CommandPort) {
    write_backplane_word(radio, STATUS, FRAME);
    assert!(!radio.irq());
}

fn starting(subscribe: bool) -> CommandPort {
    configure(subscribe, 0, 0)
}

fn configure(subscribe: bool, wsec: u32, wpa_auth: u32) -> CommandPort {
    let mut radio = port();
    let mut mask = b"event_msgs\0".to_vec();
    mask.extend([0; 20]);
    if subscribe {
        mask[11 + 16 / 8] = 1; // WLC_E_LINK
    }
    control_exchange(&mut radio, 255, 263, &mask, 0, &[]);
    control_exchange(&mut radio, 0, 263, b"chanspec\0\x01\x10\0\0", 0, &[]);
    control_exchange(&mut radio, 1, 76, &100u32.to_le_bytes(), 0, &[]);
    control_exchange(&mut radio, 2, 78, &2u32.to_le_bytes(), 0, &[]);
    for (seq, key, value) in [(3, "auth", 0), (4, "wsec", wsec), (5, "wpa_auth", wpa_auth)] {
        let input = [key.as_bytes(), &[0], &value.to_le_bytes()].concat();
        control_exchange(&mut radio, seq, 263, &input, 0, &[]);
    }
    control_exchange(&mut radio, 6, 3, &[0; 4], 0, &[]);
    control_exchange(&mut radio, 7, 263, b"apsta\0\x01\0\0\0", 0, &[]);
    control_exchange(&mut radio, 8, 20, &1u32.to_le_bytes(), 0, &[]);
    control_exchange(&mut radio, 9, 118, &1u32.to_le_bytes(), 0, &[]);
    control_exchange(&mut radio, 10, 86, &[0; 4], 0, &[]);
    control_exchange(&mut radio, 11, 2, &1u32.to_le_bytes(), 0, &[]);
    let mut ssid = [0; 36];
    ssid[0] = 5;
    ssid[4..9].copy_from_slice(b"probe");
    control_exchange(&mut radio, 12, 26, &ssid, 0, &[]);
    // SET_SSID success precedes the BSSID becoming available.
    control_exchange(&mut radio, 13, 23, &[0; 6], -17, &[]);
    acknowledge(&mut radio);
    assert_eq!(radio.next_poll_ms(), Some(1));
    radio.poll(0).unwrap();
    assert!(!radio.irq());
    radio
}

// The nine-bit CMD53 byte count encodes a 512-byte request as zero.
fn byte_count(size: usize) -> u32 {
    assert!((1..=512).contains(&size));
    (size & 511) as u32
}

fn read_fifo(radio: &mut CommandPort, out: &mut [u8], now: u64) {
    let read = cmd53(false, 2, false, false, FIFO, byte_count(out.len()));
    radio
        .complete(0x353a0011, read, out.len() as u16, 1, out, now)
        .unwrap();
}

fn check_link(packet: &[u8], sequence: u8, up: bool) {
    let (frame, used) = wire::decode_sdpcm(packet).unwrap().unwrap();
    assert_eq!(frame.header.channel, Channel::Event);
    assert_eq!(frame.header.sequence, sequence);
    assert_eq!(used, 12 + 4 + wire::event::OVERHEAD);
    assert!(packet[used..].iter().all(|&x| x == 0));
    let bdc = wire::decode_bdc(frame.payload).unwrap();
    assert_eq!(bdc.header.interface, 0);
    let event = wire::event::decode(bdc.ethernet).unwrap();
    assert_eq!(event.event_type, 16);
    assert_eq!(event.flags, u16::from(up));
    assert_eq!(event.status, 0);
    assert_eq!(event.reason, if up { 0 } else { 4 }); // WLC_E_LINK_BSSCFG_DIS
    assert_eq!((event.destination, event.address), (MAC, MAC));
    assert_eq!((event.ifidx, event.bsscfgidx), (0, 0));
    assert!(event.data.is_empty());
}

#[test]
fn link_edges_survive_start_and_partial_fifo_checkpoints() {
    let mut radio = starting(true);
    let mut restored = port();
    restored
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    assert!(!restored.irq());
    assert_eq!(restored.next_poll_ms(), Some(1));
    restored.poll(1).unwrap();
    assert!(restored.irq());
    assert_eq!(backplane_word(&mut restored, STATUS) & FRAME, FRAME);
    assert_eq!(restored.next_poll_ms(), None);

    let mut packet = [0xaa; 128];
    read_fifo(&mut restored, &mut packet[..32], 1);
    radio
        .restore_checkpoint(&restored.checkpoint().unwrap())
        .unwrap();
    assert!(radio.irq());
    acknowledge(&mut radio);
    read_fifo(&mut radio, &mut packet[32..], 1);
    check_link(&packet, 15, true);
    assert!(!radio.irq());
    read_fifo(&mut radio, &mut packet, 1);
    assert_eq!(packet, [0; 128]);

    control_exchange_at(&mut radio, 14, 23, &[0; 6], 0, &MAC, 1);
    control_exchange_at(&mut radio, 15, 3, &[0; 4], 0, &[], 1);
    acknowledge(&mut radio);
    assert_eq!(radio.next_poll_ms(), Some(2));
    radio.poll(2).unwrap();
    assert!(radio.irq());
    read_fifo(&mut radio, &mut packet, 2);
    check_link(&packet, 18, false);
    acknowledge(&mut radio);
    assert_eq!(radio.next_poll_ms(), None);
    control_exchange_at(&mut radio, 16, 23, &[0; 6], -17, &[], 2);
}

#[test]
fn masking_link_suppresses_delivery_but_not_activation() {
    let mut radio = starting(false);
    radio.poll(1).unwrap();
    assert!(!radio.irq());
    assert_eq!(radio.next_poll_ms(), None);
    let mut packet = [0xaa; 128];
    read_fifo(&mut radio, &mut packet, 1);
    assert_eq!(packet, [0; 128]);
    control_exchange_at(&mut radio, 14, 23, &[0; 6], 0, &MAC, 1);
    control_exchange_at(&mut radio, 15, 3, &[0; 4], 0, &[], 1);
    acknowledge(&mut radio);
    radio.poll(2).unwrap();
    assert!(!radio.irq());
    read_fifo(&mut radio, &mut packet, 2);
    assert_eq!(packet, [0; 128]);
    control_exchange_at(&mut radio, 16, 23, &[0; 6], -17, &[], 2);
}

#[test]
fn down_before_activation_cancels_the_pending_link() {
    let mut radio = starting(true);
    control_exchange(&mut radio, 14, 3, &[], 0, &[]);
    acknowledge(&mut radio);
    assert_eq!(radio.next_poll_ms(), None);
    radio.poll(20).unwrap();
    assert!(!radio.irq());
    control_exchange_at(&mut radio, 15, 23, &[0; 6], -17, &[], 20);
}

const PEER: [u8; 6] = [2, 0, 0, 0, 0, 3];

fn request(subtype: u8, sequence: u16, fixed: &[u8]) -> Vec<u8> {
    let mut frame = vec![subtype, 0, 0, 0];
    frame.extend(MAC);
    frame.extend(PEER);
    frame.extend(MAC);
    frame.extend((sequence << 4).to_le_bytes());
    frame.extend(fixed);
    if matches!(subtype, 0 | 0x40) {
        frame.extend([0, 5]);
        frame.extend(b"probe");
        frame.extend([1, 4, 0x82, 0x84, 0x8b, 0x96]);
    }
    frame
}

fn join(radio: &mut CommandPort) {
    let auth = request(0xb0, 1, &[0, 0, 1, 0, 0, 0]);
    assert!(radio.association_response(6, &auth).unwrap().is_none());
    let reply = radio.association_response(1, &auth).unwrap().unwrap();
    assert_eq!(&reply[24..], &[0, 0, 2, 0, 0, 0]);
    assert_eq!(radio.associated_peer(), None);
    let assoc = request(0, 2, &[1, 0, 10, 0]);
    let reply = radio.association_response(1, &assoc).unwrap().unwrap();
    assert_eq!(reply[0], 0x10);
    assert_eq!(&reply[26..30], &[0, 0, 1, 0xc0]);
    assert_eq!(radio.associated_peer(), Some(PEER));
}

#[test]
fn sdiod_radio_obeys_host_activation_channel_and_power() {
    let probe = request(0x40, 0, &[]);
    let mut radio = starting(false);
    assert_eq!(radio.next_beacon_ms(), None);
    assert!(radio.probe_response(1, &probe).unwrap().is_none());
    radio.poll(1).unwrap();
    assert_eq!(radio.next_beacon_ms(), Some(1));
    let beacon = radio.beacon().unwrap().unwrap();
    assert_eq!(beacon[0], 0x80);
    assert_eq!(&beacon[10..16], &MAC);
    assert_eq!(&beacon[32..34], &100u16.to_le_bytes());
    assert_eq!(radio.next_beacon_ms(), Some(104));
    assert!(radio.beacon().unwrap().is_none());
    assert!(radio.probe_response(6, &probe).unwrap().is_none());
    let response = radio.probe_response(1, &probe).unwrap().unwrap();
    assert_eq!(response[0], 0x50);
    assert_eq!(&response[4..10], &PEER);
    join(&mut radio);
    assert!(!radio.irq());

    let mut resumed = port();
    resumed
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    assert_eq!(resumed.associated_peer(), Some(PEER));
    for enabled in [0, 2, 4] {
        direct(&mut resumed, true, 0, 2, enabled).unwrap();
        assert_eq!(resumed.next_beacon_ms(), None);
        assert_eq!(resumed.associated_peer(), None);
        assert!(resumed.probe_response(1, &probe).unwrap().is_none());
    }
    direct(&mut resumed, true, 0, 2, 6).unwrap();
    assert_eq!(resumed.associated_peer(), Some(PEER));
    control_exchange_at(&mut resumed, 14, 38, &[1, 0, 1, 0], 0, &[], 1);
    assert_eq!(resumed.associated_peer(), None);
    assert_eq!(resumed.next_beacon_ms(), None);
    assert!(resumed.probe_response(1, &probe).unwrap().is_none());
    resumed.poll(104).unwrap();
    assert!(resumed.beacon().unwrap().is_none());
}

#[test]
fn peer_uplink_reaches_the_host_fifo_and_obeys_interrupt_masks() {
    let ethernet = [MAC.as_slice(), &PEER, &[8, 6, 1, 2, 3, 4]].concat();
    let mut mpdu = wire::data::from_peer(MAC, PEER, &ethernet, 5).unwrap();
    let mut radio = starting(false);
    radio.poll(1).unwrap();
    assert!(!radio.receive_data(1, &mpdu).unwrap());
    join(&mut radio);
    assert!(!radio.receive_data(6, &mpdu).unwrap());
    direct(&mut radio, true, 0, 2, 2).unwrap();
    assert!(!radio.receive_data(1, &mpdu).unwrap());
    direct(&mut radio, true, 0, 2, 6).unwrap();
    assert_eq!(backplane_word(&mut radio, STATUS) & FRAME, 0);
    // Mask at SDIOD, then unmask the already latched arrival.
    write_backplane_word(&mut radio, 0x18004024, 0);
    assert!(radio.receive_data(1, &mpdu).unwrap());
    assert!(!radio.irq());
    assert_eq!(backplane_word(&mut radio, STATUS) & FRAME, FRAME);
    write_backplane_word(&mut radio, 0x18004024, FRAME);
    assert!(radio.irq());
    acknowledge(&mut radio);
    mpdu[1] |= 8; // Retry of the same sequence.
    assert!(!radio.receive_data(1, &mpdu).unwrap());
    assert!(!radio.irq());
    let mut packet = [0; 128];
    read_fifo(&mut radio, &mut packet, 1);
    let (frame, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(frame.header.channel, Channel::Data);
    assert_eq!(frame.header.sequence, 15);
    let bdc = wire::decode_bdc(frame.payload).unwrap();
    assert_eq!(bdc.ethernet, ethernet);
    assert_eq!(bdc.header.interface, 0);
    read_fifo(&mut radio, &mut packet, 1);
    assert_eq!(packet, [0; 128]);
    let fresh = wire::data::from_peer(MAC, PEER, &ethernet, 6).unwrap();
    assert!(radio.receive_data(1, &fresh).unwrap());
    assert!(radio.irq());
}

fn queue_downlink(radio: &mut CommandPort, sequence: u8, ethernet: &[u8]) {
    let mut bdc = [0; 512];
    let n = wire::encode_bdc(
        wire::BdcHeader {
            priority: 0,
            interface: 0,
            checksum_requested: false,
            checksum_verified: false,
        },
        ethernet,
        &mut bdc,
    )
    .unwrap();
    let mut packet = [0; 512];
    let n = wire::encode_sdpcm(
        SdpcmHeader {
            sequence,
            channel: Channel::Data,
            next_length_units: 0,
            flow_control: 0,
            transmit_window: 0,
        },
        &[],
        &bdc[..n],
        &mut packet,
    )
    .unwrap();
    let send = cmd53(true, 2, false, false, FIFO, byte_count(n));
    radio
        .complete(0x353a0001, send, n as u16, 1, &mut packet[..n], 1)
        .unwrap();
}

#[test]
fn host_downlink_and_credit_survive_restore_independently() {
    let mut radio = starting(false);
    radio.poll(1).unwrap();
    join(&mut radio);
    let ethernet = [PEER.as_slice(), &MAC, &[8, 6, 5, 6, 7, 8]].concat();
    queue_downlink(&mut radio, 14, &ethernet);
    let mut packet = [0; 128];
    let mut restored = port();
    restored
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    direct(&mut restored, true, 0, 2, 2).unwrap();
    assert!(restored.take_data().is_none());
    direct(&mut restored, true, 0, 2, 6).unwrap();
    let mpdu = restored.take_data().unwrap();
    assert_eq!(
        wire::data::to_peer(MAC, PEER, &mpdu).unwrap().unwrap(),
        ethernet
    );
    assert!(restored.take_data().is_none());
    assert!(restored.irq());
    read_fifo(&mut restored, &mut packet, 1);
    let (credit, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(credit.header.channel, Channel::Data);
    assert!(credit.payload.is_empty());
}

fn subscribed_ap() -> CommandPort {
    let mut radio = starting(false);
    radio.poll(1).unwrap();
    let mut mask = b"event_msgs\0".to_vec();
    mask.extend([0; 20]);
    mask[12] = 1; // WLC_E_ASSOC_IND, independent of LINK.
    control_exchange_at(&mut radio, 14, 263, &mask, 0, &[], 1);
    acknowledge(&mut radio);
    radio
}

#[test]
fn subscribed_join_queues_original_ies_once_across_restore_and_retry() {
    let mut radio = subscribed_ap();
    let mut assoc = request(0, 2, &[1, 0, 10, 0]);
    assoc.extend([50, 2, 48, 72]);
    let rejected = radio.association_response(1, &assoc).unwrap().unwrap();
    assert_eq!(rejected[0], 0xc0);
    let auth = request(0xb0, 1, &[0, 0, 1, 0, 0, 0]);
    radio.association_response(1, &auth).unwrap().unwrap();
    let mut wrong = assoc.clone();
    wrong[30] ^= 1;
    let rejected = radio.association_response(1, &wrong).unwrap().unwrap();
    assert_eq!(rejected[26], 12);
    assert_eq!(radio.associated_peer(), None);
    assert!(!radio.irq());

    let joined = radio.association_response(1, &assoc).unwrap().unwrap();
    assert_eq!(&joined[26..30], &[0, 0, 1, 0xc0]);
    assert!(radio.irq());
    assert_eq!(backplane_word(&mut radio, STATUS) & FRAME, FRAME);
    let mut resumed = port();
    resumed
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    assert!(resumed.irq());
    acknowledge(&mut resumed);
    assoc[1] |= 8; // Retry after the original response was lost.
    let retry = resumed.association_response(1, &assoc).unwrap().unwrap();
    assert_eq!(&retry[24..], &joined[24..]);
    assert!(!resumed.irq());

    let mut packet = [0; 128];
    read_fifo(&mut resumed, &mut packet, 1);
    let (frame, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(frame.header.channel, Channel::Event);
    assert_eq!(frame.header.sequence, 16);
    let bdc = wire::decode_bdc(frame.payload).unwrap();
    let event = wire::event::decode(bdc.ethernet).unwrap();
    assert_eq!(event.event_type, 8);
    assert_eq!((event.destination, event.address), (MAC, PEER));
    assert_eq!((event.flags, event.status, event.reason), (0, 0, 0));
    assert_eq!((event.ifidx, event.bsscfgidx), (0, 0));
    assert_eq!(event.data, &assoc[28..]);
    read_fifo(&mut resumed, &mut packet, 1);
    assert_eq!(packet, [0; 128]);
    // A new authentication followed by a fresh association is a new edge.
    join(&mut resumed);
    assert!(resumed.irq());
}

#[test]
fn subscribed_join_can_retry_after_host_fifo_pressure() {
    let mut radio = subscribed_ap();
    // Each authentication restarts peer state. Leave successful association
    // indications queued until the station's 32-frame host FIFO is full.
    for _ in 0..32 {
        join(&mut radio);
    }
    acknowledge(&mut radio);
    let auth = request(0xb0, 3, &[0, 0, 1, 0, 0, 0]);
    let auth_reply = radio.association_response(1, &auth).unwrap().unwrap();
    let assoc = request(0, 4, &[1, 0, 10, 0]);
    assert!(radio.association_response(1, &assoc).is_err());
    assert_eq!(radio.associated_peer(), None);
    assert!(!radio.irq());
    let mut resumed = port();
    resumed
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    read_fifo(&mut resumed, &mut [0; 128], 1);
    let reply = resumed.association_response(1, &assoc).unwrap().unwrap();
    let seq = |frame: &[u8]| u16::from_le_bytes([frame[22], frame[23]]) >> 4;
    assert_eq!(seq(&reply), seq(&auth_reply) + 1);
    assert_eq!(resumed.associated_peer(), Some(PEER));
    assert!(resumed.irq());
}

#[test]
fn peer_departure_is_reported_once_and_clears_stale_data_across_restore() {
    for (subtype, kind, reason) in [(0xa0, 12u32, 8u16), (0xc0, 6, 3)] {
        let mut radio = starting(false);
        radio.poll(1).unwrap();
        join(&mut radio);
        let mut mask = b"event_msgs\0".to_vec();
        mask.extend([0; 20]);
        mask[11 + kind as usize / 8] |= 1 << (kind % 8);
        control_exchange_at(&mut radio, 14, 263, &mask, 0, &[], 1);
        let downlink = [PEER.as_slice(), &MAC, &[8, 6, 1, 2]].concat();
        queue_downlink(&mut radio, 15, &downlink);
        let mut packet = [0; 128];
        read_fifo(&mut radio, &mut packet, 1); // Host credit only.
        let uplink = [MAC.as_slice(), &PEER, &[8, 6, 3, 4]].concat();
        let mut mpdu = wire::data::from_peer(MAC, PEER, &uplink, 29).unwrap();
        assert!(radio.receive_data(1, &mpdu).unwrap());
        read_fifo(&mut radio, &mut packet, 1);
        mpdu[1] |= 8;
        assert!(!radio.receive_data(1, &mpdu).unwrap());
        acknowledge(&mut radio);

        let mut depart = request(subtype, 3, &reason.to_le_bytes());
        assert!(radio.association_response(1, &depart).unwrap().is_none());
        assert!(radio.irq());
        assert_eq!(radio.associated_peer(), None);
        assert!(!radio.receive_data(1, &mpdu).unwrap());
        let mut copy = port();
        copy.restore_checkpoint(&radio.checkpoint().unwrap())
            .unwrap();
        assert!(copy.irq());
        assert!(copy.take_data().is_none());
        acknowledge(&mut copy);
        depart[1] |= 8;
        assert!(copy.association_response(1, &depart).unwrap().is_none());
        assert!(!copy.irq());
        read_fifo(&mut copy, &mut packet, 1);
        let (frame, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
        assert_eq!(frame.header.channel, Channel::Event);
        let bdc = wire::decode_bdc(frame.payload).unwrap();
        let event = wire::event::decode(bdc.ethernet).unwrap();
        assert_eq!((event.event_type, event.address), (kind, PEER));
        assert_eq!(
            (event.status, event.flags, event.reason),
            (0, 0, reason.into())
        );
        assert_eq!(event.data, reason.to_le_bytes());
        read_fifo(&mut copy, &mut packet, 1);
        assert_eq!(packet, [0; 128]);

        let assoc = request(0, 4, &[1, 0, 10, 0]);
        let response = copy.association_response(1, &assoc).unwrap().unwrap();
        if subtype == 0xa0 {
            assert_eq!(response[0], 0x10);
        } else {
            assert_eq!(response[0], 0xc0);
            assert_eq!(copy.associated_peer(), None);
            join(&mut copy);
        }
        assert_eq!(copy.associated_peer(), Some(PEER));
        assert!(copy.take_data().is_none());
        assert!(copy.receive_data(1, &mpdu).unwrap());
    }
}

#[test]
fn masked_departure_and_authenticated_only_deauth_use_independent_subscriptions() {
    let mut radio = starting(false);
    radio.poll(1).unwrap();
    join(&mut radio);
    let mut mask = b"event_msgs\0".to_vec();
    mask.extend([0; 20]);
    mask[11] = 1 << 6;
    control_exchange_at(&mut radio, 14, 263, &mask, 0, &[], 1);
    acknowledge(&mut radio);
    radio
        .association_response(1, &request(0xa0, 3, &[8, 0]))
        .unwrap();
    assert!(!radio.irq());
    assert_eq!(radio.associated_peer(), None);
    radio
        .association_response(1, &request(0xc0, 4, &[3, 0]))
        .unwrap();
    assert!(radio.irq());
    let mut packet = [0; 128];
    read_fifo(&mut radio, &mut packet, 1);
    let (frame, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    let bdc = wire::decode_bdc(frame.payload).unwrap();
    assert_eq!(wire::event::decode(bdc.ethernet).unwrap().event_type, 6);
}

fn protected_join() -> CommandPort {
    let mut radio = configure(false, 0x44, 0x80);
    radio.poll(1).unwrap();
    let auth = request(0xb0, 1, &[0, 0, 1, 0, 0, 0]);
    radio.association_response(1, &auth).unwrap().unwrap();
    let mut assoc = request(0, 2, &[0x11, 0, 10, 0]);
    assoc.extend(wire::rsn::Rsn::psk_ccmp().encode());
    let reply = radio.association_response(1, &assoc).unwrap().unwrap();
    assert_eq!(&reply[24..30], &[0x11, 0, 0, 0, 1, 0xc0]);
    radio
}

#[test]
fn protected_bss_admits_only_unicast_eapol_before_key_installation() {
    let mut radio = protected_join();
    let inbound = |dest: [u8; 6], kind: [u8; 2]| {
        let ethernet = [dest.as_slice(), &PEER, &kind, &[2, 1, 0, 0]].concat();
        wire::data::from_peer(MAC, PEER, &ethernet, 3).unwrap()
    };
    assert!(!radio.receive_data(1, &inbound(MAC, [8, 0])).unwrap());
    assert!(
        !radio
            .receive_data(1, &inbound([255; 6], [0x88, 0x8e]))
            .unwrap()
    );
    assert!(!radio.irq());
    assert!(radio.receive_data(1, &inbound(MAC, [0x88, 0x8e])).unwrap());
    assert!(radio.irq());
    let mut packet = [0; 128];
    read_fifo(&mut radio, &mut packet, 1);
    let (frame, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(
        &wire::decode_bdc(frame.payload).unwrap().ethernet[12..],
        &[0x88, 0x8e, 2, 1, 0, 0]
    );
    for (seq, dest, kind) in [(14, PEER, [8, 6]), (15, [255; 6], [0x88, 0x8e])] {
        queue_downlink(
            &mut radio,
            seq,
            &[dest.as_slice(), &MAC, &kind, &[2, 1, 0, 0]].concat(),
        );
        assert!(radio.take_data().is_none());
        read_fifo(&mut radio, &mut packet, 1);
        assert!(
            wire::decode_sdpcm(&packet)
                .unwrap()
                .unwrap()
                .0
                .payload
                .is_empty()
        );
    }
    let eapol = [
        PEER.as_slice(),
        &MAC,
        &[0x88, 0x8e, 2, 0, 0, 5, 1, 1, 0, 5, 1],
    ]
    .concat();
    queue_downlink(&mut radio, 16, &eapol);
    let mut restored = port();
    restored
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    let frame = restored.take_data().unwrap();
    assert_eq!(
        wire::data::to_peer(MAC, PEER, &frame).unwrap().unwrap(),
        eapol
    );
    assert!(!restored.receive_data(1, &inbound(MAC, [8, 0])).unwrap());
}

fn install(radio: &mut CommandPort, seq: u8, id: u8, key: &[u8; 16]) {
    let mut input = [0; 164];
    input[0] = id;
    input[4] = 16;
    input[8..24].copy_from_slice(key);
    input[112] = 4;
    if id == 0 {
        input[156..162].copy_from_slice(&PEER);
    } else {
        input[116] = 2;
    }
    let var = [b"wsec_key\0".as_slice(), &input].concat();
    control_exchange_at(radio, seq, 263, &var, 0, &[], 1);
}

fn downlink(radio: &mut CommandPort, seq: u8, data: &[u8]) -> Vec<u8> {
    queue_downlink(radio, seq, data);
    let mut packet = [0; 128];
    read_fifo(radio, &mut packet, 1);
    assert!(
        wire::decode_sdpcm(&packet)
            .unwrap()
            .unwrap()
            .0
            .payload
            .is_empty()
    );
    radio.take_data().unwrap()
}

fn uplink(radio: &mut CommandPort, frame: &[u8]) -> Vec<u8> {
    assert!(radio.receive_data(1, frame).unwrap());
    let mut packet = [0; 256];
    read_fifo(radio, &mut packet, 1);
    let (header, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(header.header.channel, Channel::Data);
    wire::decode_bdc(header.payload).unwrap().ethernet.to_vec()
}

#[test]
fn four_way_exchange_key_install_and_encrypted_traffic_through_function_two() {
    use fujimod_emulator_parts_wifi_network::wpa2::{Authenticator, supplicant::Supplicant};
    use wire::{ccmp, data};
    let mut radio = protected_join();
    let mut ap = Authenticator::new("synthetic-test", "probe").unwrap();
    let mut phone = Supplicant::new("synthetic-test", "probe", PEER, MAC, [0x45; 32]).unwrap();
    use fujimod_emulator_ip::sdhci::sdh30::Endpoint;
    let mut milestones = serde_json::json!({
        "requested": true, "online": true, "wpa2": true, "associated": true,
        "pairwise_key_installed": false, "group_key_installed": false
    });
    assert_eq!(
        radio.protocol_diagnostics().unwrap()["access_point"],
        milestones
    );
    let first = downlink(&mut radio, 14, &ap.message1(PEER, MAC));
    let second = phone
        .message1(&data::to_peer(MAC, PEER, &first).unwrap().unwrap())
        .unwrap();
    let second = uplink(&mut radio, &data::from_peer(MAC, PEER, &second, 3).unwrap());
    let third = ap.message2(&second, PEER, MAC).unwrap();
    let third = downlink(&mut radio, 15, &third);
    let fourth = phone
        .message3(&data::to_peer(MAC, PEER, &third).unwrap().unwrap())
        .unwrap();
    let fourth = uplink(&mut radio, &data::from_peer(MAC, PEER, &fourth, 4).unwrap());
    assert!(ap.message4(&fourth));
    let pairwise = ap.pairwise_key(PEER, MAC).unwrap();
    let (id, group) = ap.group_key().unwrap();
    install(&mut radio, 16, id, group);
    install(&mut radio, 17, 0, &pairwise);

    let tk = phone.pairwise_key().unwrap();
    let from_phone = [MAC.as_slice(), &PEER, &[8, 0, 1, 2, 3, 4]].concat();
    let clear = data::from_peer(MAC, PEER, &from_phone, 5).unwrap();
    assert!(!radio.receive_data(1, &clear).unwrap());
    let sealed = ccmp::protect(tk, 0, 1, &clear).unwrap();
    let mut damaged = sealed.clone();
    *damaged.last_mut().unwrap() ^= 1;
    assert!(!radio.receive_data(1, &damaged).unwrap());
    assert_eq!(uplink(&mut radio, &sealed), from_phone);
    let unicast = [PEER.as_slice(), &MAC, &[8, 0, 5, 6, 7, 8]].concat();
    let group_frame = [&[255; 6][..], &MAC, &[8, 6, 9, 10]].concat();
    queue_downlink(&mut radio, 18, &unicast);
    queue_downlink(&mut radio, 19, &group_frame);
    let mut restored = port();
    restored
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    milestones["pairwise_key_installed"] = true.into();
    milestones["group_key_installed"] = true.into();
    assert_eq!(
        restored.protocol_diagnostics().unwrap()["access_point"],
        milestones
    );
    assert!(!restored.receive_data(1, &sealed).unwrap());
    let (kid, gtk) = phone.group_key().unwrap();
    for (key, index, expected) in [(tk, 0, &unicast), (gtk, kid, &group_frame)] {
        let mpdu = restored.take_data().unwrap();
        let (pn, plain) = ccmp::unprotect(key, index, 0, &mpdu).unwrap();
        assert_eq!(pn, 1);
        assert_eq!(
            &data::to_peer(MAC, PEER, &plain).unwrap().unwrap(),
            expected
        );
        read_fifo(&mut restored, &mut [0; 128], 1);
    }
    // Reinstalling the same key preserves both directions' counters.
    install(&mut restored, 20, 0, &pairwise);
    assert!(!restored.receive_data(1, &sealed).unwrap());
    let next = downlink(&mut restored, 21, &unicast);
    assert_eq!(ccmp::unprotect(tk, 0, 1, &next).unwrap().0, 2);
}

#[test]
fn simulated_phone_joins_and_exchanges_protected_ethernet_through_command_port() {
    use fujimod_emulator_parts_cyw43455::phone::Phone;
    use fujimod_emulator_parts_wifi_network::wpa2::Authenticator;

    fn host_send(radio: &mut CommandPort, sequence: u8, ethernet: &[u8]) {
        queue_downlink(radio, sequence, ethernet);
        // Drain only the SDPCM credit. The phone consumes the radio frame.
        let mut credit = [0; 128];
        read_fifo(radio, &mut credit, 1);
        let (frame, _) = wire::decode_sdpcm(&credit).unwrap().unwrap();
        assert!(frame.payload.is_empty());
    }

    fn host_receive(radio: &mut CommandPort) -> Vec<u8> {
        let mut packet = [0; 512];
        read_fifo(radio, &mut packet, 1);
        let (frame, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
        assert_eq!(frame.header.channel, Channel::Data);
        wire::decode_bdc(frame.payload).unwrap().ethernet.to_vec()
    }

    let mut radio = configure(false, 0x44, 0x80);
    radio.poll(1).unwrap();
    let mut phone = Phone::new("probe", "synthetic-test", PEER, [0x45; 32]).unwrap();
    let mut ap = Authenticator::new("synthetic-test", "probe").unwrap();
    for _ in 0..4 {
        phone.poll(&mut radio).unwrap();
        if phone.associated() {
            break;
        }
    }
    assert!(phone.associated());
    assert_eq!(radio.associated_peer(), Some(PEER));
    assert!(!phone.installed());

    host_send(&mut radio, 14, &ap.message1(PEER, MAC));
    phone.poll(&mut radio).unwrap();
    assert!(!phone.installed());
    let third = ap.message2(&host_receive(&mut radio), PEER, MAC).unwrap();
    host_send(&mut radio, 15, &third);
    phone.poll(&mut radio).unwrap();
    assert!(ap.message4(&host_receive(&mut radio)));
    assert!(phone.installed());
    assert!(phone.receive().is_none());

    let (id, group) = ap.group_key().unwrap();
    install(&mut radio, 16, id, group);
    install(&mut radio, 17, 0, &ap.pairwise_key(PEER, MAC).unwrap());
    let uplink = [MAC.as_slice(), &PEER, &[8, 0, 1, 2, 3, 4]].concat();
    phone.send(&mut radio, &uplink).unwrap();
    assert_eq!(host_receive(&mut radio), uplink);

    // A bridged Ethernet source survives protection independently of the BSSID.
    let sender = [2, 9, 8, 7, 6, 5];
    let unicast = [PEER.as_slice(), &sender, &[8, 0, 5, 6, 7, 8]].concat();
    let broadcast = [&[255; 6][..], &sender, &[8, 6, 9, 10]].concat();
    host_send(&mut radio, 18, &unicast);
    host_send(&mut radio, 19, &broadcast);
    for expected in [unicast, broadcast] {
        phone.poll(&mut radio).unwrap();
        assert_eq!(phone.receive(), Some(expected));
        assert!(phone.receive().is_none());
    }
    // Serve DHCP only through the same host Ethernet FIFO. Both broadcast
    // replies cross the radio protected with the installed group key.
    use fujimod_emulator_parts_wifi_network::virtual_network::{AccessPoint, Network};
    let lan = AccessPoint {
        ssid: "probe".into(),
        bssid: MAC,
        channel: 1,
        rcpi: 180,
        gateway: [192, 168, 4, 1],
        dns_servers: [[192, 168, 4, 1], [192, 168, 4, 2]],
        hostname: "camera.test".into(),
        host: [203, 0, 113, 10],
        host_port: 443,
        local_port: 8080,
        wpa2_passphrase: None,
        ntp: None,
        pc: None,
    };
    let mut server = Network::default();
    phone.poll_network(&mut radio, 1).unwrap();
    for (seq, ms) in [(20, 2), (21, 4)] {
        assert_eq!(phone.address(), None);
        phone.poll_network(&mut radio, ms).unwrap();
        let request = host_receive(&mut radio);
        let replies = server.receive(&lan, &request, ms);
        assert_eq!(replies.len(), 1);
        host_send(&mut radio, seq, &replies[0]);
        phone.poll_network(&mut radio, ms + 1).unwrap();
    }
    assert_eq!(phone.address(), Some(lan.client_address()));
}

#[test]
fn vendor_elements_follow_packet_flags_across_checkpoint_and_delete() {
    const BEACON: &[u8] = &[221, 5, 0x02, 0x11, 0x22, 1, 0xaa];
    const PROBE: &[u8] = &[221, 5, 0x02, 0x11, 0x22, 2, 0xbb];

    fn change(action: &[u8; 4], flags: u32, ie: &[u8]) -> Vec<u8> {
        let mut input = b"vndr_ie\0".to_vec();
        input.extend(action);
        input.extend(1u32.to_le_bytes());
        input.extend(flags.to_le_bytes());
        input.extend(ie);
        input
    }

    fn check_frames(radio: &mut CommandPort, beacon: bool, probe: bool) {
        let request = request(0x40, 0, &[]);
        let response = radio.probe_response(1, &request).unwrap().unwrap();
        assert_eq!(&response[4..10], &PEER);
        for (frame, expected, excluded, present) in [
            (radio.beacon().unwrap().unwrap(), BEACON, PROBE, beacon),
            (response, PROBE, BEACON, probe),
        ] {
            let mut ies = &frame[36..];
            let mut count = 0;
            while !ies.is_empty() {
                let (ie, rest) = ies.split_at(2 + usize::from(ies[1]));
                assert_ne!(ie, excluded);
                count += usize::from(ie == expected);
                ies = rest;
            }
            assert_eq!(count, usize::from(present));
        }
    }

    let mut radio = starting(false);
    control_exchange(&mut radio, 14, 106, &[0; 4], 0, &[]);
    control_exchange(&mut radio, 15, 106, &1u32.to_le_bytes(), -23, &[]);
    control_exchange(&mut radio, 16, 105, &[0; 4], 0, &[0; 4]);
    control_exchange(&mut radio, 17, 263, &change(b"add\0", 1, BEACON), 0, &[]);
    control_exchange(&mut radio, 18, 263, &change(b"add\0", 2, PROBE), 0, &[]);
    let truncated = change(b"del\0", 1, &BEACON[..BEACON.len() - 1]);
    control_exchange(&mut radio, 19, 263, &truncated, -2, &[]);

    let mut resumed = port();
    resumed
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    resumed.poll(1).unwrap();
    check_frames(&mut resumed, true, true);
    for (seq, flags, ie) in [(20, 1, BEACON), (21, 2, PROBE)] {
        let now = resumed.next_beacon_ms().unwrap();
        resumed.poll(now).unwrap();
        control_exchange_at(
            &mut resumed,
            seq,
            263,
            &change(b"del\0", flags, ie),
            0,
            &[],
            now,
        );
        check_frames(&mut resumed, false, flags == 1);
    }
}
