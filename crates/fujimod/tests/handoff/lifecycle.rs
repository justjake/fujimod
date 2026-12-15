use super::*;
use fujimod::camera::{
    handoff::{LaunchError, LaunchStage},
    ptp,
};
use futures_lite::future::poll_once;

#[test]
fn cancellation_reports_the_acquired_stage_and_all_cleanup_failures() {
    block_on(async {
        for before_join in [true, false] {
            let (mut platform, handoff) = ble::ready(WifiFunction::ImportImage).await;
            let saved = handoff.registered.saved().clone();
            let net = Adapter {
                hang: true,
                fail_departure: true,
                ..Default::default()
            };
            let history = net.history.clone();
            let mut link = Link::new(handoff, net);
            platform.fail_disconnect = true;
            let cancel = async {
                if !before_join {
                    futures_lite::future::yield_now().await;
                }
            };
            let Err(LaunchError::Failed {
                stage,
                cause: Error::Canceled,
                cleanup,
            }) = link
                .connect_or_close(&mut platform, TIME, TIME, cancel)
                .await
            else {
                panic!("expected canceled launch")
            };
            if before_join {
                assert_eq!(stage, LaunchStage::Preflight);
                assert!(matches!(cleanup.as_slice(), [CleanupError::Disconnect(_)]));
            } else {
                assert_eq!(stage, LaunchStage::Join);
                assert!(matches!(
                    cleanup.as_slice(),
                    [CleanupError::Network(_), CleanupError::Disconnect(_)]
                ));
            }
            assert_eq!(link.saved(), &saved);
            platform.fail_disconnect = false;
            link.close(&mut platform, TIME).await.unwrap();
            link.close(&mut platform, TIME).await.unwrap();
            assert_eq!(platform.disconnects, 2);
            let log = history.lock().unwrap();
            assert_eq!(log.joins, usize::from(!before_join));
            assert_eq!(log.departures, 2 * log.joins);
            assert!(log.ports.is_empty());
        }
    });
}

#[test]
fn socket_denial_truncated_ack_and_camera_refusal_do_not_replay_setup() {
    block_on(async {
        for case in 0..3 {
            let (mut platform, handoff) = ble::ready(WifiFunction::ImportImage).await;
            let net = Adapter {
                fail_socket: case == 0,
                replies: if case == 2 {
                    [12u32, 5, 7]
                        .into_iter()
                        .flat_map(u32::to_le_bytes)
                        .collect()
                } else {
                    intro()[..10].to_vec()
                },
                ..Default::default()
            };
            let history = net.history.clone();
            let mut link = Link::new(handoff, net);
            let Err(LaunchError::Failed {
                stage,
                cause,
                cleanup,
            }) = link
                .connect_or_close(&mut platform, TIME, TIME, pending())
                .await
            else {
                panic!("expected launch failure")
            };
            assert!(cleanup.is_empty());
            assert_eq!(
                stage,
                if case == 0 {
                    LaunchStage::CommandSocket
                } else {
                    LaunchStage::CameraSession
                }
            );
            if case == 2 {
                assert!(matches!(cause, Error::Refused(7)));
            } else {
                assert!(matches!(cause, Error::Ptp(ptp::Error::Transport(_))));
            }
            assert!(link.import().is_none());
            assert!(link.camera().is_none());
            assert!(matches!(
                link.connect_or_close(&mut platform, TIME, TIME, pending())
                    .await,
                Err(LaunchError::AlreadyAttempted)
            ));
            link.close(&mut platform, TIME).await.unwrap();
            assert_eq!(platform.disconnects, 1);
            let log = history.lock().unwrap();
            assert_eq!((log.joins, log.departures), (1, 1));
            assert_eq!(log.ports, [PTP_PORT]);
            assert_eq!(log.sent.is_empty(), case == 0);
        }
    });
}

#[test]
fn interrupted_shutdown_retains_the_ptp_outcome_and_never_replays_close() {
    block_on(async {
        for dropped_during_ptp in [false, true] {
            let (mut platform, handoff) = ble::ready(WifiFunction::ImportImage).await;
            let net = Adapter {
                replies: if dropped_during_ptp {
                    intro()
                } else {
                    [intro(), packet(3, 0x2002, 2, &[])].concat()
                },
                stall_at_eof: dropped_during_ptp,
                stall_first_leave: !dropped_during_ptp,
                fail_departure: true,
                ..Default::default()
            };
            let history = net.history.clone();
            let mut link = Link::new(handoff, net);
            link.connect_or_close(&mut platform, TIME, TIME, pending())
                .await
                .unwrap();
            assert!(matches!(
                link.connect_or_close(&mut platform, TIME, TIME, pending())
                    .await,
                Err(LaunchError::AlreadyAttempted)
            ));
            assert!(link.import().is_some());
            assert!(poll_once(link.close(&mut platform, TIME)).await.is_none());
            assert!(link.import().is_none());
            let sent = history.lock().unwrap().sent.clone();
            assert!(sent.ends_with(&packet(1, 0x1003, 2, &[])));
            platform.fail_disconnect = true;
            let errors = link.close(&mut platform, TIME).await.unwrap_err();
            if dropped_during_ptp {
                assert!(matches!(errors[0], CleanupError::InterruptedSession));
            } else {
                assert!(matches!(
                    errors[0],
                    CleanupError::Command(Error::Ptp(ptp::Error::Response { code: 0x2002, .. }))
                ));
            }
            assert!(matches!(
                &errors[1..],
                [CleanupError::Network(_), CleanupError::Disconnect(_)]
            ));
            platform.fail_disconnect = false;
            link.close(&mut platform, TIME).await.unwrap();
            assert_eq!(platform.disconnects, 2);
            let log = history.lock().unwrap();
            assert_eq!(log.sent, sent);
            assert_eq!(log.departures, 2 + usize::from(!dropped_during_ptp));
        }
    });
}

#[test]
fn dropped_disconnect_preserves_failed_network_restoration_until_reported() {
    block_on(async {
        let (mut platform, handoff) = ble::ready(WifiFunction::ImportImage).await;
        let saved = handoff.registered.saved().clone();
        let net = Adapter {
            fail_socket: true,
            fail_departure: true,
            ..Default::default()
        };
        let history = net.history.clone();
        let mut link = Link::new(handoff, net);
        platform.stall_disconnect = true;
        // Socket creation fails after selecting the camera network. Cleanup
        // fails to restore the previous selection and then stalls in BLE.
        assert!(
            poll_once(link.connect_or_close(&mut platform, TIME, TIME, pending()))
                .await
                .is_none()
        );
        assert_eq!(platform.disconnects, 1);
        assert!(history.lock().unwrap().camera_network_selected);
        // Restore succeeds, but the BLE wait is interrupted a second time.
        assert!(poll_once(link.close(&mut platform, TIME)).await.is_none());
        assert!(!history.lock().unwrap().camera_network_selected);
        platform.stall_disconnect = false;
        let errors = link.close(&mut platform, TIME).await.unwrap_err();
        assert!(matches!(errors.as_slice(),
            [CleanupError::RecoveredNetwork(Error::Protocol(message))] if message == "leave"));
        link.close(&mut platform, TIME).await.unwrap();
        assert_eq!(platform.disconnects, 3);
        assert_eq!(link.saved(), &saved);
        {
            let log = history.lock().unwrap();
            assert_eq!((log.joins, log.departures), (1, 2));
            assert_eq!(log.ports, [PTP_PORT]);
            assert!(log.sent.is_empty());
        }

        // An explicit fresh handoff can use the same network selection again.
        let (mut platform, handoff) = ble::ready(WifiFunction::ImportImage).await;
        let mut fresh = Link::new(
            handoff,
            Adapter {
                history: history.clone(),
                replies: [intro(), ok(2)].concat(),
                ..Default::default()
            },
        );
        fresh
            .connect_or_close(&mut platform, TIME, TIME, pending())
            .await
            .unwrap();
        assert!(fresh.import().is_some());
        fresh.close(&mut platform, TIME).await.unwrap();
        let log = history.lock().unwrap();
        assert_eq!((log.joins, log.departures), (2, 3));
        assert_eq!(log.ports, [PTP_PORT, PTP_PORT]);
        assert!(!log.camera_network_selected);
    });
}
