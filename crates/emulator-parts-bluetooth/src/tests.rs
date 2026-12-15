use super::*;

fn controller() -> Controller {
    Controller::new(Config {
        model: Model::Standard,
        address: [1, 2, 3, 4, 5, 6],
    })
    .unwrap()
}
fn feed(c: &mut Controller, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    for &byte in bytes {
        output.extend(c.receive(byte)?);
    }
    Ok(output)
}
fn command(c: &mut Controller, opcode: u16, args: &[u8]) -> Vec<u8> {
    let mut packet = vec![1];
    packet.extend(opcode.to_le_bytes());
    packet.push(args.len() as u8);
    packet.extend(args);
    feed(c, &packet).unwrap()
}
fn connect(c: &mut Controller) {
    assert_eq!(command(c, 0x200a, &[1])[6], 0);
    c.central(Central::Connect {
        address: [6, 5, 4, 3, 2, 1],
    })
    .unwrap();
}
fn frame(payload: usize) -> Vec<u8> {
    let mut bytes = (payload as u16).to_le_bytes().to_vec();
    bytes.extend(4u16.to_le_bytes());
    bytes.extend((0..payload).map(|i| i as u8));
    bytes
}
fn acl(boundary: u16, bytes: &[u8]) -> Vec<u8> {
    let mut packet = vec![2];
    packet.extend((HANDLE | boundary << 12).to_le_bytes());
    packet.extend((bytes.len() as u16).to_le_bytes());
    packet.extend(bytes);
    packet
}

#[test]
fn host_fragments_reassemble_and_each_packet_returns_one_credit() {
    let mut c = controller();
    connect(&mut c);
    assert_eq!(
        command(&mut c, 0x2002, &[]),
        [4, 14, 7, 1, 2, 32, 0, 251, 0, 1]
    );
    let original = frame(517);
    for (i, chunk) in original.chunks(251).enumerate() {
        assert_eq!(
            feed(&mut c, &acl(u16::from(i != 0), chunk)).unwrap(),
            [4, 19, 5, 1, 1, 0, 1, 0]
        );
        assert!(c.valid());
        if i < 2 {
            assert!(c.take_acl().is_none());
        }
    }
    assert_eq!(c.take_acl(), Some(original));
    assert!(c.take_acl().is_none());
}

#[test]
fn central_fragments_preserve_l2cap_bytes_and_boundaries() {
    let mut c = controller();
    connect(&mut c);
    let original = frame(517);
    let packets = c.central(Central::Acl(original.clone())).unwrap();
    let mut at = 0;
    let mut recovered = Vec::new();
    let mut index = 0;
    while at < packets.len() {
        assert_eq!(
            &packets[at..at + 3],
            &[2, 1, if index == 0 { 32 } else { 16 }]
        );
        let length = usize::from(word(&packets[at + 3..]));
        assert_eq!(length, if index < 2 { 251 } else { 19 });
        recovered.extend_from_slice(&packets[at + 5..at + 5 + length]);
        at += 5 + length;
        index += 1;
    }
    assert_eq!(index, 3);
    assert_eq!(recovered, original);
    assert!(c.valid());
}

#[test]
fn backpressure_retains_final_byte_and_retry_does_not_duplicate() {
    let mut c = controller();
    connect(&mut c);
    let original = frame(1);
    let packet = acl(0, &original);
    for _ in 0..QUEUE {
        feed(&mut c, &packet).unwrap();
    }
    assert!(feed(&mut c, &packet).unwrap_err().contains("queue full"));
    assert_eq!(c.packet, packet[..packet.len() - 1]);
    assert!(c.valid());
    assert_eq!(c.take_acl(), Some(original.clone()));
    assert_eq!(
        c.receive(*packet.last().unwrap()).unwrap(),
        [4, 19, 5, 1, 1, 0, 1, 0]
    );
    for _ in 0..QUEUE {
        assert_eq!(c.take_acl(), Some(original.clone()));
    }
    assert!(c.take_acl().is_none());
}

#[test]
fn masks_suppress_events_without_suppressing_link_state_or_credits() {
    let mut c = controller();
    command(&mut c, 0x0c01, &0u64.to_le_bytes());
    command(&mut c, 0x200a, &[1]);
    assert!(
        c.central(Central::Connect { address: [9; 6] })
            .unwrap()
            .is_empty()
    );
    assert!(!c.advertising);
    assert!(c.connected.is_some());
    assert!(!feed(&mut c, &acl(0, &frame(1))).unwrap().is_empty());
    assert!(c.central(Central::Disconnect).unwrap().is_empty());
    assert!(c.connected.is_none());
    command(&mut c, 0x0c01, &LE_META.to_le_bytes());
    command(&mut c, 0x2001, &0u64.to_le_bytes());
    command(&mut c, 0x200a, &[1]);
    assert!(
        c.central(Central::Connect { address: [9; 6] })
            .unwrap()
            .is_empty()
    );
}

#[test]
fn disconnect_and_reset_clear_acl_state_and_reset_defaults() {
    let mut c = controller();
    connect(&mut c);
    feed(&mut c, &acl(0, &frame(1))).unwrap();
    feed(&mut c, &acl(0, &frame(10)[..5])).unwrap();
    assert_eq!(
        c.central(Central::Disconnect).unwrap(),
        [4, 5, 4, 0, 1, 0, 19]
    );
    assert!(c.fragment.0.is_empty());
    assert!(c.take_acl().is_none());
    assert!(c.central(Central::Acl(frame(1))).is_err());
    connect(&mut c);
    feed(&mut c, &acl(0, &frame(10)[..5])).unwrap();
    assert_eq!(command(&mut c, 0x0c03, &[]), [4, 14, 4, 1, 3, 12, 0]);
    assert_eq!(c.last_command.take(), Some(0x0c03));
    assert_eq!(c, controller());
}

#[test]
fn malformed_packets_and_vendor_commands_fail_without_invented_success() {
    let mut c = controller();
    assert!(c.receive(3).is_err());
    assert!(c.packet.is_empty());
    for byte in [1, 0x27, 0xfc] {
        assert!(c.receive(byte).unwrap().is_empty());
    }
    assert!(c.receive(0).unwrap_err().contains("0xfc27"));
    assert_eq!(c.packet, [1, 0x27, 0xfc]);
    assert_eq!(c.diagnostic_state()["opcode"], "0xfc27");
    assert!(c.valid());
    for packet in [
        acl(1, &frame(1)),
        acl(2, &frame(1)),
        acl(0, &[0, 0, 0, 0]),
        acl(0, &[0, 0, 4, 0, 1]),
        acl(0, &[0; 252]),
    ] {
        let mut c = controller();
        connect(&mut c);
        assert!(feed(&mut c, &packet).is_err());
        assert!(c.take_acl().is_none());
        assert!(c.valid());
    }
    let mut c = controller();
    connect(&mut c);
    assert!(c.central(Central::Acl(frame(518))).is_err());
    assert!(c.central(Central::Acl(vec![0, 0, 0, 0])).is_err());
}

#[test]
fn checkpoint_round_trip_continues_partial_uart_and_l2cap() {
    let mut c = controller();
    connect(&mut c);
    let original = frame(300);
    feed(&mut c, &acl(0, &original[..251])).unwrap();
    let continuation = acl(1, &original[251..]);
    feed(&mut c, &continuation[..3]).unwrap();
    use fujimod_emulator_devices::checkpoint::Checkpoint;
    let serialized = Checkpoint::encode("controller", &c).unwrap();
    let mut restored: Controller = serialized.decode("controller").unwrap();
    assert!(restored.valid());
    assert_eq!(c, restored);
    assert_eq!(
        feed(&mut c, &continuation[3..]).unwrap(),
        feed(&mut restored, &continuation[3..]).unwrap()
    );
    assert_eq!(restored.take_acl(), Some(original));
}

#[test]
fn checkpoint_validation_rejects_impossible_states() {
    let c = controller();
    let mut bad = c.clone();
    bad.config.address = [0; 6];
    assert!(!bad.valid());
    let mut bad = c.clone();
    bad.packet = vec![1, 3, 12, 0];
    assert!(!bad.valid());
    let mut bad = c.clone();
    bad.packet = vec![3];
    assert!(!bad.valid());
    let mut bad = c.clone();
    bad.channels = 0;
    assert!(!bad.valid());
    let mut bad = c.clone();
    bad.data = vec![0; 32];
    assert!(!bad.valid());
    let mut bad = c.clone();
    bad.fragment = Frame(frame(1));
    assert!(!bad.valid());
    let mut bad = c.clone();
    bad.outgoing.push_back(Frame(frame(1)));
    assert!(!bad.valid());
    let mut bad = c;
    connect(&mut bad);
    bad.advertising = true;
    assert!(!bad.valid());
    bad.advertising = false;
    bad.outgoing = (0..=QUEUE).map(|_| Frame(frame(1))).collect();
    assert!(!bad.valid());
}

#[test]
fn informational_commands_report_only_the_virtual_le_peripheral() {
    let mut c = controller();
    let before = c.clone();
    let complete = command(&mut c, 0x1002, &[]);
    assert_eq!(complete.len(), 7 + 64);
    assert_eq!(&complete[..7], &[4, 14, 68, 1, 2, 16, 0]);
    let bits: Vec<_> = (0..512)
        .filter(|bit| complete[7 + bit / 8] & (1 << (bit % 8)) != 0)
        .collect();
    assert_eq!(
        bits,
        [
            5, 46, 47, 56, 57, 58, 59, 60, 61, 62, 63, 68, 69, 72, 73, 74, 75, 102, 103, 115, 117,
            118, 119, 121, 125, 136, 137, 141, 142, 197, 198, 200, 201, 202, 204, 205, 207, 208,
            209, 210, 211, 214, 215, 216, 217, 222, 223, 225, 226, 227
        ]
    );
    for (opcode, data) in [
        (0x1001, &[6, 0, 0, 6, 255, 255, 0, 0][..]),
        (0x1003, &[0, 0, 0, 0, 0x60, 0, 0, 0x80]),
        (0x1005, &[0; 7]),
        (0x2003, &[1, 0, 0, 0, 0, 0, 0, 0]),
        (0x201c, &[0xb4, 0x44, 0, 0x0c, 0, 0, 0, 0]),
    ] {
        let reply = command(&mut c, opcode, &[]);
        assert_eq!(&reply[7..], data);
        assert_eq!(usize::from(reply[2]), data.len() + 4);
        assert_eq!(reply[6], 0);
        assert_eq!(command(&mut c, opcode, &[0])[6], 0x12);
    }
    assert_eq!(command(&mut c, 0x1002, &[0])[6], 0x12);
    assert_eq!(c.last_command.take(), Some(0x1002));
    assert_eq!(c, before);
}

#[test]
fn local_feature_pages_track_le_host_support_through_reset() {
    let mut c = controller();
    assert_eq!(
        &command(&mut c, 0x1004, &[0])[9..],
        &command(&mut c, 0x1003, &[])[7..]
    );
    assert_eq!(
        &command(&mut c, 0x1004, &[1])[7..],
        &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(command(&mut c, 0x0c6d, &[2, 0])[6], 0x12);
    assert_eq!(command(&mut c, 0x0c6d, &[1, 0])[6], 0);
    assert_eq!(&command(&mut c, 0x0c6c, &[])[7..], &[1, 0]);
    assert_eq!(
        &command(&mut c, 0x1004, &[1])[7..],
        &[1, 1, 2, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        &command(&mut c, 0x1004, &[2])[7..],
        &[2, 1, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(command(&mut c, 0x1004, &[])[6], 0x12);
    command(&mut c, 0x0c03, &[]);
    assert_eq!(&command(&mut c, 0x0c6c, &[])[7..], &[0, 0]);
}

#[test]
fn encrypt_nist_vector_in_hci_octet_order() {
    let mut c = controller();
    let mut args: Vec<u8> = (0..16).rev().collect();
    args.extend((0..16).rev().map(|n| n * 17));
    let response = command(&mut c, 0x2017, &args);
    assert_eq!(&response[..7], &[4, 14, 20, 1, 0x17, 0x20, 0]);
    assert_eq!(
        &response[7..],
        &[
            0x5a, 0xc5, 0xb4, 0x70, 0x80, 0xb7, 0xcd, 0xd8, 0x30, 0x04, 0x7b, 0x6a, 0xd8, 0xe0,
            0xc4, 0x69
        ]
    );
    assert_eq!(command(&mut c, 0x2017, &[0; 31])[6], 0x12);
}
#[test]
fn random_stream_replays_checkpoints_but_does_not_restart_on_reset() {
    let mut c = controller();
    let first = command(&mut c, 0x2018, &[]);
    assert_eq!(first.len(), 15);
    let mut restored: Controller =
        serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    command(&mut c, 0x0c03, &[]);
    let second = command(&mut c, 0x2018, &[]);
    assert_ne!(first, second);
    assert_eq!(second, command(&mut restored, 0x2018, &[]));
    assert!(restored.valid());
    assert_eq!(command(&mut c, 0x2018, &[0])[6], 0x12);
}
#[test]
fn random_address_advertising_and_reset() {
    let mut c = controller();
    let parameters = [0x20, 0, 0x20, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0];
    assert_eq!(command(&mut c, 0x2006, &parameters)[6], 0);
    assert_eq!(command(&mut c, 0x200a, &[1])[6], 0x12);
    let address = [1, 2, 3, 4, 5, 0xc6];
    for bad in [
        [0; 6],
        [255; 6],
        [1, 2, 3, 4, 5, 0x80],
        [0, 0, 0, 0, 0, 0xc0],
    ] {
        assert_eq!(command(&mut c, 0x2005, &bad)[6], 0x12);
    }
    assert_eq!(command(&mut c, 0x2005, &address)[6], 0);
    assert_eq!(command(&mut c, 0x200a, &[1])[6], 0);
    let advert = c.advertisement().unwrap();
    assert_eq!((advert.address_type, advert.address), (1, address));
    assert_eq!(command(&mut c, 0x2005, &[1, 2, 3, 4, 5, 0xc7])[6], 0x0c);
    assert_eq!(c.advertisement().unwrap(), advert);
    let restored: Controller = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(restored.valid());
    assert_eq!(restored.advertisement().unwrap(), advert);
    command(&mut c, 0x0c03, &[]);
    assert!(c.random_address.is_none());
    assert_eq!(c.own_address_type, 0);
    command(&mut c, 0x200a, &[1]);
    assert_eq!(c.advertisement().unwrap().address_type, 0);
}

#[test]
fn random_counter_exhaustion_and_invalid_checkpoint_state_are_refused() {
    let mut c = controller();
    c.rand_counter = u64::MAX;
    assert!(feed(&mut c, &[1, 0x18, 0x20, 0]).is_err());
    assert_eq!(c.rand_counter, u64::MAX);
    let mut c = controller();
    c.own_address_type = 2;
    assert!(!c.valid());
    c.own_address_type = 1;
    c.advertising = true;
    assert!(!c.valid());
    c.random_address = Some([1, 2, 3, 4, 5, 0xc6]);
    assert!(c.valid());
}

#[test]
fn local_name_exact_width_reset_checkpoint_and_validation() {
    let mut c = controller();
    let initial = command(&mut c, 0x0c14, &[]);
    assert_eq!(initial.len(), Controller::MAX_RESPONSE_BYTES);
    assert_eq!(&initial[..7], &[4, 14, 252, 1, 0x14, 0x0c, 0]);
    assert_eq!(&initial[7..], &[0; 248]);
    let mut name = [0; 248];
    name[..5].copy_from_slice(b"TEST\0");
    name[247] = 255; // Ignored tail remains byte-for-byte intact.
    assert_eq!(command(&mut c, 0x0c13, &name)[6], 0);
    assert_eq!(&command(&mut c, 0x0c14, &[])[7..], &name);
    command(&mut c, 0x0c03, &[]);
    assert_eq!(&command(&mut c, 0x0c14, &[])[7..], &name);
    let mut restored: Controller =
        serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(restored.valid());
    assert_eq!(&command(&mut restored, 0x0c14, &[])[7..], &name);
    for invalid in [vec![0; 247], vec![0; 249], vec![255; 248]] {
        assert_eq!(command(&mut c, 0x0c13, &invalid)[6], 0x12);
        assert_eq!(&command(&mut c, 0x0c14, &[])[7..], &name);
    }
    assert_eq!(command(&mut c, 0x0c14, &[0])[6], 0x12);
    assert_eq!(command(&mut c, 0x0c13, &[b'x'; 248])[6], 0);
    assert_eq!(&command(&mut c, 0x0c14, &[])[7..], &[b'x'; 248]);
    restored.local_name.pop();
    assert!(!restored.valid());
}

#[test]
fn classic_scanning_stays_disabled_and_unsupported_requests_refuse() {
    let mut c = controller();
    assert_eq!(
        command(&mut c, 0x0c19, &[]),
        [4, 14, 5, 1, 0x19, 0x0c, 0, 0]
    );
    assert_eq!(command(&mut c, 0x0c1a, &[0])[6], 0);
    for opcode in [0x0c19, 0x0c1a] {
        let args: &[u8] = if opcode == 0x0c19 { &[0] } else { &[] };
        assert_eq!(command(&mut c, opcode, args)[6], 0x12);
    }
    assert_eq!(command(&mut c, 0x0c1a, &[4])[6], 0x12);
    for mode in 1..=3 {
        let mut c = controller();
        assert!(feed(&mut c, &[1, 0x1a, 0x0c, 1, mode]).is_err());
        assert_eq!(c.packet, [1, 0x1a, 0x0c, 1]);
    }
}

#[test]
fn baseband_configuration_roundtrip_and_invalid_writes() {
    let mut c = controller();
    assert_eq!(command(&mut c, 0x0c24, &[0x10, 6, 0x80])[6], 0);
    assert_eq!(&command(&mut c, 0x0c23, &[])[7..], &[0x10, 6, 0x80]);
    assert_eq!(command(&mut c, 0x0c26, &[0x60, 0])[6], 0);
    for invalid in [&[1][..], &[0, 3], &[0, 4], &[0, 0x80]] {
        assert_eq!(command(&mut c, 0x0c26, invalid)[6], 0x12);
    }
    assert_eq!(&command(&mut c, 0x0c25, &[])[7..], &[0x60, 0]);
    c.voice_setting = 0x300;
    assert!(!c.valid());
}

#[test]
fn inquiry_data_is_independent_of_le_advertising_and_clears_on_reset() {
    let mut c = controller();
    assert_eq!(command(&mut c, 0x0c45, &[2])[6], 0);
    assert_eq!(command(&mut c, 0x0c45, &[3])[6], 0x12);
    assert_eq!(&command(&mut c, 0x0c44, &[])[7..], &[2]);
    let mut data = [0; 241];
    data[..5].copy_from_slice(&[1, 3, 9, b'A', b'B']);
    assert_eq!(command(&mut c, 0x0c52, &data)[6], 0);
    assert_eq!(&command(&mut c, 0x0c51, &[])[7..], &data);
    assert!(c.advertisement().is_none());
    data[0] = 2;
    assert_eq!(command(&mut c, 0x0c52, &data)[6], 0x12);
    command(&mut c, 0x0c03, &[]);
    assert_eq!(&command(&mut c, 0x0c51, &[])[7..], &[0; 241]);
    assert!(c.valid());
}

#[test]
fn classic_timeouts_validate_slots_and_restore_defaults_on_reset() {
    let mut c = controller();
    for (read, default, max) in [(0x0c15, 0x1fa0u16, 0xb540u16), (0x0c17, 0x2000, 0xffff)] {
        let write = read + 1;
        assert_eq!(&command(&mut c, read, &[])[7..], &default.to_le_bytes());
        assert_eq!(command(&mut c, write, &max.to_le_bytes())[6], 0);
        assert_eq!(command(&mut c, write, &[0, 0])[6], 0x12);
        assert_eq!(command(&mut c, write, &[1])[6], 0x12);
        if let Some(invalid) = max.checked_add(1) {
            assert_eq!(command(&mut c, write, &invalid.to_le_bytes())[6], 0x12);
        }
        assert_eq!(&command(&mut c, read, &[])[7..], &max.to_le_bytes());
        command(&mut c, 0x0c03, &[]);
        assert_eq!(&command(&mut c, read, &[])[7..], &default.to_le_bytes());
    }
}

#[test]
fn authentication_enable_accepts_only_the_disabled_default() {
    let mut c = controller();
    let disabled = [4, 14, 5, 1, 0x1f, 0x0c, 0, 0];
    assert_eq!(command(&mut c, 0x0c1f, &[]), disabled);
    assert_eq!(command(&mut c, 0x0c20, &[0]), [4, 14, 4, 1, 0x20, 0x0c, 0]);
    assert_eq!(command(&mut c, 0x0c1f, &[]), disabled);
    for args in [vec![], vec![0, 0], vec![2], vec![255]] {
        assert_eq!(command(&mut c, 0x0c20, &args)[6], 0x12);
        assert_eq!(command(&mut c, 0x0c1f, &[]), disabled);
    }
    assert_eq!(command(&mut c, 0x0c1f, &[0])[6], 0x12);
    command(&mut c, 0x0c03, &[]);
    assert_eq!(command(&mut c, 0x0c1f, &[]), disabled);
    let mut restored: Controller =
        serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(restored.valid());
    assert_eq!(command(&mut restored, 0x0c1f, &[]), disabled);
    assert!(
        feed(&mut c, &[1, 0x20, 0x0c, 1, 1])
            .unwrap_err()
            .contains("Classic authentication")
    );
    assert_eq!(c.packet, [1, 0x20, 0x0c, 1]);
    // Unsupported final byte was not consumed; a disabled setting is retryable.
    assert_eq!(c.receive(0).unwrap(), [4, 14, 4, 1, 0x20, 0x0c, 0]);
    assert_eq!(command(&mut c, 0x0c1f, &[]), disabled);
}

#[test]
fn host_pairing_flag_and_le_support_have_independent_feature_bits() {
    let mut c = controller();
    assert_eq!(&command(&mut c, 0x0c55, &[])[7..], &[0]);
    assert_eq!(command(&mut c, 0x0c56, &[1])[6], 0);
    assert_eq!(&command(&mut c, 0x1004, &[1])[7..10], &[1, 1, 1]);
    assert_eq!(command(&mut c, 0x0c56, &[2])[6], 0x12);
    assert_eq!(command(&mut c, 0x0c56, &[])[6], 0x12);
    assert_eq!(&command(&mut c, 0x0c55, &[])[7..], &[1]);
    command(&mut c, 0x0c6d, &[1, 0]);
    assert_eq!(&command(&mut c, 0x1004, &[1])[7..10], &[1, 1, 3]);
    command(&mut c, 0x0c03, &[]);
    assert_eq!(&command(&mut c, 0x1004, &[1])[7..10], &[1, 0, 0]);
}

fn scan_parameters(active: u8, interval: u16, window: u16, own: u8, filter: u8) -> Vec<u8> {
    let mut bytes = vec![active];
    bytes.extend(interval.to_le_bytes());
    bytes.extend(window.to_le_bytes());
    bytes.extend([own, filter]);
    bytes
}
fn reported_advertisement() -> Advertisement {
    Advertisement {
        address_type: 0,
        address: [7, 8, 9, 10, 11, 12],
        data: vec![2, 1, 6],
        scan_response: vec![2, 9, b'P'],
    }
}
fn report(c: &mut Controller) -> Vec<u8> {
    c.central(Central::Report {
        advertisement: reported_advertisement(),
        rssi: -42,
    })
    .unwrap()
}
fn expected_scan_report(event_type: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![
        4,
        0x3e,
        (12 + data.len()) as u8,
        2,
        1,
        event_type,
        0,
        7,
        8,
        9,
        10,
        11,
        12,
        data.len() as u8,
    ];
    bytes.extend(data);
    bytes.push((-42i8) as u8);
    bytes
}
fn scanning(active: u8, duplicates: u8) -> Controller {
    let mut c = controller();
    command(&mut c, 0x0c01, &LE_META.to_le_bytes());
    command(&mut c, 0x2001, &2u64.to_le_bytes());
    assert_eq!(
        command(&mut c, 0x200b, &scan_parameters(active, 16, 8, 0, 0))[6],
        0
    );
    assert_eq!(command(&mut c, 0x200c, &[1, duplicates])[6], 0);
    c
}

#[test]
fn passive_and_active_scans_emit_exact_separate_h4_reports() {
    for active in [0, 1] {
        let mut c = scanning(active, 0);
        let mut expected = expected_scan_report(0, &[2, 1, 6]);
        if active == 1 {
            expected.extend(expected_scan_report(4, &[2, 9, b'P']));
        }
        assert_eq!(report(&mut c), expected);
        assert_eq!(report(&mut c), expected); // Filtering explicitly off.
        assert!(c.valid());
        assert_eq!(command(&mut c, 0x200c, &[1, 0])[6], 0);
        assert_eq!(
            command(&mut c, 0x200b, &scan_parameters(active, 32, 8, 0, 0))[6],
            0x0c
        );
        assert_eq!(report(&mut c), expected); // Refused changes preserve scan mode.
    }
}

#[test]
fn scan_parameter_ranges_lengths_and_random_own_address() {
    let mut c = controller();
    for (interval, window) in [(4, 4), (0x4000, 0x4000), (0x4000, 4)] {
        for active in [0, 1] {
            assert_eq!(
                command(
                    &mut c,
                    0x200b,
                    &scan_parameters(active, interval, window, 0, 0)
                )[6],
                0
            );
        }
    }
    for (interval, window) in [(3, 3), (4, 3), (0x4001, 4), (4, 5)] {
        assert_eq!(
            command(&mut c, 0x200b, &scan_parameters(0, interval, window, 0, 0))[6],
            0x12
        );
    }
    for (opcode, args) in [
        (0x200b, vec![0; 6]),
        (0x200b, vec![0; 8]),
        (0x200c, vec![1]),
        (0x200c, vec![1, 0, 0]),
        (0x200c, vec![2, 0]),
        (0x200c, vec![1, 2]),
    ] {
        assert_eq!(command(&mut c, opcode, &args)[6], 0x12);
    }
    assert_eq!(command(&mut c, 0x2005, &[1, 2, 3, 4, 5, 0xc6])[6], 0);
    assert_eq!(
        command(&mut c, 0x200b, &scan_parameters(1, 4, 4, 1, 0))[6],
        0
    );
    assert_eq!(command(&mut c, 0x200c, &[1, 0])[6], 0);
    assert_eq!(command(&mut c, 0x2005, &[1, 2, 3, 4, 5, 0xc7])[6], 0x0c);
    assert_eq!(command(&mut c, 0x200c, &[0, 0])[6], 0);
    assert_eq!(command(&mut c, 0x2005, &[1, 2, 3, 4, 5, 0xc7])[6], 0);
}

#[test]
fn scan_event_masks_and_duplicate_checkpoint_reset() {
    for (general, le) in [(0u64, 2u64), (LE_META, 0)] {
        let mut c = scanning(1, 0);
        command(&mut c, 0x0c01, &general.to_le_bytes());
        command(&mut c, 0x2001, &le.to_le_bytes());
        assert!(report(&mut c).is_empty());
        command(&mut c, 0x0c01, &LE_META.to_le_bytes());
        command(&mut c, 0x2001, &2u64.to_le_bytes());
        assert!(!report(&mut c).is_empty());
    }
    let mut c = scanning(1, 1);
    let first = report(&mut c);
    assert!(!first.is_empty());
    assert!(report(&mut c).is_empty());
    let mut restored: Controller =
        serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(restored.valid());
    assert!(report(&mut restored).is_empty());
    command(&mut restored, 0x200c, &[0, 0]);
    command(&mut restored, 0x200c, &[1, 1]);
    assert_eq!(report(&mut restored), first);
    command(&mut restored, 0x0c03, &[]);
    // Reset disabled scanning, permitting parameters to be configured again.
    assert_eq!(
        command(&mut restored, 0x200b, &scan_parameters(1, 16, 8, 0, 0))[6],
        0
    );
    command(&mut restored, 0x0c01, &LE_META.to_le_bytes());
    command(&mut restored, 0x2001, &2u64.to_le_bytes());
    assert_eq!(command(&mut restored, 0x200c, &[1, 1])[6], 0);
    assert_eq!(report(&mut restored), first);
}

#[test]
fn scan_reenable_updates_filter_and_disable_ignores_filter() {
    let mut c = scanning(0, 1);
    let first = report(&mut c);
    assert!(!first.is_empty());
    assert!(report(&mut c).is_empty());
    assert_eq!(command(&mut c, 0x200c, &[1, 0])[6], 0);
    assert_eq!(report(&mut c), first);
    assert_eq!(report(&mut c), first);
    assert_eq!(command(&mut c, 0x200c, &[0, 255])[6], 0);
    assert_eq!(
        command(&mut c, 0x200b, &scan_parameters(0, 4, 4, 0, 0))[6],
        0
    );
}

#[test]
fn scan_privacy_and_extended_filters_are_not_silently_enabled() {
    for (own, filter) in [(2, 0), (3, 0), (0, 2), (0, 3)] {
        let mut c = controller();
        let args = scan_parameters(0, 16, 8, own, filter);
        let mut h4 = vec![1, 0x0b, 0x20, 7];
        h4.extend(args);
        match feed(&mut c, &h4) {
            Err(_) => {} // Explicit unsupported model boundary.
            Ok(response) => assert_ne!(response[6], 0),
        }
    }
}

#[test]
fn accept_list_commands_are_bounded_typed_and_idempotent() {
    let mut c = controller();
    assert_eq!(command(&mut c, 0x200f, &[]), [4, 14, 5, 1, 15, 32, 0, 16]);
    for (opcode, args) in [
        (0x200f, &[1][..]),
        (0x2010, &[0, 1, 2, 3, 4, 5, 6]),
        (0x2011, &[1, 1, 2, 3, 4, 5]),
        (0x2012, &[0, 1, 2, 3, 4, 5, 6, 7]),
        (0x2011, &[2, 1, 2, 3, 4, 5, 6]),
        (0x2011, &[1, 1, 2, 3, 4, 5, 0x80]),
    ] {
        assert_eq!(command(&mut c, opcode, args)[6], 0x12);
    }
    for i in 1..=16 {
        assert_eq!(command(&mut c, 0x2011, &[0, i, 2, 3, 4, 5, 6])[6], 0);
    }
    let public = [0, 1, 2, 3, 4, 5, 6];
    let random = [1, 1, 2, 3, 4, 5, 6];
    assert_eq!(command(&mut c, 0x2011, &public)[6], 0);
    assert_eq!(command(&mut c, 0x2011, &random)[6], 7);
    assert_eq!(command(&mut c, 0x2012, &random)[6], 2);
    assert_eq!(command(&mut c, 0x2012, &public)[6], 0);
    assert_eq!(command(&mut c, 0x2011, &random)[6], 0);
    assert_eq!(command(&mut c, 0x2010, &[])[6], 0);
    assert_eq!(command(&mut c, 0x2012, &random)[6], 2);
    assert_eq!(command(&mut c, 0x2011, &[0xff; 7])[6], 0);
    assert_eq!(command(&mut c, 0x2012, &[0xff, 0, 1, 2, 3, 4, 5])[6], 0);
}

#[test]
fn filtered_scan_checks_address_type_before_reporting_or_remembering() {
    let mut c = scanning(1, 0);
    let random = [1, 7, 8, 9, 10, 11, 12];
    // An active, unfiltered scan does not lock the shared list.
    assert_eq!(command(&mut c, 0x2011, &random)[6], 0);
    assert_eq!(command(&mut c, 0x200c, &[0, 0])[6], 0);
    assert_eq!(
        command(&mut c, 0x200b, &scan_parameters(1, 16, 8, 0, 1))[6],
        0
    );
    assert_eq!(command(&mut c, 0x200c, &[1, 1])[6], 0);
    assert!(report(&mut c).is_empty());
    for (opcode, args) in [(0x2010, &[][..]), (0x2011, &random), (0x2012, &random)] {
        assert_eq!(command(&mut c, opcode, args)[6], 0x0c);
    }
    assert_eq!(command(&mut c, 0x200f, &[])[6], 0);
    let restored = serde_json::to_value(&c).unwrap();
    assert_eq!(restored["scan"]["seen"], serde_json::json!([]));
    let mut c: Controller = serde_json::from_value(restored).unwrap();
    assert!(c.valid());
    assert!(report(&mut c).is_empty());
    let mut advertisement = reported_advertisement();
    advertisement.address_type = 1;
    let input = Central::Report {
        advertisement,
        rssi: -42,
    };
    let mut expected = expected_scan_report(0, &[2, 1, 6]);
    expected[6] = 1;
    let mut scan = expected_scan_report(4, &[2, 9, b'P']);
    scan[6] = 1;
    expected.extend(scan);
    assert_eq!(c.central(input.clone()).unwrap(), expected);
    assert!(c.central(input).unwrap().is_empty());
    assert_eq!(command(&mut c, 0x0c03, &[])[6], 0);
    assert_eq!(command(&mut c, 0x2012, &random)[6], 2);
}

#[test]
fn filtered_connect_ignores_unknown_centrals_and_unlocks_after_connect() {
    let mut c = controller();
    let parameters = [0x20, 0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 2];
    assert_eq!(command(&mut c, 0x2006, &parameters)[6], 0);
    let accepted = [0, 6, 5, 4, 3, 2, 1];
    assert_eq!(command(&mut c, 0x2011, &accepted)[6], 0);
    assert_eq!(command(&mut c, 0x200a, &[1])[6], 0);
    assert_eq!(command(&mut c, 0x2010, &[])[6], 0x0c);
    assert!(
        c.central(Central::Connect { address: [4; 6] })
            .unwrap()
            .is_empty()
    );
    assert!(c.advertisement().is_some());
    assert!(c.connected.is_none());
    c.central(Central::Connect {
        address: [6, 5, 4, 3, 2, 1],
    })
    .unwrap();
    assert!(c.advertisement().is_none());
    assert!(c.connected.is_some());
    assert_eq!(command(&mut c, 0x2010, &[])[6], 0);
}

#[test]
fn invalid_filter_list_checkpoints_are_rejected() {
    let c = controller();
    for entries in [
        vec![(0u8, [1u8; 6]); 2],
        vec![(0xff, [1; 6])],
        vec![(2, [1; 6])],
        (1..=17).map(|i| (0, [i; 6])).collect(),
    ] {
        let mut saved = serde_json::to_value(&c).unwrap();
        saved["accept_list"] = serde_json::json!(entries);
        let restored: Controller = serde_json::from_value(saved).unwrap();
        assert!(!restored.valid());
    }
}

#[test]
fn scanning_continues_across_advertising_and_peripheral_connection() {
    for active in [0, 1] {
        let mut c = scanning(active, 0);
        assert_eq!(command(&mut c, 0x200a, &[1])[6], 0);
        assert!(c.advertisement().is_some());
        assert!(c.valid());
        let before = report(&mut c);
        assert!(!before.is_empty());
        c.central(Central::Connect { address: [4; 6] }).unwrap();
        assert!(c.advertisement().is_none());
        assert!(c.valid());
        assert_eq!(report(&mut c), before);
        assert_eq!(command(&mut c, 0x200c, &[0, 0])[6], 0);
        assert!(report(&mut c).is_empty());
        assert!(c.connected.is_some());
    }
}

#[test]
fn last_command_records_complete_commands_including_refusals_without_payload() {
    let mut c = controller();
    assert!(c.diagnostic_state()["last_command"].is_null());
    feed(&mut c, &[1, 3, 12]).unwrap();
    assert!(c.diagnostic_state()["last_command"].is_null());
    c.receive(0).unwrap();
    assert_eq!(c.diagnostic_state()["last_command"], "0x0c03");
    // A complete command rejected with an HCI status still counts.
    assert_eq!(command(&mut c, 0x200a, &[255])[6], 0x12);
    assert_eq!(c.diagnostic_state()["last_command"], "0x200a");
    feed(&mut c, &[1, 0x27, 0xfc]).unwrap();
    assert_eq!(c.diagnostic_state()["last_command"], "0x200a");
    assert!(c.receive(0).is_err());
    assert_eq!(c.diagnostic_state()["last_command"], "0xfc27");
    assert_eq!(c.packet, [1, 0x27, 0xfc]);
    let restored: Controller = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert_eq!(restored.diagnostic_state()["last_command"], "0xfc27");
    let mut old = serde_json::to_value(controller()).unwrap();
    old.as_object_mut().unwrap().remove("last_command");
    let old: Controller = serde_json::from_value(old).unwrap();
    assert!(old.valid());
    assert!(old.diagnostic_state()["last_command"].is_null());
    let mut c = controller();
    connect(&mut c);
    let before = c.diagnostic_state()["last_command"].clone();
    feed(&mut c, &acl(0, &frame(1))).unwrap();
    assert_eq!(c.diagnostic_state()["last_command"], before);
    assert!(feed(&mut c, &[255]).is_err());
    assert_eq!(c.diagnostic_state()["last_command"], before);
}

#[test]
fn broadcom_reports_both_buffer_pools_after_reset() {
    let mut c = Controller::new(Config {
        model: Model::Broadcom,
        address: [1, 2, 3, 4, 5, 6],
    })
    .unwrap();
    command(&mut c, 0x0c03, &[]);
    assert_eq!(
        &command(&mut c, 0x1005, &[])[7..],
        &[253, 3, 64, 8, 0, 1, 0]
    );
    assert_eq!(&command(&mut c, 0x2002, &[])[7..], &[251, 0, 1]);
}

#[test]
fn broadcom_accepts_flushable_starts_without_overwriting_a_partial_frame() {
    let mut c = Controller::new(Config {
        model: Model::Broadcom,
        address: [1, 2, 3, 4, 5, 6],
    })
    .unwrap();
    connect(&mut c);
    let mut data = frame(12);
    data[2] = 5;
    let packet = acl(2, &data);
    feed(&mut c, &packet[..20]).unwrap();
    let state = c.diagnostic_state();
    assert_eq!(
        state["acl_header"],
        serde_json::json!({
            "handle":1, "flags":2, "length":16, "channel":5
        })
    );
    feed(&mut c, &packet[20..]).unwrap();
    assert_eq!(c.take_acl(), Some(data.clone()));
    feed(&mut c, &acl(2, &data[..8])).unwrap();
    let mut invalid = c.clone();
    assert!(feed(&mut invalid, &packet).is_err());
    assert_eq!(invalid.fragment, c.fragment);
    feed(&mut c, &acl(1, &data[8..])).unwrap();
    assert_eq!(c.take_acl(), Some(data));
}

fn encryption_request() -> Central {
    Central::StartEncryption {
        random: [0x23; 8],
        diversifier: 0x4567,
        key: [0xab; 16],
    }
}

#[test]
fn legacy_encryption_request_reply_and_checkpoint() {
    let mut c = controller();
    assert!(c.central(encryption_request()).is_err());
    connect(&mut c);
    c.event_mask |= LE_META;
    let mut event = vec![4, 0x3e, 13, 5, 1, 0];
    event.extend([0x23; 8]);
    event.extend([0x67, 0x45]);
    assert_eq!(c.central(encryption_request()).unwrap(), event);
    assert!(c.central(encryption_request()).is_err());
    assert!(c.valid());
    let mut c: Controller = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(c.valid());
    assert_eq!(
        format!("{:?}", encryption_request()),
        "StartEncryption { .. }"
    );
    assert!(!format!("{c:?}").contains("171"));
    let mut reply = vec![1, 0];
    reply.extend([0xab; 16]);
    assert_eq!(
        command(&mut c, 0x201a, &reply),
        [4, 14, 6, 1, 0x1a, 0x20, 0, 1, 0, 4, 8, 4, 0, 1, 0, 1]
    );
    assert_eq!(c.diagnostic_state()["encrypted"], true);
    assert!(c.valid());
    assert!(c.central(encryption_request()).is_err());
    assert_eq!(command(&mut c, 0x201a, &reply)[6], 0x0c);
    c.central(Central::Disconnect).unwrap();
    assert!(!c.encrypted && c.pending_key.is_none());
}

#[test]
fn encryption_masks_failures_and_reset() {
    for negative in [false, true] {
        let mut c = controller();
        connect(&mut c);
        // LE Meta masked by reset default; pending state still exists.
        assert!(c.central(encryption_request()).unwrap().is_empty());
        assert_eq!(command(&mut c, 0x201b, &[2, 0])[6], 2);
        assert!(c.pending_key.is_some());
        let mut reply = vec![1, 0];
        if !negative {
            reply.extend([0xcd; 16]);
        }
        let response = command(&mut c, if negative { 0x201b } else { 0x201a }, &reply);
        if negative {
            assert_eq!(response.len(), 9);
        } else {
            assert_eq!(&response[9..], &[4, 5, 4, 0, 1, 0, 0x3d]);
            assert!(c.connected.is_none());
            connect(&mut c);
        }
        assert!(!c.encrypted && c.pending_key.is_none());
        c.event_mask |= LE_META;
        c.le_mask &= !(1 << 4);
        assert!(c.central(encryption_request()).unwrap().is_empty());
        c.event_mask &= !(1 << 7);
        assert_eq!(command(&mut c, 0x201b, &[1, 0]).len(), 9);
        c.central(encryption_request()).unwrap();
        command(&mut c, 0x0c03, &[]);
        assert!(!c.encrypted && c.pending_key.is_none() && c.valid());
    }
    let mut c = controller();
    for (opcode, args) in [(0x201a, vec![1, 0]), (0x201b, vec![1])] {
        assert_eq!(command(&mut c, opcode, &args)[6], 0x12);
    }
    let mut value = serde_json::to_value(&c).unwrap();
    value["encrypted"] = true.into();
    assert!(!serde_json::from_value::<Controller>(value).unwrap().valid());
    c.pending_key = Some([0; 16]);
    assert!(!c.valid());
    connect(&mut c);
    c.encrypted = true;
    assert!(!c.valid());
}

#[test]
fn le_rssi_reports_unavailable_without_inventing_radio_measurements() {
    let mut c = scanning(0, 0);
    c.central(Central::Report {
        advertisement: reported_advertisement(),
        rssi: -42,
    })
    .unwrap();
    connect(&mut c);
    command(&mut c, 0x0c01, &[0; 8]); // Command Complete is not maskable.
    assert_eq!(
        command(&mut c, 0x1405, &[1, 0]),
        [4, 14, 7, 1, 5, 20, 0, 1, 0, 127]
    );
    let snapshot = serde_json::to_value(&c).unwrap();
    let mut restored: Controller = serde_json::from_value(snapshot).unwrap();
    assert!(restored.valid());
    assert_eq!(
        command(&mut restored, 0x1405, &[1, 0]),
        [4, 14, 7, 1, 5, 20, 0, 1, 0, 127]
    );
    restored.central(Central::Disconnect).unwrap();
    assert_eq!(
        command(&mut restored, 0x1405, &[1, 0]),
        [4, 14, 7, 1, 5, 20, 2, 1, 0, 127]
    );
}
#[test]
fn le_rssi_checks_handle_range_lengths_and_reset() {
    let mut c = controller();
    for connected in [false, true] {
        if connected {
            connect(&mut c);
        }
        for handle in [0u16, 2, 0x0eff, 0x0f00, 0x1001, 0xffff] {
            let [lo, hi] = handle.to_le_bytes();
            let status = if handle > 0x0eff { 0x12 } else { 2 };
            assert_eq!(
                command(&mut c, 0x1405, &[lo, hi]),
                [4, 14, 7, 1, 5, 20, status, lo, hi, 127]
            );
        }
        for args in [&[][..], &[1][..]] {
            assert_eq!(command(&mut c, 0x1405, args), [4, 14, 4, 1, 5, 20, 0x12]);
        }
        for args in [&[1, 0, 0][..], &[0x34, 0x02, 0xff, 0xff][..]] {
            assert_eq!(
                command(&mut c, 0x1405, args),
                [4, 14, 6, 1, 5, 20, 0x12, args[0], args[1]]
            );
        }
    }
    command(&mut c, 0x0c03, &[]);
    assert_eq!(command(&mut c, 0x1405, &[1, 0])[6], 2);
}

#[test]
fn legacy_scan_and_connection_filters_are_independent_across_checkpoints() {
    for policy in 0..=3 {
        let mut c = controller();
        let params = [0x20, 0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, policy];
        assert_eq!(command(&mut c, 0x2006, &params)[6], 0);
        assert_eq!(command(&mut c, 0x2011, &[1, 6, 5, 4, 3, 2, 0xc1])[6], 0);
        let mut data = [0; 32];
        data[..4].copy_from_slice(&[3, 2, 9, b'X']);
        assert_eq!(command(&mut c, 0x2009, &data)[6], 0);
        assert_eq!(command(&mut c, 0x200a, &[1])[6], 0);
        let saved = serde_json::to_value(&c).unwrap();
        let mut c: Controller = serde_json::from_value(saved.clone()).unwrap();
        assert!(c.valid());
        let mut request = [0x43, 12, 6, 5, 4, 3, 2, 0xc1, 1, 2, 3, 4, 5, 6];
        let response = vec![4, 9, 1, 2, 3, 4, 5, 6, 2, 9, b'X'];
        assert_eq!(c.scan_request(&request), Some(response.clone()));
        request[0] = 3; // Same bytes, public ScanA instead of random.
        assert_eq!(
            c.scan_request(&request),
            (policy & 1 == 0).then_some(response)
        );
        assert_eq!(
            c.advertisement().unwrap().scan_response.is_empty(),
            policy & 1 != 0
        );
        assert_eq!(serde_json::to_value(&c).unwrap(), saved);
        assert_eq!(
            command(&mut c, 0x2010, &[])[6],
            if policy == 0 { 0 } else { 0x0c }
        );
        c.central(Central::Connect { address: [4; 6] }).unwrap();
        assert_eq!(c.connected.is_some(), policy & 2 == 0);
        assert_eq!(command(&mut c, 0x0c03, &[])[6], 0);
        assert_eq!(command(&mut c, 0x200a, &[1])[6], 0);
        assert_eq!(c.scan_request(&request), Some(vec![4, 6, 1, 2, 3, 4, 5, 6]));
    }
}

#[test]
fn scan_request_requires_the_active_typed_advertiser_and_valid_pdu() {
    let mut c = controller();
    let params = [0x20, 0, 0x20, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0];
    assert_eq!(command(&mut c, 0x2006, &params)[6], 0);
    assert_eq!(command(&mut c, 0x2005, &[1, 2, 3, 4, 5, 0xc6])[6], 0);
    let request = [0x83, 12, 6, 5, 4, 3, 2, 1, 1, 2, 3, 4, 5, 0xc6];
    assert_eq!(c.scan_request(&request), None);
    assert_eq!(command(&mut c, 0x200a, &[1])[6], 0);
    assert_eq!(
        c.scan_request(&request),
        Some(vec![0x44, 6, 1, 2, 3, 4, 5, 0xc6])
    );
    for (offset, value) in [(0, 3), (0, 0x84), (1, 11), (8, 2)] {
        let mut invalid = request;
        invalid[offset] = value;
        assert_eq!(c.scan_request(&invalid), None);
    }
    for len in 0..request.len() {
        assert_eq!(c.scan_request(&request[..len]), None);
    }
    c.central(Central::Connect { address: [4; 6] }).unwrap();
    assert_eq!(c.scan_request(&request), None);
}

#[test]
fn active_scanner_retries_until_response_with_independent_duplicate_history() {
    let mut scanner = scanning(1, 1);
    let mut peer = Controller::new(Config {
        model: Model::Standard,
        address: reported_advertisement().address,
    })
    .unwrap();
    let mut data = [0; 32];
    data[..4].copy_from_slice(&[3, 2, 9, b'P']);
    assert_eq!(command(&mut peer, 0x2009, &data)[6], 0);
    assert_eq!(command(&mut peer, 0x200a, &[1])[6], 0);
    let mut ad = [0, 9, 7, 8, 9, 10, 11, 12, 2, 1, 6];
    let request = vec![3, 12, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    let mut response = peer.scan_request(&request).unwrap();
    let silent = (Vec::new(), None);
    assert_eq!(scanner.scan_pdu(&response, -42).unwrap(), silent);
    assert_eq!(
        scanner.scan_pdu(&ad, -42).unwrap(),
        (expected_scan_report(0, &ad[8..]), Some(request.clone()))
    );
    ad[10] = 7;
    assert_eq!(scanner.scan_pdu(&ad, -42).unwrap(), (vec![], Some(request)));
    let saved = serde_json::to_value(&scanner).unwrap();
    let mut scanner: Controller = serde_json::from_value(saved).unwrap();
    assert!(scanner.valid());
    assert_eq!(
        scanner.scan_pdu(&response, -42).unwrap(),
        (expected_scan_report(4, &response[8..]), None)
    );
    response[10] = b'Q';
    assert!(scanner.scan_pdu(&ad, -42).unwrap().1.is_some());
    assert_eq!(scanner.scan_pdu(&response, -42).unwrap(), silent);
    assert!(report(&mut scanner).is_empty());
    command(&mut scanner, 0x200c, &[0, 0]);
    command(&mut scanner, 0x200c, &[1, 1]);
    assert_eq!(scanner.scan_pdu(&response, -42).unwrap(), silent);
    assert_eq!(
        scanner.scan_pdu(&ad, -42).unwrap().0,
        expected_scan_report(0, &ad[8..])
    );
}

#[test]
fn scan_pdu_types_masks_and_addresses() {
    let mut c = scanning(0, 0);
    let mut ad = [6, 6, 7, 8, 9, 10, 11, 12];
    assert_eq!(
        c.scan_pdu(&ad, -42).unwrap(),
        (expected_scan_report(2, &[]), None)
    );
    command(&mut c, 0x200c, &[0, 0]);
    assert_eq!(command(&mut c, 0x2005, &[1, 2, 3, 4, 5, 0xc6])[6], 0);
    assert_eq!(
        command(&mut c, 0x200b, &scan_parameters(1, 16, 8, 1, 0))[6],
        0
    );
    command(&mut c, 0x200c, &[1, 0]);
    ad[0] = 2;
    assert_eq!(
        c.scan_pdu(&ad, -42).unwrap(),
        (expected_scan_report(3, &[]), None)
    );
    ad[0] = 0x46;
    command(&mut c, 0x2001, &[0; 8]);
    assert_eq!(
        c.scan_pdu(&ad, -42).unwrap(),
        (
            vec![],
            Some(vec![0xc3, 12, 1, 2, 3, 4, 5, 0xc6, 7, 8, 9, 10, 11, 12])
        )
    );
    command(&mut c, 0x2001, &2u64.to_le_bytes());
    ad[0] = 4; // Same bytes but a different address type.
    assert_eq!(c.scan_pdu(&ad, -42).unwrap(), (vec![], None));
    ad[0] = 0x44;
    assert_eq!(c.scan_pdu(&ad, -42).unwrap(), (vec![], None));
}

#[test]
fn scan_backoff_is_bounded_replayable_and_validated() {
    let mut c = scanning(1, 1);
    let ad = [0, 6, 7, 8, 9, 10, 11, 12];
    c.scan_pdu(&ad, -42).unwrap();
    let saved = serde_json::to_value(&c).unwrap();
    assert!(c.scan_pdu(&ad[..7], -42).is_err());
    assert!(c.scan_pdu(&ad, 21).is_err());
    assert_eq!(serde_json::to_value(&c).unwrap(), saved);
    let mut invalid = saved.clone();
    invalid["scan"]["accepted_only"] = true.into();
    assert!(
        !serde_json::from_value::<Controller>(invalid)
            .unwrap()
            .valid()
    );
    for (field, value) in [("count", 0), ("count", 2), ("limit", 3), ("limit", 512)] {
        let mut invalid = saved.clone();
        invalid["scan"]["backoff"][field] = value.into();
        assert!(
            !serde_json::from_value::<Controller>(invalid)
                .unwrap()
                .valid()
        );
    }
    let mut restored: Controller = serde_json::from_value(saved).unwrap();
    let mut skipped = 0;
    for _ in 0..64 {
        let output = c.scan_pdu(&ad, -42).unwrap();
        assert_eq!(output, restored.scan_pdu(&ad, -42).unwrap());
        assert!(output.0.is_empty());
        skipped += usize::from(output.1.is_none());
        assert!(c.valid());
    }
    assert!((1..64).contains(&skipped));
    command(&mut c, 0x200c, &[0, 0]);
    assert!(c.valid());
}

#[test]
fn timed_scan_rotates_channels_and_ignores_packets_outside_windows() {
    let mut c = scanning(0, 1); // 10 ms interval, 5 ms window.
    let ad = [2, 6, 7, 8, 9, 10, 11, 12];
    for (time, channel) in [
        (0, Some(37)),
        (4999, Some(37)),
        (5000, None),
        (9999, None),
        (10000, Some(38)),
        (20000, Some(39)),
        (30000, Some(37)),
    ] {
        assert_eq!(c.scan_channel_at(time), channel);
    }
    for (time, channel) in [(0, 39), (5000, 37), (9999, 38), (10000, 37)] {
        assert_eq!(
            c.scan_pdu_at(time, channel, &ad, -42).unwrap(),
            (vec![], None)
        );
    }
    assert_eq!(
        c.scan_pdu_at(10000, 38, &ad, -42).unwrap(),
        (expected_scan_report(3, &[]), None)
    );
    assert_eq!(c.scan_pdu_at(20000, 39, &ad, -42).unwrap(), (vec![], None));
    let saved = serde_json::to_value(&c).unwrap();
    assert!(c.scan_pdu_at(19999, 38, &ad, -42).is_err());
    assert!(c.scan_pdu_at(30000, 40, &ad, -42).is_err());
    assert!(c.scan_pdu_at(30000, 37, &ad[..7], -42).is_err());
    assert_eq!(serde_json::to_value(&c).unwrap(), saved);
}

#[test]
fn timed_active_scan_preserves_pending_request_only_within_same_window() {
    let mut c = scanning(1, 1);
    let ad = [0, 6, 7, 8, 9, 10, 11, 12];
    let rsp = [4, 6, 7, 8, 9, 10, 11, 12];
    assert!(c.scan_pdu_at(10000, 38, &ad, -42).unwrap().1.is_some());
    assert_eq!(c.scan_pdu_at(10100, 37, &rsp, -42).unwrap(), (vec![], None));
    let saved = serde_json::to_value(&c).unwrap();
    let mut restored: Controller = serde_json::from_value(saved).unwrap();
    assert!(restored.valid());
    assert!(restored.scan_pdu_at(10000, 38, &rsp, -42).is_err());
    assert_eq!(
        restored.scan_pdu_at(10604, 38, &rsp, -42).unwrap(),
        (expected_scan_report(4, &[]), None)
    );
    for (time, channel) in [(15000, 38), (20000, 39), (40000, 38)] {
        let mut late = c.clone();
        assert_eq!(
            late.scan_pdu_at(time, channel, &rsp, -42).unwrap(),
            (vec![], None)
        );
        assert!(late.valid());
        assert!(serde_json::to_value(&late).unwrap()["scan"]["backoff"]["pending"].is_null());
    }
}

#[test]
fn continuous_timed_scan_restarts_only_after_disable() {
    let mut c = controller();
    assert_eq!(c.scan_channel_at(0), None);
    assert_eq!(command(&mut c, 0x200c, &[1, 0])[6], 0);
    assert_eq!(c.scan_channel_at(9999), Some(37));
    assert_eq!(c.scan_channel_at(10000), Some(38));
    let ad = [0, 6, 7, 8, 9, 10, 11, 12];
    c.scan_pdu_at(u64::MAX, 37, &ad, -42).unwrap();
    assert_eq!(command(&mut c, 0x200c, &[1, 1])[6], 0);
    assert!(c.scan_pdu_at(0, 37, &ad, -42).is_err());
    assert_eq!(command(&mut c, 0x200c, &[0, 0])[6], 0);
    assert!(c.valid());
    let mut invalid = serde_json::to_value(&c).unwrap();
    invalid["scan"]["elapsed_us"] = 1.into();
    assert!(
        !serde_json::from_value::<Controller>(invalid)
            .unwrap()
            .valid()
    );
    assert_eq!(command(&mut c, 0x200c, &[1, 0])[6], 0);
    assert_eq!(c.scan_channel_at(0), Some(37));
    c.scan_pdu_at(0, 37, &ad, -42).unwrap();
}

fn timed_advertiser(channels: u8, policy: u8) -> Controller {
    let mut c = controller();
    let params = [
        0x20, 0, 0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, channels, policy,
    ];
    assert_eq!(command(&mut c, 0x2006, &params)[6], 0);
    let mut data = [0; 32];
    data[..4].copy_from_slice(&[3, 2, 1, 6]);
    assert_eq!(command(&mut c, 0x2008, &data)[6], 0);
    assert_eq!(command(&mut c, 0x200a, &[1])[6], 0);
    c
}

#[test]
fn timed_advertising_follows_channel_map_interval_and_reset() {
    let mut c = timed_advertiser(5, 0);
    assert_eq!(c.peek_next_advertisement_time().unwrap(), Some(0));
    let first = c.next_advertisement().unwrap().unwrap();
    assert_eq!(
        (first.elapsed_us, first.channel, first.request_us),
        (0, 37, 302)
    );
    assert_eq!(first.pdu, [0, 9, 1, 2, 3, 4, 5, 6, 2, 1, 6]);
    let second = c.next_advertisement().unwrap().unwrap();
    assert_eq!((second.elapsed_us, second.channel), (4000, 39));
    let mut restored: Controller =
        serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    let mut last = 0;
    for _ in 0..20 {
        let start = c.peek_next_advertisement_time().unwrap();
        let next = c.next_advertisement().unwrap().unwrap();
        assert_eq!(start, Some(next.elapsed_us));
        assert_eq!(restored.next_advertisement().unwrap().unwrap(), next);
        assert!((20000..=30000).contains(&(next.elapsed_us - last)));
        assert_eq!(next.channel, 37);
        last = next.elapsed_us;
        let second = c.next_advertisement().unwrap().unwrap();
        assert_eq!(restored.next_advertisement().unwrap().unwrap(), second);
        assert_eq!((second.elapsed_us - last, second.channel), (4000, 39));
        assert!(restored.valid());
    }
    command(&mut c, 0x200a, &[0]);
    assert!(c.valid());
    assert!(c.next_advertisement().unwrap().is_none());
    command(&mut c, 0x200a, &[1]);
    assert_eq!(c.next_advertisement().unwrap().unwrap(), first);
    command(&mut c, 0x0c03, &[]);
    assert!(c.valid());
    assert!(c.next_advertisement().unwrap().is_none());
}

#[test]
fn timed_scanner_exchanges_packets_and_excludes_a_second_request() {
    let mut c = timed_advertiser(7, 0);
    let mut peer = scanning(1, 1);
    peer.config.address = [7, 8, 9, 10, 11, 12];
    let packet = c.next_advertisement().unwrap().unwrap();
    let (event, request) = peer
        .scan_pdu_at(packet.elapsed_us, packet.channel, &packet.pdu, -42)
        .unwrap();
    assert_eq!(event[5], 0);
    let request = request.unwrap();
    // Updating data cannot change the airtime of the packet already sent.
    command(&mut c, 0x2008, &[0; 32]);
    let mut c: Controller = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(c.valid());
    let time = packet.request_us;
    assert_eq!(c.peek_next_advertisement_time().unwrap(), Some(2000));
    assert!(c.scan_request_at(time - 3, 37, &request).is_none());
    assert!(c.scan_request_at(time, 38, &request).is_none());
    let response = c.scan_request_at(time, 37, &request).unwrap();
    assert_eq!(response, [4, 6, 1, 2, 3, 4, 5, 6]);
    // A 22-octet LE 1M SCAN_REQ followed by one inter-frame space.
    let (event, request) = peer
        .scan_pdu_at(time + 176 + 150, 37, &response, -42)
        .unwrap();
    assert_eq!(event[5], 4);
    assert!(request.is_none());
    let mut c: Controller = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(
        c.connect_at(time, 37, peer.config.address, 0, c.config.address)
            .unwrap()
            .is_empty()
    );
    assert!(c.connected.is_none());
    assert_eq!(c.next_advertisement().unwrap().unwrap().channel, 38);
}

#[test]
fn timed_connection_requires_matching_window_address_and_policy() {
    let mut c = timed_advertiser(2, 2);
    let peer = [6, 5, 4, 3, 2, 1];
    let target = c.config.address;
    command(&mut c, 0x200a, &[0]);
    assert_eq!(command(&mut c, 0x2011, &[0, 6, 5, 4, 3, 2, 1])[6], 0);
    command(&mut c, 0x200a, &[1]);
    command(&mut c, 0x0c01, &LE_META.to_le_bytes());
    let time = c.next_advertisement().unwrap().unwrap().request_us;
    for (delta, channel, initiator, kind, address) in [
        (3, 38, peer, 0, target),
        (0, 39, peer, 0, target),
        (0, 38, [4; 6], 0, target),
        (0, 38, peer, 1, target),
        (0, 38, peer, 0, [4; 6]),
    ] {
        let mut miss = c.clone();
        assert!(
            miss.connect_at(time + delta, channel, initiator, kind, address)
                .unwrap()
                .is_empty()
        );
        assert!(miss.connected.is_none());
        assert!(miss.valid());
    }
    let event = c.connect_at(time + 2, 38, peer, 0, target).unwrap();
    assert_eq!(&event[..5], &[4, 0x3e, 19, 1, 0]);
    assert_eq!(c.connected, Some(peer));
    assert!(c.valid());
    assert!(c.next_advertisement().unwrap().is_none());
}

#[test]
fn malformed_advertising_checkpoints_are_rejected() {
    let mut c = timed_advertiser(4, 0);
    c.next_advertisement().unwrap();
    let saved = serde_json::to_value(&c).unwrap();
    for (key, value) in [
        ("channel", 37),
        ("data_len", 32),
        ("event_us", 1),
        ("event_us", u64::MAX),
    ] {
        let mut invalid = saved.clone();
        invalid["transmission"][key] = value.into();
        assert!(
            !serde_json::from_value::<Controller>(invalid)
                .unwrap()
                .valid()
        );
    }
}

fn connect_ind() -> [u8; 36] {
    [
        0x65, 34, // Random InitA, public AdvA, peer supports CSA #2.
        6, 5, 4, 3, 2, 0xc1, 1, 2, 3, 4, 5, 6, 0xd4, 0xc3, 0xb2, 0xa1, 0xab, 0xcd,
        0xef, // AA, CRCInit
        2, 1, 0, 32, 0, 2, 0, 44, 1, // Window, interval, latency, timeout
        1, 8, 0, 0, 0x10, // Channels 0, 11, 36
        0xab, // SCA 5, hop 11
    ]
}

#[test]
fn raw_connection_reports_link_parameters_and_restores_channel_selection() {
    let mut c = timed_advertiser(7, 0);
    command(&mut c, 0x0c01, &LE_META.to_le_bytes());
    let tx = c.next_advertisement().unwrap().unwrap();
    let pdu = connect_ind();
    let event = c.connect_ind_at(tx.request_us, tx.channel, &pdu).unwrap();
    assert_eq!(
        event,
        [
            4, 0x3e, 19, 1, 0, 1, 0, 1, 1, 6, 5, 4, 3, 2, 0xc1, 32, 0, 2, 0, 44, 1, 5
        ]
    );
    let parameters = *c.connection_parameters().unwrap();
    assert_eq!(parameters.access_address, 0xa1b2c3d4);
    assert_eq!(parameters.crc_init, [0xab, 0xcd, 0xef]);
    assert_eq!((parameters.window_size, parameters.window_offset), (2, 1));
    assert_eq!(parameters.channel_map, [1, 8, 0, 0, 0x10]);
    assert!(c.advertisement().is_none());
    let saved = serde_json::to_value(&c).unwrap();
    let mut restored: Controller = serde_json::from_value(saved.clone()).unwrap();
    assert!(restored.valid());
    assert_eq!(restored.connection_parameters(), Some(&parameters));
    // Unmapped 11 is enabled. 22, 33, 7, 18 and 29 need remapping.
    assert_eq!(
        (0..6)
            .map(|i| parameters.data_channel(i).unwrap())
            .collect::<Vec<_>>(),
        [11, 11, 0, 11, 0, 36]
    );
    for (key, value) in [
        ("initiator_type", 2),
        ("clock_accuracy", 8),
        ("hop_increment", 17),
    ] {
        let mut bad = saved.clone();
        bad["parameters"][key] = value.into();
        assert!(!serde_json::from_value::<Controller>(bad).unwrap().valid());
    }
    let mut bad = saved;
    bad["connected"] = serde_json::Value::Null;
    assert!(!serde_json::from_value::<Controller>(bad).unwrap().valid());
    restored.central(Central::Disconnect).unwrap();
    assert!(restored.connection_parameters().is_none());
    assert!(restored.valid());
}

#[test]
fn raw_connection_obeys_typed_filter_and_target_even_with_masked_events() {
    let mut c = timed_advertiser(2, 2);
    command(&mut c, 0x200a, &[0]);
    command(&mut c, 0x0c01, &[0; 8]);
    assert_eq!(command(&mut c, 0x2011, &[1, 6, 5, 4, 3, 2, 0xc1])[6], 0);
    command(&mut c, 0x200a, &[1]);
    let mut pdu = connect_ind();
    for (index, mask) in [(0, 0x40), (0, 0x80), (8, 1)] {
        let tx = c.next_advertisement().unwrap().unwrap();
        let mut wrong = pdu;
        wrong[index] ^= mask;
        assert!(
            c.connect_ind_at(tx.request_us, tx.channel, &wrong)
                .unwrap()
                .is_empty()
        );
        assert!(
            c.connect_ind_at(tx.request_us, tx.channel, &pdu)
                .unwrap()
                .is_empty()
        );
        assert!(c.advertisement().is_some());
    }
    let tx = c.next_advertisement().unwrap().unwrap();
    pdu[34] |= 0xe0; // Ignore reserved bits on reception.
    assert!(
        c.connect_ind_at(tx.request_us, 37, &pdu)
            .unwrap()
            .is_empty()
    );
    assert!(c.connection_parameters().is_none());
    assert!(
        c.connect_ind_at(tx.request_us, 38, &pdu)
            .unwrap()
            .is_empty()
    );
    assert_eq!(c.connection_parameters().unwrap().channel_map[4], 0x10);
    assert!(c.valid());
    command(&mut c, 0x0c03, &[]);
    assert!(c.connection_parameters().is_none());
}

#[test]
fn raw_connection_rejects_invalid_link_data_without_consuming_opportunity() {
    let mut c = timed_advertiser(1, 0);
    let tx = c.next_advertisement().unwrap().unwrap();
    let before = c.clone();
    let pdu = connect_ind();
    for len in 0..36 {
        assert!(c.connect_ind_at(tx.request_us, 37, &pdu[..len]).is_err());
    }
    for (index, value) in [
        (0, 3),
        (1, 33),
        (7, 0x80),
        (21, 0),
        (21, 9),
        (22, 33),
        (24, 5),
        (25, 13),
        (27, 2),
        (29, 13),
        (35, 4),
        (35, 17),
    ] {
        let mut bad = pdu;
        bad[index] = value;
        assert!(
            c.connect_ind_at(tx.request_us, 37, &bad).is_err(),
            "field {index}"
        );
    }
    for aa in [
        0x8e89_bed6u32,
        0x8e89_bed7,
        0x7171_7171,
        0xaaaa_aaab,
        0xa100_2468,
        0x0f12_3456,
    ] {
        let mut bad = pdu;
        bad[14..18].copy_from_slice(&aa.to_le_bytes());
        assert!(
            c.connect_ind_at(tx.request_us, 37, &bad).is_err(),
            "AA {aa:x}"
        );
    }
    let mut bad = pdu;
    bad[30..35].copy_from_slice(&[1, 0, 0, 0, 0xe0]);
    assert!(c.connect_ind_at(tx.request_us, 37, &bad).is_err());
    let mut boundary = pdu;
    boundary[28..30].copy_from_slice(&24u16.to_le_bytes());
    assert!(c.connect_ind_at(tx.request_us, 37, &boundary).is_err());
    assert!(c == before);
    boundary[28] += 1;
    boundary[0] = 5;
    c.connect_ind_at(tx.request_us, 37, &boundary).unwrap();
    assert_eq!(c.connection_parameters().unwrap().initiator_type, 0);
}

fn supervised_link() -> (Controller, u64) {
    let mut c = timed_advertiser(1, 0);
    let tx = c.next_advertisement().unwrap().unwrap();
    c.connect_ind_at(tx.request_us, tx.channel, &connect_ind())
        .unwrap();
    // CONNECT_IND airtime, transmit window delay and a one-unit offset.
    (c, tx.request_us + 352 + 1250 + 1250)
}

#[test]
fn establishment_allows_six_inclusive_transmit_windows_then_disconnects() {
    let (mut c, first) = supervised_link();
    let good = LinkEvent::Packet { crc_ok: true };
    // SCA 5: ceil(205352 µs × 50 ppm) + 16 µs.
    let end = first + 5 * 40_000 + 2500 + 27;
    assert_eq!(c.link_deadline_us(), Some(end + 1));
    let before = c.clone();
    for t in [first - 18, first + 2518, first + 39_980] {
        assert!(c.link_event_at(t, good).is_err());
        assert!(c == before);
    }
    for t in [first - 17, first, first + 2517, first + 39_981, end] {
        let mut timely = c.clone();
        assert!(timely.link_event_at(t, good).unwrap().is_empty());
        assert_eq!(timely.link_deadline_us(), Some(t + 3_000_000));
        assert!(timely.valid());
    }
    assert!(c.link_event_at(end, LinkEvent::Poll).unwrap().is_empty());
    let mut restored: Controller =
        serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(restored.valid());
    for event in [LinkEvent::Poll, good] {
        let mut missed = restored.clone();
        assert_eq!(
            missed.link_event_at(end + 1, event).unwrap(),
            [4, 5, 4, 0, 1, 0, 0x3e]
        );
        assert_eq!(missed.link_deadline_us(), None);
        assert!(missed.connection_parameters().is_none());
        assert!(missed.valid());
        assert!(
            missed
                .link_event_at(end + 2, LinkEvent::Poll)
                .unwrap()
                .is_empty()
        );
    }
    command(&mut restored, 0x0c01, &[0; 8]);
    assert!(
        restored
            .link_event_at(end + 1, LinkEvent::Poll)
            .unwrap()
            .is_empty()
    );
    assert!(restored.connected.is_none());
}

#[test]
fn matching_bad_crc_establishes_but_only_a_valid_packet_refreshes_supervision() {
    let (mut c, first) = supervised_link();
    let bad = LinkEvent::Packet { crc_ok: false };
    let good = LinkEvent::Packet { crc_ok: true };
    c.link_event_at(first, bad).unwrap();
    // Timer still runs from the end of CONNECT_IND.
    assert_eq!(c.link_deadline_us(), Some(first - 2500 + 3_000_000));
    let last = first + 40_000;
    c.link_event_at(last, good).unwrap();
    let deadline = last + 3_000_000;
    let mut c: Controller = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert!(c.valid());
    assert_eq!(c.link_deadline_us(), Some(deadline));
    assert!(c.link_event_at(last - 1, good).is_err());
    c.link_event_at(last + 40_000, bad).unwrap();
    // Host commands and L2CAP input are not evidence of a received radio packet.
    command(&mut c, 0x1405, &[1, 0]);
    c.central(Central::Acl(frame(4))).unwrap();
    assert_eq!(c.link_deadline_us(), Some(deadline));
    let mut refreshed = c.clone();
    refreshed.link_event_at(deadline - 40_000, good).unwrap();
    assert_eq!(refreshed.link_deadline_us(), Some(deadline + 2_960_000));
    c.link_event_at(deadline - 1, LinkEvent::Poll).unwrap();
    assert_eq!(
        c.link_event_at(deadline, good).unwrap(),
        [4, 5, 4, 0, 1, 0, 0x08]
    );
    assert!(c.valid());
    assert!(c.connected.is_none());
}

#[test]
fn supervision_checkpoints_validate_time_order_and_preserve_untimed_paths() {
    let (mut c, first) = supervised_link();
    c.link_event_at(first, LinkEvent::Packet { crc_ok: true })
        .unwrap();
    let state = serde_json::to_value(&c).unwrap();
    for (key, value) in [
        ("request_us", u64::MAX),
        ("now_us", first - 1),
        ("now_us", first + 3_000_000),
        ("anchor_us", first - 18),
        ("last_valid_us", first + 1),
    ] {
        let mut invalid = state.clone();
        invalid["supervision"][key] = value.into();
        assert!(
            !serde_json::from_value::<Controller>(invalid)
                .unwrap()
                .valid()
        );
    }
    let mut startup = serde_json::to_value(controller()).unwrap();
    startup["supervision"] = state["supervision"].clone();
    assert!(
        !serde_json::from_value::<Controller>(startup.clone())
            .unwrap()
            .valid()
    );
    for mut old in [startup, state] {
        old.as_object_mut().unwrap().remove("supervision");
        let mut restored: Controller = serde_json::from_value(old).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.link_deadline_us(), None);
        assert!(
            restored
                .link_event_at(u64::MAX, LinkEvent::Poll)
                .unwrap()
                .is_empty()
        );
        assert!(
            restored
                .link_event_at(0, LinkEvent::Packet { crc_ok: true })
                .is_err()
        );
    }
    command(&mut c, 0x0c03, &[]);
    assert_eq!(c.link_deadline_us(), None);
    connect(&mut c);
    assert_eq!(c.link_deadline_us(), None);
    assert!(c.valid());
}

#[test]
fn le_crc_published_wire_vectors_and_negotiated_seed() {
    // Core 5.4 Vol 6 Part C §2.1 reference information, before coding.
    // https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/low-energy-controller/sample-data.html
    let reference = [0, 3, 0x42, 0x4c, 0x45];
    assert_eq!(packet::crc24([0x55; 3], &reference), [0x29, 0x0a, 0xce]);
    // RevEng CRC-24/BLE check 0xc25a56, least significant octet first.
    // https://reveng.sourceforge.io/crc-catalogue/17plus.htm#crc.cat.crc-24-ble
    assert_eq!(packet::crc24([0x55; 3], b"123456789"), [0x56, 0x5a, 0xc2]);
    // Independently generated using Scapy 2.6.1 BTLE.compute_crc(pdu, init).
    // https://github.com/secdev/scapy/blob/v2.6.1/scapy/layers/bluetooth4LE.py
    let advertising = packet::advertising(&connect_ind()).unwrap();
    assert_eq!(&advertising[..5], &[0xaa, 0xd6, 0xbe, 0x89, 0x8e]);
    assert_eq!(&advertising[41..], &[0x5d, 0xd6, 0x4d]);
    let (c, _) = supervised_link();
    let mut link = *c.connection_parameters().unwrap();
    // BTLE_CONNECT_REQ(connect_ind()[2:]).crc_init is 0xabcdef in Scapy.
    // This is the octet sequence AB CD EF, register value 0xefcdab
    // in Core Vol 6 Part B §§1.2 and 3.1.1.
    assert_eq!(link.crc_init, [0xab, 0xcd, 0xef]);
    for (pdu, expected) in [
        (&[1, 0][..], [0xab, 0x96, 0x2f]),
        (&[9, 0], [0x0d, 0x9b, 0x2f]),
        (&[2, 4, 0xde, 0xad, 0xbe, 0xef], [0x29, 0xed, 0xa6]),
    ] {
        let bytes = packet::data(&link, pdu).unwrap();
        assert_eq!(&bytes[..5], &[0xaa, 0xd4, 0xc3, 0xb2, 0xa1]);
        assert_eq!(&bytes[5 + pdu.len()..], &expected);
        assert_eq!(packet::crc24(link.crc_init, &bytes[5..]), [0; 3]);
    }
    link.access_address |= 1;
    assert_eq!(packet::data(&link, &[1, 0]).unwrap()[0], 0x55);
}

#[test]
fn crc_checked_connection_requires_advertising_access_address_and_valid_checksum() {
    let mut c = timed_advertiser(7, 0);
    let tx = c.next_advertisement().unwrap().unwrap();
    let bytes = packet::advertising(&connect_ind()).unwrap();
    let mut wrong = bytes.clone();
    wrong[2] ^= 1;
    assert!(
        c.connect_packet_at(tx.request_us, 37, &wrong)
            .unwrap()
            .is_empty()
    );
    wrong = bytes.clone();
    wrong[42] ^= 1;
    assert!(
        c.connect_packet_at(tx.request_us, 37, &wrong)
            .unwrap()
            .is_empty()
    );
    assert!(
        c.connect_packet_at(tx.request_us, 37, &bytes)
            .unwrap()
            .is_empty()
    );
    assert!(c.connection_parameters().is_none());
    let tx = c.next_advertisement().unwrap().unwrap();
    c.connect_packet_at(tx.request_us, tx.channel, &bytes)
        .unwrap();
    assert!(c.connection_parameters().is_some());
    assert!(c.valid());
}

#[test]
fn data_packet_checks_hopping_access_address_and_crc_across_restore() {
    let (mut c, first) = supervised_link();
    let empty = packet::data(c.connection_parameters().unwrap(), &[1, 0]).unwrap();
    let original = c.link_deadline_us();
    let mut other = empty.clone();
    other[1] ^= 2;
    c.data_packet_at(first, 11, &other).unwrap();
    c.data_packet_at(first, 0, &empty).unwrap();
    c.data_packet_at(first + 2518, 11, &empty).unwrap();
    assert_eq!(c.link_deadline_us(), original);
    // First packet arrives in the second window, after its nominal start.
    let anchor = first + 40_000 + 1000;
    let mut corrupt = empty.clone();
    corrupt[9] ^= 1;
    c.data_packet_at(anchor, 11, &corrupt).unwrap();
    assert_eq!(c.link_deadline_us(), Some(first - 2500 + 3_000_000));
    let mut c: Controller = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    // Event 2 starts relative to the actual anchor and remaps to channel 0.
    c.data_packet_at(anchor + 39_981, 0, &empty).unwrap();
    c.data_packet_at(anchor + 40_000, 11, &empty).unwrap();
    assert_eq!(c.link_deadline_us(), Some(first - 2500 + 3_000_000));
    c.data_packet_at(anchor + 40_000, 0, &empty).unwrap();
    let deadline = anchor + 40_000 + 3_000_000;
    assert_eq!(c.link_deadline_us(), Some(deadline));
    assert_eq!(
        c.data_packet_at(deadline, 11, &empty).unwrap(),
        [4, 5, 4, 0, 1, 0, 8]
    );
}

#[test]
fn malformed_le_packets_do_not_advance_radio_state() {
    let mut c = timed_advertiser(7, 0);
    let tx = c.next_advertisement().unwrap().unwrap();
    let bytes = packet::advertising(&connect_ind()).unwrap();
    let before = c.clone();
    for len in 0..bytes.len() {
        assert!(
            c.connect_packet_at(tx.request_us, 37, &bytes[..len])
                .is_err()
        );
    }
    assert!(c == before);
    let (mut c, first) = supervised_link();
    let link = *c.connection_parameters().unwrap();
    for bad in [
        &[][..],
        &[1],
        &[2, 0],
        &[3, 0],
        &[0, 0],
        &[1, 1],
        &[0x21, 0],
    ] {
        assert!(packet::data(&link, bad).is_err());
    }
    let mut oversized = [0; 40];
    oversized[1] = 38;
    assert!(packet::advertising(&oversized).is_err());
    let before = c.clone();
    let mut empty = packet::data(&link, &[1, 0]).unwrap();
    assert!(c.data_packet_at(first, 37, &empty).is_err());
    empty[0] ^= 1;
    assert!(c.data_packet_at(first, 11, &empty).is_err());
    empty[0] ^= 1;
    empty[6] = 1;
    assert!(c.data_packet_at(first, 11, &empty).is_err());
    assert!(c == before);
}

#[test]
fn crc_framed_scan_validates_both_request_and_response() {
    let mut c = timed_advertiser(7, 0);
    let tx = c.next_advertisement().unwrap().unwrap();
    let pdu = [3, 12, 9, 9, 9, 9, 9, 9, 1, 2, 3, 4, 5, 6];
    let mut request = packet::advertising(&pdu).unwrap();
    request[7] ^= 1;
    assert!(
        c.scan_request_packet_at(tx.request_us, tx.channel, &request)
            .unwrap()
            .is_none()
    );
    request[7] ^= 1;
    let mut response = c
        .scan_request_packet_at(tx.request_us, tx.channel, &request)
        .unwrap()
        .unwrap();
    assert_eq!(
        packet::advertising_pdu(&response).unwrap(),
        Some(&[4, 6, 1, 2, 3, 4, 5, 6][..])
    );
    response[9] ^= 1;
    assert_eq!(packet::advertising_pdu(&response).unwrap(), None);
    assert!(packet::advertising_pdu(&response[..8]).is_err());
}

#[test]
fn widened_windows_recover_early_and_late_hops_and_ignore_duplicate_packets() {
    let (mut c, first) = supervised_link();
    let empty = packet::data(c.connection_parameters().unwrap(), &[1, 0]).unwrap();
    c.data_packet_at(first, 11, &empty).unwrap();
    c.data_packet_at(first + 1, 11, &empty).unwrap();
    c.data_packet_at(first + 20_000, 11, &empty).unwrap();
    assert_eq!(c.last_valid_packet_us(), Some(first));

    // Miss event 1. At 50 ppm, event 2 has ±(16 + 4) µs of allowance.
    let early = first + 80_000 - 20;
    c.data_packet_at(early - 1, 0, &empty).unwrap();
    c.data_packet_at(early, 11, &empty).unwrap(); // Previous channel.
    let mut bad = empty.clone();
    bad[8] ^= 1;
    c.data_packet_at(early, 0, &bad).unwrap();
    c.data_packet_at(early + 1, 0, &empty).unwrap(); // Same event again.
    assert_eq!(c.last_valid_packet_us(), Some(first));
    let saved = serde_json::to_value(&c).unwrap();
    let mut restored: Controller = serde_json::from_value(saved.clone()).unwrap();
    assert!(restored.valid());
    for (key, value) in [("event", 1), ("at_us", early + 5)] {
        let mut broken = saved.clone();
        broken["supervision"]["sync"][key] = value.into();
        assert!(
            !serde_json::from_value::<Controller>(broken)
                .unwrap()
                .valid()
        );
    }

    // The bad CRC synchronized the clock. Event 3 arrives 38 µs before
    // its original prediction, just inside the updated ±18 µs margin.
    let next = early + 40_000 - 18;
    restored.data_packet_at(next, 11, &empty).unwrap();
    assert_eq!(restored.last_valid_packet_us(), Some(next));
    let late = next + 40_000 + 18;
    let mut missed = restored.clone();
    missed.data_packet_at(late + 1, 0, &empty).unwrap();
    assert_eq!(missed.last_valid_packet_us(), Some(next));
    restored.data_packet_at(late, 0, &empty).unwrap();
    assert_eq!(restored.last_valid_packet_us(), Some(late));
    assert!(restored.valid());
}

#[test]
fn negotiated_clock_class_controls_the_receive_margin_and_loss_limit() {
    let good = LinkEvent::Packet { crc_ok: true };
    for (class, margin) in [
        (0, 36),
        (1, 26),
        (2, 22),
        (3, 20),
        (4, 19),
        (5, 18),
        (6, 18),
        (7, 17),
    ] {
        let mut c = timed_advertiser(1, 0);
        let tx = c.next_advertisement().unwrap().unwrap();
        let mut pdu = connect_ind();
        pdu[35] = (class << 5) | 11;
        c.connect_ind_at(tx.request_us, 37, &pdu).unwrap();
        let first = tx.request_us + 2852;
        c.link_event_at(first, good).unwrap();
        let at = first + 40_000 + margin;
        let mut missed = c.clone();
        missed.link_event_at(at + 1, good).unwrap();
        assert_eq!(missed.last_valid_packet_us(), Some(first));
        c.link_event_at(at, good).unwrap();
        assert_eq!(c.last_valid_packet_us(), Some(at));
    }

    // At 7.5 ms and 500 ppm, the widening reaches half the interval
    // minus T_IFS (3600 µs) before the 32 s supervision timeout.
    let mut c = timed_advertiser(1, 0);
    let tx = c.next_advertisement().unwrap().unwrap();
    let mut pdu = connect_ind();
    pdu[24..26].copy_from_slice(&6u16.to_le_bytes());
    pdu[28..30].copy_from_slice(&3200u16.to_le_bytes());
    pdu[35] = 11;
    c.connect_ind_at(tx.request_us, 37, &pdu).unwrap();
    let first = tx.request_us + 2852;
    c.link_event_at(first, good).unwrap();
    let limit = first + 7_166_001;
    assert_eq!(c.link_deadline_us(), Some(limit));
    assert!(
        c.link_event_at(limit - 1, LinkEvent::Poll)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        c.link_event_at(limit, LinkEvent::Poll).unwrap(),
        [4, 5, 4, 0, 1, 0, 8]
    );
}

#[test]
fn ideal_phone_schedule_and_old_anchor_checkpoints_keep_their_event_numbers() {
    for start_delay in [29_001, 30_000] {
        let mut c = timed_advertiser(1, 0);
        let tx = c.next_advertisement().unwrap().unwrap();
        let mut pdu = connect_ind();
        pdu[22..24].copy_from_slice(&21u16.to_le_bytes());
        pdu[24..26].copy_from_slice(&24u16.to_le_bytes());
        pdu[26..28].copy_from_slice(&0u16.to_le_bytes());
        pdu[28..30].copy_from_slice(&200u16.to_le_bytes());
        pdu[35] = 11;
        c.connect_ind_at(tx.request_us, 37, &pdu).unwrap();
        let link = *c.connection_parameters().unwrap();
        let empty = packet::data(&link, &[1, 0]).unwrap();
        for index in 0..100 {
            let at = tx.request_us + start_delay + index * 30_000;
            c.data_packet_at(at, link.data_channel(index).unwrap(), &empty)
                .unwrap();
            assert_eq!(c.last_valid_packet_us(), Some(at));
            if index == 40 {
                let mut old = serde_json::to_value(&c).unwrap();
                old["supervision"].as_object_mut().unwrap().remove("sync");
                c = serde_json::from_value(old).unwrap();
            }
            assert!(c.valid());
        }
    }
}

mod exchange;
mod oscillator;
