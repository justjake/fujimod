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
            5, 46, 47, 56, 57, 58, 59, 60, 61, 62, 63, 72, 73, 74, 75, 102, 103, 115, 117, 118,
            119, 121, 136, 137, 197, 198, 200, 201, 202, 204, 205, 207, 208, 209, 222, 223, 227
        ]
    );
    for (opcode, data) in [
        (0x1001, &[6, 0, 0, 6, 255, 255, 0, 0][..]),
        (0x1003, &[0, 0, 0, 0, 0x60, 0, 0, 0x80]),
        (0x1005, &[0; 7]),
        (0x2003, &[0; 8]),
        (0x201c, &[0x84, 0, 0, 0, 0, 0, 0, 0]),
    ] {
        let reply = command(&mut c, opcode, &[]);
        assert_eq!(&reply[7..], data);
        assert_eq!(usize::from(reply[2]), data.len() + 4);
        assert_eq!(reply[6], 0);
        assert_eq!(command(&mut c, opcode, &[0])[6], 0x12);
    }
    assert_eq!(command(&mut c, 0x1002, &[0])[6], 0x12);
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
