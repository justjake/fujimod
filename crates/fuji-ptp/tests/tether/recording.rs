use super::*;
use fujimod_fuji_ptp::tether::ExposureOutcome;
use std::{
    future::{pending, poll_fn},
    task::Poll,
};
fn actions(writable: bool, values: &[u16]) -> Exchange {
    let mut data = vec![8, 0xd2, 4, 0, u8::from(writable), 0, 0, 0, 0, 2];
    data.extend((values.len() as u16).to_le_bytes());
    for value in values {
        data.extend(value.to_le_bytes());
    }
    read(GET_DEVICE_PROP_DESC, &[0xd208], data)
}
fn prefix() -> Vec<Exchange> {
    vec![get(0xd16e, 5), get(0xd207, 2)]
}
#[test]
fn bulb_mf_and_movie_require_both_advertised_writable_gestures() {
    block_on(async {
        let mut ops = prefix();
        ops.extend([
            actions(false, &[0x500, 12]),
            actions(true, &[0x400, 12]),
            actions(true, &[0x500]),
            actions(true, &[0x804, 0x80]),
            actions(true, &[0x500, 12]),
            get(0x500a, 1),
            set(0xd208, 0x500),
            capture(),
            set(0xd208, 12),
            capture(),
            actions(true, &[0x800, 0x80]),
            set(0xd208, 0x800),
            capture(),
            set(0xd208, 0x80),
            capture(),
        ]);
        let mut s = session(ops);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        for _ in 0..3 {
            assert!(tether.start_bulb().await.is_err());
        }
        assert!(tether.start_movie().await.is_err());
        tether.start_bulb().await.unwrap();
        assert!(tether.start_movie().await.is_err());
        tether.let_go().await.unwrap();
        tether.start_movie().await.unwrap();
        tether.let_go().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn bulb_requires_locked_autofocus_and_releases_failed_or_unconfirmed_af() {
    block_on(async {
        for status in [0, 2, 3] {
            let mut ops = prefix();
            ops.extend([
                actions(true, &[0x200, 4, 0x500, 12]),
                get(0x500a, 0x8001),
                set(0xd208, 0x200),
                capture(),
                get(0xd209, status),
            ]);
            if status == 2 {
                ops.extend([set(0xd208, 0x500), capture(), set(0xd208, 12), capture()]);
            } else {
                ops.extend([set(0xd208, 4), capture()]);
            }
            let mut s = session(ops);
            let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
            let result = tether.start_bulb().await;
            assert_eq!(result.is_ok(), status == 2);
            tether.let_go().await.unwrap();
            assert!(s.into_inner().into_inner().0.is_empty());
        }
    });
}
#[test]
fn timed_bulb_cancel_before_start_or_after_open_never_repeats_open() {
    block_on(async {
        let mut ops = prefix();
        ops.extend([
            actions(true, &[0x500, 12]),
            get(0x500a, 1),
            set(0xd208, 0x500),
            capture(),
            set(0xd208, 12),
            capture(),
        ]);
        let mut s = session(ops);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(
            tether
                .bulb_for(Duration::ZERO, Duration::from_secs(1), pending())
                .await
                .is_err()
        );
        assert!(
            tether
                .bulb_for(Duration::from_secs(2), Duration::from_secs(1), pending())
                .await
                .is_err()
        );
        assert_eq!(
            tether
                .bulb_for(Duration::from_secs(1), Duration::from_secs(1), async {})
                .await
                .unwrap(),
            ExposureOutcome::CanceledBeforeStart
        );
        let mut polled = false;
        let cancel = poll_fn(|_| {
            if polled {
                Poll::Ready(())
            } else {
                polled = true;
                Poll::Pending
            }
        });
        assert_eq!(
            tether
                .bulb_for(Duration::from_secs(1), Duration::from_secs(1), cancel)
                .await
                .unwrap(),
            ExposureOutcome::CanceledAndReleased
        );
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
#[test]
fn failed_bulb_close_retains_release_obligation() {
    block_on(async {
        let mut ops = prefix();
        let mut fail = set(0xd208, 12);
        fail.code = 0x2002;
        ops.extend([
            actions(true, &[0x500, 12]),
            get(0x500a, 1),
            set(0xd208, 0x500),
            capture(),
            fail,
            set(0xd208, 12),
            capture(),
        ]);
        let mut s = session(ops);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(
            tether
                .bulb_for(Duration::from_millis(1), Duration::from_secs(1), pending())
                .await
                .is_err()
        );
        assert!(tether.start_bulb().await.is_err());
        tether.let_go().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

#[test]
fn dropped_hold_and_failed_open_keep_closing_obligation() {
    block_on(async {
        let mut ops = prefix();
        ops.extend([
            actions(true, &[0x500, 12]),
            get(0x500a, 1),
            set(0xd208, 0x500),
            capture(),
            set(0xd208, 12),
            capture(),
        ]);
        let mut s = session(ops);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        let mut exposure =
            Box::pin(tether.bulb_for(Duration::from_secs(60), Duration::from_secs(60), pending()));
        assert!(
            futures_lite::future::poll_once(exposure.as_mut())
                .await
                .is_none()
        );
        drop(exposure);
        assert!(tether.start_movie().await.is_err());
        tether.let_go().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());

        let mut ops = prefix();
        let mut fail = capture();
        fail.code = 0x2002;
        let mut cleanup = set(0xd208, 12);
        cleanup.code = 0x2002;
        ops.extend([
            actions(true, &[0x500, 12]),
            get(0x500a, 1),
            set(0xd208, 0x500),
            fail,
            cleanup,
            set(0xd208, 12),
            capture(),
        ]);
        let mut s = session(ops);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(tether.start_bulb().await.is_err());
        assert!(tether.start_bulb().await.is_err());
        tether.let_go().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

#[test]
fn timed_bulb_checks_the_timer_and_af_before_opening_and_closes_on_expiry() {
    block_on(async {
        let mut ops = prefix();
        ops.extend([
            actions(true, &[0x500, 12, 0x200]),
            get(0x500a, 0x8002),
            actions(true, &[0x500, 12]),
            get(0x500a, 1),
            set(0xd208, 0x500),
            capture(),
            set(0xd208, 12),
            capture(),
        ]);
        let mut s = session(ops);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        assert!(
            tether
                .bulb_for(Duration::MAX, Duration::MAX, pending())
                .await
                .is_err()
        );
        assert!(tether.start_bulb().await.is_err());
        assert_eq!(
            tether
                .bulb_for(Duration::from_millis(1), Duration::from_secs(1), pending())
                .await
                .unwrap(),
            ExposureOutcome::Released
        );
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
