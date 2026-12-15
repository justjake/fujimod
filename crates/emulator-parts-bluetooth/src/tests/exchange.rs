use super::*;

fn exchange(
    c: &mut Controller,
    first: u64,
    index: u64,
    request: &[u8],
    expected: &[u8],
) -> Vec<u8> {
    let link = *c.connection_parameters().unwrap();
    let at = first + index * 40_000;
    let packet = packet::data(&link, request).unwrap();
    let result = c
        .exchange_data_packet_at(at, link.data_channel(index).unwrap(), &packet)
        .unwrap();
    let reply = result.reply.unwrap();
    assert_eq!(reply.start_us, at + packet.len() as u64 * 8 + 150);
    assert_eq!(reply.bytes, packet::data(&link, expected).unwrap());
    assert_eq!(packet::crc24(link.crc_init, &reply.bytes[5..]), [0; 3]);
    assert!(c.valid());
    result.h4
}

fn pdu(header: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![header, data.len() as u8];
    bytes.extend(data);
    bytes
}

#[test]
fn simultaneous_fragments_resume_and_duplicates_are_not_redelivered() {
    let (mut c, first) = supervised_link();
    let outbound = frame(31);
    let inbound = frame(26);
    feed(&mut c, &acl(0, &outbound)).unwrap();
    let request = pdu(2, &inbound[..27]);
    let response = pdu(6, &outbound[..27]);
    assert!(exchange(&mut c, first, 0, &request, &response).is_empty());
    assert!(c.take_acl().is_none());
    use fujimod_emulator_devices::checkpoint::Checkpoint;
    let saved = Checkpoint::encode("radio", &c).unwrap();
    let mut c: Controller = saved.decode("radio").unwrap();
    assert!(c.valid());
    assert!(exchange(&mut c, first, 1, &request, &response).is_empty());
    let last = pdu(13, &inbound[27..]);
    let tail = pdu(9, &outbound[27..]);
    assert_eq!(exchange(&mut c, first, 2, &last, &tail), acl(2, &inbound));
    assert!(exchange(&mut c, first, 3, &last, &tail).is_empty());
    assert!(exchange(&mut c, first, 4, &[1, 0], &[5, 0]).is_empty());
    assert!(c.outgoing.is_empty());
}

#[test]
fn failed_crc_cannot_ack_or_deliver_and_retries_update_only_nesn() {
    let (mut c, first) = supervised_link();
    let link = *c.connection_parameters().unwrap();
    let mut bad = packet::data(&link, &pdu(6, &frame(1))).unwrap();
    bad[5] ^= 0x20; // Even the header cannot be trusted.
    let reply = c.exchange_data_packet_at(first, 11, &bad).unwrap();
    assert!(reply.h4.is_empty());
    assert_eq!(
        reply.reply.unwrap().bytes,
        packet::data(&link, &[1, 0]).unwrap()
    );
    assert_eq!(c.last_valid_packet_us(), None);
    let queued = frame(2);
    feed(&mut c, &acl(0, &queued)).unwrap();
    // A new central PDU without the ACK changes NESN, not our outstanding
    // empty payload or SN. The queued host frame must wait another event.
    assert!(exchange(&mut c, first, 1, &[1, 0], &[5, 0]).is_empty());
    let sent = pdu(10, &queued);
    assert!(exchange(&mut c, first, 2, &[13, 0], &sent).is_empty());
    let reply = c
        .exchange_data_packet_at(first + 120_000, link.data_channel(3).unwrap(), &bad)
        .unwrap();
    assert!(reply.h4.is_empty());
    assert_eq!(
        reply.reply.unwrap().bytes,
        packet::data(&link, &sent).unwrap()
    );
    assert_eq!(c.last_valid_packet_us(), Some(first + 80_000));
}

#[test]
fn misses_unsupported_input_and_expiry_never_produce_spurious_replies() {
    let (mut c, first) = supervised_link();
    let link = *c.connection_parameters().unwrap();
    let empty = packet::data(&link, &[1, 0]).unwrap();
    for (at, channel) in [(first - 100, 11), (first, 0)] {
        assert!(
            c.exchange_data_packet_at(at, channel, &empty)
                .unwrap()
                .reply
                .is_none()
        );
    }
    let mut foreign = empty.clone();
    foreign[1] ^= 2;
    assert!(
        c.exchange_data_packet_at(first, 11, &foreign)
            .unwrap()
            .reply
            .is_none()
    );
    let before = c.clone();
    for pdu in [
        vec![3, 1, 0],
        vec![1, 1, 0],
        pdu(2, &[0; 28]),
        pdu(2, &[0, 0, 4, 0, 1]),
    ] {
        let bytes = packet::data(&link, &pdu).unwrap();
        assert!(c.exchange_data_packet_at(first, 11, &bytes).is_err());
        assert_eq!(c, before);
    }
    exchange(&mut c, first, 0, &[1, 0], &[5, 0]);
    assert!(
        c.exchange_data_packet_at(first, 11, &empty)
            .unwrap()
            .reply
            .is_none()
    );
    assert!(c.exchange_data_packet_at(first - 1, 11, &empty).is_err());
    assert!(c.central(Central::Acl(frame(0))).is_err());
    let expired = c
        .exchange_data_packet_at(first + 3_000_000, 11, &empty)
        .unwrap();
    assert_eq!(expired.h4, [4, 5, 4, 0, 1, 0, 8]);
    assert!(expired.reply.is_none());
    assert!(c.exchange.is_none());
    assert!(c.valid());
}

#[test]
fn impossible_in_flight_state_is_rejected_and_legacy_links_remain_separate() {
    let (mut c, first) = supervised_link();
    let empty = packet::data(c.connection_parameters().unwrap(), &[1, 0]).unwrap();
    let second = c.connection_parameters().unwrap().data_channel(1).unwrap();
    let mut legacy = c.clone();
    legacy.data_packet_at(first, 11, &empty).unwrap();
    assert!(
        legacy
            .exchange_data_packet_at(first + 40_000, second, &empty)
            .is_err()
    );
    exchange(&mut c, first, 0, &[1, 0], &[5, 0]);
    for key in ["offset", "sent"] {
        let mut state = serde_json::to_value(&c).unwrap();
        state["exchange"][key] = 1.into();
        assert!(!serde_json::from_value::<Controller>(state).unwrap().valid());
    }
    assert!(c.data_packet_at(first + 40_000, second, &empty).is_err());
    c.central(Central::Disconnect).unwrap();
    assert!(c.valid());
    assert!(c.exchange.is_none());
}

#[test]
fn maximum_frame_crosses_multiple_ll_and_hci_boundaries() {
    let (mut c, first) = supervised_link();
    let payload = frame(MAX_FRAME - 4);
    let mut expected = Vec::new();
    for (index, chunk) in payload.chunks(ACL_BYTES).enumerate() {
        feed(&mut c, &acl(if index == 0 { 0 } else { 1 }, chunk)).unwrap();
        expected.extend(acl(if index == 0 { 2 } else { 1 }, chunk));
    }
    let mut received = Vec::new();
    for (i, chunk) in payload.chunks(27).enumerate() {
        let llid = if i == 0 { 2 } else { 1 };
        let bits = if i % 2 == 0 { 0 } else { 12 };
        received.extend(exchange(
            &mut c,
            first,
            i as u64,
            &pdu(llid | bits, chunk),
            &pdu(llid | (bits ^ 4), chunk),
        ));
    }
    assert_eq!(received, expected);
    // Twenty fragments sent. The final acknowledgment frees the host frame.
    exchange(&mut c, first, 20, &[1, 0], &[5, 0]);
    assert!(c.outgoing.is_empty());
}
