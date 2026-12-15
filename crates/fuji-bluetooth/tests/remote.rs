use async_trait::async_trait;
use fujimod_fuji_bluetooth::{remote::*, *};
use futures::{executor::block_on, future::pending, poll};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    task::Poll,
    time::Duration,
};
#[derive(Debug)]
enum Op {
    BlockHas,
    Write(Vec<u8>, Result<(), Error>),
    Delay(Duration, Result<(), Error>),
    BlockWrite(Vec<u8>),
    BlockDelay(Duration),
}
#[derive(Clone)]
struct Script(Arc<Mutex<VecDeque<Op>>>);
impl Script {
    fn pop(&self) -> Op {
        self.0.lock().unwrap().pop_front().expect("unexpected I/O")
    }
    fn done(&self) {
        assert!(self.0.lock().unwrap().is_empty());
    }
}
#[async_trait]
impl GattClient for Script {
    async fn has(&self, id: Uuid) -> Result<bool, Error> {
        assert_eq!(id, SHUTTER);
        let block = {
            let mut ops = self.0.lock().unwrap();
            if matches!(ops.front(), Some(Op::BlockHas)) {
                ops.pop_front();
                true
            } else {
                false
            }
        };
        if block {
            pending::<()>().await;
        }
        Ok(true)
    }
    async fn secure(&self) -> Result<(), Error> {
        panic!()
    }
    async fn read(&self, _: Uuid) -> Result<Vec<u8>, Error> {
        panic!()
    }
    async fn write(&self, id: Uuid, value: &[u8]) -> Result<(), Error> {
        assert_eq!(id, SHUTTER);
        match self.pop() {
            Op::Write(bytes, result) => {
                assert_eq!(bytes, value);
                result
            }
            Op::BlockWrite(bytes) => {
                assert_eq!(bytes, value);
                pending().await
            }
            other => panic!("{other:?}"),
        }
    }
    async fn subscribe(&self, _: Uuid, _: bool) -> Result<(), Error> {
        panic!()
    }
    async fn next_value(&self, _: Uuid, _: Duration) -> Result<Option<Vec<u8>>, Error> {
        panic!()
    }
    async fn delay(&self, duration: Duration) -> Result<(), Error> {
        match self.pop() {
            Op::Delay(d, r) => {
                assert_eq!(d, duration);
                r
            }
            Op::BlockDelay(d) => {
                assert_eq!(d, duration);
                pending().await
            }
            other => panic!("{other:?}"),
        }
    }
    fn maximum_write_len(&self) -> usize {
        512
    }
}
fn write(n: u8) -> Op {
    Op::Write(vec![n, 0], Ok(()))
}
fn controller(ops: Vec<Op>) -> (RemoteButtons<Script>, Script) {
    let script = Script(Arc::new(Mutex::new(ops.into())));
    (
        RemoteButtons::new(
            Camera::new(script.clone(), Options::default()),
            Duration::from_secs(2),
        )
        .unwrap(),
        script,
    )
}
fn duration() -> Duration {
    Duration::from_millis(150)
}
#[test]
fn focus_press_release_and_timed_capture_own_states() {
    block_on(async {
        let (mut remote, script) = controller(vec![
            write(1),
            write(3),
            write(1),
            write(2),
            write(1),
            write(0),
        ]);
        remote.focus().await.unwrap();
        assert_eq!(remote.state(), ButtonState::FocusHeld);
        assert!(remote.focus().await.is_err());
        remote.press().await.unwrap();
        assert_eq!(remote.state(), ButtonState::ShutterHeld);
        assert!(remote.press().await.is_err());
        remote.release().await.unwrap();
        assert_eq!(remote.state(), ButtonState::Idle);
        assert!(remote.into_camera().is_ok());
        script.done();
        let (mut remote, script) = controller(vec![
            write(1),
            write(3),
            Op::Delay(duration(), Ok(())),
            write(1),
            write(2),
            Op::Delay(duration(), Ok(())),
            write(1),
            write(0),
        ]);
        remote
            .pulse(PulseTiming {
                focus_hold: Some(duration()),
                shutter_hold: duration(),
            })
            .await
            .unwrap();
        assert_eq!(remote.state(), ButtonState::Idle);
        script.done();
    });
}
#[test]
fn movie_toggle_is_one_shutter_pulse_without_focus_or_status_claims() {
    block_on(async {
        let (mut remote, script) = controller(vec![
            write(1),
            write(2),
            Op::Delay(duration(), Ok(())),
            write(1),
            write(0),
        ]);
        remote
            .toggle_movie_in_camera_movie_mode(duration())
            .await
            .unwrap();
        script.done();
    });
}
#[test]
fn uncertain_press_releases_and_never_retries_press() {
    block_on(async {
        let failure = Error::Transport("private camera identifier".into());
        let (mut remote, script) = controller(vec![
            write(1),
            Op::Write(vec![2, 0], Err(failure.clone())),
            write(1),
            write(0),
        ]);
        let error = remote.press().await.unwrap_err();
        assert_eq!(error.cause, failure);
        assert!(error.action_may_have_run);
        assert!(error.release_error.is_none());
        assert!(!format!("{error:?} {error}").contains("private"));
        assert_eq!(remote.state(), ButtonState::Idle);
        script.done();
    });
}
#[test]
fn delay_failure_and_cleanup_failure_retain_both_and_require_recovery() {
    block_on(async {
        let (mut remote, script) = controller(vec![
            write(1),
            write(2),
            Op::Delay(duration(), Err(Error::Busy)),
            write(1),
            Op::Write(vec![0, 0], Err(Error::Limit)),
            write(1),
            write(0),
        ]);
        let error = remote
            .pulse(PulseTiming {
                focus_hold: None,
                shutter_hold: duration(),
            })
            .await
            .unwrap_err();
        assert_eq!(error.cause, Error::Busy);
        assert_eq!(error.release_error, Some(Error::Limit));
        assert_eq!(remote.state(), ButtonState::ReleaseRequired);
        assert!(remote.press().await.is_err());
        let mut remote = match remote.into_camera() {
            Err(remote) => remote,
            Ok(_) => panic!("held controller escaped"),
        };
        remote.release().await.unwrap();
        script.done();
    });
}
#[test]
fn cancel_during_preamble_press_hold_and_release_requires_explicit_release() {
    block_on(async {
        for ops in [
            vec![Op::BlockWrite(vec![1, 0])],
            vec![write(1), Op::BlockWrite(vec![2, 0])],
            vec![write(1), write(2), Op::BlockDelay(duration())],
            vec![
                write(1),
                write(2),
                Op::Delay(duration(), Ok(())),
                write(1),
                Op::BlockWrite(vec![0, 0]),
            ],
        ] {
            let mut ops = ops;
            ops.extend([write(1), write(0)]);
            let (mut remote, script) = controller(ops);
            let mut future = Box::pin(remote.toggle_movie_in_camera_movie_mode(duration()));
            assert!(matches!(poll!(&mut future), Poll::Pending));
            drop(future);
            assert_eq!(remote.state(), ButtonState::ReleaseRequired);
            assert!(
                remote
                    .toggle_movie_in_camera_movie_mode(duration())
                    .await
                    .is_err()
            );
            remote.release().await.unwrap();
            assert_eq!(remote.state(), ButtonState::Idle);
            script.done();
        }
    });
}
#[test]
fn timing_validation_has_no_io_and_failed_release_is_not_retried() {
    block_on(async {
        let (mut remote, script) = controller(vec![]);
        for timing in [
            PulseTiming {
                focus_hold: None,
                shutter_hold: Duration::ZERO,
            },
            PulseTiming {
                focus_hold: Some(Duration::from_secs(3)),
                shutter_hold: duration(),
            },
            PulseTiming {
                focus_hold: None,
                shutter_hold: Duration::from_secs(3),
            },
        ] {
            assert!(!remote.pulse(timing).await.unwrap_err().action_may_have_run);
            assert_eq!(remote.state(), ButtonState::Idle);
        }
        script.done();
        let (mut remote, script) = controller(vec![Op::Write(vec![1, 0], Err(Error::Busy))]);
        assert_eq!(remote.release().await.unwrap_err().cause, Error::Busy);
        assert_eq!(remote.state(), ButtonState::ReleaseRequired);
        script.done();
    });
}

#[test]
fn explicit_cancellation_cleans_every_pulse_window_without_repeating_press() {
    block_on(async {
        let operations = || {
            vec![
                write(1),
                write(3),
                Op::Delay(duration(), Ok(())),
                write(1),
                write(2),
                Op::Delay(duration(), Ok(())),
                write(1),
                write(0),
            ]
        };
        for window in 0..8 {
            let mut ops = operations();
            ops.truncate(window + 1);
            ops[window] = match &ops[window] {
                Op::Write(bytes, _) => Op::BlockWrite(bytes.clone()),
                Op::Delay(d, _) => Op::BlockDelay(*d),
                _ => unreachable!(),
            };
            ops.extend([write(1), write(0)]);
            let (mut remote, script) = controller(ops);
            let (send, receive) = futures::channel::oneshot::channel();
            let mut pulse = Box::pin(remote.pulse_cancellable(
                PulseTiming {
                    focus_hold: Some(duration()),
                    shutter_hold: duration(),
                },
                async {
                    let _ = receive.await;
                },
            ));
            assert!(poll!(&mut pulse).is_pending());
            send.send(()).unwrap();
            let error = pulse.await.unwrap_err();
            assert_eq!(error.cause, Error::Canceled);
            assert!(error.action_may_have_run);
            assert!(error.release_error.is_none());
            assert_eq!(remote.state(), ButtonState::Idle);
            script.done();
        }
    });
}

#[test]
fn cancellation_before_io_is_certain_and_cancellation_cleanup_can_fail() {
    block_on(async {
        let (mut remote, script) = controller(vec![]);
        let error = remote
            .toggle_movie_in_camera_movie_mode_cancellable(duration(), async {})
            .await
            .unwrap_err();
        assert_eq!(error.cause, Error::Canceled);
        assert!(!error.action_may_have_run);
        assert_eq!(remote.state(), ButtonState::Idle);
        script.done();
        let (mut remote, script) = controller(vec![
            write(1),
            Op::BlockWrite(vec![2, 0]),
            write(1),
            Op::Write(vec![0, 0], Err(Error::Busy)),
            write(1),
            write(0),
        ]);
        let (send, receive) = futures::channel::oneshot::channel();
        let mut movie = Box::pin(remote.toggle_movie_in_camera_movie_mode_cancellable(
            duration(),
            async {
                let _ = receive.await;
            },
        ));
        assert!(poll!(&mut movie).is_pending());
        send.send(()).unwrap();
        let error = movie.await.unwrap_err();
        assert_eq!(error.cause, Error::Canceled);
        assert!(error.action_may_have_run);
        assert_eq!(error.release_error, Some(Error::Busy));
        assert_eq!(remote.state(), ButtonState::ReleaseRequired);
        assert!(remote.press().await.is_err());
        remote.release().await.unwrap();
        script.done();
    });
}

#[test]
fn dropping_cancellation_cleanup_keeps_recovery_obligation() {
    block_on(async {
        let (mut remote, script) = controller(vec![
            Op::BlockWrite(vec![1, 0]),
            Op::BlockWrite(vec![1, 0]),
            write(1),
            write(0),
        ]);
        let (send, receive) = futures::channel::oneshot::channel();
        let mut movie = Box::pin(remote.toggle_movie_in_camera_movie_mode_cancellable(
            duration(),
            async {
                let _ = receive.await;
            },
        ));
        assert!(poll!(&mut movie).is_pending());
        send.send(()).unwrap();
        assert!(poll!(&mut movie).is_pending());
        drop(movie);
        assert_eq!(remote.state(), ButtonState::ReleaseRequired);
        remote.release().await.unwrap();
        script.done();
    });
}

#[test]
fn a_pending_cancellation_signal_does_not_change_successful_movie_pulse() {
    block_on(async {
        let (mut remote, script) = controller(vec![
            write(1),
            write(2),
            Op::Delay(duration(), Ok(())),
            write(1),
            write(0),
        ]);
        remote
            .toggle_movie_in_camera_movie_mode_cancellable(duration(), pending())
            .await
            .unwrap();
        assert_eq!(remote.state(), ButtonState::Idle);
        script.done();
    });
}

#[test]
fn cancellation_during_discovery_and_error_cleanup_is_explicitly_released() {
    block_on(async {
        for prefix in [
            vec![Op::BlockHas],
            vec![
                Op::Write(vec![1, 0], Err(Error::Busy)),
                Op::BlockWrite(vec![1, 0]),
            ],
        ] {
            let mut ops = prefix;
            ops.extend([write(1), write(0)]);
            let (mut remote, script) = controller(ops);
            let (send, receive) = futures::channel::oneshot::channel();
            let mut movie = Box::pin(remote.toggle_movie_in_camera_movie_mode_cancellable(
                duration(),
                async {
                    let _ = receive.await;
                },
            ));
            assert!(poll!(&mut movie).is_pending());
            send.send(()).unwrap();
            let error = movie.await.unwrap_err();
            assert_eq!(error.cause, Error::Canceled);
            assert!(error.action_may_have_run);
            assert!(error.release_error.is_none());
            assert_eq!(remote.state(), ButtonState::Idle);
            script.done();
        }
    });
}
