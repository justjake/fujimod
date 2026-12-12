#![cfg(any(
    target_vendor = "apple",
    target_os = "android",
    target_os = "linux",
    target_os = "windows"
))]
//! No manager, adapter discovery, OS backend, or radio is constructed in these tests.
use async_trait::async_trait;
use btleplug::{api::*, platform::PeripheralId};
use fujimod::camera::{
    ble_native::{Bonds, Limits, Platform},
    bluetooth::{
        Error, GattClient, Uuid,
        workflow::{BlePlatform, Connection},
    },
};
use futures_lite::{
    Stream,
    future::{pending, poll_once},
    stream,
};
use std::{
    collections::BTreeSet,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
const CHARACTERISTIC: Uuid = Uuid::from_u128(1);
const SERVICE: Uuid = Uuid::from_u128(2);
const TIMEOUT: Duration = Duration::from_secs(2);
#[derive(Debug, Default)]
struct State {
    calls: Vec<String>,
    connected: bool,
    pending_write: bool,
    pending_discovery: bool,
    fail_discovery: bool,
}
#[derive(Clone, Debug)]
struct FakePeripheral {
    state: Arc<Mutex<State>>,
    mtu: u16,
}
impl FakePeripheral {
    fn new(mtu: u16) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            mtu,
        }
    }
    fn record(&self, call: &str) {
        self.state.lock().unwrap().calls.push(call.into());
    }
    fn calls(&self) -> Vec<String> {
        self.state.lock().unwrap().calls.clone()
    }
}
fn characteristic() -> Characteristic {
    Characteristic {
        uuid: CHARACTERISTIC,
        service_uuid: SERVICE,
        properties: CharPropFlags::READ | CharPropFlags::WRITE | CharPropFlags::NOTIFY,
        descriptors: BTreeSet::new(),
    }
}
#[async_trait]
impl Peripheral for FakePeripheral {
    fn id(&self) -> PeripheralId {
        panic!("no platform identifier needed")
    }
    fn address(&self) -> BDAddr {
        panic!("no hardware address needed")
    }
    fn mtu(&self) -> u16 {
        self.mtu
    }
    async fn properties(&self) -> btleplug::Result<Option<PeripheralProperties>> {
        panic!("not scanning")
    }
    fn services(&self) -> BTreeSet<Service> {
        [Service {
            uuid: SERVICE,
            primary: true,
            characteristics: [characteristic()].into(),
        }]
        .into()
    }
    async fn is_connected(&self) -> btleplug::Result<bool> {
        Ok(self.state.lock().unwrap().connected)
    }
    async fn connect(&self) -> btleplug::Result<()> {
        self.record("connect");
        self.state.lock().unwrap().connected = true;
        Ok(())
    }
    async fn disconnect(&self) -> btleplug::Result<()> {
        self.record("disconnect");
        self.state.lock().unwrap().connected = false;
        Ok(())
    }
    async fn discover_services(&self) -> btleplug::Result<()> {
        self.record("discover");
        if self.state.lock().unwrap().pending_discovery {
            return pending().await;
        }
        if self.state.lock().unwrap().fail_discovery {
            Err(btleplug::Error::NotConnected)
        } else {
            Ok(())
        }
    }
    async fn write(
        &self,
        c: &Characteristic,
        bytes: &[u8],
        kind: WriteType,
    ) -> btleplug::Result<()> {
        assert_eq!(c, &characteristic());
        assert_eq!(kind, WriteType::WithResponse);
        self.record(&format!("write:{bytes:?}"));
        let waits = self.state.lock().unwrap().pending_write;
        if waits {
            pending::<()>().await;
        }
        Ok(())
    }
    async fn read(&self, c: &Characteristic) -> btleplug::Result<Vec<u8>> {
        assert_eq!(c, &characteristic());
        self.record("read");
        Ok(vec![9, 8])
    }
    async fn subscribe(&self, c: &Characteristic) -> btleplug::Result<()> {
        assert_eq!(c, &characteristic());
        self.record("subscribe");
        Ok(())
    }
    async fn unsubscribe(&self, _: &Characteristic) -> btleplug::Result<()> {
        self.record("unsubscribe");
        Ok(())
    }
    async fn notifications(
        &self,
    ) -> btleplug::Result<Pin<Box<dyn Stream<Item = ValueNotification> + Send>>> {
        self.record("notifications");
        Ok(Box::pin(stream::pending()))
    }
    async fn write_descriptor(&self, _: &Descriptor, _: &[u8]) -> btleplug::Result<()> {
        panic!("no raw CCCD writes")
    }
    async fn read_descriptor(&self, _: &Descriptor) -> btleplug::Result<Vec<u8>> {
        panic!("no descriptor reads")
    }
}
#[derive(Clone, Default)]
struct FakeCentral {
    scan_log: Arc<Mutex<Vec<&'static str>>>,
    denied: bool,
    powered_off: bool,
    fail_cleanup: bool,
}
#[async_trait]
impl Central for FakeCentral {
    type Peripheral = FakePeripheral;
    async fn events(&self) -> btleplug::Result<Pin<Box<dyn Stream<Item = CentralEvent> + Send>>> {
        self.scan_log.lock().unwrap().push("events");
        if self.powered_off {
            return Ok(Box::pin(stream::once(CentralEvent::StateUpdate(
                CentralState::PoweredOff,
            ))));
        }
        Ok(Box::pin(stream::pending()))
    }
    async fn start_scan(&self, _: ScanFilter) -> btleplug::Result<()> {
        self.scan_log.lock().unwrap().push("start");
        if self.denied {
            return Err(btleplug::Error::PermissionDenied);
        }
        Ok(())
    }
    async fn stop_scan(&self) -> btleplug::Result<()> {
        self.scan_log.lock().unwrap().push("stop");
        if self.fail_cleanup {
            return Err(btleplug::Error::UnexpectedCallback);
        }
        Ok(())
    }
    async fn peripherals(&self) -> btleplug::Result<Vec<FakePeripheral>> {
        panic!("not scanning")
    }
    async fn peripheral(&self, _: &PeripheralId) -> btleplug::Result<FakePeripheral> {
        panic!("direct peer")
    }
    async fn add_peripheral(&self, _: &PeripheralId) -> btleplug::Result<FakePeripheral> {
        panic!("direct peer")
    }
    async fn clear_peripherals(&self) -> btleplug::Result<()> {
        panic!("no cache")
    }
    async fn adapter_info(&self) -> btleplug::Result<String> {
        panic!("no adapter")
    }
    async fn adapter_state(&self) -> btleplug::Result<CentralState> {
        Ok(CentralState::PoweredOn)
    }
}
#[derive(Clone)]
struct FakeBonds {
    calls: Arc<Mutex<Vec<Option<Vec<u8>>>>>,
    identity: Vec<u8>,
}
#[async_trait]
impl Bonds<FakePeripheral> for FakeBonds {
    async fn secure(&self, _: &FakePeripheral, saved: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        self.calls.lock().unwrap().push(saved.map(<[u8]>::to_vec));
        Ok(self.identity.clone())
    }
}
fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(test);
}
#[test]
fn acknowledged_io_subscription_and_explicit_disconnect() {
    run(async {
        let peer = FakePeripheral::new(23);
        let mut platform = Platform::new(FakeCentral::default(), Limits::default()).unwrap();
        let Connection::Connected(gatt) = platform.connect(&peer, None, TIMEOUT).await.unwrap()
        else {
            panic!("connected")
        };
        assert_eq!(gatt.maximum_write_len(), 20);
        assert!(gatt.has(CHARACTERISTIC).await.unwrap());
        assert_eq!(gatt.read(CHARACTERISTIC).await.unwrap(), [9, 8]);
        gatt.write(CHARACTERISTIC, &[1, 2]).await.unwrap();
        gatt.subscribe(CHARACTERISTIC, false).await.unwrap();
        assert_eq!(
            gatt.next_value(CHARACTERISTIC, Duration::ZERO)
                .await
                .unwrap(),
            None
        );
        platform.disconnect(&gatt).await.unwrap();
        let io: Vec<_> = peer
            .calls()
            .into_iter()
            .filter(|c| c == "read" || c.starts_with("write:") || c == "subscribe")
            .collect();
        assert_eq!(io, ["read", "write:[1, 2]", "subscribe"]);
        assert!(peer.calls().iter().any(|c| c == "disconnect"));
    });
}
#[test]
fn unavailable_or_short_mtu_never_sends_a_write() {
    run(async {
        for mtu in [0, 3] {
            let peer = FakePeripheral::new(mtu);
            let mut platform = Platform::new(FakeCentral::default(), Limits::default()).unwrap();
            if let Ok(Connection::Connected(gatt)) = platform.connect(&peer, None, TIMEOUT).await {
                assert_eq!(gatt.maximum_write_len(), 0);
                assert!(gatt.write(CHARACTERISTIC, &[1]).await.is_err());
                platform.disconnect(&gatt).await.unwrap();
            }
            assert!(!peer.calls().iter().any(|c| c.starts_with("write:")));
        }
    });
}
#[test]
fn secure_is_idempotent_and_saved_bond_mismatch_is_refused() {
    run(async {
        for mismatch in [false, true] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let bonds = FakeBonds {
                calls: calls.clone(),
                identity: vec![7],
            };
            let peer = FakePeripheral::new(23);
            let mut platform =
                Platform::with_bonds(FakeCentral::default(), Limits::default(), bonds).unwrap();
            let saved: &[u8] = if mismatch { &[8] } else { &[7] };
            match platform.connect(&peer, Some(saved), TIMEOUT).await {
                Ok(Connection::Connected(gatt)) => {
                    if mismatch {
                        assert!(gatt.secure().await.is_err());
                        assert!(gatt.read(CHARACTERISTIC).await.is_err());
                    } else {
                        gatt.secure().await.unwrap();
                        gatt.secure().await.unwrap();
                        assert_eq!(platform.bond(&gatt).await.unwrap(), [7]);
                        assert_eq!(calls.lock().unwrap().as_slice(), &[Some(vec![7])]);
                    }
                    platform.disconnect(&gatt).await.unwrap();
                }
                Err(_) if mismatch => assert!(peer.calls().iter().any(|c| c == "disconnect")),
                _ => panic!("unexpected connection result"),
            }
        }
    });
}
#[test]
fn pending_write_overlap_is_busy_and_cancellation_poisons_link() {
    run(async {
        let peer = FakePeripheral::new(23);
        peer.state.lock().unwrap().pending_write = true;
        let mut platform = Platform::new(FakeCentral::default(), Limits::default()).unwrap();
        let Connection::Connected(gatt) = platform.connect(&peer, None, TIMEOUT).await.unwrap()
        else {
            panic!("connected")
        };
        let mut write = Box::pin(gatt.write(CHARACTERISTIC, &[1]));
        assert!(poll_once(&mut write).await.is_none());
        assert_eq!(gatt.read(CHARACTERISTIC).await, Err(Error::Busy));
        drop(write);
        assert!(gatt.read(CHARACTERISTIC).await.is_err());
        assert!(!peer.calls().iter().any(|c| c == "read"));
        platform.disconnect(&gatt).await.unwrap();
    });
}
#[test]
fn failed_discovery_disconnects_partial_connection() {
    run(async {
        let peer = FakePeripheral::new(23);
        peer.state.lock().unwrap().fail_discovery = true;
        let mut platform = Platform::new(FakeCentral::default(), Limits::default()).unwrap();
        assert!(platform.connect(&peer, None, TIMEOUT).await.is_err());
        assert_eq!(peer.calls(), ["connect", "discover", "disconnect"]);
    });
}

#[test]
fn preexisting_connection_is_never_adopted_or_disconnected() {
    run(async {
        let peer = FakePeripheral::new(23);
        peer.state.lock().unwrap().connected = true;
        let mut platform = Platform::new(FakeCentral::default(), Limits::default()).unwrap();
        assert!(matches!(
            platform.connect(&peer, None, TIMEOUT).await,
            Err(Error::Busy)
        ));
        assert!(peer.calls().is_empty());
        assert!(peer.is_connected().await.unwrap());
    });
}

#[test]
fn dropped_connect_and_dropped_session_release_before_reuse() {
    run(async {
        let peer = FakePeripheral::new(23);
        peer.state.lock().unwrap().pending_discovery = true;
        let mut platform = Platform::new(FakeCentral::default(), Limits::default()).unwrap();
        let mut connecting = Box::pin(platform.connect(&peer, None, TIMEOUT));
        assert!(poll_once(&mut connecting).await.is_none());
        drop(connecting);
        assert!(matches!(
            platform.connect(&peer, None, TIMEOUT).await,
            Err(Error::Busy)
        ));
        tokio::task::yield_now().await;
        assert_eq!(peer.calls(), ["connect", "discover", "disconnect"]);
        peer.state.lock().unwrap().pending_discovery = false;
        let Connection::Connected(gatt) = platform.connect(&peer, None, TIMEOUT).await.unwrap()
        else {
            panic!()
        };
        assert!(matches!(
            platform.next_candidate(TIMEOUT).await,
            Err(Error::Busy)
        ));
        let mut other = Platform::new(FakeCentral::default(), Limits::default()).unwrap();
        assert!(other.disconnect(&gatt).await.is_err());
        drop(gatt);
        tokio::task::yield_now().await;
        assert_eq!(
            peer.calls(),
            [
                "connect",
                "discover",
                "disconnect",
                "connect",
                "discover",
                "notifications",
                "disconnect"
            ]
        );
    });
}

#[test]
fn scan_denial_power_off_timeout_and_abandoned_scan_stop_the_adapter() {
    run(async {
        for case in 0..5 {
            let central = FakeCentral {
                denied: case == 1,
                powered_off: case == 2,
                fail_cleanup: case == 4,
                ..Default::default()
            };
            let log = central.scan_log.clone();
            let mut platform = Platform::new(central, Limits::default()).unwrap();
            if case == 3 {
                let mut scan = Box::pin(platform.next_candidate(TIMEOUT));
                assert!(poll_once(&mut scan).await.is_none());
                drop(scan);
                tokio::task::yield_now().await;
            } else {
                let result = platform.next_candidate(Duration::from_millis(5)).await;
                if case == 0 {
                    assert!(matches!(result, Ok(None)));
                } else {
                    assert!(matches!(result, Err(Error::Transport(_))));
                }
                if case == 4 {
                    assert!(platform.next_candidate(TIMEOUT).await.is_err());
                }
            }
            assert_eq!(*log.lock().unwrap(), ["events", "start", "stop"]);
        }
    });
}

#[test]
fn timed_out_write_requires_reconnect_and_is_never_replayed() {
    run(async {
        let peer = FakePeripheral::new(23);
        peer.state.lock().unwrap().pending_write = true;
        let limits = Limits {
            io_timeout: Duration::from_millis(5),
            ..Default::default()
        };
        let mut platform = Platform::new(FakeCentral::default(), limits).unwrap();
        let Connection::Connected(gatt) = platform.connect(&peer, None, TIMEOUT).await.unwrap()
        else {
            panic!()
        };
        assert_eq!(
            gatt.write(CHARACTERISTIC, &[1]).await,
            Err(Error::Timeout(CHARACTERISTIC))
        );
        assert!(gatt.write(CHARACTERISTIC, &[1]).await.is_err());
        platform.disconnect(&gatt).await.unwrap();
        peer.state.lock().unwrap().pending_write = false;
        let Connection::Connected(next) = platform.connect(&peer, None, TIMEOUT).await.unwrap()
        else {
            panic!()
        };
        next.read(CHARACTERISTIC).await.unwrap();
        platform.disconnect(&next).await.unwrap();
        assert_eq!(
            peer.calls()
                .iter()
                .filter(|s| s.starts_with("write:"))
                .count(),
            1
        );
    });
}
