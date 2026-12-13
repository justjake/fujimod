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
    After(Duration, Vec<u8>),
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
            Step::After(elapsed, value) => {
                assert!(elapsed <= timeout);
                self.now += elapsed;
                Ok(Some(value))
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

struct SecurityBearer {
    script: Script,
    result: Option<Result<(), Error>>,
    calls: usize,
}
impl Bearer for SecurityBearer {
    fn send(&mut self, frame: Vec<u8>) -> Result<(), Error> {
        self.script.send(frame)
    }
    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Error> {
        self.script.receive(timeout)
    }
    fn now(&self) -> Duration {
        self.script.now()
    }
    fn secure(&mut self, timeout: Duration) -> Result<(), Error> {
        assert_eq!(timeout, TIMEOUT);
        self.calls += 1;
        self.result.take().expect("unexpected security retry")
    }
}

#[test]
fn security_requires_backend_acknowledgement_and_passes_timeout() {
    block_on(async {
        let c = Client::discover(
            SecurityBearer {
                script: script(discovery()),
                result: Some(Ok(())),
                calls: 0,
            },
            23,
            TIMEOUT,
        )
        .unwrap();
        c.secure().await.unwrap();
        assert!(c.has(TIME).await.unwrap());
        let io = c.into_inner();
        assert_eq!(io.calls, 1);
        assert!(io.script.steps.is_empty());
    });
}

#[test]
fn security_transport_error_requires_reconnection() {
    block_on(async {
        let c = Client::discover(
            SecurityBearer {
                script: script(discovery()),
                result: Some(Err(Error::Transport("security failed".into()))),
                calls: 0,
            },
            23,
            TIMEOUT,
        )
        .unwrap();
        assert!(
            matches!(c.secure().await, Err(Error::Transport(message)) if message == "security failed")
        );
        assert!(matches!(c.secure().await, Err(Error::Transport(_))));
        assert!(matches!(c.has(TIME).await, Err(Error::Transport(_))));
        assert_eq!(c.into_inner().calls, 1);
    });
}

#[test]
fn failed_att_link_never_requests_security() {
    block_on(async {
        let mut steps = discovery();
        steps.extend([send(&[18, 3, 0, 1]), receive(&[19, 0])]);
        let c = Client::discover(
            SecurityBearer {
                script: script(steps),
                result: Some(Ok(())),
                calls: 0,
            },
            23,
            TIMEOUT,
        )
        .unwrap();
        assert!(c.write(SHUTTER, &[1]).await.is_err());
        assert!(matches!(c.secure().await, Err(Error::Transport(_))));
        assert_eq!(c.into_inner().calls, 0);
    });
}

#[test]
fn default_security_refusal_preserves_healthy_link() {
    block_on(async {
        let c = client(vec![]);
        assert!(matches!(c.secure().await, Err(Error::Unsupported)));
        assert!(matches!(c.secure().await, Err(Error::Unsupported)));
        assert!(c.has(TIME).await.unwrap());
        done(c);
    });
}

#[test]
fn unsubscribe_acknowledges_zero_and_preserves_interleaved_values() {
    use fujimod_fuji_bluetooth::background_sync::SyncClient;
    block_on(async {
        let c = client(vec![
            send(&[4, 4, 0, 7, 0]),
            receive(&[0x1b, 3, 0, 1]),
            receive(&[0x1b, 9, 0, 2]),
            receive(&[5, 1, 5, 0, 2, 41]),
            send(&[18, 5, 0, 0, 0]),
            receive(&[0x1d, 3, 0, 3]),
            send(&[0x1e]),
            receive(&[0x1b, 9, 0, 4]),
            receive(&[19]),
            Step::Receive(None),
        ]);
        c.unsubscribe(SHUTTER).await.unwrap();
        assert_eq!(
            c.next_value(TIME, Duration::ZERO).await.unwrap(),
            Some(vec![2])
        );
        assert_eq!(
            c.next_value(TIME, Duration::ZERO).await.unwrap(),
            Some(vec![4])
        );
        assert_eq!(c.next_value(SHUTTER, Duration::ZERO).await.unwrap(), None);
        done(c);
    });
}

#[test]
fn unsuccessful_unsubscribe_keeps_pending_values() {
    use fujimod_fuji_bluetooth::background_sync::SyncClient;
    block_on(async {
        let c = client(vec![
            send(&[4, 4, 0, 7, 0]),
            receive(&[0x1b, 3, 0, 7]),
            receive(&[1, 4, 4, 0, 10]),
        ]);
        assert!(matches!(
            c.unsubscribe(SHUTTER).await,
            Err(Error::Unsupported)
        ));
        assert_eq!(
            c.next_value(SHUTTER, Duration::ZERO).await.unwrap(),
            Some(vec![7])
        );
        done(c);
    });
}

#[test]
fn zero_time_poll_drains_interleaved_events_without_advancing_time() {
    block_on(async {
        let c = client(vec![receive(&[0x1b, 9, 0, 8]), Step::Receive(None)]);
        assert_eq!(c.next_value(SHUTTER, Duration::ZERO).await.unwrap(), None);
        assert_eq!(
            c.next_value(TIME, Duration::ZERO).await.unwrap(),
            Some(vec![8])
        );
        done(c);
    });
}

#[test]
fn unsubscribe_write_refusal_is_not_reported_as_success() {
    use fujimod_fuji_bluetooth::background_sync::SyncClient;
    block_on(async {
        let c = client(vec![
            send(&[4, 4, 0, 7, 0]),
            receive(&[5, 1, 5, 0, 2, 41]),
            send(&[18, 5, 0, 0, 0]),
            receive(&[0x1b, 3, 0, 7]),
            receive(&[1, 18, 5, 0, 3]),
        ]);
        assert!(matches!(
            c.unsubscribe(SHUTTER).await,
            Err(Error::Transport(_))
        ));
        assert!(matches!(
            c.unsubscribe(SHUTTER).await,
            Err(Error::Transport(_))
        ));
        done(c);
    });
}

fn prompt_client(extra: Vec<Step>) -> Client<Script> {
    use fujimod_fuji_bluetooth::FujiBle;
    let mut steps = discovery();
    steps[3] = receive(&declaration(2, 3, FujiBle::DATE_SYNC_STATE));
    steps[5] = receive(&declaration(8, 9, FujiBle::GEOTAG_UPDATE));
    steps.extend(extra);
    Client::discover(script(steps), 23, TIMEOUT).unwrap()
}
fn prompt_config() -> fujimod_fuji_bluetooth::background_sync::Config {
    fujimod_fuji_bluetooth::background_sync::Config {
        clock: true,
        location: true,
        maximum_fix_age: TIMEOUT,
        wait_timeout: TIMEOUT,
    }
}
#[test]
fn prompt_wait_prioritizes_queued_handles_and_retains_remaining_values() {
    use fujimod_fuji_bluetooth::{FujiBle, background_sync::SyncClient, device::SyncRequest};
    block_on(async {
        for first in [false, true] {
            let c = prompt_client(vec![
                send(&[10, 3, 0]),
                receive(&[0x1b, 9, 0, 1]),
                receive(&[0x1b, 3, 0, 2]),
                receive(&[0x1b, 9, 0, 3]),
                receive(&[11, 0]),
            ]);
            c.read(FujiBle::DATE_SYNC_STATE).await.unwrap();
            assert_eq!(
                c.wait_prompt(prompt_config(), first).await.unwrap(),
                Some(if first {
                    SyncRequest::Location
                } else {
                    SyncRequest::Clock
                })
            );
            let remaining = if first {
                FujiBle::DATE_SYNC_STATE
            } else {
                FujiBle::GEOTAG_UPDATE
            };
            assert_eq!(
                c.next_value(remaining, Duration::ZERO).await.unwrap(),
                Some(vec![if first { 2 } else { 1 }])
            );
            assert_eq!(
                c.next_value(FujiBle::GEOTAG_UPDATE, Duration::ZERO)
                    .await
                    .unwrap(),
                Some(vec![3])
            );
            done(c);
        }
    });
}
#[test]
fn prompt_wait_has_one_deadline_and_no_delay_for_second_handle() {
    use fujimod_fuji_bluetooth::{background_sync::SyncClient, device::SyncRequest};
    block_on(async {
        for first in [false, true] {
            let handle = if first { 3 } else { 9 };
            let c = prompt_client(vec![Step::After(
                Duration::from_millis(250),
                frame(&[0x1b, handle, 0, 1]),
            )]);
            assert_eq!(
                c.wait_prompt(prompt_config(), first).await.unwrap(),
                Some(if first {
                    SyncRequest::Clock
                } else {
                    SyncRequest::Location
                })
            );
            let io = c.into_inner();
            assert_eq!(io.now, Duration::from_millis(250));
            assert!(io.steps.is_empty());
        }
        let c = prompt_client(vec![Step::Receive(None)]);
        assert_eq!(c.wait_prompt(prompt_config(), false).await.unwrap(), None);
        let io = c.into_inner();
        assert_eq!(io.now, TIMEOUT);
        assert!(io.steps.is_empty());
    });
}
