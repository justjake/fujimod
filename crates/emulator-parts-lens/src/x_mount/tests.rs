use super::model::{Packet, valid_word};
use super::*;
use fujimod_emulator_parts_io::serial::{Frame, Wire};
use std::path::Path;

const TPS: u64 = 1_000_000;
const MS: u64 = 1_000;
const BYTE: u64 = 5;

fn timing() -> Timing {
    Timing {
        startup_ticks: 2 * MS,
        busy_ticks: 20 * MS,
        operation_ticks: MS,
    }
}
fn pins() -> Pins {
    Pins::supplied(true)
}
fn off() -> Pins {
    Pins::supplied(false)
}
fn lens() -> Port {
    Port::with_timing(
        Spec::preset("xf18-55").unwrap(),
        timing(),
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap()
}
fn frame(byte: u8) -> Frame {
    Frame {
        bits: 8,
        mode: 3,
        word: u16::from(byte),
    }
}
fn transfer(port: &mut Port, input: &[u8], time: &mut u64) -> Result<Vec<u8>, String> {
    input
        .iter()
        .map(|byte| {
            *time += BYTE;
            let frame = frame(*byte);
            let token = port.begin(frame)?;
            port.finish(token, frame, *time).map(|value| value as u8)
        })
        .collect()
}
fn bytes(port: &mut Port, input: &[u8], time: &mut u64) -> Vec<u8> {
    transfer(port, input, time).unwrap()
}
fn word(port: &mut Port, value: u32, time: &mut u64) -> Result<u32, String> {
    Ok(u32::from_be_bytes(
        transfer(port, &value.to_be_bytes(), time)?
            .try_into()
            .unwrap(),
    ))
}
fn exchange(port: &mut Port, header: u32, time: &mut u64) -> Result<u32, String> {
    let sent = word(port, header, time)?;
    let counter = port.save()["state"]["link"]["receive_counter"]
        .as_u64()
        .unwrap() as u16;
    let ack = Packet::encode(0x0800 | (counter << 8), Packet(sent).family(), true).0;
    let lens_ack = word(port, ack, time)?;
    assert!(Packet(lens_ack).ack(), "lens acknowledgment {lens_ack:08x}");
    assert_eq!(Packet(lens_ack).family(), Packet(header).family());
    Ok(sent)
}
fn request(port: &mut Port, family: u16, payload: u16, time: &mut u64) -> Result<u16, String> {
    exchange(port, Packet::encode(payload, family, false).0, time)?;
    let reply = exchange(port, 0, time)?;
    assert_eq!(Packet(reply).family(), family, "reply {reply:08x}");
    Ok(Packet(reply).payload())
}
fn powered(port: &Port, time: &mut u64) {
    port.tick(*time, pins());
    *time += 2 * MS;
    port.tick(*time, pins());
    assert!(port.serving());
}
fn released(port: &Port, time: &mut u64) {
    *time += 20 * MS;
    port.tick(*time, pins());
    assert!(port.ready_high());
}
fn started(time: &mut u64) -> Port {
    started_with(lens(), time)
}
fn started_with(port: Port, time: &mut u64) -> Port {
    *time = 0;
    powered(&port, time);
    released(&port, time);
    port
}

#[test]
fn packets_use_the_x_mount_framing_and_check() {
    let sync = Packet::encode(0, family::SYNC, false);
    assert!(valid_word(sync.0));
    assert_eq!(sync.family(), family::SYNC);
    assert!(!valid_word(sync.0 ^ 0x2), "a flipped check bit fails");
    assert!(!valid_word(sync.0 | 1), "bit 0 must be clear");
    let ack = Packet::encode(0x0a00, 0x21, true);
    assert!(ack.ack() && valid_word(ack.0));
    assert_eq!((ack.payload(), ack.family()), (0x0a00, 0x21));
    for payload in [0u16, 1, 0x7fff, 0xffff] {
        for family in [0u16, 0x14, 0x54, 0x11a, 0x1ff] {
            let packet = Packet::encode(payload, family, false);
            assert_eq!(
                (packet.payload(), packet.family(), packet.ack()),
                (payload, family, false)
            );
            assert!(valid_word(packet.0));
        }
    }
}

#[test]
fn identification_record_is_registered_and_sums_to_zero() {
    for name in ["xf18-55", "prime", "xf23"] {
        let spec = Spec::preset(name).unwrap();
        let record = &spec.identification;
        assert_eq!(record.len(), 128);
        assert!(record[8..16].iter().any(|byte| *byte != 0xff));
        assert_eq!(
            record.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
            0
        );
        assert!(record[0x20..0x40].starts_with(spec.name.as_bytes()));
    }
    assert!(Spec::preset("none").is_none());
}

#[test]
fn all_driven_supplies_and_reset_start_one_exact_deadline() {
    let mut port = lens();
    assert!(port.ready_high());
    assert_eq!(port.next_event_tick(0, Pins::default()), None);
    assert!(port.begin(frame(0)).is_err());
    let partial = Pins {
        supplies: [Some(true), None],
        reset_released: Some(true),
    };
    assert_eq!(port.next_event_tick(10, partial), Some(10));
    port.tick(10, partial);
    assert_eq!(port.next_event_tick(10, partial), None);
    port.tick(100, pins());
    assert_eq!(port.next_event_tick(100, pins()), Some(100 + 2 * MS));
    let before = port.save();
    for at in [100, 101, 100 + 2 * MS - 1] {
        port.tick(at, pins());
        assert_eq!(port.save(), before);
        assert!(port.ready_high());
    }
    port.tick(100 + 2 * MS, pins());
    assert!(!port.ready_high());
    assert_eq!(
        port.next_event_tick(100 + 2 * MS, pins()),
        Some(100 + 22 * MS)
    );
    let mut time = 100 + 2 * MS;
    for value in [0, 0, 0x3f, 0xc6] {
        time += 1;
        assert_eq!(bytes(&mut port, &[value], &mut time), [0]);
    }
}

#[test]
fn startup_is_independent_of_the_polling_cadence() {
    let a = lens();
    let b = lens();
    for port in [&a, &b] {
        port.tick(10, pins());
    }
    for at in [11, 100, 249, 2_010] {
        a.tick(at, pins());
    }
    b.tick(10_000, pins());
    assert_eq!(a.save(), b.save());
}

#[test]
fn power_ready_sequence_and_power_loss_cancel_startup() {
    let mut port = lens();
    let mut time = 0;
    assert!(port.ready_high() && !port.serving());
    assert!(port.begin(frame(0)).is_err(), "no frames before power");
    port.tick(time, pins());
    assert_eq!(port.next_event_tick(time, pins()), Some(2 * MS));
    assert!(port.ready_high(), "ready stays high while starting");
    time += 2 * MS;
    port.tick(time, pins());
    assert!(
        port.serving() && !port.ready_high(),
        "startup pulls ready low"
    );
    time += 20 * MS;
    port.tick(time, pins());
    assert!(port.ready_high(), "busy ends with ready released high");
    // A frame started before power falls reads the undriven line.
    let token = port.begin(frame(0x12)).unwrap();
    port.tick(time + MS, off());
    assert!(!port.serving() && port.ready_high());
    assert_eq!(port.finish(token, frame(0x12), time + MS).unwrap(), 0xff);
    // The next power-up starts its own startup delay.
    port.tick(time + 2 * MS, pins());
    assert_eq!(
        port.next_event_tick(time + 2 * MS, pins()),
        Some(time + 4 * MS)
    );
}

#[test]
fn reset_clears_protocol_and_invalidates_frames_from_an_earlier_epoch() {
    let mut port = lens();
    let mut time = 0;
    powered(&port, &mut time);
    let token = port.begin(frame(0x3f)).unwrap();
    let reset = Pins {
        reset_released: Some(false),
        ..pins()
    };
    port.tick(time + 1, reset);
    assert!(port.ready_high());
    port.tick(time + 2, pins());
    port.tick(time + 2 + 2 * MS, pins());
    let before = port.save();
    assert_eq!(
        port.finish(token, frame(0x3f), time + 2 + 3 * MS).unwrap(),
        0xff
    );
    assert_eq!(port.save(), before);
    assert_eq!(port.save()["state"]["link"]["frames"], 0);
}

#[test]
fn declared_busy_duration_returns_ready_high_and_keeps_serving() {
    let mut port = Port::with_timing(
        Spec::preset("xf18-55").unwrap(),
        Timing {
            startup_ticks: 240,
            busy_ticks: 1_000,
            operation_ticks: 1,
        },
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    port.tick(100, pins());
    assert_eq!(port.next_event_tick(100, pins()), Some(340));
    port.tick(340, pins());
    assert!(!port.ready_high());
    assert_eq!(port.next_event_tick(340, pins()), Some(1_340));
    for (index, value) in [0, 0, 0x3f, 0xc6].into_iter().enumerate() {
        let mut time = 350 + index as u64;
        assert_eq!(bytes(&mut port, &[value], &mut time)[0], 0);
    }
    port.tick(5_000, pins());
    assert!(port.ready_high());
    assert!(port.serving());
    assert_eq!(port.save()["state"]["power"]["until"], 1_340);
    let saved = port.checkpoint().unwrap();
    let mut restored = Port::with_timing(
        Spec::preset("xf18-55").unwrap(),
        Timing {
            startup_ticks: 240,
            busy_ticks: 1_000,
            operation_ticks: 1,
        },
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.save(), port.save());
    let mut different = Port::with_timing(
        Spec::preset("xf18-55").unwrap(),
        Timing {
            startup_ticks: 240,
            busy_ticks: 2_000,
            operation_ticks: 1,
        },
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    assert!(different.restore_checkpoint(&saved).is_err());
}

#[test]
fn checkpoint_restore_is_atomic_and_resumes_power_deadlines_and_partial_frames() {
    let mut a = lens();
    a.tick(10, pins());
    let mut b = lens();
    b.restore(&a.save()).unwrap();
    for port in [&a, &b] {
        port.tick(10 + 2 * MS, pins());
    }
    let mut time = 10 + 2 * MS;
    exchange(&mut a, Packet::encode(0, family::SYNC, false).0, &mut time).unwrap();
    exchange(&mut b, Packet::encode(0, family::SYNC, false).0, &mut time).unwrap();
    b.restore(&a.save()).unwrap();
    for value in [0x3f, 0xc6, 8, 0x10, 0x80, 0x22] {
        time += BYTE;
        let frame = frame(value);
        let (ta, tb) = (a.begin(frame).unwrap(), b.begin(frame).unwrap());
        assert_eq!(
            a.finish(ta, frame, time).unwrap(),
            b.finish(tb, frame, time).unwrap()
        );
        assert_eq!(a.save(), b.save());
    }
    let before = a.save();
    for bad in [
        {
            let mut value = before.clone();
            value["timing"]["startup_ticks"] = serde_json::json!(1);
            value
        },
        {
            let mut value = before.clone();
            value["state"]["power"] = serde_json::json!({"kind":"off"});
            value
        },
        {
            let mut value = before.clone();
            value["state"]["link"]["receive_counter"] = serde_json::json!(8);
            value
        },
    ] {
        assert!(a.restore(&bad).is_err());
        assert_eq!(a.save(), before);
    }
    assert!(
        Port::with_timing(
            Spec::preset("xf18-55").unwrap(),
            Timing {
                startup_ticks: 0,
                ..timing()
            },
            ApertureStateLayout::DriveField,
            TPS,
        )
        .is_err()
    );
}

#[test]
fn startup_link_then_identification_bulk_read() {
    let mut port = lens();
    let mut time = 0;
    powered(&port, &mut time);
    assert_eq!(
        exchange(
            &mut port,
            Packet::encode(0, family::SYNC, false).0,
            &mut time
        )
        .unwrap(),
        0
    );
    let params = Packet::encode(0xb801, family::PARAMETERS, false).0;
    assert_eq!(
        exchange(&mut port, params, &mut time).unwrap(),
        Packet::encode(0, family::SYNC, false).0
    );
    let identification = Packet::encode(0, family::IDENTIFICATION, false).0;
    assert_eq!(
        exchange(&mut port, identification, &mut time).unwrap(),
        params
    );
    assert_eq!(exchange(&mut port, 0, &mut time).unwrap(), identification);
    let spec = Spec::preset("xf18-55").unwrap();
    for (input, header) in [([0xff, 0xff], [0, 0]), ([0xff, 0x00], [0xff, 0xff])] {
        let mut request = input.to_vec();
        request.extend([0; 128]);
        request.push(0x5a);
        let reply = bytes(&mut port, &request, &mut time);
        assert_eq!(&reply[..2], &header);
        assert_eq!(&reply[2..130], spec.identification.as_slice());
        assert_eq!(
            reply[130],
            reply[..130]
                .iter()
                .fold(0u8, |sum, byte| sum.wrapping_add(*byte))
        );
    }
    assert_eq!(port.identification_reads(), 1);
    assert_eq!(
        request(&mut port, family::STATUS, 0, &mut time).unwrap(),
        0x04c0
    );
}

#[test]
fn ring_and_detail_reads_keep_their_tags_and_external_data_in_any_order() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    for sequence in 0..18 {
        let (family, value) = [
            (family::DETAIL_STATUS, 0x0014),
            (family::FOCUS_RING, 0xffff),
            (family::APERTURE_RING, 0),
        ][sequence % 3];
        assert_eq!(request(&mut port, family, 0, &mut time).unwrap(), value);
    }
}

fn catalog_fixture() -> Spec {
    let mut spec = Spec::preset("xf18-55").unwrap();
    spec.catalogs = vec![
        ReadCatalog {
            selector: 6,
            attributes: 3,
            data: (0..4096)
                .map(|i| ((i * 17 + i / 2048) & 255) as u8)
                .collect(),
        },
        ReadCatalog {
            selector: 1,
            attributes: 0,
            data: vec![0xa7; 2048],
        },
    ];
    spec
}

#[test]
fn catalog_reads_use_declared_banks_and_continue_a_partial_block_after_restore() {
    let config = catalog_fixture();
    let mut port = Port::with_timing(
        config.clone(),
        timing(),
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    let mut time = 0;
    powered(&port, &mut time);
    for catalog in &config.catalogs {
        let query = Packet::encode(catalog.selector as u16, family::READ_CATALOG, false).0;
        exchange(&mut port, query, &mut time).unwrap();
        let reply = exchange(&mut port, 0, &mut time).unwrap();
        assert_eq!(Packet(reply).payload(), catalog.word());
        let count = catalog.data.len() / CATALOG_BLOCK_BYTES;
        for block in 0..=count {
            let requested: u16 = if block < count - 1 {
                (block + 1) as u16
            } else if block == count - 1 {
                0xffff
            } else {
                0xff00
            };
            let returned: u16 = if block < count { block as u16 } else { 0xffff };
            let mut request = requested.to_be_bytes().to_vec();
            request.extend([0; CATALOG_BLOCK_BYTES]);
            request.push(0x5a);
            let first = bytes(&mut port, &request[..37], &mut time);
            let saved = port.checkpoint().unwrap();
            let mut restored = Port::with_timing(
                config.clone(),
                timing(),
                ApertureStateLayout::DriveField,
                TPS,
            )
            .unwrap();
            restored.restore_checkpoint(&saved).unwrap();
            let mut other_time = time;
            let suffix = bytes(&mut port, &request[37..], &mut time);
            assert_eq!(
                bytes(&mut restored, &request[37..], &mut other_time),
                suffix
            );
            assert_eq!(restored.save(), port.save());
            let mut output = first;
            output.extend(suffix);
            let offset = block.min(count - 1) * CATALOG_BLOCK_BYTES;
            assert_eq!(&output[..2], &returned.to_be_bytes());
            assert_eq!(
                &output[2..CATALOG_BLOCK_BYTES + 2],
                &catalog.data[offset..offset + CATALOG_BLOCK_BYTES]
            );
            assert_eq!(
                output[CATALOG_BLOCK_BYTES + 2],
                output[..CATALOG_BLOCK_BYTES + 2]
                    .iter()
                    .fold(0u8, |sum, byte| sum.wrapping_add(*byte))
            );
        }
    }
    assert!(request(&mut port, family::READ_CATALOG, 7, &mut time).is_err());
}

#[test]
fn catalog_configuration_rejects_unknown_geometry_metadata_and_duplicate_selectors() {
    let bank = ReadCatalog {
        selector: 6,
        attributes: 0,
        data: vec![0; CATALOG_BLOCK_BYTES],
    };
    for catalog in [
        ReadCatalog {
            data: vec![],
            ..bank.clone()
        },
        ReadCatalog {
            data: vec![0; 2047],
            ..bank.clone()
        },
        ReadCatalog {
            selector: 16,
            ..bank.clone()
        },
        ReadCatalog {
            attributes: 32,
            ..bank.clone()
        },
    ] {
        let mut spec = Spec::preset("xf18-55").unwrap();
        spec.catalogs = vec![catalog];
        assert!(Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).is_err());
    }
    let mut spec = Spec::preset("xf18-55").unwrap();
    spec.catalogs = vec![bank.clone(), bank];
    assert!(Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).is_err());
}

#[test]
fn bounded_control20_writes_echo_and_latch_only_at_an_acknowledged_sync() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    assert_eq!(port.save()["state"]["control20"], serde_json::Value::Null);
    for (family, value) in [
        (family::CONTROL20, 1),
        (family::SYNC, 0),
        (family::CONTROL20, 2),
        (family::SYNC, 0),
        (family::CONTROL20, 0),
        (family::STATUS, 0),
        (family::SYNC, 0),
    ] {
        let before = port.save()["state"]["control20"].clone();
        let staged = port.save()["state"]["staged_control20"].clone();
        assert_eq!(
            request(&mut port, family, value, &mut time).unwrap(),
            if family == family::STATUS {
                0x04c0
            } else {
                value
            }
        );
        if family == family::CONTROL20 {
            assert_eq!(port.save()["state"]["control20"], before);
            assert_eq!(port.save()["state"]["staged_control20"], value);
        } else if family == family::SYNC {
            assert_eq!(port.save()["state"]["control20"], staged);
            assert_eq!(
                port.save()["state"]["staged_control20"],
                serde_json::Value::Null
            );
        }
    }
    assert!(request(&mut port, family::CONTROL20, 3, &mut time).is_err());
    let saved = port.save();
    for field in ["control20", "staged_control20"] {
        let mut bad = saved.clone();
        bad["state"][field] = serde_json::json!(3);
        assert!(port.restore(&bad).is_err());
        assert_eq!(port.save(), saved);
    }
}

#[test]
fn status_reads_use_external_data_and_normal_queue_counters() {
    for status in [0x04c1, 0x0080, 0x0010] {
        let mut spec = Spec::preset("xf18-55").unwrap();
        spec.link.status = status;
        let mut port =
            Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).unwrap();
        let mut time = 0;
        powered(&port, &mut time);
        for _ in 0..18 {
            assert_eq!(
                request(&mut port, family::STATUS, 0, &mut time).unwrap(),
                status
            );
        }
    }
}

#[test]
fn aperture_ring_changes_raise_status_until_the_ring_is_read() {
    let mut spec = Spec::preset("xf23").unwrap();
    spec.link.status = 0;
    let mut port =
        Port::with_timing(spec.clone(), timing(), ApertureStateLayout::DriveField, TPS).unwrap();
    let mut time = 0;
    powered(&port, &mut time);
    assert_eq!(
        request(&mut port, family::STATUS, 0, &mut time).unwrap() & 0x10,
        0
    );
    port.set_aperture_ring(0).unwrap();
    assert_eq!(
        request(&mut port, family::STATUS, 0, &mut time).unwrap() & 0x10,
        0
    );
    port.set_aperture_ring(56).unwrap();
    assert_eq!(
        request(&mut port, family::STATUS, 0, &mut time).unwrap() & 0x10,
        0x10
    );
    assert_eq!(
        request(&mut port, family::APERTURE_RING, 0, &mut time).unwrap(),
        7
    );
    assert_eq!(
        request(&mut port, family::STATUS, 0, &mut time).unwrap() & 0x10,
        0
    );
    let saved = port.checkpoint().unwrap();
    let mut restored =
        Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).unwrap();
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.aperture_ring(), 7);
}

#[test]
fn configured_part_data_and_message_order_determine_replies() {
    let mut spec = Spec::preset("xf18-55").unwrap();
    spec.link.parameters = 0x1234;
    let mut port = Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).unwrap();
    let mut time = 0;
    powered(&port, &mut time);
    for _ in 0..10 {
        assert_eq!(
            request(&mut port, family::PARAMETERS, 0xb801, &mut time).unwrap(),
            0x1234
        );
    }
}

#[test]
fn partial_packet_and_record_restore_continue_without_host_effects() {
    let mut source = lens();
    let mut time = 0;
    powered(&source, &mut time);
    exchange(
        &mut source,
        Packet::encode(0, family::SYNC, false).0,
        &mut time,
    )
    .unwrap();
    exchange(
        &mut source,
        Packet::encode(0, family::IDENTIFICATION, false).0,
        &mut time,
    )
    .unwrap();
    exchange(&mut source, 0, &mut time).unwrap();
    let mut request = vec![0xff, 0xff];
    request.extend([0; 128]);
    request.push(0x5a);
    bytes(&mut source, &request[..37], &mut time);
    let saved = source.save();
    let mut resumed = lens();
    resumed.restore(&saved).unwrap();
    let mut other = time;
    assert_eq!(
        transfer(&mut source, &request[37..], &mut time).unwrap(),
        transfer(&mut resumed, &request[37..], &mut other).unwrap()
    );
    assert_eq!(source.save(), resumed.save());
}

#[test]
fn invalid_wire_packets_and_checkpoints_do_not_publish_partial_state() {
    let mut port = lens();
    let mut time = 0;
    powered(&port, &mut time);
    bytes(&mut port, &[0xb8, 1, 6], &mut time);
    assert_eq!(transfer(&mut port, &[0x27], &mut time).unwrap(), [0]);
    assert!(
        port.take_logs()
            .iter()
            .any(|line| line.contains("invalid header"))
    );
    let saved = port.save();
    assert_eq!(saved["state"]["link"]["input"], serde_json::json!([]));
    assert_eq!(saved["state"]["link"]["replies"], serde_json::json!([]));
    let mut bad = saved.clone();
    bad["state"]["receive_counter"] = serde_json::json!(8);
    assert!(port.restore(&bad).is_err());
    assert_eq!(port.save(), saved);
    assert!(
        port.begin(Frame {
            mode: 0,
            ..frame(0)
        })
        .is_err()
    );
    let token = port.begin(frame(0)).unwrap();
    assert!(port.finish(token + 1, frame(0), time).is_err());
    assert_eq!(port.save(), saved);
}

#[test]
fn header_delivery_waits_for_the_peer_acknowledgment_and_sync_does_not_reset_counters() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    assert_eq!(word(&mut port, 0xb8010626, &mut time).unwrap(), 0);
    let pending = port.save();
    assert_eq!(pending["state"]["link"]["transmit_counter"], 0);
    let wrong = Packet::encode(0x0910, 0, true).bytes();
    assert!(
        transfer(&mut port, &wrong, &mut time)
            .unwrap_err()
            .contains("unexpected message counter")
    );
    assert_eq!(port.save()["state"]["link"]["transmit_counter"], 0);
    port.restore(&pending).unwrap();
    assert_eq!(word(&mut port, 0x08108022, &mut time).unwrap(), 0x0800862a);
    // While the lens sends its parameter reply (sequence zero), the peer
    // sends sync as its second message. The acknowledgment must carry one.
    assert_eq!(word(&mut port, 0x00003fc6, &mut time).unwrap(), 0xb8010626);
    assert_eq!(
        word(
            &mut port,
            Packet::encode(0x0900, family::PARAMETERS, true).0,
            &mut time
        )
        .unwrap(),
        0x0800bfd8
    );
    assert_eq!(word(&mut port, 0, &mut time).unwrap(), 0x00003fc6);
    assert_eq!(
        word(&mut port, 0x0800bfd8, &mut time).unwrap(),
        Packet::encode(0x0900, 0, true).0
    );
    assert_eq!(port.save()["state"]["link"]["receive_counter"], 2);
    assert_eq!(port.save()["state"]["link"]["transmit_counter"], 2);
}

#[test]
fn zero_acknowledgment_tags_keep_serving_later_messages() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    for _ in 0..3 {
        assert_eq!(
            word(
                &mut port,
                Packet::encode(0, family::STATUS, false).0,
                &mut time
            )
            .unwrap(),
            0
        );
        let ack = Packet::encode(0x0800, family::STATUS, true).0;
        assert!(Packet(word(&mut port, ack, &mut time).unwrap()).ack());
        let reply = word(&mut port, 0, &mut time).unwrap();
        assert_eq!(Packet(reply).family(), family::STATUS);
        assert!(Packet(word(&mut port, ack, &mut time).unwrap()).ack());
    }
}

#[test]
fn typed_checkpoint_restores_partial_headers_and_validates_pending_tokens() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    let header = Packet::encode(0, family::FEEDBACK, false);
    bytes(&mut port, &header.bytes()[..2], &mut time);
    let saved = port.checkpoint().unwrap();
    port.validate_checkpoint(&saved).unwrap();
    let json = port.save();
    let mut copy = lens();
    copy.restore_checkpoint(&saved).unwrap();
    assert_eq!(copy.save(), json);
    let mut a = time;
    let mut b = time;
    assert_eq!(
        transfer(&mut port, &header.bytes()[2..], &mut a).unwrap(),
        transfer(&mut copy, &header.bytes()[2..], &mut b).unwrap()
    );
    assert_eq!(port.save(), copy.save());
    let before = port.save();
    assert!(
        port.restore_checkpoint(&saved.clone().with_children(vec![saved.clone()]))
            .is_err()
    );
    assert_eq!(port.save(), before);
    let other = Port::with_timing(
        Spec::preset("prime").unwrap(),
        timing(),
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    assert!(other.validate_checkpoint(&saved).is_err());
    let token = (1u64 << 32) | json["state"]["link"]["frames"].as_u64().unwrap();
    port.validate_pending(&saved, token, frame(0)).unwrap();
    assert!(port.validate_pending(&saved, token + 1, frame(0)).is_err());
}

#[test]
fn declared_fixed_replies_answer_their_family_for_any_payload_and_nothing_else() {
    let mut spec = Spec::preset("prime").unwrap();
    spec.link.replies = vec![FixedReply {
        family: 0x11,
        payload: 0x1234,
    }];
    let mut port =
        Port::with_timing(spec.clone(), timing(), ApertureStateLayout::DriveField, TPS).unwrap();
    let mut time = 0;
    powered(&port, &mut time);
    for payload in [0, 1, 0x7fff, 0xffff] {
        assert_eq!(
            request(&mut port, 0x11, payload, &mut time).unwrap(),
            0x1234
        );
    }
    assert!(request(&mut port, 0x12, 0, &mut time).is_err());
    spec.link.replies = vec![FixedReply {
        family: family::FEEDBACK,
        payload: 1,
    }];
    assert!(Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).is_err());
    let base = Spec::preset("prime").unwrap();
    for family in [0, family::STATUS, family::SYNC, 0x200] {
        let mut bad = base.clone();
        bad.link.replies = vec![FixedReply { family, payload: 0 }];
        assert!(
            Port::with_timing(bad, timing(), ApertureStateLayout::DriveField, TPS).is_err(),
            "{family:#x}"
        );
    }
    let mut duplicate = base;
    duplicate.link.replies = vec![
        FixedReply {
            family: 0x11,
            payload: 0,
        },
        FixedReply {
            family: 0x11,
            payload: 1,
        },
    ];
    assert!(Port::with_timing(duplicate, timing(), ApertureStateLayout::DriveField, TPS).is_err());
}

#[test]
fn a_focus_drive_refuses_bad_limits_and_fixed_replies_for_its_families() {
    let base = Spec::preset("xf18-55").unwrap();
    let focus = base.motion.focus;
    for axis in [
        Axis {
            initial: focus.max + 1,
            ..focus
        },
        Axis {
            min: 10,
            max: -10,
            ..focus
        },
    ] {
        let mut spec = base.clone();
        spec.motion.focus = axis;
        assert!(Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).is_err());
    }
    for family in [family::FEEDBACK, family::FOCUS_TARGET, family::FOCUS_SPEED] {
        let mut spec = base.clone();
        spec.link.replies = vec![FixedReply { family, payload: 0 }];
        assert!(Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).is_err());
    }
}

#[test]
fn a_focus_drive_moves_to_its_clamped_target_over_board_time() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    assert_eq!(
        request(&mut port, family::FEEDBACK, 0, &mut time).unwrap(),
        2000
    );
    request(&mut port, family::FOCUS_TARGET, 2400, &mut time).unwrap();
    port.tick(time, pins());
    assert!(!port.ready_high());
    assert_eq!(port.focus(time).1, 2400);
    let (position, _) = port.focus(time);
    assert!(position > 2000 && position < 2400, "{position}");
    let inside = request(&mut port, family::FEEDBACK, 0, &mut time).unwrap();
    assert!(inside > 2000 && inside < 2400, "{inside}");
    assert_eq!(port.reported_focus(), Some(inside as i16));
    let end = port.next_event_tick(time, pins()).unwrap();
    time = end;
    port.tick(time, pins());
    assert!(port.ready_high());
    assert_eq!(
        request(&mut port, family::FEEDBACK, 0, &mut time).unwrap(),
        2400
    );
    request(&mut port, family::FOCUS_TARGET, (-400i16) as u16, &mut time).unwrap();
    time += 200 * MS;
    assert_eq!(
        request(&mut port, family::FEEDBACK, 0, &mut time).unwrap(),
        0
    );
    request(&mut port, family::FOCUS_TARGET, 0x7fff, &mut time).unwrap();
    time += 200 * MS;
    assert_eq!(
        request(&mut port, family::FEEDBACK, 0, &mut time).unwrap(),
        4000
    );
}

#[test]
fn a_scan_move_without_the_absolute_flag_goes_to_its_target_at_the_scan_speed() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    request(&mut port, family::FOCUS_FLAGS, 0x201, &mut time).unwrap();
    request(&mut port, family::FOCUS_TARGET, 179, &mut time).unwrap();
    time += 100 * MS;
    assert_eq!(port.focus(time), (179, 179));
    request(&mut port, family::FOCUS_SPEED, 6000, &mut time).unwrap();
    request(&mut port, family::FOCUS_FLAGS, 0x200, &mut time).unwrap();
    request(&mut port, family::FOCUS_TARGET, 3815, &mut time).unwrap();
    time += 100 * MS;
    let (position, target) = port.focus(time);
    assert_eq!(target, 3815);
    assert!(position > 600 && position < 900, "{position}");
    time += 1000 * MS;
    assert_eq!(port.focus(time), (3815, 3815));
    request(&mut port, family::FOCUS_FLAGS, 0x101, &mut time).unwrap();
    request(&mut port, family::FOCUS_TARGET, 300, &mut time).unwrap();
    assert_eq!(port.focus(time).1, 300);
}

#[test]
fn a_focus_stop_holds_the_position_the_sweep_reached() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    request(&mut port, family::FOCUS_SPEED, 6000, &mut time).unwrap();
    request(&mut port, family::FOCUS_TARGET, 3815, &mut time).unwrap();
    time += 100 * MS;
    let (reached, _) = port.focus(time);
    assert!(reached > 200 && reached < 4000, "{reached}");
    port.tick(time, pins());
    assert!(!port.ready_high());
    request(&mut port, family::FOCUS_DRIVE, 0, &mut time).unwrap();
    let (stopped, target) = port.focus(time);
    assert_eq!(target, stopped);
    assert!(stopped.abs_diff(reached) < 10, "{stopped} {reached}");
    let release = port.next_event_tick(time, pins()).unwrap();
    assert!(release < time + 50 * MS, "ready held until {release}");
    port.tick(release, pins());
    assert!(port.ready_high());
    time += 100 * MS;
    assert_eq!(port.focus(time), (stopped, stopped));
}

#[test]
fn aperture_state_uses_the_body_declared_layout() {
    // The X-E2 4.11 reads the stop in the drive field; XP5 bodies (X-M5 1.30
    // 0x01685c48) read it from the high byte.
    for (layout, expected) in [
        (ApertureStateLayout::DriveField, 10 << 6),
        (ApertureStateLayout::StopByte, 10 << 8),
    ] {
        let mut time = 0;
        let mut port = started_with(
            Port::with_timing(Spec::preset("xf18-55").unwrap(), timing(), layout, TPS).unwrap(),
            &mut time,
        );
        time = 22 * MS;
        request(
            &mut port,
            family::APERTURE_DRIVE,
            0x7000 | 10 << 6,
            &mut time,
        )
        .unwrap();
        time += 20 * MS;
        assert_eq!(port.aperture(time).1, 10);
        assert_eq!(
            request(&mut port, family::APERTURE_STATE, 1, &mut time).unwrap(),
            expected,
            "{layout:?}"
        );
    }
}

#[test]
fn aperture_setpoint_moves_the_index() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    request(&mut port, family::APERTURE_TARGET, 6, &mut time).unwrap();
    assert_eq!(port.aperture(time).1, 6);
    time += 10 * MS;
    assert_eq!(
        request(&mut port, family::APERTURE_STATE, 0, &mut time).unwrap(),
        6 << 6
    );
    request(&mut port, family::APERTURE_DRIVE, 0x480 | 0x5000, &mut time).unwrap();
    time += 20 * MS;
    assert_eq!(port.aperture(time), (18, 18));
    request(&mut port, family::APERTURE_DRIVE, 6 << 6, &mut time).unwrap();
    time += 20 * MS;
    assert_eq!(port.aperture(time), (6, 6));
    request(&mut port, family::APERTURE_STEP, (-2i16) as u16, &mut time).unwrap();
    time += 10 * MS;
    assert_eq!(port.aperture(time), (4, 4));
    request(&mut port, family::APERTURE_TARGET, 99, &mut time).unwrap();
    time += 100 * MS;
    assert_eq!(port.aperture(time), (18, 18));
}

#[test]
fn state_request_echoes_and_holds_ready_low_for_one_operation() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    port.take_logs();
    assert_eq!(
        request(&mut port, family::STATE_REQUEST, 1, &mut time).unwrap(),
        1
    );
    port.tick(time, pins());
    assert!(!port.ready_high());
    time = port.next_event_tick(time, pins()).unwrap();
    port.tick(time, pins());
    assert!(port.ready_high());
    // Leave the echo queued, then restore it into a fresh lens.
    exchange(
        &mut port,
        Packet::encode(2, family::STATE_REQUEST, false).0,
        &mut time,
    )
    .unwrap();
    let saved = port.checkpoint().unwrap();
    let mut restored = Port::with_timing(
        Spec::preset("xf18-55").unwrap(),
        timing(),
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    restored.restore_checkpoint(&saved).unwrap();
    assert_eq!(restored.save(), port.save());
}

#[test]
fn every_family_answers_and_unknown_families_refuse_or_log_in_discovery() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    port.take_logs();
    assert_eq!(request(&mut port, 0xa8, 3, &mut time).unwrap(), 3);
    assert_eq!(request(&mut port, 0x10, 0, &mut time).unwrap(), 0);
    assert_eq!(
        request(&mut port, family::DETAIL_STATUS, 0, &mut time).unwrap(),
        0x14
    );
    assert_eq!(
        request(&mut port, family::FOCUS_RING, 0, &mut time).unwrap(),
        0xffff
    );
    assert!(request(&mut port, 0x177, 5, &mut time).is_err());
    let mut discovery = started(&mut 0);
    let mut time = 22 * MS;
    discovery.set_discovery(true);
    assert_eq!(request(&mut discovery, 0x177, 5, &mut time).unwrap(), 0);
    assert_eq!(request(&mut discovery, 0x177, 6, &mut time).unwrap(), 0);
    let logs = discovery.take_logs();
    assert_eq!(
        logs.iter()
            .filter(|line| line.contains("discovery"))
            .count(),
        1
    );
}

#[test]
fn malformed_frames_resynchronize() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    assert_eq!(
        bytes(&mut port, &0xdeadbeefu32.to_be_bytes(), &mut time),
        [0; 4]
    );
    assert_eq!(
        request(&mut port, family::STATUS, 0, &mut time).unwrap(),
        0x04c0
    );
    assert!(
        port.take_logs()
            .iter()
            .any(|line| line.contains("invalid header"))
    );
}

#[test]
fn checkpoints_restore_link_motion_and_power_exactly() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    request(&mut port, family::FOCUS_TARGET, 3000, &mut time).unwrap();
    bytes(
        &mut port,
        &Packet::encode(0, family::FEEDBACK, false).bytes()[..2],
        &mut time,
    );
    let saved = port.checkpoint().unwrap();
    port.validate_checkpoint(&saved).unwrap();
    let json = port.save();
    let mut copy = lens();
    copy.restore_checkpoint(&saved).unwrap();
    assert_eq!(copy.save(), json);
    let rest = &Packet::encode(0, family::FEEDBACK, false).bytes()[2..];
    let mut ta = time;
    let mut tb = time;
    assert_eq!(
        transfer(&mut port, rest, &mut ta).unwrap(),
        transfer(&mut copy, rest, &mut tb).unwrap()
    );
    assert_eq!(port.save(), copy.save());
    let other = Port::with_timing(
        Spec::preset("prime").unwrap(),
        timing(),
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    assert!(other.validate_checkpoint(&saved).is_err());
    let mut json_copy = lens();
    json_copy.restore(&json).unwrap();
    assert_eq!(json_copy.save(), json);
    let token = (1u64 << 32) | json["state"]["link"]["frames"].as_u64().unwrap();
    port.validate_pending(&saved, token, frame(0)).unwrap();
    assert!(port.validate_pending(&saved, token + 1, frame(0)).is_err());
}

#[test]
fn identification_satisfies_the_x_t5_startup_checks() {
    for name in ["xf18-55", "prime", "xf23"] {
        let record = Spec::preset(name).unwrap().identification;
        assert!(record[8..16].iter().any(|byte| *byte != 0xff));
        assert_eq!(record[9], b'L');
        assert!(b"PSZ".contains(&record[0x0a]));
        assert!(b"GNS".contains(&record[0x0b]));
        assert!(b"AFW".contains(&record[0x0c]));
        assert_eq!((record[0x62], record[0x63]), (1, 0));
        assert_ne!(record[0x65] & 2, 0);
        assert_eq!(record[0x64] & 0x30, 0);
    }
}

#[test]
fn family_0x96_starts_the_extended_record_bulk_read() {
    let mut port = lens();
    let mut time = 0;
    powered(&port, &mut time);
    let extended = Packet::encode(0, family::EXTENDED_IDENTIFICATION, false).0;
    exchange(&mut port, extended, &mut time).unwrap();
    assert_eq!(exchange(&mut port, 0, &mut time).unwrap(), extended);
    let spec = Spec::preset("xf18-55").unwrap();
    for (input, header) in [([0xff, 0xff], [0, 0]), ([0xff, 0x00], [0xff, 0xff])] {
        let mut request = input.to_vec();
        request.extend([0; 128]);
        request.push(0x5a);
        let reply = bytes(&mut port, &request, &mut time);
        assert_eq!(&reply[..2], &header);
        assert_eq!(&reply[2..130], spec.extended.as_ref().unwrap().as_slice());
    }
    assert_eq!((port.identification_reads(), port.extended_reads()), (0, 1));
}

#[test]
fn catalog_6_serves_its_blocks_in_the_requested_order_with_the_marker() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    let spec = Spec::preset("xf18-55").unwrap();
    let query = Packet::encode(6, family::READ_CATALOG, false).0;
    exchange(&mut port, query, &mut time).unwrap();
    let reply = exchange(&mut port, 0, &mut time).unwrap();
    assert_eq!(Packet(reply).payload(), 43);
    let mut headers = vec![];
    let mut blocks = vec![];
    for request in (1u16..43).chain([0xffff, 0xff00]) {
        let mut request_bytes = request.to_be_bytes().to_vec();
        request_bytes.extend(vec![0; CATALOG_BLOCK_BYTES]);
        request_bytes.push(0x5a);
        let out = bytes(&mut port, &request_bytes, &mut time);
        headers.push(u16::from_be_bytes([out[0], out[1]]));
        blocks.push(out[2..CATALOG_BLOCK_BYTES + 2].to_vec());
    }
    assert_eq!(headers, (0u16..43).chain([0xffff]).collect::<Vec<_>>());
    assert_eq!((blocks[39][0x47], blocks[39][0x48]), (0x55, 0xaa));
    assert!(blocks[39][0x4a..].starts_with(b"XF18-55mmF2.8-4 R LM OIS\0"));
    assert_eq!(port.catalog_reads(), 1);
    assert_eq!(&blocks[0], &spec.catalogs[0].data[..CATALOG_BLOCK_BYTES]);
}

fn configuration(spec: &Spec) -> impl Fn(u32) -> u8 + '_ {
    let catalog = &spec.catalogs[0];
    let lens_blocks = catalog.word() as u32 - 4;
    move |config: u32| {
        let at = if config >= 0x722000 {
            config - 0x722000
        } else {
            lens_blocks * CATALOG_BLOCK_BYTES as u32 + config - 0x720000
        };
        let block = at as usize / CATALOG_BLOCK_BYTES;
        let offset = at as usize % CATALOG_BLOCK_BYTES;
        assert!(block < catalog.word() as usize);
        catalog.data[block * CATALOG_BLOCK_BYTES + offset]
    }
}
fn u16_at(read: &impl Fn(u32) -> u8, config: u32) -> u16 {
    u16::from_le_bytes([read(config), read(config + 1)])
}

#[test]
fn the_lens_data_carries_identity_names_and_serial_where_the_body_reads_them() {
    let spec = Spec::preset("xf23").unwrap();
    let record = &spec.identification;
    let read = configuration(&spec);
    let bytes = |from: u32, n: u32| (from..from + n).map(&read).collect::<Vec<u8>>();
    assert_eq!(bytes(0x720000, 8), record[0x10..0x18]);
    assert_eq!(bytes(0x720014, 10), record[0x50..0x5a]);
    assert_eq!(bytes(0x720038, 12), b"FUJIFILM\0\0\0\0");
    assert_eq!(bytes(0x72004a, 16), b"XF23mmF2.8 R WR\0");
    assert_eq!(read(0x720009), 0);
}

#[test]
fn the_lens_data_gives_the_x_t5_focal_length_and_f_number_tables() {
    let spec = Spec::preset("xf23").unwrap();
    let read = configuration(&spec);
    assert_eq!((read(0x720f80), read(0x720f82)), (1, 16));
    assert_eq!(u16_at(&read, 0x722134), 230);
    assert_eq!(u16_at(&read, 0x7221fd), 230);
    assert_eq!((read(0x7222c8), read(0x72232d)), (0, 15));
    let f = |z: u32, c: u32| u16_at(&read, 0x722530 + 2 * read(0x734600 + 31 * z + c) as u32);
    assert_eq!(f(0, 0), 280);
    assert_eq!(f(0, 15), 1600);
    assert_eq!(read(0x734600 + 16), 0xff);
    assert_eq!(u16_at(&read, 0x732400) as i16, 3000);
    assert_eq!(u16_at(&read, 0x732400 + 2 * 15) as i16, 8000);

    let spec = Spec::preset("xf18-55").unwrap();
    let read = configuration(&spec);
    assert_eq!((read(0x720f80), read(0x720f82)), (8, 19));
    assert_eq!(u16_at(&read, 0x722134), 180);
    assert_eq!(u16_at(&read, 0x722134 + 2 * 7), 550);
    let f = |z: u32, c: u32| u16_at(&read, 0x722530 + 2 * read(0x734600 + 31 * z + c) as u32);
    assert_eq!(f(0, read(0x7222c8) as u32), 280);
    assert_eq!(f(7, read(0x7222c8 + 7) as u32), 400);
    assert_eq!(f(7, read(0x72232d + 7) as u32), 2200);
}

#[test]
fn the_lens_data_focus_tables_rise_from_infinity_inside_the_travel() {
    let spec = Spec::preset("xf23").unwrap();
    let read = configuration(&spec);
    let infinity = u16_at(&read, 0x720317);
    let offsets: Vec<u16> = [0x7203e0, 0x7204a9, 0x720572, 0x72063b, 0x720704, 0x7207cd]
        .iter()
        .map(|table| u16_at(&read, *table))
        .collect();
    assert!(
        offsets.windows(2).all(|pair| pair[0] <= pair[1]),
        "{offsets:?}"
    );
    assert!(infinity > spec.motion.focus.min as u16);
    assert!(infinity + offsets[5] < spec.motion.focus.max as u16);
    let travel = (spec.motion.focus.max - spec.motion.focus.min) as u16;
    assert!(offsets[2] > travel * 3 / 4, "{offsets:?}");
    for margin in [0x720cd2, 0x720d9b, 0x720b40, 0x720c09] {
        let margin = u16_at(&read, margin);
        assert!(margin > 0 && infinity - margin >= spec.motion.focus.min as u16);
    }
    for table in [0x721674, 0x721a84, 0x7215a6, 0x7215a8] {
        assert!(u16_at(&read, table) > 0);
    }
    assert_eq!(read(0x721213), read(0x720f80));
    assert_eq!(u16_at(&read, 0x720a6b), spec.motion.focus.min as u16);
    assert_eq!(u16_at(&read, 0x7209a2), spec.motion.focus.max as u16);
    assert_eq!(u16_at(&read, 0x720243), 0);
}

#[test]
fn the_lens_data_focus_sensitivity_makes_a_depth_of_focus_a_short_distance() {
    let spec = Spec::preset("xf18-55").unwrap();
    let read = configuration(&spec);
    assert_eq!(u16_at(&read, 0x722640), 1000);
    assert_eq!(u16_at(&read, 0x722643), 180);
    for index in 0..11 {
        assert_eq!(u16_at(&read, 0x731b00 + 2 * index), 34);
        assert_eq!(u16_at(&read, 0x731b00 + 22 * 7 + 2 * index), 363);
    }
    assert_eq!(
        1848 / (u32::from(u16_at(&read, 0x722640)) * u32::from(u16_at(&read, 0x731b00)) / 1000),
        54
    );
}

#[test]
fn every_preset_keeps_the_range_limit_table_clear_of_the_0x720989_table() {
    for name in ["xf18-55", "prime", "xf23"] {
        let spec = Spec::preset(name).unwrap();
        let read = configuration(&spec);
        let steps = u32::from(read(0x720f80));
        assert!((1..=12).contains(&steps), "{name}");
        assert_eq!(
            u16_at(&read, 0x7209a2 + 2 * (steps - 1)),
            spec.motion.focus.max as u16,
            "{name}"
        );
    }
}

#[test]
fn every_preset_catalog_fits_the_x_t5_lens_data_window() {
    for name in ["xf18-55", "prime", "xf23"] {
        let spec = Spec::preset(name).unwrap();
        let catalog = &spec.catalogs[0];
        let blocks = catalog.word() as u32;
        assert!(0x722000 + (blocks - 4) * CATALOG_BLOCK_BYTES as u32 <= 0x735d00);
        let marker = (blocks - 4) as usize * CATALOG_BLOCK_BYTES;
        assert_eq!(
            (catalog.data[marker + 0x47], catalog.data[marker + 0x48]),
            (0x55, 0xaa)
        );
    }
}

fn position_at_aperture(
    read: &impl Fn(u32) -> u8,
    zoom: u32,
    position: i32,
    from: u32,
    to: u32,
) -> i32 {
    let s8 = |at: u32| i32::from(read(at) as i8);
    let infinity = i32::from(u16_at(read, 0x720317 + 2 * zoom) as i16);
    let grid: Vec<i32> = std::iter::once(infinity * 10)
        .chain(
            (0..6).map(|k| (infinity + i32::from(u16_at(read, 0x72c000 + 12 * zoom + 2 * k))) * 10),
        )
        .collect();
    let curve = |code: u32| -> Vec<i32> {
        let scale = s8(0x72270c);
        let mut out: Vec<i32> = (0..7u32)
            .map(|j| {
                grid[j as usize]
                    + (0..code.min(9))
                        .map(|i| s8(0x72c4b0 + 63 * zoom + 9 * j + i) * scale)
                        .sum::<i32>()
            })
            .collect();
        if code >= 10 {
            for k in 0..4u32 {
                out[2 * k as usize] += (10..=code)
                    .map(|i| s8(0x72dd42 + 84 * zoom + 21 * k + i) * scale)
                    .sum::<i32>();
            }
            for j in [1usize, 3, 5] {
                let (g0, g1, g2) = (grid[j - 1], grid[j], grid[j + 1]);
                let rise = i64::from(out[j + 1] - out[j - 1]) * i64::from(g1 - g0);
                out[j] = out[j - 1]
                    + if g0 == g2 {
                        rise
                    } else {
                        rise / i64::from(g2 - g0)
                    } as i32;
            }
        }
        out
    };
    let (source, target) = (curve(from), curve(to));
    let segment = (1..6).find(|&k| position * 10 < source[k]).unwrap_or(6);
    let (s0, s1) = (source[segment - 1], source[segment]);
    let tenths = if s0 == s1 {
        target[segment]
    } else {
        target[segment - 1]
            + (i64::from(position * 10 - s0) * i64::from(target[segment] - target[segment - 1])
                / i64::from(s1 - s0)) as i32
    };
    (tenths + if tenths < 0 { -5 } else { 5 }) / 10
}

#[test]
fn a_focus_position_is_the_same_at_every_aperture() {
    for name in ["xf18-55", "prime", "xf23"] {
        let spec = Spec::preset(name).unwrap();
        let read = configuration(&spec);
        let steps = u32::from(read(0x720f80));
        for zoom in [0, steps - 1] {
            let offsets: Vec<u16> = (0..6)
                .map(|k| u16_at(&read, 0x72c000 + 12 * zoom + 2 * k))
                .collect();
            assert!(
                offsets[0] > 0 && offsets.windows(2).all(|pair| pair[0] < pair[1]),
                "{name} {offsets:?}"
            );
            for position in [
                spec.motion.focus.min,
                spec.motion.focus.min + 200,
                (spec.motion.focus.min + spec.motion.focus.max) / 2,
                spec.motion.focus.max,
            ] {
                for (from, to) in [(0, 5), (0, 18), (12, 0)] {
                    assert_eq!(
                        position_at_aperture(&read, zoom, i32::from(position), from, to),
                        i32::from(position),
                        "{name} z{zoom}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_blur_circle_of_the_whole_travel_follows_the_lens_geometry() {
    let spec = Spec::preset("xf18-55").unwrap();
    assert_eq!(spec.defocus_circle_um(), Some(483));
    for name in ["prime", "xf23", "xf16-80"] {
        assert!(
            Spec::preset(name).unwrap().defocus_circle_um().unwrap() > 0,
            "{name}"
        );
    }
}

#[test]
fn catalog_lenses_load_and_invented_records_match_the_generator() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog/parts");
    let mut seen = 0;
    for entry in std::fs::read_dir(&root).unwrap() {
        let directory = entry.unwrap().path();
        let file = directory.join("part.json");
        if !file.exists() {
            continue;
        }
        let document: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        if document
            .pointer("/model/interface/kind")
            .and_then(serde_json::Value::as_str)
            != Some("x-mount-lens")
        {
            continue;
        }
        let description = description_from_document(document).unwrap();
        if let Some(preset) = [
            "xf18-55-lens",
            "xf16-80-lens",
            "xf35mmf2-r-wr-lens",
            "xf23mmf2.8-r-wr-lens",
        ]
        .into_iter()
        .find(|preset| *preset == description.id)
        {
            assert_eq!(description, Description::preset(preset).unwrap());
        }
        if description.id != "xf18-55-lens"
            && description.id != "xf16-80-lens"
            && description.id != "xf35mmf2-r-wr-lens"
            && description.id != "xf23mmf2.8-r-wr-lens"
            && description.id != "xf23mmf1.4-r-lens"
            && description.id != "xf50mmf1.0-r-wr-lens"
        {
            continue;
        }
        seen += 1;
        let loaded = Spec::load(&directory).unwrap();
        if description.source == Source::Invented {
            let (identification, extended, catalogs) = records::generate(
                description.identity.as_ref().unwrap(),
                &description.optics,
                &description.motion,
                &description.id,
                &description.name,
            )
            .unwrap();
            assert_eq!(loaded.identification, identification);
            assert_eq!(loaded.extended, extended);
            assert_eq!(loaded.catalogs, catalogs);
            for (name, bytes) in [
                (
                    &description.records.identification,
                    identification.as_slice(),
                ),
                (
                    description.records.extended.as_ref().unwrap(),
                    extended.as_deref().unwrap(),
                ),
            ] {
                let stored = std::fs::read(directory.join(name)).unwrap();
                assert_eq!(
                    zstd::decode_all(stored.as_slice()).unwrap().as_slice(),
                    bytes
                );
            }
            for (file, catalog) in description.records.catalogs.iter().zip(&catalogs) {
                let stored = std::fs::read(directory.join(&file.data)).unwrap();
                assert_eq!(
                    zstd::decode_all(stored.as_slice()).unwrap().as_slice(),
                    catalog.data
                );
            }
        }
    }
    assert_eq!(seen, 6);
}

fn synthetic_page(seed: u8) -> Vec<u8> {
    (0..IDENTIFICATION_BYTES)
        .map(|i| seed.wrapping_add((i as u8).wrapping_mul(7)).wrapping_add(3))
        .collect()
}
fn body_page_request(block: u16, page: &[u8], corrupt_checksum: bool) -> Vec<u8> {
    assert_eq!(page.len(), IDENTIFICATION_BYTES);
    let mut request = block.to_be_bytes().to_vec();
    request.extend_from_slice(page);
    let mut checksum = request
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    if corrupt_checksum {
        checksum = checksum.wrapping_add(1);
    }
    request.push(checksum);
    request
}
/// Observed body transmit side of the closing transfer: the same page
/// resent under `0xffff`, with the wrapping sum over header and page.
/// (`0xff00` is the lens header for this transfer, not a body header.)
fn body_closing_request(page: &[u8]) -> Vec<u8> {
    body_page_request(0xffff, page, false)
}
fn body_write_reply(port: &mut Port, time: &mut u64) -> u16 {
    let request = Packet::encode(0, family::BODY_IDENTIFICATION, false).0;
    exchange(port, request, time).unwrap();
    let reply = exchange(port, 0, time).unwrap();
    assert_eq!(Packet(reply).family(), family::BODY_IDENTIFICATION);
    Packet(reply).payload()
}
/// Inferred lens receive side for a write transfer: its header, then
/// zeroes with the `0x5a` dummy in place of a checksum.
fn expected_body_write_reply(header: u16) -> Vec<u8> {
    let mut reply = header.to_be_bytes().to_vec();
    reply.resize(IDENTIFICATION_BYTES + 2, 0);
    reply.push(0x5a);
    reply
}
fn finish_body_write(port: &mut Port, time: &mut u64, page: &[u8]) {
    assert_eq!(
        bytes(port, &body_closing_request(page), time),
        expected_body_write_reply(0xff00)
    );
    assert_eq!(
        port.save()["state"]["link"]["phase"],
        serde_json::json!({"kind": "header"})
    );
}

#[test]
fn body_identification_write_stores_the_page_and_returns_to_the_header_phase() {
    let mut port = started(&mut 0);
    let mut time = 22 * MS;
    let page = synthetic_page(0x40);
    assert_eq!(body_write_reply(&mut port, &mut time), 0);
    assert_eq!(
        port.save()["state"]["link"]["phase"],
        serde_json::json!({"kind": "bulk-write", "next": 0xffff, "stored": false})
    );
    let page_request = body_page_request(0, &page, false);
    let first = bytes(&mut port, &page_request[..37], &mut time);
    let saved = port.checkpoint().unwrap();
    let mut restored = lens();
    restored.restore_checkpoint(&saved).unwrap();
    let mut other_time = time;
    let suffix = bytes(&mut port, &page_request[37..], &mut time);
    assert_eq!(
        bytes(&mut restored, &page_request[37..], &mut other_time),
        suffix
    );
    assert_eq!(restored.save(), port.save());
    let mut reply = first;
    reply.extend(suffix);
    assert_eq!(reply, expected_body_write_reply(0xffff));
    assert_eq!(port.body_identification(), Some(page.clone()));
    assert_eq!(port.body_identification_writes(), 0);
    assert_eq!(
        port.save()["state"]["link"]["phase"],
        serde_json::json!({"kind": "bulk-write", "next": 0xff00, "stored": true})
    );
    let before = port.save();
    for bad in [
        {
            let mut value = before.clone();
            value["state"]["link"]["phase"]["next"] = serde_json::json!(0);
            value
        },
        {
            let mut value = before.clone();
            value["state"]["link"]["body_identification"] = serde_json::json!([1, 2]);
            value
        },
    ] {
        assert!(port.restore(&bad).is_err());
        assert_eq!(port.save(), before);
    }
    finish_body_write(&mut port, &mut time, &page);
    assert_eq!(port.body_identification_writes(), 1);
    assert_eq!(port.body_identification(), Some(page));
    assert_eq!(
        request(&mut port, family::STATUS, 0, &mut time).unwrap(),
        0x04c0
    );
    // An identification read still follows the write.
    let identification = Packet::encode(0, family::IDENTIFICATION, false).0;
    exchange(&mut port, identification, &mut time).unwrap();
    assert_eq!(exchange(&mut port, 0, &mut time).unwrap(), identification);
    let mut read = vec![0xff, 0xff];
    read.extend([0; IDENTIFICATION_BYTES]);
    read.push(0x5a);
    let spec = Spec::preset("xf18-55").unwrap();
    let out = bytes(&mut port, &read, &mut time);
    assert_eq!(&out[..2], &[0, 0]);
    assert_eq!(&out[2..130], spec.identification.as_slice());
    let mut finish = vec![0xff, 0x00];
    finish.extend([0; IDENTIFICATION_BYTES]);
    finish.push(0x5a);
    bytes(&mut port, &finish, &mut time);
    assert_eq!(port.identification_reads(), 1);
}

#[test]
fn malformed_body_identification_writes_are_refused_but_the_session_closes() {
    for (block, corrupt) in [(0, true), (1, false)] {
        let mut port = started(&mut 0);
        let mut time = 22 * MS;
        port.take_logs();
        let page = synthetic_page(0x11);
        assert_eq!(body_write_reply(&mut port, &mut time), 0);
        assert_eq!(
            bytes(
                &mut port,
                &body_page_request(block, &page, corrupt),
                &mut time
            ),
            expected_body_write_reply(0xffff)
        );
        assert!(
            port.take_logs()
                .iter()
                .any(|line| line.contains("body identification page refused")),
            "block {block} corrupt {corrupt}"
        );
        finish_body_write(&mut port, &mut time, &page);
        assert_eq!(port.body_identification(), None);
        assert_eq!(port.body_identification_writes(), 0);
        assert_eq!(
            request(&mut port, family::STATUS, 0, &mut time).unwrap(),
            0x04c0
        );
    }
}

#[test]
fn body_identification_reply_keeps_the_declared_payload_and_undeclared_refuses() {
    let page = synthetic_page(0x22);
    let mut spec = Spec::preset("xf18-55").unwrap();
    for reply in &mut spec.link.replies {
        if reply.family == family::BODY_IDENTIFICATION {
            reply.payload = 0x1234;
        }
    }
    let port =
        Port::with_timing(spec.clone(), timing(), ApertureStateLayout::DriveField, TPS).unwrap();
    let mut time = 0;
    let mut port = started_with(port, &mut time);
    time = 22 * MS;
    assert_eq!(body_write_reply(&mut port, &mut time), 0x1234);
    assert_eq!(
        bytes(&mut port, &body_page_request(0, &page, false), &mut time),
        expected_body_write_reply(0xffff)
    );
    finish_body_write(&mut port, &mut time, &page);
    assert_eq!(port.body_identification_writes(), 1);

    let mut undeclared = spec;
    undeclared
        .link
        .replies
        .retain(|reply| reply.family != family::BODY_IDENTIFICATION);
    let port = Port::with_timing(
        undeclared.clone(),
        timing(),
        ApertureStateLayout::DriveField,
        TPS,
    )
    .unwrap();
    let mut time = 0;
    let mut port = started_with(port, &mut time);
    time = 22 * MS;
    assert!(request(&mut port, family::BODY_IDENTIFICATION, 0, &mut time).is_err());

    let discovery =
        Port::with_timing(undeclared, timing(), ApertureStateLayout::DriveField, TPS).unwrap();
    discovery.set_discovery(true);
    let mut time = 0;
    let mut discovery = started_with(discovery, &mut time);
    time = 22 * MS;
    assert_eq!(body_write_reply(&mut discovery, &mut time), 0);
    assert_eq!(
        bytes(
            &mut discovery,
            &body_page_request(0, &page, false),
            &mut time
        ),
        expected_body_write_reply(0xffff)
    );
    finish_body_write(&mut discovery, &mut time, &page);
    assert_eq!(discovery.body_identification_writes(), 1);
}

#[test]
fn a_captured_lens_without_an_extended_record_refuses_family_96() {
    let directory =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog/parts/xf23mmf1.4-r-lens");
    let spec = Spec::load(&directory).unwrap();
    assert_eq!(spec.id, "xf23mmf1.4-r-lens");
    assert!(spec.extended.is_none());
    let mut port = Port::with_timing(spec, timing(), ApertureStateLayout::DriveField, TPS).unwrap();
    let mut time = 0;
    powered(&port, &mut time);
    assert!(request(&mut port, family::EXTENDED_IDENTIFICATION, 0, &mut time).is_err());
}
