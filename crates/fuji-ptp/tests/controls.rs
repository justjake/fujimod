use fujimod_fuji_ptp::controls::{Control, Group, advertised};
use fujimod_ptp::{DeviceInfo, Event, EventKind};

#[test]
fn every_control_round_trips_and_unqualified_actions_stay_raw() {
    let gfx = DeviceInfo {
        manufacturer: "FUJIFILM".into(),
        model: "GFX100RF".into(),
        device_version: "1.12".into(),
        properties: vec![0xd028],
        ..Default::default()
    };
    assert_eq!(
        advertised(&gfx).collect::<Vec<_>>(),
        [Control::DepthOfFieldScale]
    );
    assert_eq!(Control::DepthOfFieldScale.group(), Group::Focus);
    let mut other = gfx.clone();
    other.device_version = "1.13".into();
    assert_eq!(advertised(&other).count(), 0);
    for &control in Control::ALL {
        assert_eq!(Control::resolve(&gfx, control as u16), Some(control));
        if control != Control::DepthOfFieldScale {
            assert_eq!(Control::from_code(control as u16), Some(control));
        }
    }
    for raw in [
        0xd028, 0xd145, 0xd146, 0xd15d, 0xd17f, 0xd183, 0xd185, 0xd18c, 0xd192, 0xd208, 0xd222,
        0xd223, 0xffff,
    ] {
        assert_eq!(Control::from_code(raw), None);
    }
}

#[test]
fn discover_without_probing_or_guessing_access() {
    let info = DeviceInfo {
        properties: vec![0xd395, 0xd043, 0xd032, 0x500a, 0xd395, 0xd189, 0xd043],
        ..Default::default()
    };
    assert_eq!(
        advertised(&info).collect::<Vec<_>>(),
        [
            Control::FocusArea,
            Control::Clarity,
            Control::FocusMode,
            Control::SmoothSkin
        ],
    );
    assert_eq!(
        advertised(&info)
            .filter(|c| c.group() == Group::Focus)
            .collect::<Vec<_>>(),
        [Control::FocusArea, Control::FocusMode],
    );
    assert_eq!(info.properties.len(), 7);
    assert_eq!(advertised(&DeviceInfo::default()).count(), 0);
}

#[test]
fn property_events_resolve_standard_and_fujifilm_codes() {
    for (raw, expected) in [
        (0x5018, Some(Control::BurstCount)),
        (0xd029, Some(Control::ColorChrome)),
        (0xd031, Some(Control::MonochromeMagentaGreen)),
        (0xd1a5, Some(Control::FujiImageSize)),
        (0xd043, None),
    ] {
        let event = Event {
            code: 0x4006,
            transaction: 1,
            params: vec![raw],
        };
        let EventKind::DevicePropChanged { property } = event.kind().unwrap() else {
            panic!("expected a property event");
        };
        assert_eq!(Control::from_code(property), expected);
    }
}
