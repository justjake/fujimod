use fujimod_fuji_bluetooth::{
    Error, GattClient, SHUTTER, TIME, Uuid,
    att::{Bearer, Client},
};
use futures::executor::block_on;
use std::{collections::VecDeque, time::Duration};
const TIMEOUT: Duration = Duration::from_secs(1);
fn frame(pdu: &[u8]) -> Vec<u8> {
    let mut b = (pdu.len() as u16).to_le_bytes().to_vec();
    b.extend(4u16.to_le_bytes());
    b.extend(pdu);
    b
}
#[derive(Debug)]
enum Step {
    Send(Vec<u8>),
    Receive(Option<Vec<u8>>),
}
struct Script {
    steps: VecDeque<Step>,
    now: Duration,
}
impl Bearer for Script {
    fn send(&mut self, bytes: Vec<u8>) -> Result<(), Error> {
        match self.steps.pop_front().expect("unexpected send") {
            Step::Send(expected) => assert_eq!(bytes, expected),
            other => panic!("expected {other:?}, got send"),
        };
        Ok(())
    }
    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Error> {
        match self.steps.pop_front().expect("unexpected receive") {
            Step::Receive(value) => {
                if value.is_none() {
                    self.now += timeout;
                }
                Ok(value)
            }
            other => panic!("expected {other:?}, got receive"),
        }
    }
    fn now(&self) -> Duration {
        self.now
    }
}
fn send(pdu: &[u8]) -> Step {
    Step::Send(frame(pdu))
}
fn receive(pdu: &[u8]) -> Step {
    Step::Receive(Some(frame(pdu)))
}
fn declaration(handle: u16, value: u16, id: Uuid) -> Vec<u8> {
    let mut b = vec![9, 21];
    b.extend(handle.to_le_bytes());
    b.push(0x3a);
    b.extend(value.to_le_bytes());
    let mut uuid = *id.as_bytes();
    uuid.reverse();
    b.extend(uuid);
    b
}
fn discovery() -> Vec<Step> {
    vec![
        send(&[2, 23, 0]),
        receive(&[3, 23, 0]),
        send(&[8, 1, 0, 255, 255, 3, 40]),
        receive(&declaration(2, 3, SHUTTER)),
        send(&[8, 3, 0, 255, 255, 3, 40]),
        receive(&declaration(8, 9, TIME)),
        send(&[8, 9, 0, 255, 255, 3, 40]),
        receive(&[1, 8, 9, 0, 10]),
    ]
}
fn script(steps: Vec<Step>) -> Script {
    Script {
        steps: steps.into(),
        now: Duration::ZERO,
    }
}
fn client(extra: Vec<Step>) -> Client<Script> {
    let mut steps = discovery();
    steps.extend(extra);
    Client::discover(script(steps), 23, TIMEOUT).unwrap()
}
fn done(c: Client<Script>) {
    assert!(c.into_inner().steps.is_empty());
}

#[test]
fn discovery_pages_by_declaration_and_decodes_128_bit_uuids() {
    block_on(async {
        let c = client(vec![]);
        assert!(c.has(SHUTTER).await.unwrap());
        assert!(c.has(TIME).await.unwrap());
        assert!(!c.has(Uuid::nil()).await.unwrap());
        assert_eq!(c.maximum_write_len(), 20);
        assert!(c.secure().await.is_err());
        done(c);
    });
}
#[test]
fn cccd_search_stops_before_next_declaration_and_writes_indication_bit() {
    block_on(async {
        let c = client(vec![
            send(&[4, 4, 0, 7, 0]),
            receive(&[5, 1, 4, 0, 1, 41, 5, 0, 2, 41]),
            send(&[18, 5, 0, 2, 0]),
            receive(&[19]),
        ]);
        c.subscribe(SHUTTER, true).await.unwrap();
        done(c);
    });
}
#[test]
fn unsolicited_indication_is_confirmed_during_write_and_queued_by_uuid() {
    block_on(async {
        let c = client(vec![
            send(&[18, 3, 0, 42]),
            receive(&[29, 9, 0, 8, 9]),
            send(&[30]),
            receive(&[19]),
        ]);
        c.write(SHUTTER, &[42]).await.unwrap();
        assert_eq!(
            c.next_value(TIME, Duration::ZERO).await.unwrap(),
            Some(vec![8, 9])
        );
        done(c);
    });
}
#[test]
fn read_uses_discovered_value_handle() {
    block_on(async {
        let c = client(vec![send(&[10, 9, 0]), receive(&[11, 1, 2, 3])]);
        assert_eq!(c.read(TIME).await.unwrap(), [1, 2, 3]);
        done(c);
    });
}
#[test]
fn timeout_is_terminal_and_does_not_replay_write() {
    block_on(async {
        let c = client(vec![send(&[18, 3, 0, 42]), Step::Receive(None)]);
        assert!(c.write(SHUTTER, &[42]).await.is_err());
        assert!(c.write(SHUTTER, &[42]).await.is_err());
        assert!(c.read(TIME).await.is_err());
        done(c);
    });
}
#[test]
fn write_larger_than_negotiated_mtu_is_rejected_without_transport() {
    block_on(async {
        let c = client(vec![]);
        assert!(c.write(SHUTTER, &[0; 21]).await.is_err());
        done(c);
    });
}
#[test]
fn malformed_mtu_and_discovery_responses_refuse() {
    for reply in [vec![3], vec![3, 22, 0], vec![3, 255, 255], vec![11, 23, 0]] {
        assert!(
            Client::discover(
                script(vec![send(&[2, 23, 0]), receive(&reply)]),
                23,
                TIMEOUT
            )
            .is_err()
        );
    }
    for reply in [
        vec![9, 0],
        vec![9, 21, 2, 0],
        vec![1, 8, 1, 0, 5],
        declaration(0, 3, SHUTTER),
        declaration(2, 2, SHUTTER),
    ] {
        assert!(
            Client::discover(
                script(vec![
                    send(&[2, 23, 0]),
                    receive(&[3, 23, 0]),
                    send(&[8, 1, 0, 255, 255, 3, 40]),
                    receive(&reply)
                ]),
                23,
                TIMEOUT
            )
            .is_err()
        );
    }
    let mut wrong = frame(&[3, 23, 0]);
    wrong[2] = 5;
    assert!(
        Client::discover(
            script(vec![send(&[2, 23, 0]), Step::Receive(Some(wrong))]),
            23,
            TIMEOUT
        )
        .is_err()
    );
    let mut wrong = frame(&[3, 23, 0]);
    wrong[0] = 4;
    assert!(
        Client::discover(
            script(vec![send(&[2, 23, 0]), Step::Receive(Some(wrong))]),
            23,
            TIMEOUT
        )
        .is_err()
    );
}
#[test]
fn malformed_write_reply_makes_connection_terminal() {
    block_on(async {
        let c = client(vec![send(&[18, 3, 0, 1]), receive(&[19, 0])]);
        assert!(c.write(SHUTTER, &[1]).await.is_err());
        assert!(c.write(SHUTTER, &[1]).await.is_err());
        done(c);
    });
}

#[test]
fn long_read_uses_byte_offsets_and_does_not_confuse_events_with_replies() {
    block_on(async {
        let mut page = vec![11];
        page.extend(0..22);
        let c = client(vec![
            send(&[10, 9, 0]),
            receive(&page),
            send(&[12, 9, 0, 22, 0]),
            receive(&[0x1b, 3, 0, 17]),
            receive(&[13, 22, 23]),
        ]);
        assert_eq!(c.read(TIME).await.unwrap(), (0..24).collect::<Vec<u8>>());
        assert_eq!(
            c.next_value(SHUTTER, Duration::ZERO).await.unwrap(),
            Some(vec![17])
        );
        done(c);
    });
}

#[test]
fn legacy_scan_response_supplies_service_and_rejects_ambiguous_tokens() {
    use fujimod_fuji_bluetooth::{AdvertKind, Advertisement, STANDBY_ADVERT};
    let data = [8, 0xff, 0xd8, 4, 2, 11, 22, 33, 44];
    let mut scan = vec![17, 7];
    scan.extend(STANDBY_ADVERT.as_u128().to_le_bytes());
    let ad = Advertisement::parse_legacy(&data, &scan).unwrap().unwrap();
    assert_eq!(ad.kind, AdvertKind::BasicStandby);
    assert_eq!(ad.token, Some([11, 22, 33, 44]));
    assert!(Advertisement::parse_legacy(&data, &data).is_err());
    assert!(Advertisement::parse_legacy(&data[..8], &scan).is_err());
    assert!(Advertisement::parse_legacy(&[0, 2], &scan).is_err());
    assert!(Advertisement::parse_legacy(&[0; 32], &[]).is_err());
    assert!(Advertisement::parse_legacy(&[2, 7, 0], &[]).is_err());
}
