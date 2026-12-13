use super::*;

fn scan() -> Vec<u8> {
    let mut input = b"escan\0".to_vec();
    let mut params = [0; 76];
    params[0] = 1;
    params[4] = 1;
    params[6..8].copy_from_slice(&0x78abu16.to_le_bytes());
    params[44..50].fill(255);
    params[50] = 2;
    params[51] = 1;
    params[52..68].fill(255);
    params[60..64].copy_from_slice(&15u32.to_le_bytes());
    params[68] = 2;
    params[72..].copy_from_slice(&[1, 0x10, 11, 0x10]);
    input.extend(params);
    input
}

fn port() -> CommandPort {
    let mut port = fullmac_port(0x248000, MAC);
    prepare_fullmac(&mut port);
    write_backplane_word(&mut port, 0x18102408, 1);
    write_backplane_word(&mut port, 0x18004024, 0x40);
    port
}

#[test]
fn empty_scan_completes_on_the_event_channel_at_the_end_of_channel_dwell() {
    let mut radio = port();
    let mut mask = b"event_msgs\0".to_vec();
    mask.extend([0; 16]);
    mask[11 + 69 / 8] |= 1 << (69 % 8);
    control_exchange(&mut radio, 255, 263, &mask, 0, &[]);
    control_exchange(&mut radio, 0, 263, &scan(), -4, &[]);
    control_exchange(&mut radio, 1, 2, &[], 0, &[]);
    control_exchange(&mut radio, 2, 162, &[0; 4], 0, &[1, 0, 0, 0]);
    control_exchange(&mut radio, 3, 263, &scan(), 0, &[]);
    control_exchange(&mut radio, 4, 263, &scan(), -16, &[]);
    write_backplane_word(&mut radio, 0x18004020, 0x40);
    assert!(!radio.irq());
    assert_eq!(radio.next_poll_ms(), Some(30));
    radio.poll(29).unwrap();
    assert!(!radio.irq());
    let mut copy = port();
    copy.restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    copy.poll(30).unwrap();
    assert!(copy.irq());
    assert_eq!(copy.next_poll_ms(), None);
    let saved = copy.checkpoint().unwrap();
    radio.restore_checkpoint(&saved).unwrap();
    radio.poll(31).unwrap();
    let mut packet = [0; 128];
    let read = cmd53(false, 2, false, false, FIFO, 128);
    radio
        .complete(0x353a0011, read, 128, 1, &mut packet, 31)
        .unwrap();
    let (frame, _) = wire::decode_sdpcm(&packet).unwrap().unwrap();
    assert_eq!(frame.header.channel, Channel::Event);
    assert_eq!(frame.header.sequence, 6);
    let data = wire::decode_bdc(frame.payload).unwrap();
    let event = wire::event::decode(data.ethernet).unwrap();
    assert_eq!(event.destination, MAC);
    assert_eq!(event.event_type, 69);
    assert_eq!(event.status, 0);
    assert_eq!(event.data, &[12, 0, 0, 0, 109, 0, 0, 0, 0xab, 0x78, 0, 0]);
    radio
        .complete(0x353a0011, read, 128, 1, &mut packet, 31)
        .unwrap();
    assert_eq!(packet, [0; 128]);
}

#[test]
fn rejected_masked_and_canceled_scans_do_not_signal_the_host() {
    for cancel in [false, true] {
        let mut radio = port();
        control_exchange(&mut radio, 255, 2, &[1, 0, 0, 0], 0, &[]);
        for (seq, at) in [0, 4, 8, 44, 51, 68, 73].into_iter().enumerate() {
            let mut malformed = scan();
            malformed[6 + at] = 0xff;
            if at == 44 {
                malformed[6 + at] = 0;
            }
            control_exchange(&mut radio, seq as u8, 263, &malformed, -2, &[]);
            assert_eq!(radio.next_poll_ms(), None);
        }
        control_exchange(&mut radio, 7, 263, &scan(), 0, &[]);
        if cancel {
            control_exchange(&mut radio, 8, 3, &[], 0, &[]);
            assert_eq!(radio.next_poll_ms(), None);
        }
        write_backplane_word(&mut radio, 0x18004020, 0x40);
        radio.poll(80).unwrap();
        assert!(!radio.irq());
        assert_eq!(radio.next_poll_ms(), None);
    }
}

#[test]
fn software_radio_disable_stops_scan_without_bringing_interface_down() {
    let mut radio = port();
    control_exchange(&mut radio, 255, 2, &[], 0, &[]);
    control_exchange(&mut radio, 0, 263, &scan(), 0, &[]);
    control_exchange(&mut radio, 1, 38, &[2, 0, 2, 0], -2, &[]);
    assert_eq!(radio.next_poll_ms(), Some(30));
    control_exchange(&mut radio, 2, 38, &[1, 0, 1, 0], 0, &[]);
    assert_eq!(radio.next_poll_ms(), None);
    let mut resumed = port();
    resumed
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    control_exchange(&mut resumed, 3, 37, &[0; 4], 0, &[1, 0, 0, 0]);
    control_exchange(&mut resumed, 4, 162, &[0; 4], 0, &[1, 0, 0, 0]);
    control_exchange(&mut resumed, 5, 263, &scan(), -9, &[]);
    control_exchange(&mut resumed, 6, 38, &[0, 0, 1, 0], 0, &[]);
    control_exchange(&mut resumed, 7, 37, &[0; 4], 0, &[0; 4]);
    control_exchange(&mut resumed, 8, 263, &scan(), 0, &[]);
    assert_eq!(resumed.next_poll_ms(), Some(30));
}

#[test]
fn scan_dwell_controls_are_per_device_and_reject_bad_values() {
    let mut radio = port();
    let mut other = port();
    let mut seq = 255u8;
    let mut other_seq = 255u8;
    for (get, default, value) in [(184, 40u32, 1u32), (186, 80, 37), (257, 130, 1000)] {
        control_exchange(&mut radio, seq, get + 1, &value.to_le_bytes(), 0, &[]);
        seq = seq.wrapping_add(1);
        for bad in [
            &[][..],
            &[1, 0, 0],
            &[1, 0, 0, 0, 0],
            &[0; 4],
            &[0xff; 4],
            &1001u32.to_le_bytes(),
        ] {
            control_exchange(&mut radio, seq, get + 1, bad, -2, &[]);
            seq += 1;
        }
        control_exchange(&mut radio, seq, get, &[0; 4], 0, &value.to_le_bytes());
        seq += 1;
        control_exchange(
            &mut other,
            other_seq,
            get,
            &[0; 4],
            0,
            &default.to_le_bytes(),
        );
        other_seq = other_seq.wrapping_add(1);
    }
}

#[test]
fn escan_captures_dwell_at_start_and_restores_future_defaults() {
    let mut radio = port();
    control_exchange(&mut radio, 255, 185, &7u32.to_le_bytes(), 0, &[]);
    control_exchange(&mut radio, 0, 187, &19u32.to_le_bytes(), 0, &[]);
    control_exchange(&mut radio, 1, 258, &31u32.to_le_bytes(), 0, &[]);
    control_exchange(&mut radio, 2, 2, &[], 0, &[]);
    let mut params = scan();
    params[6 + 51] = 0;
    params[6 + 60..6 + 64].fill(0xff);
    control_exchange(&mut radio, 3, 263, &params, 0, &[]);
    assert_eq!(radio.next_poll_ms(), Some(38));
    control_exchange_at(&mut radio, 4, 187, &23u32.to_le_bytes(), 0, &[], 5);
    let mut restored = port();
    restored
        .restore_checkpoint(&radio.checkpoint().unwrap())
        .unwrap();
    assert_eq!(restored.next_poll_ms(), Some(38));
    restored.poll(38).unwrap();
    for (seq, command, ms) in [(5, 184, 7u32), (6, 186, 23), (7, 257, 31)] {
        control_exchange_at(
            &mut restored,
            seq,
            command,
            &[0; 4],
            0,
            &ms.to_le_bytes(),
            38,
        );
    }
    control_exchange_at(&mut restored, 8, 263, &params, 0, &[], 38);
    assert_eq!(restored.next_poll_ms(), Some(84));
    restored.poll(84).unwrap();
    params[6 + 51] = 1;
    control_exchange_at(&mut restored, 9, 263, &params, 0, &[], 84);
    assert_eq!(restored.next_poll_ms(), Some(146));
    restored.poll(146).unwrap();
    // A per-request passive dwell of 15 ms overrides the saved 31 ms.
    control_exchange_at(&mut restored, 10, 263, &scan(), 0, &[], 146);
    assert_eq!(restored.next_poll_ms(), Some(176));
}
