use super::*;

fn descriptor(current: i16, writable: bool) -> Exchange {
    // Signed range -20..=20 with step 2.
    let mut b = vec![0x71, 0xd1, 3, 0, writable.into(), 0, 0];
    b.extend(current.to_le_bytes());
    b.push(1);
    for n in [-20_i16, 20, 2] {
        b.extend(n.to_le_bytes());
    }
    read(GET_DEVICE_PROP_DESC, &[0xd171], b)
}

fn busy_position() -> Exchange {
    Exchange {
        code: DEVICE_BUSY,
        ..call(GET_DEVICE_PROP_VALUE, &[0xd171])
    }
}

#[test]
fn manual_focus_samples_motion_once_per_attempt_and_reports_mismatch() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            descriptor(-10, false),
            descriptor(-10, true),
            descriptor(-10, true),
            set(0xd171, (-16_i16) as u16),
            busy_position(),
            get(0xd171, (-12_i16) as u16),
            get(0xd171, (-16_i16) as u16),
            descriptor(-16, true),
            set(0xd171, 20),
            get(0xd171, 16),
            get(0xd171, 18),
            get(0xd171, 18),
            descriptor(18, true),
            set(0xd171, 16),
            get(0xd171, 16),
            get(0xd207, 1),
        ]);
        let mut t = Tether::usb(&mut s, timing()).await.unwrap();
        assert_eq!(t.focus_position().await.unwrap(), -10);
        assert_eq!(t.set_focus_position(-10).await.unwrap().attempts, 0);
        let result = t.set_focus_position(-16).await.unwrap();
        assert!(result.reached());
        assert_eq!(result.attempts, 3);
        let result = t.set_focus_position(20).await.unwrap();
        assert!(!result.reached());
        assert_eq!(
            (result.requested, result.observed, result.attempts),
            (20, 18, 3)
        );
        assert_eq!(t.set_focus_position(16).await.unwrap().attempts, 1);
        t.release().await.unwrap();
        assert!(t.focus_position().await.is_err());
        assert!(t.set_focus_position(10).await.is_err());
        assert!(s.into_inner().into_inner().0.is_empty());
    })
}

#[test]
fn manual_focus_rejects_invalid_requests_and_propagates_read_failure() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            descriptor(0, false),
            descriptor(0, true),
            descriptor(0, true),
            read(
                GET_DEVICE_PROP_DESC,
                &[0xd171],
                vec![0x71, 0xd1, 4, 0, 1, 0, 0, 2, 0, 0],
            ),
            descriptor(0, true),
            set(0xd171, 2),
            busy_position(),
            busy_position(),
            busy_position(),
            descriptor(0, true),
            set(0xd171, 4),
            read(GET_DEVICE_PROP_VALUE, &[0xd171], vec![4]),
            get(0xd207, 1),
        ]);
        let mut t = Tether::usb(&mut s, timing()).await.unwrap();
        for target in [2, 22, 1, 2] {
            assert!(t.set_focus_position(target).await.is_err());
        }
        assert!(matches!(
            t.set_focus_position(2).await,
            Err(Error::Response {
                code: DEVICE_BUSY,
                ..
            })
        ));
        assert!(t.set_focus_position(4).await.is_err());
        t.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    })
}

#[test]
fn focus_stack_stops_before_shutter_on_mismatch_or_cancellation() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            handles(STILL, &[]),
            descriptor(0, true),
            set(0xd171, 10),
            get(0xd171, 4),
            get(0xd171, 8),
            get(0xd171, 8),
            handles(STILL, &[]),
            descriptor(8, true),
            set(0xd171, 10),
            get(0xd171, 8),
            get(0xd171, 10),
            get(0xd207, 1),
        ]);
        let mut t = Tether::usb(&mut s, timing()).await.unwrap();
        let frames = [Frame {
            changes: vec![(Control::FocusPosition, Value::I16(10))],
            ..Frame::default()
        }];
        let error = t
            .sequence(&frames, 1, || false, |_, _, _| unreachable!())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("requested focus 10, observed 8"));
        let mut checks = 0;
        let count = t
            .sequence(
                &frames,
                1,
                || {
                    checks += 1;
                    checks == 3
                },
                |_, _, _| unreachable!(),
            )
            .await
            .unwrap();
        assert_eq!(count, 0);
        t.release().await.unwrap();
        assert!(s.into_inner().into_inner().0.is_empty());
    })
}
