//! DHD control payloads with SDPCM framing and transfer padding removed.
use fujimod_emulator_parts_cyw43455_fullmac::control::{
    Firmware, reply, validate_unassociated_reply,
};

#[path = "control/revision.rs"]
mod revision;

const MAC: [u8; 6] = [2, 3, 4, 5, 6, 7];
const ID: u32 = 0xabcd_0000;

fn message(cmd: u32, len: u32, flags: u32, status: i32, data: &[u8]) -> Vec<u8> {
    let mut bytes = [cmd, len, flags, status as u32]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    bytes.extend(data);
    bytes
}

fn exchange(query: &[u8], expected: Vec<u8>) {
    let actual = Firmware::default().reply(query, MAC, 0).unwrap();
    assert_eq!(actual, expected);
    validate_unassociated_reply(&actual, MAC).unwrap();
}

#[test]
fn discovery_replies_echo_the_request_id_without_shipping_input_padding() {
    for id in [u32::from(u16::MAX) << 16, 0, ID] {
        for (command, expected) in [(0, 0x14e4_6c77u32), (1, 2)] {
            exchange(
                &message(command, 4, id, 0, &[0x88; 4]),
                message(command, 4, id, 0, &expected.to_le_bytes()),
            );
        }
        for (name, value) in [
            (b"cur_etheraddr\0".as_slice(), MAC.as_slice()),
            (b"ver\0", b"FujiMod CYW43455 emulator\n\0"),
            (b"cap\0", b"\0"),
        ] {
            let mut shared = name.to_vec();
            shared.resize(256, 0x88);
            let size = value.len() as u32;
            exchange(
                &message(262, 256, id, 0, &shared),
                message(262, size, id, 0, value),
            );
            let explicit = (name.len() as u32) << 16;
            exchange(
                &message(262, explicit | size, id, 0, name),
                message(262, size, id, 0, value),
            );
            exchange(
                &message(262, explicit | (size - 1), id, 0, name),
                message(262, size, id | 1, -14, &[]),
            );
        }
    }
}

#[test]
fn dhd_shared_buffer_clipping_has_an_exact_transport_boundary() {
    let mut bytes = message(262, 8192, ID, 0, b"cur_etheraddr\0");
    bytes.resize(1518, 0xaa);
    exchange(&bytes, message(262, 6, ID, 0, &MAC));
    assert!(reply(&bytes, MAC).is_err());
    assert!(Firmware::default().reply(&bytes[..1517], MAC, 0).is_err());
    bytes.push(0);
    assert!(Firmware::default().reply(&bytes, MAC, 0).is_err());
    bytes.pop();
    bytes[4..8].copy_from_slice(&8193u32.to_le_bytes());
    assert!(Firmware::default().reply(&bytes, MAC, 0).is_err());
    bytes[4..8].copy_from_slice(&0x2000_2000u32.to_le_bytes());
    assert!(Firmware::default().reply(&bytes, MAC, 0).is_err());
}

#[test]
fn no_association_or_configuration_success_is_implied() {
    exchange(
        &message(23, 6, ID, 0, &[0; 6]),
        message(23, 0, ID | 1, -17, &[]),
    );
    exchange(
        &message(0xffff, 48, ID, 0, &[0; 48]),
        message(0xffff, 0, ID | 1, -23, &[]),
    );
    for name in [b"ver_extra\0".as_slice(), b"cur_etheraddrx\0", b"unknown\0"] {
        exchange(
            &message(262, name.len() as u32, ID, 0, name),
            message(262, 0, ID | 1, -23, &[]),
        );
    }
    let mut write = b"cur_etheraddr\0".to_vec();
    write.extend([2, 9, 8, 7, 6, 5]);
    exchange(
        &message(263, 20, ID | 2, 0, &write),
        message(263, 0, ID | 3, -23, &[]),
    );
    exchange(
        &message(262, 20, ID, 0, &write),
        message(262, 6, ID, 0, &MAC),
    );
}

#[test]
fn malformed_controls_never_complete_as_device_errors() {
    for query in [
        message(262, 3, ID, 0, b"ver"),
        message(262, 1, ID, 0, &[0]),
        message(262, 4, ID | 2, 0, b"cap\0"),
        message(263, 4, ID, 0, b"cap\0"),
        message(1, 4, ID | 1, 0, &[0; 4]),
        message(1, 4, ID | 0x1000, 0, &[0; 4]),
        message(1, 4, ID, -1, &[0; 4]),
        message(1, 8192, ID, 0, &[0; 4]),
    ] {
        assert!(Firmware::default().reply(&query, MAC, 0).is_err());
    }
}

#[test]
fn checkpoint_rejects_changed_values_flags_lengths_and_mismatched_errors() {
    for response in [
        message(262, 6, ID, 0, &[2, 3, 4, 5, 6, 8]),
        message(262, 1, ID, 0, &[1]),
        message(262, 1, ID | 1, -23, &[0]),
        message(262, 30, ID | 1, -14, &[]),
        message(262, 6, ID, -14, &[]),
        message(23, 0, ID | 1, -23, &[]),
        message(263, 0, ID | 1, -23, &[]),
        message(263, 1, ID | 2, 0, &[]),
        message(1, 4, ID | 0x1000, 0, &[2, 0, 0, 0]),
        message(1, 4, ID, 0, &[1, 0, 0, 0]),
        message(98, 0, ID, 0, &[]),
    ] {
        assert!(validate_unassociated_reply(&response, MAC).is_err());
    }
    let version = message(262, 27, ID, 0, b"FujiMod CYW43455 emulator\n\0");
    for n in 0..version.len() {
        assert!(validate_unassociated_reply(&version[..n], MAC).is_err());
    }
}

#[test]
fn event_mask_survives_a_checkpoint_with_a_pending_reply() {
    use fujimod_emulator_parts_cyw43455_fullmac::station::Station;
    use fujimod_emulator_parts_cyw43455_wire::{Channel, SdpcmHeader, decode_sdpcm, encode_sdpcm};
    let send = |station: &mut Station, sequence, query: &[u8]| {
        let mut bytes = [0; 128];
        let used = encode_sdpcm(
            SdpcmHeader {
                sequence,
                channel: Channel::Control,
                next_length_units: 0,
                flow_control: 0,
                transmit_window: 0,
            },
            &[],
            query,
            &mut bytes,
        )
        .unwrap();
        station.write(&bytes[..used], 0).unwrap();
    };
    let receive = |station: &mut Station, expected| {
        let mut bytes = [0; 128];
        station.read(&mut bytes).unwrap();
        assert_eq!(decode_sdpcm(&bytes).unwrap().unwrap().0.payload, expected);
    };
    let mut station = Station::unassociated(MAC).unwrap();
    let mut input = b"event_msgs\0".to_vec();
    let mut mask = [0; 16];
    mask[2] = 1;
    mask[15] = 128;
    input.extend(mask);
    send(&mut station, 0, &message(263, 27, ID | 2, 0, &input));
    receive(&mut station, message(263, 0, ID | 2, 0, &[]));
    input[11..].fill(0);
    let get = message(262, (27 << 16) | 28, ID, 0, &input);
    send(&mut station, 1, &get);
    let mut resumed = Station::unassociated(MAC).unwrap();
    resumed
        .restore_checkpoint(&station.checkpoint().unwrap())
        .unwrap();
    receive(&mut resumed, message(262, 16, ID, 0, &mask));
    send(
        &mut resumed,
        2,
        &message(262, (27 << 16) | 15, ID, 0, &input),
    );
    receive(&mut resumed, message(262, 16, ID | 1, -14, &[]));
    // DHD can also send the entire shared output buffer, including its
    // unused final byte. Only the mask bytes belong in the reply.
    input.push(0xaa);
    send(&mut resumed, 3, &message(262, 28, ID, 0, &input));
    receive(&mut resumed, message(262, 16, ID, 0, &mask));
}

#[test]
fn infrastructure_and_band_inventory_are_consistent_with_scan() {
    exchange(
        &message(20, 4, ID | 2, 0, &1u32.to_le_bytes()),
        message(20, 0, ID | 2, 0, &[]),
    );
    exchange(
        &message(20, 4, ID | 2, 0, &[0; 4]),
        message(20, 0, ID | 3, -23, &[]),
    );
    exchange(
        &message(19, 4, ID, 0, &[0; 4]),
        message(19, 4, ID, 0, &1u32.to_le_bytes()),
    );
    exchange(
        &message(140, 12, ID, 0, &[0; 12]),
        message(140, 8, ID, 0, &[1, 0, 0, 0, 2, 0, 0, 0]),
    );
    exchange(
        &message(140, 4, ID, 0, &[0; 4]),
        message(140, 8, ID | 1, -14, &[]),
    );
    let mut channels = vec![11u32];
    channels.extend(1..=11);
    let list: Vec<_> = channels.iter().flat_map(|x| x.to_le_bytes()).collect();
    exchange(
        &message(217, 48, ID, 0, &list),
        message(217, 48, ID, 0, &list),
    );
    let mut input = b"chanspecs\0".to_vec();
    input.resize(128, 0);
    let specs: Vec<_> = std::iter::once(11u32)
        .chain(0x1001..=0x100b)
        .flat_map(u32::to_le_bytes)
        .collect();
    exchange(
        &message(262, 128, ID, 0, &input),
        message(262, 48, ID, 0, &specs),
    );
    let mut input = b"per_chan_info\0".to_vec();
    input.extend(0x100bu32.to_le_bytes());
    exchange(
        &message(262, input.len() as u32, ID, 0, &input),
        message(262, 4, ID, 0, &3u32.to_le_bytes()),
    );
}

#[test]
fn narrow_virtual_profile_advertises_one_receive_chain_and_no_ht_or_vht() {
    for (name, value) in [
        (b"rxchain\0".as_slice(), 1u32),
        (b"nmode\0", 0),
        (b"vhtmode\0", 0),
        (b"qtxpower\0", 0),
    ] {
        exchange(
            &message(262, name.len() as u32, ID, 0, name),
            message(262, 4, ID, 0, &value.to_le_bytes()),
        );
    }
}
