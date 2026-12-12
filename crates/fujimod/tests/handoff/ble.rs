//! Synthetic basic-camera BLE handoff for cross-transport integration tests.
use async_trait::async_trait;
use fujimod::camera::bluetooth::{workflow::*, *};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Debug)]
enum Op {
    Write(Uuid, Vec<u8>),
    Next(Option<Vec<u8>>),
    Read(Uuid, Vec<u8>),
}
pub struct Gatt(Arc<Mutex<VecDeque<Op>>>);
impl Gatt {
    fn pop(&self) -> Op {
        self.0
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected BLE I/O")
    }
}
#[async_trait]
impl GattClient for Gatt {
    async fn has(&self, id: Uuid) -> Result<bool, Error> {
        Ok(id != FujiBle::PASSWORD)
    }
    async fn secure(&self) -> Result<(), Error> {
        panic!("basic fixture cannot bond")
    }
    async fn read(&self, id: Uuid) -> Result<Vec<u8>, Error> {
        match self.pop() {
            Op::Read(expected, value) => {
                assert_eq!(id, expected);
                Ok(value)
            }
            op => panic!("expected BLE read, got {op:?}"),
        }
    }
    async fn write(&self, id: Uuid, value: &[u8]) -> Result<(), Error> {
        match self.pop() {
            Op::Write(expected, bytes) => {
                assert_eq!(id, expected);
                assert_eq!(value, bytes);
                Ok(())
            }
            op => panic!("expected BLE write, got {op:?}"),
        }
    }
    async fn subscribe(&self, _: Uuid, _: bool) -> Result<(), Error> {
        Ok(())
    }
    async fn next_value(&self, id: Uuid, timeout: Duration) -> Result<Option<Vec<u8>>, Error> {
        assert_eq!(id, FujiBle::INDICATION_1);
        match self.pop() {
            Op::Next(value) => {
                assert_eq!(timeout.is_zero(), value.is_none());
                Ok(value)
            }
            op => panic!("expected BLE notification, got {op:?}"),
        }
    }
    async fn delay(&self, _: Duration) -> Result<(), Error> {
        panic!("unexpected BLE delay")
    }
    fn maximum_write_len(&self) -> usize {
        512
    }
}
pub struct Platform {
    pub disconnects: usize,
    pub fail_disconnect: bool,
    gatt: Option<Gatt>,
    scanned: bool,
}
#[async_trait]
impl BlePlatform for Platform {
    type Peer = ();
    type Gatt = Gatt;
    async fn next_candidate(&mut self, _: Duration) -> Result<Option<Candidate<()>>, Error> {
        assert!(!self.scanned, "unexpected repeat scan");
        self.scanned = true;
        Ok(Some(Candidate {
            peer: (),
            local_name: b"TEST-CAMERA".to_vec(),
            advertisement: Advertisement {
                kind: AdvertKind::BasicPairing,
                tag: vec![],
                token: Some([1, 2, 3, 4]),
            },
        }))
    }
    async fn connect(
        &mut self,
        _: &(),
        bond: Option<&[u8]>,
        _: Duration,
    ) -> Result<Connection<Gatt>, Error> {
        assert!(self.scanned);
        assert!(bond.is_none());
        Ok(Connection::Connected(
            self.gatt.take().expect("unexpected repeat BLE connection"),
        ))
    }
    async fn bond(&mut self, _: &Gatt) -> Result<Vec<u8>, Error> {
        panic!("basic fixture has no bond")
    }
    async fn disconnect(&mut self, _: &Gatt) -> Result<(), Error> {
        self.disconnects += 1;
        if self.fail_disconnect {
            Err(Error::Transport("synthetic BLE disconnect failure".into()))
        } else {
            Ok(())
        }
    }
}
pub async fn ready(function: WifiFunction) -> (Platform, WifiHandoff<Gatt>) {
    named(function, "TESTAPP").await
}
pub async fn named(function: WifiFunction, name: &str) -> (Platform, WifiHandoff<Gatt>) {
    let ops = Arc::new(Mutex::new(VecDeque::from([
        Op::Write(FujiBle::BASIC_TOKEN, vec![1, 2, 3, 4]),
        Op::Write(FujiBle::IDENTITY, format!("{name}\0").into_bytes()),
        Op::Next(None),
        Op::Write(FujiBle::WIFI_WAKE, (function as u16).to_le_bytes().to_vec()),
        Op::Next(Some(vec![1, 0])),
        Op::Read(FujiBle::SSID, b"TEST-AP\0".to_vec()),
    ])));
    let mut platform = Platform {
        disconnects: 0,
        fail_disconnect: false,
        gatt: Some(Gatt(ops.clone())),
        scanned: false,
    };
    let handoff = prepare_wifi_handoff(
        &mut platform,
        &ConnectRequest::RegisterBasic {
            local_name: b"TEST-CAMERA".to_vec(),
        },
        name,
        WifiRequest {
            function,
            open_network: OpenNetworkPolicy::Allow,
        },
        Options::default(),
        WorkflowLimits {
            observations: 1,
            connection_attempts: 1,
            scan_timeout: Duration::from_secs(1),
            connect_timeout: Duration::from_secs(1),
        },
    )
    .await
    .expect("synthetic BLE handoff");
    assert!(ops.lock().unwrap().is_empty());
    assert_eq!(handoff.credentials.ssid, "TEST-AP");
    assert_eq!(handoff.credentials.authentication, WifiAuthentication::Open);
    assert_eq!(handoff.registered.client_name(), name);
    assert_eq!(handoff.function, function);
    (platform, handoff)
}
