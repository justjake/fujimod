use super::*;

const GOOD: LinkEvent = LinkEvent::Packet { crc_ok: true };

#[test]
fn peripheral_clock_shifts_both_edges_of_the_initial_windows() {
    // With 50 ppm central + 500 ppm receiver and 16 µs jitter, the
    // first local window is [2833, 5371] after the CONNECT_IND preamble.
    for (drift, early, late, sixth_end) in [(500, 2832, 5368, 205378), (-500, 2835, 5373, 205583)] {
        let (mut c, first) = supervised_link();
        let request = first - 2852;
        c.set_link_clock_ppm(drift, 500).unwrap();
        assert_eq!(c.link_deadline_us(), Some(request + sixth_end + 1));
        for offset in [early - 1, late + 1] {
            assert!(c.link_event_at(request + offset, GOOD).is_err());
        }
        for offset in [early, late, sixth_end] {
            let mut at_edge = c.clone();
            at_edge.link_event_at(request + offset, GOOD).unwrap();
            assert_eq!(at_edge.last_valid_packet_us(), Some(request + offset));
            assert!(at_edge.valid());
        }
    }
}

#[test]
fn missed_events_accumulate_signed_drift_and_crc_failure_resynchronizes_phase() {
    // After 50 intervals the local prediction is 2,000,000 ±1116 µs.
    // At the next event after a sync the local margin is only ±38 µs.
    for (drift, early, late, next_early, next_late) in [
        (500, 1_997_886, 2_000_115, 39_943, 40_017),
        (-500, 1_999_884, 2_002_117, 39_982, 40_058),
    ] {
        let (mut c, first) = supervised_link();
        c.set_link_clock_ppm(drift, 500).unwrap();
        c.link_event_at(first, GOOD).unwrap();
        let link = *c.connection_parameters().unwrap();
        let channel = link.data_channel(50).unwrap();
        let empty = packet::data(&link, &[1, 0]).unwrap();
        for miss in [early - 1, late + 1] {
            let mut missed = c.clone();
            missed
                .data_packet_at(first + miss, channel, &empty)
                .unwrap();
            assert_eq!(missed.last_valid_packet_us(), Some(first));
        }
        for edge in [early, late] {
            let mut received = c.clone();
            let anchor = first + edge;
            let mut bad = empty.clone();
            bad[9] ^= 1;
            received.data_packet_at(anchor, channel, &bad).unwrap();
            assert_eq!(received.last_valid_packet_us(), Some(first));
            let saved = serde_json::to_value(&received).unwrap();
            let restored: Controller = serde_json::from_value(saved).unwrap();
            assert!(restored.valid());
            assert_eq!(restored, received);
            for delta in [next_early - 1, next_early, next_late, next_late + 1] {
                let mut next = restored.clone();
                let at = anchor + delta;
                next.data_packet_at(at, link.data_channel(51).unwrap(), &empty)
                    .unwrap();
                let expected = if (next_early..=next_late).contains(&delta) {
                    at
                } else {
                    first
                };
                assert_eq!(next.last_valid_packet_us(), Some(expected));
                assert!(next.valid());
            }
        }
    }
}

#[test]
fn clock_configuration_is_bounded_per_connection_and_cannot_retime_live_links() {
    assert!(controller().set_link_clock_ppm(0, 0).is_err());
    let (mut c, first) = supervised_link();
    let original = c.clone();
    for (drift, accuracy) in [(0, 501), (i16::MIN, 500), (-51, 50), (1, 0)] {
        assert!(c.set_link_clock_ppm(drift, accuracy).is_err());
        assert_eq!(c, original);
    }
    let mut old = serde_json::to_value(&c).unwrap();
    old["supervision"].as_object_mut().unwrap().remove("clock");
    assert_eq!(serde_json::from_value::<Controller>(old).unwrap(), original);
    c.set_link_clock_ppm(-20, 50).unwrap();
    c.link_event_at(first - 2851, LinkEvent::Poll).unwrap();
    let advanced = c.clone();
    assert!(c.set_link_clock_ppm(0, 0).is_err());
    assert_eq!(c, advanced);
    c.link_event_at(first, GOOD).unwrap();
    let saved = serde_json::to_value(&c).unwrap();
    for (key, value) in [("drift_ppm", -51), ("accuracy_ppm", 501)] {
        let mut invalid = saved.clone();
        invalid["supervision"]["clock"][key] = value.into();
        assert!(
            !serde_json::from_value::<Controller>(invalid)
                .unwrap()
                .valid()
        );
    }
    let mut no_sync = saved;
    no_sync["supervision"]
        .as_object_mut()
        .unwrap()
        .remove("sync");
    assert!(
        !serde_json::from_value::<Controller>(no_sync)
            .unwrap()
            .valid()
    );
    c.central(Central::Disconnect).unwrap();
    command(&mut c, 0x200a, &[1]);
    let tx = c.next_advertisement().unwrap().unwrap();
    c.connect_ind_at(tx.request_us, tx.channel, &connect_ind())
        .unwrap();
    assert_eq!(c.link_deadline_us(), Some(tx.request_us + 205_352 + 27 + 1));
    assert!(c.valid());
}

#[test]
fn drift_combines_with_central_accuracy_for_synchronization_loss() {
    let mut c = timed_advertiser(1, 0);
    let tx = c.next_advertisement().unwrap().unwrap();
    let mut pdu = connect_ind();
    pdu[24..26].copy_from_slice(&6u16.to_le_bytes());
    pdu[28..30].copy_from_slice(&3200u16.to_le_bytes());
    pdu[35] = 11;
    c.connect_ind_at(tx.request_us, 37, &pdu).unwrap();
    c.set_link_clock_ppm(500, 500).unwrap();
    let first = tx.request_us + 2852;
    c.link_event_at(first, GOOD).unwrap();
    // 3600 µs ambiguity limit. The local clock reaches the first
    // ambiguous tick (3,583,001) at ceil(3,583,001 / 1.0005).
    let limit = first + 3_581_211;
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
