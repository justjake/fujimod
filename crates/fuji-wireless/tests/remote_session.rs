use fujimod_fuji_wireless::{
    Error, Result,
    remote::{ExposureControl, StepDirection},
    remote_session::*,
};
use fujimod_ptp::{Container, ContainerKind, Session, Transport};
use futures_lite::{
    future::{block_on, pending},
    io::Cursor,
};
use std::{collections::VecDeque, time::Duration};
const LIMIT: Duration = Duration::from_secs(1);
#[derive(Default)]
struct Script {
    changes: VecDeque<Vec<u8>>,
    refuse_movie_stop: bool,
    replies: VecDeque<Container<Vec<u8>>>,
    commands: Vec<(u16, u32, Vec<u8>)>,
}
impl Transport for Script {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        if c.kind == ContainerKind::Command {
            self.commands
                .push((c.code, c.transaction, c.payload.to_vec()));
            if c.code == 0x1015 || c.code == 0x902b || c.code == 0x1014 {
                let payload = if c.code == 0x1014 {
                    vec![0x01, 0x50, 4, 0, 1, 0, 0, 0, 0, 0]
                } else if c.payload == 0x5001u32.to_le_bytes() {
                    vec![7, 0]
                } else if c.payload == 0xd212u32.to_le_bytes() {
                    self.changes.pop_front().unwrap_or_else(|| vec![0, 0])
                } else {
                    vec![0; 4]
                };
                self.replies.push_back(Container {
                    kind: ContainerKind::Data,
                    code: c.code,
                    transaction: c.transaction,
                    payload,
                });
            }
            self.replies.push_back(Container {
                kind: ContainerKind::Response,
                code: if c.code == 0x9021 && self.refuse_movie_stop {
                    0x2019
                } else {
                    0x2001
                },
                transaction: c.transaction,
                payload: vec![],
            });
        }
        Ok(())
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        Ok(self.replies.pop_front().unwrap())
    }
}
#[derive(Default)]
struct Sockets {
    ports: Vec<u16>,
    fail: bool,
}
impl Connector for Sockets {
    type Stream = Cursor<Vec<u8>>;
    async fn connect(&mut self, port: u16) -> Result<Self::Stream> {
        self.ports.push(port);
        if self.fail && port == 55742 {
            return Err(Error::Protocol("scripted refusal".into()));
        }
        Ok(Cursor::new(vec![]))
    }
}
#[test]
fn profiles_sockets_and_original_termination() {
    block_on(async {
        for entry in [Entry::LegacyDirect, Entry::LegacyGallery, Entry::XApp] {
            let mut shooting = Shooting::new(Session::attached(Script::default(), 10), entry);
            let mut sockets = Sockets::default();
            let streams = shooting
                .start(&mut sockets, 1024, LIMIT, pending())
                .await
                .unwrap();
            assert_eq!(sockets.ports, [55741, 55742]);
            let original = shooting.capture().unwrap().transaction();
            if entry == Entry::XApp {
                assert!(shooting.shutter(LIMIT, pending()).await.is_err());
            }
            shooting.stop(LIMIT, pending()).await.unwrap();
            drop(streams);
            let script = shooting.into_session().into_inner();
            assert_eq!(script.commands.last().unwrap().0, 0x1018);
            assert_eq!(script.commands.last().unwrap().2, original.to_le_bytes());
            assert_eq!(script.commands.iter().filter(|x| x.0 == 0x101c).count(), 1);
        }
    });
}
#[test]
fn failed_socket_setup_retains_cleanup_token() {
    block_on(async {
        let mut shooting = Shooting::new(Session::attached(Script::default(), 1), Entry::XApp);
        let mut sockets = Sockets {
            fail: true,
            ..Default::default()
        };
        assert!(
            shooting
                .start(&mut sockets, 1024, LIMIT, pending())
                .await
                .is_err()
        );
        assert!(shooting.capture().is_some());
        assert!(shooting.shutter(LIMIT, pending()).await.is_err());
        shooting.stop(LIMIT, pending()).await.unwrap();
        assert!(shooting.capture().is_none());
        assert!(
            shooting
                .start(&mut sockets, 1024, LIMIT, pending())
                .await
                .is_err()
        );
    });
}
#[test]
fn cancellation_and_deadlines_are_bounded() {
    block_on(async {
        assert!(matches!(
            bounded::<()>(LIMIT, async {}, pending()).await,
            Err(Error::Canceled)
        ));
        assert!(matches!(
            bounded::<()>(Duration::from_millis(1), pending(), pending()).await,
            Err(Error::Timeout(_))
        ));
    });
}

#[test]
fn controls_validate_fresh_descriptors_and_read_back() {
    block_on(async {
        let mut shooting =
            Shooting::new(Session::attached(Script::default(), 1), Entry::LegacyDirect);
        let streams = shooting
            .start(&mut Sockets::default(), 1024, LIMIT, pending())
            .await
            .unwrap();
        assert!(
            shooting
                .set(0x5001, &fujimod_ptp::Value::U32(5), LIMIT, pending())
                .await
                .is_err()
        );
        assert_eq!(
            shooting
                .set(0x5001, &fujimod_ptp::Value::U16(5), LIMIT, pending())
                .await
                .unwrap(),
            fujimod_ptp::Value::U16(7)
        );
        shooting.stop(LIMIT, pending()).await.unwrap();
        drop(streams);
        let script = shooting.into_session().into_inner();
        assert_eq!(script.commands.iter().filter(|x| x.0 == 0x1014).count(), 2);
        assert_eq!(
            script
                .commands
                .iter()
                .filter(|x| x.0 == 0x1016 && x.2 == 0x5001u32.to_le_bytes())
                .count(),
            1
        );
    });
}

#[test]
fn ready_cancellation_never_polls_operation() {
    block_on(async {
        let mut touched = false;
        assert!(matches!(
            bounded(LIMIT, async {}, async {
                touched = true;
                Ok(())
            })
            .await,
            Err(Error::Canceled)
        ));
        assert!(!touched);
    });
}

#[test]
fn legacy_controls_and_movie_cleanup_order() {
    block_on(async {
        let mut shooting =
            Shooting::new(Session::attached(Script::default(), 1), Entry::LegacyDirect);
        let streams = shooting
            .start(&mut Sockets::default(), 1024, LIMIT, pending())
            .await
            .unwrap();
        let grid = fujimod_fuji_wireless::remote::FocusGrid::X_T100;
        assert!(shooting.focus(grid, 0, 1, LIMIT, pending()).await.is_err());
        shooting.focus(grid, 2, 3, LIMIT, pending()).await.unwrap();
        shooting.unlock_focus(LIMIT, pending()).await.unwrap();
        shooting.last_preview(LIMIT, pending()).await.unwrap();
        shooting.start_movie(LIMIT, pending()).await.unwrap();
        assert!(shooting.is_recording());
        assert!(shooting.start_movie(LIMIT, pending()).await.is_err());
        assert!(matches!(
            shooting.stop_movie(LIMIT, async {}).await,
            Err(Error::Canceled)
        ));
        assert!(shooting.is_recording());
        shooting.stop(LIMIT, pending()).await.unwrap();
        assert!(!shooting.is_recording());
        drop(streams);
        let script = shooting.into_session().into_inner();
        let start = script.commands.iter().find(|c| c.0 == 0x9020).unwrap();
        let end = &script.commands[script.commands.len() - 2];
        assert_eq!(end.0, 0x9021);
        assert_eq!(end.2, start.1.to_le_bytes());
        assert_eq!(script.commands.last().unwrap().0, 0x1018);
        assert_eq!(
            script.commands.iter().find(|c| c.0 == 0x9026).unwrap().2,
            [3, 2, 2, 3]
        );
    });
}

#[test]
fn xapp_rejects_legacy_controls_before_io() {
    block_on(async {
        let mut shooting = Shooting::new(Session::attached(Script::default(), 1), Entry::XApp);
        let streams = shooting
            .start(&mut Sockets::default(), 1024, LIMIT, pending())
            .await
            .unwrap();
        assert!(
            shooting
                .focus(
                    fujimod_fuji_wireless::remote::FocusGrid::X_T100,
                    1,
                    1,
                    LIMIT,
                    pending()
                )
                .await
                .is_err()
        );
        assert!(shooting.unlock_focus(LIMIT, pending()).await.is_err());
        assert!(shooting.last_preview(LIMIT, pending()).await.is_err());
        assert!(shooting.start_movie(LIMIT, pending()).await.is_err());
        assert!(
            shooting
                .step(
                    ExposureControl::Aperture,
                    StepDirection::Increment,
                    LIMIT,
                    pending()
                )
                .await
                .is_err()
        );
        assert!(
            shooting
                .poll_changes(LIMIT, pending())
                .await
                .unwrap()
                .is_empty()
        );
        shooting.stop(LIMIT, pending()).await.unwrap();
        drop(streams);
        assert!(
            !shooting
                .into_session()
                .into_inner()
                .commands
                .iter()
                .any(|c| [0x9020, 0x9021, 0x9022, 0x9026, 0x9027, 0x902d].contains(&c.0))
        );
    });
}

#[test]
fn failed_movie_stop_keeps_tokens_and_does_not_terminate_capture() {
    block_on(async {
        let script = Script {
            refuse_movie_stop: true,
            ..Default::default()
        };
        let mut shooting = Shooting::new(Session::attached(script, 1), Entry::LegacyDirect);
        let streams = shooting
            .start(&mut Sockets::default(), 1024, LIMIT, pending())
            .await
            .unwrap();
        shooting.start_movie(LIMIT, pending()).await.unwrap();
        assert!(shooting.stop(LIMIT, pending()).await.is_err());
        assert!(shooting.is_recording());
        assert!(shooting.capture().is_some());
        drop(streams);
        assert!(
            !shooting
                .into_session()
                .into_inner()
                .commands
                .iter()
                .any(|c| c.0 == 0x1018)
        );
    });
}

#[test]
fn relative_steps_and_status_preserve_wire_order() {
    block_on(async {
        let script = Script {
            changes: VecDeque::from([
                vec![1, 0, 7, 0x50, 12, 0, 0, 0],
                vec![2, 0, 0xef, 0xde, 0, 0, 0, 1, 0xef, 0xde, 255, 255, 255, 255],
            ]),
            ..Default::default()
        };
        let mut shooting = Shooting::new(Session::attached(script, 1), Entry::LegacyDirect);
        assert!(shooting.poll_changes(LIMIT, pending()).await.is_err());
        let streams = shooting
            .start(&mut Sockets::default(), 1024, LIMIT, pending())
            .await
            .unwrap();
        assert_eq!(streams.initial_changes, [(0x5007, 12)]);
        assert!(matches!(
            shooting
                .step(
                    ExposureControl::Aperture,
                    StepDirection::Decrement,
                    LIMIT,
                    async {}
                )
                .await,
            Err(Error::Canceled)
        ));
        for (control, direction) in [
            (ExposureControl::ShutterSpeed, StepDirection::Increment),
            (ExposureControl::Aperture, StepDirection::Decrement),
            (ExposureControl::Compensation, StepDirection::Increment),
        ] {
            shooting
                .step(control, direction, LIMIT, pending())
                .await
                .unwrap();
        }
        assert_eq!(
            shooting.poll_changes(LIMIT, pending()).await.unwrap(),
            [(0xdeef, 1 << 24), (0xdeef, u32::MAX)]
        );
        assert!(
            shooting
                .poll_changes(LIMIT, pending())
                .await
                .unwrap()
                .is_empty()
        );
        shooting.stop(LIMIT, pending()).await.unwrap();
        assert!(shooting.poll_changes(LIMIT, pending()).await.is_err());
        let commands = shooting.into_session().into_inner().commands;
        let steps: Vec<_> = commands
            .iter()
            .filter(|c| (0x902c..=0x902e).contains(&c.0))
            .map(|c| (c.0, c.2.as_slice()))
            .collect();
        assert_eq!(
            steps,
            [
                (0x902c, &[1, 0, 0, 0][..]),
                (0x902d, &[0, 0, 0, 0][..]),
                (0x902e, &[1, 0, 0, 0][..])
            ]
        );
    });
}

#[test]
fn hotspot_claims_the_offer_without_starting_an_import() {
    block_on(async {
        let offer = |mode| Script {
            changes: VecDeque::from([vec![1, 0, 0, 0xdf, mode, 0, 0, 0]]),
            ..Script::default()
        };
        let claim = |mode| {
            Shooting::from_fujimod_auto_save(Session::attached(offer(mode), 1), LIMIT, pending())
        };
        assert!(matches!(claim(6).await, Err(Error::Protocol(_))));
        let mut owner = claim(3).await.unwrap();
        let mut sockets = Sockets::default();
        let _streams = owner
            .start(&mut sockets, 1024, LIMIT, pending())
            .await
            .unwrap();
        owner.stop(LIMIT, pending()).await.unwrap();
        let script = owner.into_session().into_inner();
        let properties: Vec<_> = script
            .commands
            .iter()
            .filter(|c| c.0 == 0x1016)
            .map(|c| u32::from_le_bytes(c.2[..].try_into().unwrap()))
            .collect();
        assert_eq!(properties, [0xdf01, 0xdf24]);
        assert_eq!(sockets.ports, [55741, 55742]);
        assert_eq!(script.commands.last().unwrap().0, 0x1018);
    });
}
