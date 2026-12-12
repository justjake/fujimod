use super::*;
use controls::DepthOfFieldScale::{FilmFormatBasis, PixelBasis};

fn info(model: &str, firmware: &str, properties: &[u16]) -> Exchange {
    let mut bytes = vec![0; 8];
    write_string(&mut bytes, "");
    bytes.extend([0; 2]);
    let ops = [
        GET_DEVICE_PROP_DESC,
        GET_DEVICE_PROP_VALUE,
        SET_DEVICE_PROP_VALUE,
    ];
    for values in [&ops[..], &[], properties, &[], &[]] {
        bytes.extend((values.len() as u32).to_le_bytes());
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
    }
    for text in ["FUJIFILM", model, firmware, "test"] {
        write_string(&mut bytes, text);
    }
    read(GET_DEVICE_INFO, &[], bytes)
}
fn gfx() -> Exchange {
    info("GFX100RF", "1.12", &[0xd028, 0xd16e])
}
fn descriptor(current: u8, second: u8) -> Exchange {
    read(
        GET_DEVICE_PROP_DESC,
        &[0xd028],
        vec![
            0x28, 0xd0, 4, 0, 1, 1, 0, current, 0, 2, 2, 0, 1, 0, second, 0,
        ],
    )
}

#[test]
fn tether_scale_checks_model_mode_enum_and_readback() {
    block_on(async {
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            gfx(),
            get(0xd16e, 5),
            descriptor(1, 2),
            set(0xd028, 2),
            get(0xd028, 2),
            gfx(),
            get(0xd16e, 5),
            descriptor(2, 2),
            gfx(),
            get(0xd16e, 5),
            descriptor(2, 2),
            set(0xd028, 1),
            get(0xd028, 2),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        let result = tether
            .set_depth_of_field_scale(FilmFormatBasis)
            .await
            .unwrap();
        assert_eq!(result.support, controls::Support::Verified);
        assert_eq!(
            controls::DepthOfFieldScale::from_value(&result.descriptor.unwrap().current).unwrap(),
            FilmFormatBasis
        );
        tether
            .set_depth_of_field_scale(FilmFormatBasis)
            .await
            .unwrap();
        assert!(tether.set_depth_of_field_scale(PixelBasis).await.is_err());
        tether.release().await.unwrap();
        assert!(tether.set_depth_of_field_scale(PixelBasis).await.is_err());
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

#[test]
fn generic_control_cannot_bypass_ambiguous_property_guard() {
    block_on(async {
        let code = Control::DepthOfFieldScale;
        let mut s = session(vec![]);
        for invalid in [Value::I16(1), Value::U16(0), Value::U16(3)] {
            assert!(controls::change(&mut s, code, &invalid).await.is_err());
        }
        for exchanges in [
            vec![info("X-T5", "1.12", &[0xd028, 0xd16e])],
            vec![info("GFX100RF", "1.13", &[0xd028, 0xd16e])],
            vec![info("GFX100RF", "1.12", &[0xd16e])],
            vec![gfx(), get(0xd16e, 6)],
            vec![gfx(), get(0xd16e, 5), descriptor(1, 3)],
            vec![gfx(), get(0xd16e, 5), descriptor(0, 2)],
        ] {
            let mut s = session(exchanges);
            assert!(
                controls::change(&mut s, code, &Value::U16(2))
                    .await
                    .is_err()
            );
            assert!(s.into_inner().into_inner().0.is_empty());
        }
        let mut s = session(vec![info("X-T5", "1.12", &[0xd028])]);
        let item = controls::Observed::inspect(&mut s, code).await.unwrap();
        assert_eq!(item.support, controls::Support::Unknown);
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}

#[test]
fn poll_and_battery_reads_respect_tether_ownership() {
    use fujimod_fuji_ptp::{battery, monitor};
    block_on(async {
        let mut monitor = monitor::Monitor::new(&[0xd028]).unwrap();
        let mut s = session(vec![
            get(0xd16e, 5),
            get(0xd207, 2),
            gfx(),
            descriptor(1, 2),
            get(0xd028, 1),
            descriptor(1, 2),
            gfx(),
            gfx(),
            get(0xd207, 2),
            set(0xd207, 1),
            get(0xd207, 1),
        ]);
        let mut tether = Tether::usb(&mut s, timing()).await.unwrap();
        let baseline = tether.poll_controls(&mut monitor, || false).await.unwrap();
        assert_eq!(
            baseline.states[&0xd028],
            monitor::State::Value(Value::U16(1))
        );
        let readings = tether
            .batteries(battery::Limits::default(), || false)
            .await
            .unwrap();
        assert!(
            readings
                .iter()
                .all(|r| matches!(r.observation, battery::Observation::NotAdvertised))
        );
        tether.release().await.unwrap();
        assert_eq!(
            tether.poll_controls(&mut monitor, || false).await,
            Err(monitor::PollError::Released)
        );
        assert!(
            tether
                .batteries(battery::Limits::default(), || false)
                .await
                .is_err()
        );
        assert!(s.into_inner().into_inner().0.is_empty());
    });
}
