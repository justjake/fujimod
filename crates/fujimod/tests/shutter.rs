use fujimod::camera::{bluetooth as ble, fuji, ptp, shutter, wireless};
use futures_lite::{
    future::{block_on, pending, poll_once},
    io::Cursor,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Default)]
struct Gatt {
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
    hold: bool,
    fail: bool,
    lose_press_ack: bool,
}
#[async_trait::async_trait]
impl ble::GattClient for Gatt {
    async fn has(&self, _: ble::Uuid) -> Result<bool, ble::Error> {
        Ok(true)
    }
    async fn secure(&self) -> Result<(), ble::Error> {
        panic!()
    }
    async fn read(&self, _: ble::Uuid) -> Result<Vec<u8>, ble::Error> {
        panic!()
    }
    async fn write(&self, id: ble::Uuid, b: &[u8]) -> Result<(), ble::Error> {
        if id == ble::SHUTTER {
            self.writes.lock().unwrap().push(b.to_vec());
            // Record delivery before losing the acknowledgment: the camera may
            // have acted even though the caller cannot establish completion.
            if self.lose_press_ack && b == [2, 0] {
                return Err(ble::Error::Timeout(id));
            }
            if self.fail && b == [2, 0] {
                return Err(ble::Error::Busy);
            }
        }
        Ok(())
    }
    async fn subscribe(&self, _: ble::Uuid, _: bool) -> Result<(), ble::Error> {
        Ok(())
    }
    async fn next_value(&self, _: ble::Uuid, _: Duration) -> Result<Option<Vec<u8>>, ble::Error> {
        Ok(None)
    }
    async fn delay(&self, _: Duration) -> Result<(), ble::Error> {
        if self.hold {
            pending::<()>().await;
        }
        Ok(())
    }
    fn maximum_write_len(&self) -> usize {
        512
    }
}
struct Platform(Gatt);
#[async_trait::async_trait]
impl ble::workflow::BlePlatform for Platform {
    type Peer = ();
    type Gatt = Gatt;
    async fn next_candidate(
        &mut self,
        _: Duration,
    ) -> Result<Option<ble::workflow::Candidate<()>>, ble::Error> {
        Ok(Some(ble::workflow::Candidate {
            peer: (),
            local_name: b"TEST".to_vec(),
            advertisement: ble::Advertisement {
                kind: ble::AdvertKind::Basic,
                tag: vec![],
                token: Some([1, 2, 3, 4]),
            },
        }))
    }
    async fn connect(
        &mut self,
        _: &(),
        _: Option<&[u8]>,
        _: Duration,
    ) -> Result<ble::workflow::Connection<Gatt>, ble::Error> {
        Ok(ble::workflow::Connection::Connected(self.0.clone()))
    }
    async fn bond(&mut self, _: &Gatt) -> Result<Vec<u8>, ble::Error> {
        panic!()
    }
    async fn disconnect(&mut self, _: &Gatt) -> Result<(), ble::Error> {
        Ok(())
    }
}
async fn buttons(gatt: Gatt) -> ble::remote::RemoteButtons<Gatt> {
    use ble::workflow::*;
    let registered = connect_registered(
        &mut Platform(gatt),
        &ConnectRequest::Reconnect(SavedCamera::Basic {
            local_name: b"TEST".to_vec(),
            token: [1, 2, 3, 4],
        }),
        "TESTAPP",
        ble::Options::default(),
        WorkflowLimits {
            observations: 1,
            connection_attempts: 1,
            scan_timeout: Duration::from_secs(1),
            connect_timeout: Duration::from_secs(1),
        },
    )
    .await
    .unwrap();
    ble::remote::RemoteButtons::from_registered(registered, Duration::from_secs(1)).unwrap()
}
fn pulse() -> ble::remote::PulseTiming {
    ble::remote::PulseTiming {
        focus_hold: None,
        shutter_hold: Duration::from_millis(1),
    }
}
#[test]
fn bluetooth_releases_preserves_registration_and_never_retries() {
    block_on(async {
        for fail in [false, true] {
            let gatt = Gatt {
                fail,
                ..Default::default()
            };
            let mut remote = buttons(gatt.clone()).await;
            let mut action = shutter::bluetooth(&mut remote, pulse()).unwrap();
            fn send<T: Send>(_: &T) {}
            send(&action);
            assert_eq!(action.fire().await.is_ok(), !fail);
            assert!(action.fire().await.is_err());
            drop(action);
            assert_eq!(
                *gatt.writes.lock().unwrap(),
                vec![vec![1, 0], vec![2, 0], vec![1, 0], vec![0, 0]]
            );
            assert_eq!(remote.state(), ble::remote::ButtonState::Idle);
            assert_eq!(remote.into_registered().unwrap().client_name(), "TESTAPP");
        }
    });
}
#[test]
fn lost_bluetooth_press_ack_cleans_up_without_retry_on_reconnect() {
    block_on(async {
        let gatt = Gatt {
            lose_press_ack: true,
            ..Default::default()
        };
        let mut remote = buttons(gatt.clone()).await;
        let mut action = shutter::bluetooth(&mut remote, pulse()).unwrap();
        let failure = action.fire().await.unwrap_err();
        assert!(failure.action_may_have_run);
        assert_eq!(action.state(), shutter::State::Failed);
        assert!(matches!(
            action.fire().await.unwrap_err().cause,
            shutter::Cause::AlreadyAttempted
        ));
        drop(action);
        let expected = vec![vec![1, 0], vec![2, 0], vec![1, 0], vec![0, 0]];
        assert_eq!(*gatt.writes.lock().unwrap(), expected);
        assert_eq!(remote.state(), ble::remote::ButtonState::Idle);
        drop(remote.into_registered().unwrap());

        // A fresh registered connection shares the observed camera transcript.
        // Reconnecting alone must not recreate or retry the uncertain action.
        let reconnected = buttons(gatt.clone()).await;
        assert_eq!(reconnected.state(), ble::remote::ButtonState::Idle);
        assert_eq!(*gatt.writes.lock().unwrap(), expected);
        assert_eq!(
            gatt.writes
                .lock()
                .unwrap()
                .iter()
                .filter(|b| b.as_slice() == [2, 0])
                .count(),
            1
        );
    });
}

#[test]
fn dropped_pulse_is_latched_and_held_owner_cannot_be_reused() {
    block_on(async {
        let gatt = Gatt {
            hold: true,
            ..Default::default()
        };
        let mut remote = buttons(gatt.clone()).await;
        let mut action = shutter::bluetooth(&mut remote, pulse()).unwrap();
        let mut fire = Box::pin(action.fire());
        assert!(poll_once(fire.as_mut()).await.is_none());
        drop(fire);
        assert_eq!(action.state(), shutter::State::Attempted);
        assert!(action.fire().await.is_err());
        drop(action);
        assert!(shutter::bluetooth(&mut remote, pulse()).is_err());
        remote.release().await.unwrap();
        assert_eq!(
            *gatt.writes.lock().unwrap(),
            vec![vec![1, 0], vec![2, 0], vec![1, 0], vec![0, 0]]
        );
        let mut unregistered = ble::remote::RemoteButtons::new(
            ble::Camera::new(Gatt::default(), ble::Options::default()),
            Duration::from_secs(1),
        )
        .unwrap();
        assert!(shutter::bluetooth(&mut unregistered, pulse()).is_err());
    });
}

#[derive(Default)]
struct Peer {
    commands: Arc<Mutex<Vec<u16>>>,
    gestures: Arc<Mutex<Vec<u16>>>,
    fail_shot: bool,
    priority: u16,
}
impl ptp::TransactionHandler for Peer {
    async fn transact(
        &mut self,
        c: ptp::Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> ptp::Result<Vec<ptp::Container<Vec<u8>>>> {
        self.commands.lock().unwrap().push(c.code);
        let mut response = ptp::RESPONSE_OK;
        let mut out = vec![];
        let prop = c
            .payload
            .get(..4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        if c.code == ptp::SET_DEVICE_PROP_VALUE && prop == Some(0xd207) {
            self.priority =
                u16::from_le_bytes(data.as_ref().unwrap().as_slice().try_into().unwrap());
        }
        if c.code == ptp::SET_DEVICE_PROP_VALUE && prop == Some(0xd208) {
            let b = data.unwrap();
            let gesture = u16::from_le_bytes(b.try_into().unwrap());
            self.gestures.lock().unwrap().push(gesture);
            if gesture == 0x304 && self.fail_shot {
                response = 0x2002;
            }
        }
        if c.code == ptp::GET_DEVICE_PROP_VALUE || c.code == 0x902b {
            let bytes = match prop {
                Some(0xd16e) => 5u16.to_le_bytes().to_vec(),
                Some(0xd207) => (if self.priority == 0 { 2 } else { self.priority })
                    .to_le_bytes()
                    .to_vec(),
                Some(0xd209) => 2u16.to_le_bytes().to_vec(),
                Some(0xd212) => vec![0, 0],
                _ => vec![0; 4],
            };
            out.push(ptp::Container {
                kind: ptp::ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload: bytes,
            });
        }
        out.push(ptp::Container {
            kind: ptp::ContainerKind::Response,
            code: response,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(out)
    }
}
fn timing() -> fuji::tether::Timing {
    fuji::tether::Timing {
        settle: Duration::ZERO,
        poll: Duration::ZERO,
        attempts: 1,
    }
}
#[test]
fn tether_trigger_never_reads_or_deletes_pending_files_and_cleans_errors() {
    block_on(async {
        for fail_shot in [false, true] {
            let peer = Peer {
                fail_shot,
                ..Default::default()
            };
            let commands = peer.commands.clone();
            let gestures = peer.gestures.clone();
            let mut session = ptp::Session::attached(ptp::ManagedTransport::new(peer), 1);
            let mut tether = fuji::tether::Tether::usb(&mut session, timing())
                .await
                .unwrap();
            let mut action = shutter::tether(&mut tether).unwrap();
            assert_eq!(action.fire().await.is_ok(), !fail_shot);
            assert!(action.fire().await.is_err());
            drop(action);
            assert_eq!(
                *gestures.lock().unwrap(),
                if fail_shot {
                    vec![0x200, 0x304, 4]
                } else {
                    vec![0x200, 0x304]
                }
            );
            assert!(!commands.lock().unwrap().iter().any(|c| matches!(
                *c,
                ptp::GET_OBJECT_HANDLES | ptp::GET_OBJECT | ptp::DELETE_OBJECT
            )));
            tether.half_press().await.unwrap();
            assert!(shutter::tether(&mut tether).is_err());
            tether.let_go().await.unwrap();
            tether.release().await.unwrap();
            let before = commands.lock().unwrap().len();
            let mut action = shutter::tether(&mut tether).unwrap();
            assert!(action.fire().await.is_err());
            assert_eq!(commands.lock().unwrap().len(), before);
        }
    });
}
struct Sockets;
impl wireless::remote_session::Connector for Sockets {
    type Stream = Cursor<Vec<u8>>;
    async fn connect(&mut self, _: u16) -> wireless::Result<Self::Stream> {
        Ok(Cursor::new(vec![]))
    }
}
#[test]
fn legacy_wifi_keeps_pending_capture_and_xapp_is_not_synthesized() {
    block_on(async {
        use wireless::remote_session::*;
        let peer = Peer::default();
        let commands = peer.commands.clone();
        let mut remote = Shooting::new(
            ptp::Session::attached(ptp::ManagedTransport::new(peer), 1),
            Entry::LegacyDirect,
        );
        let streams = remote
            .start(&mut Sockets, 1024, Duration::from_secs(1), pending())
            .await
            .unwrap();
        let mut action = shutter::legacy_wifi(&mut remote, Duration::from_secs(1)).unwrap();
        assert_eq!(
            action.fire().await.unwrap().source,
            shutter::Source::LegacyWifi
        );
        assert!(action.fire().await.is_err());
        drop(action);
        assert!(remote.capture_pending());
        assert!(shutter::legacy_wifi(&mut remote, Duration::from_secs(1)).is_err());
        assert_eq!(
            commands
                .lock()
                .unwrap()
                .iter()
                .filter(|&&c| c == ptp::INITIATE_CAPTURE)
                .count(),
            1
        );
        drop(streams);
        let mut xapp = Shooting::new(
            ptp::Session::attached(ptp::ManagedTransport::new(Peer::default()), 1),
            Entry::XApp,
        );
        let _streams = xapp
            .start(&mut Sockets, 1024, Duration::from_secs(1), pending())
            .await
            .unwrap();
        let mut action = shutter::legacy_wifi(&mut xapp, Duration::from_secs(1)).unwrap();
        assert!(action.fire().await.is_err());
    });
}
