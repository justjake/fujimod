use super::*;
use crate::spi::FixedPin;

fn peer(header: [u8; 2]) -> Stabilizer {
    let mut retained = vec![0xa7; BANK_BYTES];
    retained[..2].copy_from_slice(&header);
    Stabilizer::new(&[0x39; BANK_BYTES], &retained, Timing::nominal()).unwrap()
}

fn word(peer: &mut dyn Input, tx: u32, start: u64) -> Result<u32, String> {
    let mut rx = [0; 4];
    for (i, byte) in tx.to_be_bytes().into_iter().enumerate() {
        rx[i] = peer.exchange(8, u16::from(byte), start + 288 * i as u64)? as u8;
    }
    Ok(u32::from_be_bytes(rx))
}

#[test]
fn version_depends_on_bank_and_worker_deadline() {
    for header in [[1, 0x20], [0x12, 0xa4]] {
        let mut input = peer(header);
        assert_eq!(word(&mut input, 0x514, 1000).unwrap(), 0);
        assert_eq!(word(&mut input, 0x08108022, 3500).unwrap(), 0x08108536);
        assert_eq!(word(&mut input, 0x08108022, 6000).unwrap(), 0x08008526);
        let version = u32::from(u16::from_be_bytes(header)) << 16;
        assert_eq!(
            word(&mut input, 0, 8500).unwrap(),
            checked_word(version | VERSION)
        );
    }
    let mut low = FixedPin(false);
    assert_eq!(word(&mut low, 0x514, 1000).unwrap(), 0);
    assert_eq!(word(&mut low, 0x08108022, 3500).unwrap(), 0);
    let mut delayed = peer([1, 0x20]);
    delayed.timing.worker = None;
    word(&mut delayed, 0x514, 1000).unwrap();
    for i in 1..6 {
        assert_eq!(
            word(&mut delayed, 0x08108022, 1000 + 2500 * i).unwrap(),
            0x08108536
        );
    }
}

#[test]
fn finite_requests_and_frame_errors() {
    for (tx, error) in [(0x515, 0x08018032), (0x516, 0x08028014)] {
        let mut input = peer([1, 0x20]);
        word(&mut input, tx, 1000).unwrap();
        for (tick, armed) in [(1864, error), (6863, error), (6864, 0xc33ca55a)] {
            assert_eq!(
                input.armed_word(input.phase_at(tick).unwrap()).unwrap(),
                armed
            );
        }
        assert!(input.exchange(8, 0, 8000).is_err());
    }
    for fields in [0xd8020600, 0xd8040600, 0xd0030600, 0x00103000, 0x00200000] {
        assert!(
            word(&mut peer([1, 0]), checked_word(fields), 1000)
                .unwrap_err()
                .contains("unqualified ordinary request")
        );
    }
    let mut input = peer([1, 0]);
    assert!(input.exchange(16, 0, 100).is_err());
    assert!(input.exchange(8, 256, 100).is_err());
    input.exchange(8, 0, 100).unwrap();
    assert!(input.exchange(8, 0, 100).is_err());
    assert_eq!(input.state.position, 1);
}

fn frame(index: u16, fill: u8) -> Vec<u8> {
    let mut bytes = vec![fill; FRAME];
    bytes[..2].copy_from_slice(&index.to_be_bytes());
    bytes[FRAME - 1] = bytes[..FRAME - 1]
        .iter()
        .fold(0u8, |s, b| s.wrapping_add(*b));
    bytes
}

#[test]
fn numbered_upload_checks_data_indices_and_checksum_before_next_arm() {
    let spec = Spec::decode(0xd8030600).unwrap();
    let mut upload = Receiver::new(spec);
    let push = |r: &mut Receiver, bytes: Vec<u8>| {
        let mut header = [0; 2];
        for (pos, byte) in bytes.into_iter().enumerate() {
            let rx = r.byte(pos, byte);
            if pos < 2 {
                header[pos] = rx;
            }
        }
        (u16::from_be_bytes(header), r.finish())
    };
    assert_eq!(push(&mut upload, frame(0, 0x89)), (1, Disposition::More));
    assert_eq!(push(&mut upload, frame(0, 0x77)), (2, Disposition::More));
    assert_eq!(&upload.ram()[..PAGE], &[0x77; PAGE]);
    assert_eq!(
        push(&mut upload, frame(2, 0x3b)),
        (0xffff, Disposition::More)
    );
    assert_eq!(
        push(&mut upload, frame(0xffff, 0)),
        (0xff00, Disposition::Complete)
    );
    assert_eq!(upload.copies, [0, 0, 2]);
    assert_eq!(&upload.ram()[PAGE..2 * PAGE], &[0; PAGE]);
    assert_eq!(&upload.ram()[2 * PAGE..], &[0x3b; PAGE]);
    for (mut bytes, expected) in [
        (frame(0, 0x9e), Disposition::BadChecksum),
        (frame(1, 0x9e), Disposition::UnexpectedIndex),
    ] {
        if expected == Disposition::BadChecksum {
            bytes[FRAME - 1] ^= 1;
        }
        let mut fresh = Receiver::new(spec);
        assert_eq!(push(&mut fresh, bytes), (1, expected));
        assert!(fresh.copies.is_empty());
        assert!(fresh.ram().iter().all(|v| *v == 0));
    }
}

#[test]
fn typed_restore_preserves_partial_words_pages_and_idle_worker() {
    let mut input = peer([1, 0x20]);
    let mut restored = peer([1, 0x20]);
    input.exchange(8, 0, 1).unwrap();
    let saved = input.checkpoint().unwrap();
    restored.restore_checkpoint(&saved).unwrap();
    assert!(peer([2, 0x20]).validate_checkpoint(&saved).is_err());
    assert!(FixedPin(false).validate_checkpoint(&saved).is_err());
    for (tick, b) in [(2, 0), (3, 5), (4, 0x14)] {
        assert_eq!(restored.exchange(8, b, tick), input.exchange(8, b, tick));
    }
    assert_eq!(input.checkpoint(), restored.checkpoint());
    input.state.phase = Phase::Bulk {
        bank: Bank::Retained,
        index: 0,
    };
    for tick in 5..68 {
        input.exchange(8, 0, tick).unwrap();
    }
    restored
        .restore_checkpoint(&input.checkpoint().unwrap())
        .unwrap();
    for tick in 68..5 + FRAME as u64 {
        assert_eq!(
            restored.exchange(8, 0, tick).unwrap(),
            input.exchange(8, 0, tick).unwrap()
        );
    }
    input.state.phase = Phase::ReceivingUpload;
    input.state.upload = Some(Receiver::new(Spec::decode(0xd8030600).unwrap()));
    let tx = frame(0, 0x56);
    for (n, &b) in tx[..FRAME - 1].iter().enumerate() {
        input.exchange(8, b.into(), 10000 + n as u64).unwrap();
    }
    assert_eq!(input.next_deadline(), None);
    input.advance(50000);
    assert!(input.state.upload.as_ref().unwrap().copies.is_empty());
    restored
        .restore_checkpoint(&input.checkpoint().unwrap())
        .unwrap();
    for ep in [&mut input, &mut restored] {
        ep.exchange(8, tx[FRAME - 1].into(), 50100).unwrap();
        assert_eq!(ep.next_deadline(), Some(51600));
    }
    restored
        .restore_checkpoint(&input.checkpoint().unwrap())
        .unwrap();
    for ep in [&mut input, &mut restored] {
        ep.advance(51599);
        assert!(ep.state.upload.as_ref().unwrap().copies.is_empty());
        ep.advance(51600);
        ep.advance(52000);
        assert_eq!(ep.state.upload.as_ref().unwrap().copies, [0]);
        assert_eq!(ep.next_deadline(), None);
    }
    assert_eq!(input.checkpoint(), restored.checkpoint());
    input.state.position = FRAME;
    assert!(
        restored
            .restore_checkpoint(&input.checkpoint().unwrap())
            .is_err()
    );
    assert_eq!(restored.state.position, 0);
}

#[test]
fn bank_selector_and_requested_page_determine_the_next_full_duplex_frame() {
    let packaged: Vec<u8> = (0..BANK_BYTES).map(|i| 0x18 + (i / PAGE) as u8).collect();
    let retained: Vec<u8> = (0..BANK_BYTES).map(|i| 0xa0 + (i / PAGE) as u8).collect();
    for (selector, descriptor, request, first_data, next_data) in [
        (4, 0xd8083004, 3u16, 0xa0, 0xa3),
        (8, 0xd8083004, 7, 0x18, 0x1f),
        (1, 0xd810300c, 9, 0x18, 0xa1),
    ] {
        let mut port = Stabilizer::new(&packaged, &retained, Timing::nominal()).unwrap();
        assert_eq!(
            word(&mut port, checked_word((selector << 16) | BANK_TYPE), 1000).unwrap(),
            0
        );
        assert_eq!(word(&mut port, 0x08108022, 3500).unwrap(), 0x0810b028);
        assert_eq!(word(&mut port, 0x08108022, 6000).unwrap(), 0x0800b018);
        assert_eq!(word(&mut port, 0, 8500).unwrap(), descriptor);
        assert_eq!(word(&mut port, 0x0800b018, 11000).unwrap(), 0x08008012);
        let mut tick = 15000;
        let mut clock_page = |port: &mut Stabilizer, index: u16| -> Result<Vec<u8>, String> {
            let mut rx = Vec::with_capacity(FRAME);
            for tx in frame(index, 0) {
                rx.push(port.exchange(8, tx.into(), tick)? as u8);
                tick += 288;
            }
            tick += 2000;
            Ok(rx)
        };
        for (requested, expected_index, expected_data) in [
            (request, 0, first_data),
            (request, request, next_data),
            (0xffff, request, next_data),
        ] {
            let rx = clock_page(&mut port, requested).unwrap();
            assert_eq!(&rx[..2], &expected_index.to_be_bytes());
            assert!(rx[2..2 + PAGE].iter().all(|b| *b == expected_data));
            assert_eq!(
                rx[FRAME - 1],
                rx[..FRAME - 1].iter().fold(0u8, |s, b| s.wrapping_add(*b))
            );
        }
        assert!(
            clock_page(&mut port, 0x0100)
                .unwrap_err()
                .contains("outside qualified bank")
        );
    }
}

#[test]
fn secondary_request_waits_for_its_own_completed_result() {
    let mut input = peer([1, 0x20]);
    assert_eq!(input.pending_secondary_read(), None);
    assert!(input.complete_secondary_read(0, 1, 0).is_err());
    word(&mut input, 0x008b4690, 1000).unwrap();
    let first = input.pending_secondary_read().unwrap();
    assert_eq!(first, 1864);
    assert!(input.complete_secondary_read(first, 1800, 3).is_err());
    for tick in [3500, 6000, 14000] {
        assert_eq!(word(&mut input, 0x08108022, tick).unwrap(), 0x0810c684);
    }
    let snapshot = input.checkpoint().unwrap();
    let mut other = peer([1, 0x20]);
    other.restore_checkpoint(&snapshot).unwrap();
    assert_eq!(other.pending_secondary_read(), Some(first));
    assert!(input.complete_secondary_read(first + 1, 15000, 3).is_err());
    assert!(input.complete_secondary_read(first, 14599, 3).is_err());
    input.complete_secondary_read(first, 15000, 0x5a3c).unwrap();
    assert!(input.complete_secondary_read(first, 15100, 0).is_err());
    assert_eq!(word(&mut input, 0x08108022, 17000).unwrap(), 0x0810c684);
    assert_eq!(word(&mut input, 0x08108022, 20000).unwrap(), 0x0800c6b4);
    assert_eq!(word(&mut input, 0, 23000).unwrap(), 0x5a3c4684);
    word(&mut input, 0x0800c6b4, 26000).unwrap();
    word(&mut input, 0x008b4690, 29000).unwrap();
    assert!(input.complete_secondary_read(first, 30500, 0).is_err());
    assert_eq!(input.pending_secondary_read(), Some(29864));
    assert_eq!(word(&mut other, 0x08108022, 20000).unwrap(), 0x0810c684);
}

#[test]
fn operating_request_and_prior_acknowledgement_are_independent() {
    let mut input = peer([1, 0x20]);
    word(&mut input, 0x00022006, 1000).unwrap();
    assert_eq!(word(&mut input, 0x08108022, 3500).unwrap(), 0x0810a026);
    assert_eq!(word(&mut input, 0x08108022, 6000).unwrap(), 0x0800a016);
    assert_eq!(word(&mut input, 0x00003fc6, 8500).unwrap(), 0x00022006);
    let saved = input.checkpoint().unwrap();
    assert!(word(&mut input, checked_word(ACK | 1 << 24 | 0x3fc0), 11000).is_err());
    input.restore_checkpoint(&saved).unwrap();
    assert_eq!(
        word(&mut input, checked_word(ACK | 1 << 24 | 0x2000), 11000).unwrap(),
        0x0810bfe8
    );
    for fields in [0x00032000, 0x00020a80, 0x008c4680] {
        assert!(word(&mut peer([1, 0x20]), checked_word(fields), 1000).is_err());
    }
}

#[test]
fn formatted_operating_reads_follow_the_selected_worker_value() {
    let mut input = peer([1, 0x20]);
    input.state.operating_readback = operating::Readback {
        initialized: false,
        axes: [0x0981, 0],
        ..Default::default()
    };
    for (word, expected) in [
        (0x00000a6a, 0x00000a6a),
        (0x00000aaa, 0x09810a98),
        (0x00010a8a, 0x00000aaa),
    ] {
        let cmd = Command::parse(word & !63).unwrap();
        assert_eq!(input.armed_word(Phase::Data(cmd)).unwrap(), expected);
    }
}

#[test]
fn paired_secondary_restores_the_pending_job_and_rejects_external_results() {
    let mut input = peer([1, 0x20]);
    input.attach_reset_disabled_secondary();
    word(&mut input, 0x008b4690, 1000).unwrap();
    let id = input.pending_secondary_read().unwrap();
    assert!(input.complete_secondary_read(id, 2000, 4).is_err());
    input.advance(id + 12500);
    let snap = input.checkpoint().unwrap();
    let mut resumed = peer([1, 0x20]);
    assert!(resumed.validate_checkpoint(&snap).is_err());
    resumed.attach_reset_disabled_secondary();
    resumed.restore_checkpoint(&snap).unwrap();
    for port in [&mut input, &mut resumed] {
        port.advance(id + 20000);
        assert_eq!(port.pending_secondary_read(), Some(id));
        assert_eq!(port.next_deadline(), Some(id + 27500));
        port.advance(id + 27500);
        assert_eq!(port.pending_secondary_read(), None);
        assert_eq!(port.state.secondary, Some(0));
        assert_eq!(port.state.completed_at, Some(id + 27500));
        assert_eq!(port.next_deadline(), None);
    }
    assert_eq!(input.checkpoint(), resumed.checkpoint());
}

#[test]
fn shutdown_obeys_original_busy_worker_and_bounded_terminal() {
    let mut p=peer([1,0x20]);p.state.sequence=4;
    assert_eq!(word(&mut p,0x000820d0,1000).unwrap(),0);
    assert!(p.exchange(8,0x0c,1900).unwrap_err().contains("armed"));
    assert_eq!(word(&mut p,0x0c108002,3000).unwrap(),0x0810a0ea);
    assert_eq!(word(&mut p,0x0c108002,6000).unwrap(),0x0800a0da);
    assert_eq!(word(&mut p,0,9000).unwrap(),0x000820d0);
    assert_eq!(word(&mut p,0x0800a0da,12000).unwrap(),0x0c008032);
    let saved=p.checkpoint().unwrap();assert!(p.validate_checkpoint(&saved).is_ok());
    assert!(p.exchange(8,0,15000).unwrap_err().contains("beyond qualified"));
    let mut held=peer([1,0x20]);held.state.sequence=4;held.timing.worker=None;
    word(&mut held,0x000820d0,1000).unwrap();
    for t in [3000,6000,9000] {assert_eq!(word(&mut held,0x0c108002,t).unwrap(),0x0810a0ea);}
    let mut late=peer([1,0x20]);late.state.sequence=4;late.timing.worker=Some(6000);
    word(&mut late,0x000820d0,1000).unwrap();
    assert_eq!(word(&mut late,0x0c108002,3000).unwrap(),0x0810a0ea);
    assert_eq!(word(&mut late,0x0c108002,6000).unwrap(),0x0810a0ea);
    assert_eq!(word(&mut late,0x0c108002,9000).unwrap(),0x0810a0ea);
    assert_eq!(word(&mut late,0x0c108002,12000).unwrap(),0x0800a0da);
    let mut wrong=peer([1,0x20]);wrong.state.sequence=4;word(&mut wrong,0x000820d0,1000).unwrap();
    assert!(word(&mut wrong,0x0c108003,3000).unwrap_err().contains("checksum"));
}


#[test]
fn group7_samples_only_when_the_camera_acknowledges_the_typed_response() {
    let mut input = peer([1, 0x20]);
    input.attach_reset_disabled_secondary();
    input.state.sequence = 4;
    input.state.phase = Phase::Data(Command::Operating(operating::Request::Axis(1)));
    let secondary_before = input.save()["secondary"].clone();
    assert_eq!(word(&mut input, 0x000f607c, 1_000).unwrap(), 0x00000aaa);
    assert_eq!(word(&mut input, 0x0d008aa4, 5_000).unwrap(), 0x0c10e050);
    assert_eq!(word(&mut input, 0x0d008aa4, 9_000).unwrap(), 0x0c00e040);
    assert_eq!(word(&mut input, 0, 13_000).unwrap(), 0x000f607c);
    assert!(input.state.group7_sample.is_none());
    input.state.operating_readback.group7_sources = [0x12345678, 0x87654321, 0xfedcba98];

    let mut restored = peer([1, 0x20]);
    restored.attach_reset_disabled_secondary();
    restored
        .restore_checkpoint(&input.checkpoint().unwrap())
        .unwrap();
    assert!(word(&mut input, 0x08008abc, 17_000).is_err());
    assert!(input.state.group7_sample.is_none());
    assert_eq!(input.state.sequence, 5);
    assert_eq!(word(&mut restored, 0x0800e060, 17_000).unwrap(), 0x0d00803a);
    assert_eq!(restored.state.group7_sample, Some([0x23457654, 0xedcb0000]));
    assert_eq!(restored.state.sequence, 6);
    assert!(matches!(restored.state.phase, Phase::Request));
    restored.state.operating_readback.group7_sources = [0; 3];
    assert_eq!(word(&mut restored, 0x00000a6a, 21_000).unwrap(), 0);
    assert_eq!(restored.state.group7_sample, Some([0x23457654, 0xedcb0000]));
    assert_eq!(restored.save()["secondary"], secondary_before);
}

#[test]
fn group7_keeps_the_original_request_and_overlap_boundaries() {
    let mut idle = peer([1, 0x20]);
    assert_eq!(word(&mut idle, 0x000f607c, 1000).unwrap(), 0);
    assert_eq!(word(&mut idle, 0x08108022, 5000).unwrap(), 0x0810e070);
    assert_eq!(word(&mut idle, 0x08108022, 9000).unwrap(), 0x0800e060);
    assert_eq!(word(&mut idle, 0, 13000).unwrap(), 0x000f607c);
    assert_eq!(word(&mut idle, 0x0800e060, 17000).unwrap(), 0x08008012);
    assert_eq!(idle.state.group7_sample, Some([0, 0]));

    for (phase, tx) in [
        (
            Phase::Data(Command::Operating(operating::Request::Axis(0))),
            0x000f607c,
        ),
        (Phase::Data(Command::Version), 0x000f607c),
        (Phase::Data(Command::CaptureGroup7), 0x00000a6a),
        (
            Phase::Data(Command::Operating(operating::Request::Axis(1))),
            0x08108022,
        ),
        (
            Phase::Data(Command::Operating(operating::Request::Axis(1))),
            0x000e605c,
        ),
        (
            Phase::Data(Command::Operating(operating::Request::Axis(1))),
            0x000f607e,
        ),
        (
            Phase::Data(Command::Operating(operating::Request::Axis(1))),
            0x000f607d,
        ),
        (Phase::Request, checked_word(0x000f6000)),
    ] {
        let mut input = peer([1, 0x20]);
        input.state.phase = phase;
        assert!(
            word(&mut input, tx, 1000).is_err(),
            "{phase:?} accepted {tx:08x}"
        );
        assert!(input.state.group7_sample.is_none());
        assert_eq!(input.state.sequence, 0);
        assert_eq!(input.state.position, 3);
    }

    let mut delayed = peer([1, 0x20]);
    delayed.timing.worker = None;
    word(&mut delayed, 0x000f607c, 1000).unwrap();
    for at in [5000, 9000, 13000] {
        assert_eq!(word(&mut delayed, 0x08108022, at).unwrap(), 0x0810e070);
    }
    assert!(word(&mut delayed, 0x08008abc, 17000).is_err());
    assert!(delayed.state.group7_sample.is_none());
}

#[test]
fn group7_partial_transfer_and_saved_selection_have_distinct_lifetimes() {
    let mut original = peer([1, 0x20]);
    for (i, b) in [0x00, 0x0f, 0x60].into_iter().enumerate() {
        original.exchange(8, b, 1000 + i as u64 * 288).unwrap();
    }
    assert_eq!(original.state.position, 3);
    assert!(original.state.completed_at.is_none());
    assert!(original.state.group7_sample.is_none());
    let mut restored = peer([1, 0x20]);
    restored
        .restore_checkpoint(&original.checkpoint().unwrap())
        .unwrap();
    for input in [&mut original, &mut restored] {
        input.exchange(8, 0x7c, 1864).unwrap();
        for (t, tx) in [
            (5000, 0x08108022),
            (9000, 0x08108022),
            (13000, 0),
            (17000, 0x0800e060),
        ] {
            word(input, tx, t).unwrap();
        }
    }
    assert_eq!(original.checkpoint(), restored.checkpoint());
    original.state.group7_sample = Some([1, 2]);
    assert!(
        restored
            .validate_checkpoint(&original.checkpoint().unwrap())
            .is_err()
    );
    original.state.group7_sample = None;
    original.state.phase = Phase::Data(Command::CaptureGroup7);
    original.state.previous_type = Some(0x0a40);
    assert!(
        restored
            .validate_checkpoint(&original.checkpoint().unwrap())
            .is_err()
    );

    // Snapshots from the previous endpoint predate both additional fields.
    let (id, timing, mut state): ([u8; 32], Timing, serde_json::Value) =
        restored.checkpoint().unwrap().decode(CHECKPOINT).unwrap();
    state.as_object_mut().unwrap().remove("group7_sample");
    state["operating_readback"]
        .as_object_mut()
        .unwrap()
        .remove("group7_sources");
    restored
        .restore_checkpoint(&Checkpoint::encode(CHECKPOINT, &(id, timing, state)).unwrap())
        .unwrap();
    assert!(restored.state.group7_sample.is_none());
    assert_eq!(restored.state.operating_readback.group7_sources, [0; 3]);
}

#[test]
fn group7_matches_027_original_sequence_two_followup() {
    for gap in [1000u64, 32000, 128000] {
        let mut input = peer([1, 0x20]);
        input.attach_reset_disabled_secondary();
        input.state.sequence = 2;
        input.state.phase = Phase::Data(Command::Operating(operating::Request::Axis(1)));
        assert_eq!(word(&mut input, 0x000f607c, 1000).unwrap(), 0x00000aaa);
        assert_eq!(word(&mut input, 0x0b008a94, 1000 + (gap + 864)).unwrap(), 0x0a10e040);
        assert_eq!(word(&mut input, 0x0b008a94, 1000 + 2 * (gap + 864)).unwrap(), 0x0a00e070);
        assert_eq!(word(&mut input, 0, 1000 + 3 * (gap + 864)).unwrap(), 0x000f607c);
        assert_eq!(word(&mut input, 0x0800e060, 1000 + 4 * (gap + 864)).unwrap(), 0x0b00802a);
    }
}

#[test]
fn group7_selectors_consume_only_the_acknowledged_sample() {
    let sample = [0x23457654, 0xedcb0000];
    for (fields, expected) in [(0x001c4880, 0x234548b0), (0x001d4880, 0x7654488c), (0x001e4880, 0xedcb48bc)] {
        let req = operating::Request::parse(fields).unwrap();
        assert_eq!(checked_word(req.response(Default::default(), None, None).unwrap()), 0x000048aa);
        assert_eq!(checked_word(req.response(Default::default(), None, Some(sample)).unwrap()), expected);
        assert_eq!(checked_word(req.response(Default::default(), None, Some([0,0])).unwrap()), 0x000048aa);
    }
    assert!(operating::Request::parse(0x001f4880).is_none());
    assert!(!operating::Request::Group7(3).valid());
    for phase in [Phase::Data(Command::Version), Phase::Data(Command::Operating(operating::Request::Axis(0)))] {
        let mut input = peer([1, 0x20]);
        input.state.phase = phase;
        input.state.group7_sample = Some(sample);
        assert!(word(&mut input, 0x001c4886, 1000).is_err());
    }
    let mut overlap = peer([1, 0x20]);
    overlap.state.phase = Phase::Data(Command::Operating(operating::Request::Axis(1)));
    overlap.state.group7_sample = Some(sample);
    assert_eq!(word(&mut overlap, 0x001c4886, 1000).unwrap(), 0x00000aaa);
}

#[test]
fn group7_selector_idle_original_pre_sample_ack_sequence() {
    let mut input = peer([1, 0x20]);
    input.attach_reset_disabled_secondary();
    input.state.sequence = 4;
    assert_eq!(word(&mut input, 0x001c4886, 1000).unwrap(), 0);
    assert_eq!(word(&mut input, 0x0c108002, 5000).unwrap(), 0x0810c88c);
    assert_eq!(word(&mut input, 0x0c108002, 9000).unwrap(), 0x0800c8bc);
    assert_eq!(word(&mut input, 0, 13000).unwrap(), 0x000048aa);
    let mut restored = peer([1, 0x20]);
    restored.attach_reset_disabled_secondary();
    restored.restore_checkpoint(&input.checkpoint().unwrap()).unwrap();
    assert!(word(&mut input, 0x08008abc, 17000).is_err());
    assert_eq!(word(&mut restored, 0x0800c8bc, 17000).unwrap(), 0x0c008032);
    assert_eq!(word(&mut restored, 0x00000a6a, 21000).unwrap(), 0);
}

#[test]
fn group7_selector_matches_028_original_idle_sequence() {
    for gap in [1000u64, 32000, 128000] {
        let mut input = peer([1, 0x20]);
        input.attach_reset_disabled_secondary();
        input.state.sequence = 5;
        input.state.group7_sample = Some([0; 2]);
        assert_eq!(word(&mut input, 0x001c4886, 1000).unwrap(), 0);
        assert_eq!(word(&mut input, 0x0d10800a, 1000 + (gap + 864)).unwrap(), 0x0810c88c);
        assert_eq!(word(&mut input, 0x0d10800a, 1000 + 2 * (gap + 864)).unwrap(), 0x0800c8bc);
        assert_eq!(word(&mut input, 0, 1000 + 3 * (gap + 864)).unwrap(), 0x000048aa);
        assert_eq!(word(&mut input, 0x0800c8bc, 1000 + 4 * (gap + 864)).unwrap(), 0x0d00803a);
    }
}

#[test]
fn group7_selector_after_set_3fc0_matches_original_029() {
    for gap in [1000u64, 32000, 128000] {
        let mut input = peer([1, 0x20]);
        input.attach_reset_disabled_secondary();
        input.state.sequence = 2;
        input.state.phase = Phase::Data(Command::Operating(operating::Request::Set(0x3fc0)));
        input.state.group7_sample = Some([0; 2]);
        assert_eq!(word(&mut input, 0x001e4888, 1000).unwrap(), 0x00003fc6);
        assert_eq!(word(&mut input, 0x0b00bff0, 1000 + gap + 864).unwrap(), 0x0a10c89c);
        assert_eq!(word(&mut input, 0x0b00bff0, 1000 + 2 * (gap + 864)).unwrap(), 0x0a00c88c);
        assert_eq!(word(&mut input, 0, 1000 + 3 * (gap + 864)).unwrap(), 0x000048aa);
        assert_eq!(word(&mut input, 0x0800c8bc, 1000 + 4 * (gap + 864)).unwrap(), 0x0b00802a);
    }
    let mut input = peer([1, 0x20]);
    input.state.phase = Phase::Data(Command::Operating(operating::Request::Set(0x00012000)));
    assert!(word(&mut input, 0x001e4888, 1000).is_err());
}
