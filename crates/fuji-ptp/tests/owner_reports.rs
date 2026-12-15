use fujimod_fuji_ptp::{
    recipe::{Setting, Value},
    settings::{Capabilities, Identity},
};
fn caps(model: &str, firmware: &str) -> Capabilities {
    Capabilities::documented(Identity {
        model: model.into(),
        firmware: firmware.into(),
        serial: "synthetic".into(),
    })
    .unwrap()
}
fn raw(caps: &Capabilities, setting: Setting, value: Value) -> &[u8] {
    &caps.properties[&setting].values[&value]
}
#[test]
fn owner_profiles_are_exact_firmware_bank_only_and_require_qualification() {
    for (model, firmware, slots) in [("GFX100S", "2.13", 6), ("X-M5", "1.30", 4)] {
        let c = caps(model, firmware);
        assert_eq!(c.slots, slots);
        assert_eq!(c.selector, Some(0xd18c));
        assert!(c.qualification.is_empty());
        assert!(c.properties.values().all(|p| p.live_code.is_none()));
        assert!(c.write_order.iter().all(|s| c.properties.contains_key(s)));
        for setting in [
            Setting::FilmSimulation,
            Setting::WhiteBalance,
            Setting::DynamicRange,
            Setting::DynamicRangePriority,
            Setting::Clarity,
        ] {
            assert!(!c.write_order.contains(&setting));
        }
        assert_eq!(
            raw(&c, Setting::DynamicRange, Value::Choice("AUTO".into())),
            [255, 255]
        );
        assert!(
            Capabilities::documented(Identity {
                model: model.into(),
                firmware: "unknown".into(),
                serial: String::new()
            })
            .is_err()
        );
    }
}
#[test]
fn gfx_does_not_inherit_aps_c_sizes_or_unobserved_ranges() {
    let c = caps("GFX100S", "2.13");
    assert_eq!(c.properties[&Setting::ImageSize].values.len(), 1);
    assert_eq!(
        raw(&c, Setting::ImageSize, Value::Choice("L 4:3".into())),
        [14, 0]
    );
    assert_eq!(
        raw(&c, Setting::MonochromeWarmCool, Value::Integer(2)),
        [20, 0]
    );
    assert_eq!(
        raw(&c, Setting::MonochromeMagentaGreen, Value::Integer(-1)),
        [246, 255]
    );
    assert!(
        !c.properties[&Setting::MonochromeWarmCool]
            .values
            .contains_key(&Value::Integer(18))
    );
    assert!(c.properties[&Setting::Kelvin].values.is_empty());
    assert!(
        !c.properties[&Setting::FilmSimulation]
            .values
            .contains_key(&Value::Choice("REALA ACE".into()))
    );
}
#[test]
fn xm5_retains_exact_confirmed_values_and_excludes_refused_auto_priority() {
    let c = caps("X-M5", "1.30");
    assert_eq!(
        raw(
            &c,
            Setting::FilmSimulation,
            Value::Choice("REALA ACE".into())
        ),
        [20, 0]
    );
    assert_eq!(
        raw(&c, Setting::Highlight, Value::HalfSteps(-1)),
        [251, 255]
    );
    assert_eq!(
        raw(&c, Setting::Kelvin, Value::Integer(5300)),
        5300u16.to_le_bytes()
    );
    assert_eq!(c.properties[&Setting::DynamicRangePriority].values.len(), 1);
    assert!(c.properties[&Setting::Shadow].values.is_empty());
    assert!(c.properties[&Setting::MonochromeWarmCool].values.is_empty());
    for raw in c.properties[&Setting::Grain].values.values() {
        assert!((1..=5).contains(&raw[0]));
        assert_eq!(raw.len(), 2);
    }
}
