use async_trait::async_trait;
use fujimod_fuji_bluetooth::{workflow::*, *};
use futures::executor::block_on;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
#[derive(Debug)]
enum Op {
    Scan(Option<Candidate<u8>>),
    Connect(Option<Vec<u8>>, bool),
    Secure,
    Bond(Vec<u8>),
    Write(Uuid, Vec<u8>, Result<(), Error>),
    Read(Uuid, Vec<u8>),
    Next(Option<Vec<u8>>),
    Disconnect(Result<(), Error>),
}
#[derive(Clone)]
struct Script(Arc<Mutex<VecDeque<Op>>>);
impl Script {
    fn new(ops: Vec<Op>) -> Self {
        Self(Arc::new(Mutex::new(ops.into())))
    }
    fn pop(&self) -> Op {
        self.0.lock().unwrap().pop_front().expect("unexpected call")
    }
    fn done(&self) {
        assert!(self.0.lock().unwrap().is_empty());
    }
}
#[async_trait]
impl GattClient for Script {
    async fn has(&self, _: Uuid) -> Result<bool, Error> {
        Ok(true)
    }
    async fn secure(&self) -> Result<(), Error> {
        assert!(matches!(self.pop(), Op::Secure));
        Ok(())
    }
    async fn read(&self, id: Uuid) -> Result<Vec<u8>, Error> {
        match self.pop() {
            Op::Read(c, v) => {
                assert_eq!(id, c);
                Ok(v)
            }
            o => panic!("{o:?}"),
        }
    }
    async fn write(&self, id: Uuid, v: &[u8]) -> Result<(), Error> {
        match self.pop() {
            Op::Write(c, b, r) => {
                assert_eq!(id, c);
                assert_eq!(v, b);
                r
            }
            o => panic!("{o:?}"),
        }
    }
    async fn subscribe(&self, _: Uuid, _: bool) -> Result<(), Error> {
        Ok(())
    }
    async fn next_value(&self, id: Uuid, _: Duration) -> Result<Option<Vec<u8>>, Error> {
        assert_eq!(id, FujiBle::INDICATION_1);
        match self.pop() {
            Op::Next(v) => Ok(v),
            o => panic!("{o:?}"),
        }
    }
    async fn delay(&self, _: Duration) -> Result<(), Error> {
        panic!("unexpected delay")
    }
    fn maximum_write_len(&self) -> usize {
        512
    }
}
#[async_trait]
impl BlePlatform for Script {
    type Peer = u8;
    type Gatt = Script;
    async fn next_candidate(&mut self, _: Duration) -> Result<Option<Candidate<u8>>, Error> {
        match self.pop() {
            Op::Scan(v) => Ok(v),
            o => panic!("{o:?}"),
        }
    }
    async fn connect(
        &mut self,
        peer: &u8,
        bond: Option<&[u8]>,
        _: Duration,
    ) -> Result<Connection<Script>, Error> {
        assert_eq!(*peer, 1);
        match self.pop() {
            Op::Connect(b, temporary) => {
                assert_eq!(b.as_deref(), bond);
                Ok(if temporary {
                    Connection::Rediscover
                } else {
                    Connection::Connected(self.clone())
                })
            }
            o => panic!("{o:?}"),
        }
    }
    async fn bond(&mut self, _: &Script) -> Result<Vec<u8>, Error> {
        match self.pop() {
            Op::Bond(b) => Ok(b),
            o => panic!("{o:?}"),
        }
    }
    async fn disconnect(&mut self, _: &Script) -> Result<(), Error> {
        match self.pop() {
            Op::Disconnect(r) => r,
            o => panic!("{o:?}"),
        }
    }
}
fn limits() -> WorkflowLimits {
    WorkflowLimits {
        observations: 5,
        connection_attempts: 2,
        scan_timeout: Duration::from_secs(1),
        connect_timeout: Duration::from_secs(1),
    }
}
fn candidate(kind: AdvertKind) -> Candidate<u8> {
    Candidate {
        peer: 1,
        local_name: b"body".to_vec(),
        advertisement: Advertisement {
            kind,
            tag: vec![0, 255, 3],
            token: if matches!(kind, AdvertKind::BasicPairing | AdvertKind::BasicStandby) {
                Some([1, 2, 3, 4])
            } else {
                None
            },
        },
    }
}
fn basic() -> ConnectRequest {
    ConnectRequest::Reconnect(SavedCamera::Basic {
        local_name: b"body".to_vec(),
        token: [1, 2, 3, 4],
    })
}
fn write(id: Uuid, b: &[u8]) -> Op {
    Op::Write(id, b.to_vec(), Ok(()))
}
fn registration() -> Vec<Op> {
    vec![
        write(FujiBle::BASIC_TOKEN, &[1, 2, 3, 4]),
        write(FujiBle::IDENTITY, b"app\0"),
    ]
}
#[test]
fn standby_rediscovery_uses_saved_token_then_fresh_wifi_credentials() {
    block_on(async {
        let mut wrong = candidate(AdvertKind::BasicStandby);
        wrong.local_name = b"other".to_vec();
        let mut ops = vec![
            Op::Scan(Some(wrong)),
            Op::Scan(Some(candidate(AdvertKind::BasicStandby))),
            Op::Connect(None, true),
            Op::Scan(Some(candidate(AdvertKind::Basic))),
            Op::Connect(None, false),
        ];
        ops.extend(registration());
        ops.extend([
            Op::Next(None),
            write(FujiBle::WIFI_WAKE, &[3, 0]),
            Op::Next(Some(vec![2, 128])),
            Op::Next(Some(vec![1, 128])),
            Op::Read(FujiBle::SSID, b"fresh-network\0".to_vec()),
            Op::Read(FujiBle::PASSWORD, b"fresh-password\0".to_vec()),
        ]);
        let mut s = Script::new(ops);
        let result = prepare_wifi_handoff(
            &mut s,
            &basic(),
            "app",
            WifiFunction::InCameraViewing,
            Options::default(),
            limits(),
        )
        .await
        .unwrap();
        assert_eq!(result.credentials.ssid, "fresh-network");
        assert_eq!(result.credentials.password, "fresh-password");
        assert_eq!(
            result.registered.saved,
            match basic() {
                ConnectRequest::Reconnect(p) => p,
                _ => unreachable!(),
            }
        );
        assert!(!format!("{result:?}").contains("fresh"));
        s.done();
    });
}
#[test]
fn secure_bond_verified_before_status_and_ack() {
    block_on(async {
        let request = ConnectRequest::Reconnect(SavedCamera::Secure {
            tag: vec![0, 255, 3],
            bond: vec![7],
        });
        let mut s = Script::new(vec![
            Op::Scan(Some(candidate(AdvertKind::Reconnect))),
            Op::Connect(Some(vec![7]), false),
            Op::Secure,
            Op::Bond(vec![7]),
            Op::Read(FujiBle::SECURE_STATUS, vec![9, 8, 7, 6]),
            write(FujiBle::SECURE_STATUS, &[9, 8, 7, 32]),
            write(FujiBle::IDENTITY, b"app\0"),
        ]);
        connect_registered(&mut s, &request, "app", Options::default(), limits())
            .await
            .unwrap();
        s.done();
    });
}
#[test]
fn wrong_bond_disconnects_without_registration_writes() {
    block_on(async {
        let request = ConnectRequest::Reconnect(SavedCamera::Secure {
            tag: vec![0, 255, 3],
            bond: vec![7],
        });
        let mut s = Script::new(vec![
            Op::Scan(Some(candidate(AdvertKind::Reconnect))),
            Op::Connect(Some(vec![7]), false),
            Op::Secure,
            Op::Bond(vec![8]),
            Op::Disconnect(Ok(())),
        ]);
        let e = connect_registered(&mut s, &request, "app", Options::default(), limits())
            .await
            .unwrap_err();
        assert_eq!(e.reason, WorkflowReason::BondMismatch);
        s.done();
    });
}
#[test]
fn explicit_initial_registration_captures_token_or_bond() {
    block_on(async {
        let mut ops = vec![
            Op::Scan(Some(candidate(AdvertKind::BasicPairing))),
            Op::Connect(None, false),
        ];
        ops.extend(registration());
        let mut s = Script::new(ops);
        let result = connect_registered(
            &mut s,
            &ConnectRequest::RegisterBasic {
                local_name: b"body".to_vec(),
            },
            "app",
            Options::default(),
            limits(),
        )
        .await
        .unwrap();
        assert!(matches!(
            result.saved,
            SavedCamera::Basic {
                token: [1, 2, 3, 4],
                ..
            }
        ));
        s.done();
        let mut s = Script::new(vec![
            Op::Scan(Some(candidate(AdvertKind::SecurePairing))),
            Op::Connect(None, false),
            Op::Secure,
            Op::Bond(vec![42]),
            Op::Read(FujiBle::SECURE_STATUS, vec![1, 2, 3, 4]),
            write(FujiBle::SECURE_STATUS, &[1, 2, 3, 32]),
            write(FujiBle::IDENTITY, b"app\0"),
        ]);
        let result = connect_registered(
            &mut s,
            &ConnectRequest::RegisterSecure {
                tag: vec![0, 255, 3],
            },
            "app",
            Options::default(),
            limits(),
        )
        .await
        .unwrap();
        assert!(matches!(result.saved,SavedCamera::Secure{bond,..} if bond==vec![42]));
        s.done();
    });
}
#[test]
fn registration_failure_keeps_cleanup_error_and_never_retries() {
    block_on(async {
        let mut s = Script::new(vec![
            Op::Scan(Some(candidate(AdvertKind::Basic))),
            Op::Connect(None, false),
            Op::Write(
                FujiBle::BASIC_TOKEN,
                vec![1, 2, 3, 4],
                Err(Error::Transport("SECRET token".into())),
            ),
            Op::Disconnect(Err(Error::Transport("SECRET address".into()))),
        ]);
        let e = connect_registered(&mut s, &basic(), "app", Options::default(), limits())
            .await
            .unwrap_err();
        assert_eq!(e.phase, Phase::Register);
        assert!(e.cleanup_error.is_some());
        assert!(!format!("{e:?} {e}").contains("SECRET"));
        s.done();
    });
}
#[test]
fn wifi_failure_disconnects_without_relaunch() {
    block_on(async {
        let mut ops = vec![
            Op::Scan(Some(candidate(AdvertKind::BasicPairing))),
            Op::Connect(None, false),
        ];
        ops.extend(registration());
        ops.extend([
            Op::Next(None),
            write(FujiBle::WIFI_WAKE, &[4, 0]),
            Op::Next(Some(vec![0, 0])),
            Op::Disconnect(Ok(())),
        ]);
        let mut s = Script::new(ops);
        let e = prepare_wifi_handoff(
            &mut s,
            &ConnectRequest::RegisterBasic {
                local_name: b"body".to_vec(),
            },
            "app",
            WifiFunction::RemoteShooting,
            Options::default(),
            limits(),
        )
        .await
        .unwrap_err();
        assert_eq!(e.phase, Phase::WakeWifi);
        assert_eq!(e.cause, Some(Error::Busy));
        assert_eq!(
            e.saved.as_deref(),
            Some(&SavedCamera::Basic {
                local_name: b"body".to_vec(),
                token: [1, 2, 3, 4],
            })
        );
        assert!(!format!("{e:?}").contains("body"));
        s.done();
    });
}
#[test]
fn bounded_retries_scanning_and_invalid_input() {
    block_on(async {
        let mut s = Script::new(vec![
            Op::Scan(Some(candidate(AdvertKind::BasicStandby))),
            Op::Connect(None, true),
            Op::Scan(Some(candidate(AdvertKind::BasicStandby))),
            Op::Connect(None, true),
        ]);
        assert_eq!(
            connect_registered(&mut s, &basic(), "app", Options::default(), limits())
                .await
                .unwrap_err()
                .reason,
            WorkflowReason::Exhausted
        );
        s.done();
        let mut s = Script::new(vec![Op::Scan(None)]);
        assert_eq!(
            connect_registered(&mut s, &basic(), "app", Options::default(), limits())
                .await
                .unwrap_err()
                .reason,
            WorkflowReason::NotFound
        );
        s.done();
        let mut s = Script::new(vec![]);
        assert_eq!(
            connect_registered(&mut s, &basic(), "", Options::default(), limits())
                .await
                .unwrap_err()
                .phase,
            Phase::Validate
        );
        s.done();
        let mut s = Script::new(vec![Op::Scan(Some(candidate(AdvertKind::Other)))]);
        assert_eq!(
            connect_registered(
                &mut s,
                &basic(),
                "app",
                Options::default(),
                WorkflowLimits {
                    observations: 1,
                    ..limits()
                }
            )
            .await
            .unwrap_err()
            .reason,
            WorkflowReason::Exhausted
        );
        s.done();
    });
}
#[test]
fn selection_requires_full_identity_and_matching_token() {
    let mut c = candidate(AdvertKind::BasicStandby);
    assert!(basic().matches(&c));
    c.advertisement.token = Some([9; 4]);
    assert!(!basic().matches(&c));
    let request = ConnectRequest::Reconnect(SavedCamera::Secure {
        tag: vec![0, 255, 3],
        bond: vec![7],
    });
    let mut c = candidate(AdvertKind::Reconnect);
    assert!(request.matches(&c));
    c.advertisement.tag.push(0);
    assert!(!request.matches(&c));
    assert!(!request.matches(&candidate(AdvertKind::SecurePairing)));
    assert!(!format!("{:?}", basic()).contains("body"));
    assert!(!format!("{c:?}").contains("255"));
}
