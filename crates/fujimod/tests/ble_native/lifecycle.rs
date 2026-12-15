//! Exercise the actual adapter lease and GATT state machine with a scripted
//! central and peripheral. No system Bluetooth manager is involved.
use super::*;
use tokio::sync::Notify;

fn platform() -> Platform<FakeCentral> {
    Platform::new(FakeCentral::default(), Limits::default()).unwrap()
}

async fn assert_retired(owner: &mut Platform<FakeCentral>) {
    // A different, idle peripheral distinguishes a retired owner from an
    // ordinary busy result caused by the previous connection still being up.
    let other = FakePeripheral::new(23);
    assert!(matches!(
        owner.connect(&other, None, TIMEOUT).await,
        Err(Error::AdapterRetired)
    ));
    assert!(other.calls().is_empty());
    assert!(matches!(
        owner.next_candidate(TIMEOUT).await,
        Err(Error::AdapterRetired)
    ));
}

#[test]
fn denied_scan_and_failed_stop_preserve_both_errors_and_retire_the_owner() {
    run(async {
        let central = FakeCentral {
            denied: true,
            fail_cleanup: true,
            ..Default::default()
        };
        let log = central.scan_log.clone();
        let mut owner = Platform::new(central, Limits::default()).unwrap();
        let Err(Error::OperationAndCleanup { operation, cleanup }) =
            owner.next_candidate(TIMEOUT).await
        else {
            panic!("expected scan and cleanup errors")
        };
        assert_eq!(*operation, Error::PermissionDenied);
        assert_eq!(
            *cleanup,
            Error::Transport("Bluetooth operation failed".into())
        );
        assert_retired(&mut owner).await;
        assert_eq!(*log.lock().unwrap(), ["events", "start", "stop"]);
    });
}

#[test]
fn denied_connection_can_retry_after_permission_grant_and_confirmed_disconnect() {
    run(async {
        let peer = FakePeripheral::new(23);
        let mut owner = platform();
        {
            let mut state = peer.state.lock().unwrap();
            state.deny_connect = true;
            state.disconnect = Disconnect::NotConnected;
        }
        assert!(matches!(
            owner.connect(&peer, None, TIMEOUT).await,
            Err(Error::PermissionDenied)
        ));
        assert_eq!(peer.calls(), ["connect", "disconnect"]);
        {
            let mut state = peer.state.lock().unwrap();
            state.deny_connect = false;
            state.disconnect = Disconnect::Normal;
        }
        let Connection::Connected(gatt) = owner.connect(&peer, None, TIMEOUT).await.unwrap() else {
            panic!("expected fresh connection")
        };
        assert_eq!(gatt.read(CHARACTERISTIC).await.unwrap(), [9, 8]);
        owner.disconnect(&gatt).await.unwrap();
        assert_eq!(
            peer.calls(),
            [
                "connect",
                "disconnect",
                "connect",
                "discover",
                "notifications",
                "read",
                "disconnect"
            ]
        );
    });
}

#[test]
fn link_loss_during_write_requires_fresh_discovery_and_never_replays() {
    run(async {
        let peer = FakePeripheral::new(23);
        let mut owner = platform();
        let Connection::Connected(old) = owner.connect(&peer, None, TIMEOUT).await.unwrap() else {
            panic!()
        };
        old.subscribe(CHARACTERISTIC, false).await.unwrap();
        {
            let mut state = peer.state.lock().unwrap();
            state.drop_on_write = true;
            state.disconnect = Disconnect::NotConnected;
        }
        assert_eq!(
            old.write(CHARACTERISTIC, &[42]).await,
            Err(Error::Disconnected)
        );
        assert!(old.write(CHARACTERISTIC, &[42]).await.is_err());
        assert!(matches!(
            owner.connect(&peer, None, TIMEOUT).await,
            Err(Error::Busy)
        ));
        owner.disconnect(&old).await.unwrap();
        {
            let mut state = peer.state.lock().unwrap();
            state.drop_on_write = false;
            state.disconnect = Disconnect::Normal;
        }
        let Connection::Connected(fresh) = owner.connect(&peer, None, TIMEOUT).await.unwrap()
        else {
            panic!()
        };
        assert!(old.read(CHARACTERISTIC).await.is_err());
        assert!(owner.disconnect(&old).await.is_err());
        fresh.subscribe(CHARACTERISTIC, false).await.unwrap();
        fresh.read(CHARACTERISTIC).await.unwrap();
        owner.disconnect(&fresh).await.unwrap();
        assert_eq!(
            peer.calls(),
            [
                "connect",
                "discover",
                "notifications",
                "subscribe",
                "write:[42]",
                "disconnect",
                "connect",
                "discover",
                "notifications",
                "subscribe",
                "read",
                "disconnect",
            ]
        );
    });
}

#[test]
fn contradictory_disconnect_state_retires_the_owner() {
    run(async {
        let peer = FakePeripheral::new(23);
        let mut owner = platform();
        let Connection::Connected(gatt) = owner.connect(&peer, None, TIMEOUT).await.unwrap() else {
            panic!()
        };
        peer.state.lock().unwrap().disconnect = Disconnect::NotConnected;
        assert!(owner.disconnect(&gatt).await.is_err());
        assert!(peer.is_connected().await.unwrap());
        assert_retired(&mut owner).await;
    });
}

#[test]
fn canceled_disconnect_keeps_its_slot_until_the_same_cleanup_completes() {
    run(async {
        let peer = FakePeripheral::new(23);
        let mut owner = platform();
        let Connection::Connected(gatt) = owner.connect(&peer, None, TIMEOUT).await.unwrap() else {
            panic!()
        };
        let signal = Arc::new(Notify::new());
        peer.state.lock().unwrap().disconnect = Disconnect::Wait(signal.clone());
        assert!(poll_once(owner.disconnect(&gatt)).await.is_none());
        assert!(gatt.read(CHARACTERISTIC).await.is_err());
        assert!(matches!(
            owner.next_candidate(TIMEOUT).await,
            Err(Error::Busy)
        ));
        signal.notify_one();
        tokio::task::yield_now().await;
        assert_eq!(
            peer.calls(),
            ["connect", "discover", "notifications", "disconnect"]
        );
        peer.state.lock().unwrap().disconnect = Disconnect::Normal;
        let Connection::Connected(fresh) = owner.connect(&peer, None, TIMEOUT).await.unwrap()
        else {
            panic!()
        };
        // Collect the old result after a new connection is already live.
        owner.disconnect(&gatt).await.unwrap();
        assert!(owner.disconnect(&gatt).await.is_err());
        assert!(peer.is_connected().await.unwrap());
        assert_eq!(
            peer.calls()
                .iter()
                .filter(|call| *call == "disconnect")
                .count(),
            1
        );
        owner.disconnect(&fresh).await.unwrap();
    });
}

#[test]
fn interrupted_disconnect_reports_the_original_failure_on_retry() {
    run(async {
        let peer = FakePeripheral::new(23);
        let mut owner = platform();
        let Connection::Connected(gatt) = owner.connect(&peer, None, TIMEOUT).await.unwrap() else {
            panic!()
        };
        peer.state.lock().unwrap().disconnect = Disconnect::NotConnected;
        assert!(poll_once(owner.disconnect(&gatt)).await.is_none());
        assert_eq!(owner.disconnect(&gatt).await, Err(Error::Disconnected));
        assert_eq!(
            peer.calls(),
            ["connect", "discover", "notifications", "disconnect"]
        );
        assert_retired(&mut owner).await;
    });
}

#[test]
fn runtime_shutdown_during_cleanup_cannot_silently_reopen_the_owner() {
    for started in [false, true] {
        let peer = FakePeripheral::new(23);
        let mut owner = platform();
        peer.state.lock().unwrap().disconnect = Disconnect::Wait(Arc::new(Notify::new()));
        run(async {
            let Connection::Connected(gatt) = owner.connect(&peer, None, TIMEOUT).await.unwrap()
            else {
                panic!()
            };
            if started {
                assert!(poll_once(owner.disconnect(&gatt)).await.is_none());
            }
            drop(gatt);
            // Exiting the runtime discards pending tasks.
        });
        run(async {
            assert!(peer.is_connected().await.unwrap());
            assert_retired(&mut owner).await;
        });
    }
}

#[test]
fn registration_exposes_scan_and_cleanup_errors_separately() {
    use fujimod::camera::bluetooth::{
        Options,
        workflow::{ConnectRequest, Phase, WorkflowLimits, connect_registered},
    };
    run(async {
        let central = FakeCentral {
            denied: true,
            fail_cleanup: true,
            ..Default::default()
        };
        let mut owner = Platform::new(central, Limits::default()).unwrap();
        let Err(error) = connect_registered(
            &mut owner,
            &ConnectRequest::RegisterBasic {
                local_name: b"TARGET".to_vec(),
            },
            "PC",
            Options::default(),
            WorkflowLimits {
                observations: 1,
                connection_attempts: 1,
                scan_timeout: TIMEOUT,
                connect_timeout: TIMEOUT,
            },
        )
        .await
        else {
            panic!("unexpected registration")
        };
        assert_eq!(error.phase, Phase::Scan);
        assert_eq!(error.cause, Some(Error::PermissionDenied));
        assert_eq!(
            error.cleanup_error,
            Some(Error::Transport("Bluetooth operation failed".into()))
        );
        assert_retired(&mut owner).await;
    });
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
#[test]
fn native_adapter_reconnect_contract() {
    use super::ble_contract::{Attempt, FAULTS, reconnect};
    run(async {
        for fault in FAULTS {
            let target = observed(1, "TEST-CAMERA");
            let peer = target.1.clone();
            let central = FakeCentral {
                observed: vec![target],
                ..Default::default()
            };
            let log = central.scan_log.clone();
            let mut owner = Platform::new(
                central,
                Limits {
                    io_timeout: Duration::from_millis(10),
                    ..Default::default()
                },
            )
            .unwrap();
            {
                let mut state = peer.state.lock().unwrap();
                state.deny_connect = fault == Attempt::Denied;
                state.connected = fault == Attempt::Busy;
                state.drop_on_write = fault == Attempt::Lost;
                state.pending_write = matches!(fault, Attempt::Cancel | Attempt::Timeout);
            }
            reconnect(&mut owner, fault).await;
            if fault == Attempt::Cancel {
                // Dropping the registration future drops its GATT handle.
                tokio::task::yield_now().await;
            }
            if fault == Attempt::Busy {
                assert!(peer.calls().is_empty());
                assert!(peer.is_connected().await.unwrap());
            } else {
                assert!(!peer.is_connected().await.unwrap());
            }
            let writes = peer
                .calls()
                .into_iter()
                .filter(|c| c.starts_with("write:"))
                .collect::<Vec<_>>();
            if matches!(fault, Attempt::Busy | Attempt::Denied) {
                assert!(writes.is_empty());
            } else {
                assert_eq!(writes, ["write:[1, 2, 3, 4]"]);
            }
            *peer.state.lock().unwrap() = State::default();
            reconnect(&mut owner, Attempt::Fresh).await;
            assert_eq!(
                peer.calls(),
                [
                    "connect",
                    "discover",
                    "notifications",
                    "write:[1, 2, 3, 4]",
                    "write:[80, 67, 0]",
                    "disconnect"
                ]
            );
            assert_eq!(
                *log.lock().unwrap(),
                ["events", "start", "stop", "events", "start", "stop"]
            );
        }
    });
}
