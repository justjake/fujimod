use super::*;
use fujimod_emulator_parts_cyw43455::backplane::Backplane;
use fujimod_emulator_parts_cyw43455_fullmac::station::Station;
use fujimod_emulator_parts_cyw43455_wire::{Channel, SdpcmHeader, decode_sdpcm, encode_sdpcm};

fn expected() -> Vec<u8> {
    let mut bytes: Vec<_> = [
        0x14e4_u32, 0x43ab, 0x58_030b, 6, 54, 0, 0, 0, 0, 0, 0, 0x4345, 11, 20, 0, 2, 0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    bytes.resize(224, 0);
    bytes
}

#[test]
fn legacy_linux_and_dhd_receive_only_complete_layouts() {
    for capacity in [0, 1, 47] {
        exchange(
            &message(98, capacity, ID, 0, &vec![0xaa; capacity as usize]),
            message(98, 48, ID | 1, -14, &[]),
        );
    }
    let bytes = expected();
    for (capacity, returned) in [
        (48, 48),
        (67, 48),
        (68, 68),
        (223, 68),
        (224, 224),
        (256, 224),
    ] {
        let response = message(98, returned, ID, 0, &bytes[..returned as usize]);
        exchange(
            &message(98, capacity, ID, 0, &vec![0xaa; capacity as usize]),
            response.clone(),
        );
        exchange(&message(98, (4 << 16) | capacity, ID, 0, &[0; 4]), response);
    }
    assert!(
        Firmware::default()
            .reply(&message(98, 48, ID | 2, 0, &[0; 48]), MAC, 0)
            .is_err()
    );
}

#[test]
fn revision_agrees_with_virtual_chipcommon_and_d11() {
    let mut bp = Backplane::new(0, 4096)
        .unwrap()
        .with_4345_rev6_discovery(0x18108000)
        .unwrap();
    let mut read = |address: u32| {
        for (register, shift) in [(0x1000a, 8), (0x1000b, 16), (0x1000c, 24)] {
            bp.write(register, &[((address & !0x7fff) >> shift) as u8])
                .unwrap();
        }
        let mut bytes = [0; 4];
        bp.read(0x8000 | (address & 0x7fff), &mut bytes).unwrap();
        u32::from_le_bytes(bytes)
    };
    let chip = read(0x1800_0000);
    let erom = read(0x1800_00fc);
    assert_eq!((read(erom + 16) >> 8) & 0xfff, 0x812);
    let response = Firmware::default()
        .reply(&message(98, 68, ID, 0, &[0; 68]), MAC, 0)
        .unwrap();
    let field =
        |offset: usize| u32::from_le_bytes(response[16 + offset..20 + offset].try_into().unwrap());
    assert_eq!(field(12), (chip >> 16) & 0xf);
    assert_eq!(field(16), read(erom + 20) >> 24);
    assert_eq!(field(44), chip & 0xffff);
    assert_eq!(field(60), (chip >> 20) & 0xf);
}

#[test]
fn largest_revision_survives_partial_fifo_checkpoint_and_rejects_tampering() {
    let mut station = Station::unassociated(MAC).unwrap();
    let mut packet = [0; 252];
    let header = SdpcmHeader {
        sequence: 0,
        channel: Channel::Control,
        next_length_units: 0,
        flow_control: 0,
        transmit_window: 0,
    };
    encode_sdpcm(
        header,
        &[],
        &message(98, 224, ID, 0, &[0; 224]),
        &mut packet,
    )
    .unwrap();
    station.write(&packet, 0).unwrap();
    station.read(&mut packet[..31]).unwrap();
    let saved = station.checkpoint().unwrap();
    let mut resumed = Station::unassociated(MAC).unwrap();
    resumed.restore_checkpoint(&saved).unwrap();
    resumed.read(&mut packet[31..]).unwrap();
    assert!(!resumed.pending());
    let (frame, used) = decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(used, 252);
    assert_eq!(frame.payload, message(98, 224, ID, 0, &expected()));
    for offset in 0..224 {
        let mut altered = frame.payload.to_vec();
        altered[16 + offset] ^= 1;
        assert!(validate_unassociated_reply(&altered, MAC).is_err());
    }
    for len in [68, 224] {
        assert!(validate_unassociated_reply(&message(98, len, ID | 1, -14, &[]), MAC).is_err());
    }
    assert!(validate_unassociated_reply(&message(98, 64, ID, 0, &expected()[..64]), MAC).is_err());
}
