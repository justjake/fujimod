use async_trait::async_trait;
use fujimod_fuji_bluetooth::{Error, grip::*};
use futures::{executor::block_on, task::noop_waker};
use std::{
    collections::VecDeque,
    future::Future,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
#[derive(Default)]
struct Fake {
    writes: Arc<Mutex<Vec<[u8; 3]>>>,
    outcomes: VecDeque<u8>,
}
#[async_trait]
impl Peripheral for Fake {
    async fn notify_state(&mut self, value: [u8; 3]) -> Result<(), Error> {
        self.writes.lock().unwrap().push(value);
        match self.outcomes.pop_front().unwrap_or(0) {
            1 => Err(Error::Transport("private adapter diagnostic".into())),
            2 => futures::future::pending().await,
            _ => Ok(()),
        }
    }
}
fn ready(outcomes: VecDeque<u8>) -> (Session<Fake>, Arc<Mutex<Vec<[u8; 3]>>>) {
    let fake = Fake {
        outcomes,
        ..Fake::default()
    };
    let writes = fake.writes.clone();
    let mut session = Session::new(fake, Duration::from_millis(100)).unwrap();
    session.connected().unwrap();
    session.subscription(true).unwrap();
    session.control(&[1]).unwrap();
    session.control(&[2]).unwrap();
    block_on(session.release()).unwrap();
    (session, writes)
}
#[test]
fn exact_packets() {
    for (button, byte) in [
        (Buttons::Released, 0),
        (Buttons::Focus, 16),
        (Buttons::Shutter, 48),
        (Buttons::Movie, 64),
        (Buttons::Zoom(Zoom::TeleFast), 1),
        (Buttons::Zoom(Zoom::TeleSlow), 3),
        (Buttons::Zoom(Zoom::WideFast), 4),
        (Buttons::Zoom(Zoom::WideSlow), 12),
    ] {
        assert_eq!(button.packet(), [0, 0, byte]);
    }
}
#[test]
fn readiness_bounds_and_handshake_repeats() {
    let mut s = Session::new(Fake::default(), Duration::from_secs(1)).unwrap();
    assert!(s.control(&[2]).is_err());
    s.connected().unwrap();
    assert!(s.connected().is_err());
    assert!(s.control(&[]).is_err());
    assert!(s.control(&[1; 21]).is_err());
    assert!(s.control(&[3]).is_err());
    for byte in [1, 1, 2, 2, 1] {
        s.control(&[byte]).unwrap();
    }
    assert_eq!(s.handshake(), Handshake::Ready);
    assert!(block_on(s.press(Buttons::Movie)).is_err());
    s.subscription(true).unwrap();
    assert!(block_on(s.press(Buttons::Movie)).is_err());
    block_on(s.release()).unwrap();
    block_on(s.press(Buttons::Movie)).unwrap();
}
#[test]
fn focus_shutter_and_watchdog_do_not_extend_hold() {
    let (mut s, w) = ready(VecDeque::new());
    block_on(s.press(Buttons::Focus)).unwrap();
    assert!(!block_on(s.advance(Duration::from_millis(60))).unwrap());
    block_on(s.press(Buttons::Focus)).unwrap();
    block_on(s.press(Buttons::Shutter)).unwrap();
    assert!(block_on(s.press(Buttons::Zoom(Zoom::WideFast))).is_err());
    assert!(block_on(s.advance(Duration::from_millis(40))).unwrap());
    assert_eq!(
        *w.lock().unwrap(),
        vec![[0, 0, 0], [0, 0, 16], [0, 0, 48], [0, 0, 0]]
    );
    assert_eq!(s.buttons(), ButtonState::Released);
}
#[test]
fn send_errors_cleanup_and_cleanup_errors_remain_owned() {
    for cleanup in [0, 1] {
        let (mut s, w) = ready(VecDeque::from([0, 1, cleanup]));
        let error = block_on(s.press(Buttons::Movie)).unwrap_err();
        assert_eq!(error.cleanup.is_some(), cleanup == 1);
        assert!(error.action_may_have_run);
        assert!(!format!("{error:?}").contains("private"));
        assert_eq!(*w.lock().unwrap(), vec![[0, 0, 0], [0, 0, 64], [0, 0, 0]]);
        assert_eq!(
            s.buttons(),
            if cleanup == 0 {
                ButtonState::Released
            } else {
                ButtonState::ReleaseRequired
            }
        );
        if cleanup == 1 {
            assert!(block_on(s.press(Buttons::Focus)).is_err());
            block_on(s.release()).unwrap();
        }
    }
}
#[test]
fn canceled_notification_requires_release() {
    let (mut s, w) = ready(VecDeque::from([0, 2]));
    {
        let mut future = pin!(s.press(Buttons::Movie));
        let waker = noop_waker();
        assert!(matches!(
            future.as_mut().poll(&mut Context::from_waker(&waker)),
            Poll::Pending
        ));
    }
    assert_eq!(s.buttons(), ButtonState::ReleaseRequired);
    assert!(block_on(s.press(Buttons::Movie)).is_err());
    block_on(s.release()).unwrap();
    assert_eq!(*w.lock().unwrap(), vec![[0, 0, 0], [0, 0, 64], [0, 0, 0]]);
}
#[test]
fn unsubscribe_and_reconnect_never_restore_held_input() {
    let (mut s, w) = ready(VecDeque::new());
    block_on(s.press(Buttons::Zoom(Zoom::TeleSlow))).unwrap();
    s.subscription(false).unwrap();
    assert!(block_on(s.release()).is_err());
    s.subscription(true).unwrap();
    assert!(block_on(s.press(Buttons::Movie)).is_err());
    block_on(s.release()).unwrap();
    s.disconnected();
    s.connected().unwrap();
    s.subscription(true).unwrap();
    assert_eq!(s.handshake(), Handshake::Waiting);
    assert!(block_on(s.press(Buttons::Movie)).is_err());
    s.control(&[2]).unwrap();
    block_on(s.release()).unwrap();
    assert_eq!(
        *w.lock().unwrap(),
        vec![[0, 0, 0], [0, 0, 3], [0, 0, 0], [0, 0, 0]]
    );
    s.disconnected();
    assert!(s.into_peripheral().is_ok());
}

#[test]
fn release_cancellation_and_timer_overflow_are_safe() {
    let (mut s, _) = ready(VecDeque::from([0, 0, 2]));
    block_on(s.press(Buttons::Focus)).unwrap();
    {
        let mut future = pin!(s.release());
        let waker = noop_waker();
        assert!(matches!(
            future.as_mut().poll(&mut Context::from_waker(&waker)),
            Poll::Pending
        ));
    }
    let rejected = block_on(s.press(Buttons::Shutter)).unwrap_err();
    assert!(!rejected.action_may_have_run);
    assert!(block_on(s.advance(Duration::MAX)).unwrap());
    assert_eq!(s.buttons(), ButtonState::Released);
    assert!(Session::new(Fake::default(), Duration::ZERO).is_err());
}
