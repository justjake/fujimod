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
    Prompt(Uuid, Result<(), Error>),
    Bond(Vec<u8>),
    Write(Uuid, Vec<u8>, Result<(), Error>),
    Read(Uuid, Vec<u8>),
    Next(Option<Vec<u8>>),
    Value(Uuid, Option<Vec<u8>>),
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
    async fn subscribe(&self, id: Uuid, indication: bool) -> Result<(), Error> {
        if matches!(id, FujiBle::DATE_SYNC_STATE | FujiBle::GEOTAG_UPDATE) {
            assert!(!indication);
            if let Op::Prompt(expected, result) = self.pop() {
                assert_eq!(id, expected);
                return result;
            }
            panic!("unexpected sync prompt");
        }
        Ok(())
    }
    async fn next_value(&self, id: Uuid, _: Duration) -> Result<Option<Vec<u8>>, Error> {
        match self.pop() {
            Op::Next(v) => {
                assert_eq!(id, FujiBle::INDICATION_1);
                Ok(v)
            }
            Op::Value(expected, v) => {
                assert_eq!(id, expected);
                Ok(v)
            }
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
        let registered = connect_registered(&mut s, &basic(), "app", Options::default(), limits())
            .await
            .unwrap();
        let persisted = registered.saved().clone();
        let result = registered
            .launch_wifi(
                &mut s,
                WifiRequest {
                    function: WifiFunction::InCameraViewing,
                    open_network: OpenNetworkPolicy::Reject,
                },
            )
            .await
            .unwrap();
        assert_eq!(result.registered.saved(), &persisted);
        assert_eq!(result.credentials.ssid, "fresh-network");
        assert_eq!(
            result.credentials.authentication,
            WifiAuthentication::Passphrase("fresh-password".into())
        );
        assert_eq!(result.function, WifiFunction::InCameraViewing);
        assert_eq!(result.registered.client_name(), "app");
        assert_eq!(
            result.registered.saved().clone(),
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
            result.saved().clone(),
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
            Op::Prompt(FujiBle::DATE_SYNC_STATE, Ok(())),
            Op::Prompt(FujiBle::GEOTAG_UPDATE, Ok(())),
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
        assert!(matches!(result.saved().clone(),SavedCamera::Secure{bond,..} if bond==vec![42]));
        s.done();
    });
}
#[test]
fn partial_pairing_prompt_setup_disconnects_without_replaying_registration() {
    block_on(async {
        let mut s = Script::new(vec![
            Op::Scan(Some(candidate(AdvertKind::SecurePairing))),
            Op::Connect(None, false),
            Op::Secure,
            Op::Bond(vec![42]),
            Op::Read(FujiBle::SECURE_STATUS, vec![1, 2, 3, 4]),
            write(FujiBle::SECURE_STATUS, &[1, 2, 3, 32]),
            write(FujiBle::IDENTITY, b"app\0"),
            Op::Prompt(FujiBle::DATE_SYNC_STATE, Ok(())),
            Op::Prompt(FujiBle::GEOTAG_UPDATE, Err(Error::Unsupported)),
            Op::Disconnect(Ok(())),
        ]);
        let error = connect_registered(
            &mut s,
            &ConnectRequest::RegisterSecure {
                tag: vec![0, 255, 3],
            },
            "app",
            Options::default(),
            limits(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.phase, Phase::Register);
        assert!(error.cleanup_error.is_none());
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
            WifiRequest {
                function: WifiFunction::RemoteShooting,
                open_network: OpenNetworkPolicy::Reject,
            },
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

fn bound_prep(request: Uuid, state: Uuid) -> Vec<Op> {
    vec![
        Op::Value(state, None),
        Op::Value(FujiBle::FILE_TRANSACTION_STATE, None),
        write(request, &[1, 0]),
        Op::Value(state, Some(vec![1, 0])),
        write(FujiBle::FILE_PARTIAL_SIZE, &120u32.to_le_bytes()),
        write(FujiBle::FILE_INDEX, &[0; 4]),
    ]
}
fn bound_info() -> Vec<u8> {
    let mut info = vec![0; 44];
    info[..10].copy_from_slice(b"backup.dat");
    info[40..].copy_from_slice(&3u32.to_le_bytes());
    info
}
fn bound_download() -> Vec<Op> {
    let mut ops = bound_prep(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE);
    ops.extend([
        Op::Value(FujiBle::FILE_TRANSACTION_STATE, Some(vec![1, 0])),
        Op::Read(
            FujiBle::FILE_PARTIAL_DATA,
            vec![255, 255, 5, 0, 0, 0, 1, 2, 3, 6, 0],
        ),
        Op::Value(FujiBle::FILE_TRANSACTION_STATE, Some(vec![3, 0])),
        Op::Read(FujiBle::FILE_INFORMATION, bound_info()),
        write(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]),
    ]);
    ops
}
fn bound_upload() -> Vec<Op> {
    let mut ops = bound_prep(RESTORE_REQUEST, RESTORE_STATE);
    ops.extend([
        write(FujiBle::FILE_INFORMATION, &bound_info()),
        Op::Value(FujiBle::FILE_TRANSACTION_STATE, Some(vec![1, 0])),
        write(
            FujiBle::FILE_PARTIAL_DATA,
            &restore_frames(&[1, 2, 3]).unwrap()[0],
        ),
        Op::Value(FujiBle::FILE_TRANSACTION_STATE, Some(vec![3, 0])),
        write(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]),
    ]);
    ops
}
fn artifact_limits() -> PayloadLimits {
    PayloadLimits {
        wire_bytes: 4096,
        expanded_bytes: 4096,
    }
}
async fn registered_script(remaining: Vec<Op>) -> (Script, Registered<Script>) {
    let mut ops = vec![
        Op::Scan(Some(candidate(AdvertKind::Basic))),
        Op::Connect(None, false),
    ];
    ops.extend(registration());
    ops.extend(remaining);
    let mut script = Script::new(ops);
    let camera = connect_registered(&mut script, &basic(), "app", Options::default(), limits())
        .await
        .unwrap();
    (script, camera)
}
#[test]
fn bound_backup_persists_reopens_and_restores_on_new_registered_session() {
    block_on(async {
        use fujimod_fuji_bluetooth::bound_backup::*;
        let firmware = Uuid::from_u128(0x00002a26_0000_1000_8000_00805f9b34fb);
        let model = Uuid::from_u128(0x00002a24_0000_1000_8000_00805f9b34fb);
        let serial = Uuid::from_u128(0x00002a25_0000_1000_8000_00805f9b34fb);
        let mut ops = vec![
            Op::Read(model, b"Synthetic".to_vec()),
            Op::Read(serial, b"TEST-000".to_vec()),
            Op::Read(firmware, b"1.32".to_vec()),
        ];
        ops.extend(bound_download());
        let (s, mut camera) = registered_script(ops).await;
        let artifact = camera
            .backup_bound(BindingChecks {
                model: true,
                serial: true,
                firmware: true,
            })
            .await
            .unwrap();
        s.done();
        let persisted = artifact.to_bytes(artifact_limits()).unwrap();
        let reopened =
            BoundBackup::from_bytes(&persisted, camera.saved(), artifact_limits()).unwrap();
        assert_eq!(reopened.backup(), artifact.backup());
        let approval = reopened.review(artifact_limits()).unwrap().approve();
        assert_eq!(reopened.observations().len(), 3);
        let mut ops = vec![
            Op::Read(model, b"Synthetic".to_vec()),
            Op::Read(serial, b"TEST-000".to_vec()),
            Op::Read(firmware, b"1.32".to_vec()),
        ];
        ops.extend(bound_upload());
        let (s, mut camera) = registered_script(ops).await;
        camera.restore_approved(&approval).await.unwrap();
        s.done();
        let mut ops = vec![
            Op::Read(model, b"Synthetic".to_vec()),
            Op::Read(serial, b"TEST-000".to_vec()),
            Op::Read(firmware, b"1.32".to_vec()),
        ];
        ops.extend(bound_download());
        let (s, mut reconnected) = registered_script(ops).await;
        assert!(
            reconnected
                .verify_restored(&approval)
                .await
                .unwrap()
                .verification()
                .is_exact()
        );
        s.done();
        for text in [
            format!("{artifact:?}"),
            format!("{approval:?}"),
            format!(
                "{:?}",
                approval.artifact().review(artifact_limits()).unwrap()
            ),
        ] {
            assert!(!text.contains("body"));
            assert!(!text.contains("1.32"));
            assert!(!text.contains("1, 2, 3"));
        }
    });
}
#[test]
fn bound_restore_rejects_other_registration_before_io_and_changed_firmware_before_write() {
    block_on(async {
        use fujimod_fuji_bluetooth::bound_backup::*;
        let firmware = Uuid::from_u128(0x00002a26_0000_1000_8000_00805f9b34fb);
        let mut ops = vec![Op::Read(firmware, b"1.32".to_vec())];
        ops.extend(bound_download());
        let (s, mut camera) = registered_script(ops).await;
        let artifact = camera
            .backup_bound(BindingChecks {
                firmware: true,
                ..Default::default()
            })
            .await
            .unwrap();
        s.done();
        let approved = artifact.review(artifact_limits()).unwrap().approve();
        let mut ops = vec![
            Op::Scan(Some(candidate(AdvertKind::Basic))),
            Op::Connect(None, false),
        ];
        ops.extend([
            write(FujiBle::BASIC_TOKEN, &[9; 4]),
            write(FujiBle::IDENTITY, b"app\0"),
        ]);
        let mut s = Script::new(ops);
        let mut other = connect_registered(
            &mut s,
            &ConnectRequest::Reconnect(SavedCamera::Basic {
                local_name: b"body".to_vec(),
                token: [9; 4],
            }),
            "app",
            Options::default(),
            limits(),
        )
        .await
        .unwrap();
        assert_eq!(
            other.restore_approved(&approved).await.unwrap_err().0,
            Error::Invalid("registered camera mismatch")
        );
        assert_eq!(
            other.verify_restored(&approved).await.unwrap_err().0,
            Error::Invalid("registered camera mismatch")
        );
        s.done();
        let (s, mut changed) = registered_script(vec![Op::Read(firmware, b"1.33".to_vec())]).await;
        assert!(changed.restore_approved(&approved).await.is_err());
        s.done();
    });
}
#[test]
fn bound_review_owns_exact_payload_and_rejects_inconsistent_metadata() {
    block_on(async {
        use fujimod_fuji_bluetooth::bound_backup::*;
        let (s, mut camera) = registered_script(bound_download()).await;
        let artifact = camera.backup_bound(BindingChecks::default()).await.unwrap();
        s.done();
        let approved = artifact.review(artifact_limits()).unwrap().approve();
        assert_eq!(approved.artifact().backup().data, [1, 2, 3]);
        let bytes = artifact.to_bytes(artifact_limits()).unwrap();
        assert!(!bytes.windows(4).any(|w| w == [1, 2, 3, 4] || w == b"body"));
        let wrong = SavedCamera::Basic {
            local_name: b"body".to_vec(),
            token: [9; 4],
        };
        assert!(BoundBackup::from_bytes(&bytes, &wrong, artifact_limits()).is_err());
        for end in 0..bytes.len() {
            assert!(
                BoundBackup::from_bytes(&bytes[..end], camera.saved(), artifact_limits()).is_err()
            );
        }
        let mut bad = bytes.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(BoundBackup::from_bytes(&bad, camera.saved(), artifact_limits()).is_err());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(BoundBackup::from_bytes(&trailing, camera.saved(), artifact_limits()).is_err());
        assert!(
            artifact
                .review(PayloadLimits {
                    wire_bytes: 2,
                    expanded_bytes: 3
                })
                .is_err()
        );
        assert!(!format!("{:?}", BoundError(Error::Transport("SECRET".into()))).contains("SECRET"));
    });
}

#[async_trait]
impl background_sync::SyncClient for Script {
    async fn unsubscribe(&self, id: Uuid) -> Result<(), Error> {
        assert_eq!(id, FujiBle::DATE_SYNC_STATE);
        Ok(())
    }
}

#[test]
fn clock_service_returns_the_same_registration_for_wifi_handoff() {
    use background_sync::{Config, Service};
    block_on(async {
        let (script, registered) =
            registered_script(vec![Op::Prompt(FujiBle::DATE_SYNC_STATE, Ok(()))]).await;
        let saved = registered.saved().clone();
        let name = registered.client_name().to_owned();
        let mut config = Config {
            clock: true,
            location: false,
            maximum_fix_age: Duration::ZERO,
            wait_timeout: Duration::ZERO,
        };
        let (_, registered) = *Service::from_registered(registered, config).unwrap_err();
        config.wait_timeout = Duration::from_secs(1);
        let mut service = Service::from_registered(registered, config).unwrap();
        service.start(std::future::pending()).await.unwrap();
        assert_eq!(service.saved(), Some(&saved));
        let mut service = *service.into_registered().unwrap_err();
        assert!(service.stop().await.is_empty());
        let registered = service.into_registered().unwrap();
        assert_eq!(registered.saved(), &saved);
        assert_eq!(registered.client_name(), name);
        script.done();
    })
}

#[test]
fn remote_buttons_preserve_registration_and_refuse_return_until_release() {
    use remote::{ButtonState, RemoteButtons};
    block_on(async {
        let (script, registered) = registered_script(vec![
            write(SHUTTER, &[1, 0]),
            write(SHUTTER, &[3, 0]),
            write(SHUTTER, &[1, 0]),
            Op::Write(SHUTTER, vec![0, 0], Err(Error::Busy)),
            write(SHUTTER, &[1, 0]),
            write(SHUTTER, &[0, 0]),
        ])
        .await;
        let saved = registered.saved().clone();
        let name = registered.client_name().to_owned();
        let (_, registered) =
            *RemoteButtons::from_registered(registered, Duration::ZERO).unwrap_err();
        let mut remote =
            RemoteButtons::from_registered(registered, Duration::from_secs(1)).unwrap();
        assert_eq!(remote.saved(), Some(&saved));
        assert!(!format!("{remote:?}").contains(&name));
        remote.focus().await.unwrap();
        let mut remote = *remote.into_registered().unwrap_err();
        assert_eq!(remote.state(), ButtonState::FocusHeld);
        remote.release().await.unwrap_err();
        let mut remote = *remote.into_registered().unwrap_err();
        assert_eq!(remote.state(), ButtonState::ReleaseRequired);
        remote.release().await.unwrap();
        let registered = remote.into_registered().unwrap();
        assert_eq!(registered.saved(), &saved);
        assert_eq!(registered.client_name(), name);
        let (camera, _) = registered.into_parts();
        assert!(
            RemoteButtons::new(camera, Duration::from_secs(1))
                .unwrap()
                .into_registered()
                .is_err()
        );
        script.done();
    });
}

fn readback_download(data: &[u8], format: TransferFormat) -> Vec<Op> {
    let wire = encode_payload(data, format, artifact_limits()).unwrap();
    let frames = restore_frames(&wire).unwrap();
    assert_eq!(frames.len(), 1);
    let mut info = bound_info();
    info[40..].copy_from_slice(&(data.len() as u32).to_le_bytes());
    let mut ops = bound_prep(FujiBle::BACKUP_REQUEST, FujiBle::BACKUP_STATE);
    ops.extend([
        Op::Value(FujiBle::FILE_TRANSACTION_STATE, Some(vec![1, 0])),
        Op::Read(FujiBle::FILE_PARTIAL_DATA, frames[0].clone()),
        Op::Value(FujiBle::FILE_TRANSACTION_STATE, Some(vec![3, 0])),
        Op::Read(FujiBle::FILE_INFORMATION, info),
        write(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]),
    ]);
    ops
}
#[test]
fn reconnect_readback_compares_expanded_data_and_retains_fresh_artifact() {
    use bound_backup::*;
    block_on(async {
        let (script, mut camera) = registered_script(bound_download()).await;
        let expected = camera.backup_bound(BindingChecks::default()).await.unwrap();
        script.done();
        let approval = expected.review(artifact_limits()).unwrap().approve();
        for (bytes, format, differences) in [
            (vec![1, 2, 3], TransferFormat::Zlib, 0),
            (vec![1, 9, 3], TransferFormat::Plain, 1),
            (vec![1, 2], TransferFormat::Plain, 1),
            (vec![8, 2, 3, 4], TransferFormat::Zlib, 2),
        ] {
            let (script, mut reconnected) =
                registered_script(readback_download(&bytes, format)).await;
            let readback = reconnected.verify_restored(&approval).await.unwrap();
            assert_eq!(readback.verification().expected_bytes, 3);
            assert_eq!(readback.verification().observed_bytes, bytes.len());
            assert_eq!(readback.verification().differing_bytes, differences);
            assert_eq!(readback.verification().is_exact(), differences == 0);
            let artifact = readback.artifact();
            assert_eq!(artifact.backup().format, format);
            assert_eq!(artifact.backup().data, bytes);
            let persisted = artifact.to_bytes(artifact_limits()).unwrap();
            let reopened =
                BoundBackup::from_bytes(&persisted, reconnected.saved(), artifact_limits())
                    .unwrap();
            assert_eq!(
                approval
                    .verify_readback(&reopened, artifact_limits())
                    .unwrap(),
                *readback.verification()
            );
            assert!(
                approval
                    .verify_readback(
                        &reopened,
                        PayloadLimits {
                            wire_bytes: 1,
                            expanded_bytes: 1
                        }
                    )
                    .is_err()
            );
            let debug = format!("{readback:?}");
            for private in ["backup.dat", "body", "1, 2, 3"] {
                assert!(!debug.contains(private));
            }
            assert_eq!(readback.into_artifact().registered(), reconnected.saved());
            script.done();
        }
    });
}
#[test]
fn readback_requires_exact_optional_observations_before_download() {
    use bound_backup::*;
    block_on(async {
        let firmware = Uuid::from_u128(0x00002a26_0000_1000_8000_00805f9b34fb);
        let mut ops = vec![Op::Read(firmware, b"1.32".to_vec())];
        ops.extend(bound_download());
        let (script, mut camera) = registered_script(ops).await;
        let expected = camera
            .backup_bound(BindingChecks {
                firmware: true,
                ..Default::default()
            })
            .await
            .unwrap();
        let approval = expected.review(artifact_limits()).unwrap().approve();
        script.done();
        let (script, mut camera) =
            registered_script(vec![Op::Read(firmware, b"1.33".to_vec())]).await;
        assert!(camera.verify_restored(&approval).await.is_err());
        script.done();
        let mut ops = vec![Op::Read(firmware, b"1.32".to_vec())];
        ops.extend(bound_download());
        let (script, mut camera) = registered_script(ops).await;
        assert!(
            camera
                .verify_restored(&approval)
                .await
                .unwrap()
                .verification()
                .is_exact()
        );
        script.done();
        let (script, mut camera) = registered_script(bound_download()).await;
        let unbound = camera.backup_bound(BindingChecks::default()).await.unwrap();
        assert!(
            approval
                .verify_readback(&unbound, artifact_limits())
                .is_err()
        );
        script.done();
    });
}

#[test]
fn readback_validates_approved_payload_against_new_session_limits_before_io() {
    use bound_backup::*;
    block_on(async {
        let (script, mut camera) = registered_script(bound_download()).await;
        let approval = camera
            .backup_bound(BindingChecks::default())
            .await
            .unwrap()
            .review(artifact_limits())
            .unwrap()
            .approve();
        script.done();
        let mut ops = vec![
            Op::Scan(Some(candidate(AdvertKind::Basic))),
            Op::Connect(None, false),
        ];
        ops.extend(registration());
        let mut script = Script::new(ops);
        let mut camera = connect_registered(
            &mut script,
            &basic(),
            "app",
            Options {
                max_expanded_size: 2,
                ..Default::default()
            },
            limits(),
        )
        .await
        .unwrap();
        assert_eq!(
            camera.verify_restored(&approval).await.unwrap_err().0,
            Error::Limit
        );
        script.done();
    });
}
