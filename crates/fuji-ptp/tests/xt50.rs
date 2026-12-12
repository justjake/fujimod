use fujimod_fuji_ptp::{
    recipe::{Recipe, Setting, Value},
    settings::*,
};
use std::collections::BTreeMap;
fn caps(firmware: &str) -> Capabilities {
    Capabilities::documented(Identity {
        model: "X-T50".into(),
        firmware: firmware.into(),
        serial: "synthetic".into(),
    })
    .unwrap()
}
fn choice(name: &str) -> Value {
    Value::Choice(name.into())
}
fn snapshot(c: &Capabilities) -> Snapshot {
    let mut values: BTreeMap<_, _> = c
        .properties
        .iter()
        .map(|(s, p)| (*s, p.values.values().next().unwrap().clone()))
        .collect();
    for (s, v) in [
        (Setting::FilmSimulation, choice("ACROS")),
        (Setting::DynamicRangePriority, choice("OFF")),
        (Setting::WhiteBalance, choice("DAYLIGHT")),
    ] {
        values.insert(s, c.properties[&s].values[&v].clone());
    }
    Snapshot {
        identity: c.identity.clone(),
        target: Target::Slot(7),
        values,
    }
}
fn recipe(setting: Setting, value: Value) -> Recipe {
    Recipe {
        name: String::new(),
        settings: BTreeMap::from([(setting, value)]),
    }
}
#[test]
fn exact_body_firmware_and_slot_namespace() {
    use Setting::*;
    let expected = [
        (FilmSimulation, 0xd192),
        (DynamicRangePriority, 0xd191),
        (WhiteBalance, 0xd199),
        (Kelvin, 0xd19c),
        (DynamicRange, 0xd190),
        (Highlight, 0xd19d),
        (Shadow, 0xd19e),
        (Color, 0xd19f),
        (Sharpness, 0xd1a0),
        (Clarity, 0xd1a2),
        (WhiteBalanceRed, 0xd19a),
        (WhiteBalanceBlue, 0xd19b),
        (Grain, 0xd195),
        (ColorChrome, 0xd196),
        (ColorChromeBlue, 0xd197),
        (NoiseReduction, 0xd1a1),
        (MonochromeWarmCool, 0xd193),
        (MonochromeMagentaGreen, 0xd194),
        (ImageSize, 0xd18e),
        (ImageQuality, 0xd18f),
        (SmoothSkin, 0xd198),
        (LensModulationOptimizer, 0xd1a3),
        (ColorSpace, 0xd1a4),
    ];
    for firmware in ["1.31", "1.32"] {
        let c = caps(firmware);
        assert_eq!(
            (c.slots, c.selector, c.required_usb_mode),
            (7, Some(0xd18c), 6)
        );
        assert!(c.qualification.is_empty());
        assert_eq!(c.properties.len(), 23);
        for (setting, code) in expected {
            let p = &c.properties[&setting];
            assert_eq!(p.slot_code, Some(code));
            assert_eq!(p.live_code, None);
            assert!(p.values.values().all(|raw| raw.len() == 2));
        }
    }
    for firmware in ["1.30", "1.33", "1.320", ""] {
        assert!(
            Capabilities::documented(Identity {
                model: "X-T50".into(),
                firmware: firmware.into(),
                serial: String::new()
            })
            .is_err()
        );
    }
    assert!(caps("1.31").write_order.is_empty());
}
#[test]
fn measured_and_capability_domains_preserve_semantic_reads() {
    use Setting::*;
    let c = caps("1.32");
    for (setting, name, raw) in [
        (DynamicRange, "AUTO", 0xffffu16),
        (ColorSpace, "ADOBE RGB", 2),
        (WhiteBalance, "CUSTOM 1", 0x8008),
        (WhiteBalance, "CUSTOM 2", 0x8009),
        (WhiteBalance, "CUSTOM 3", 0x800a),
        (WhiteBalance, "AUTO WHITE PRIORITY", 0x8020),
        (WhiteBalance, "AUTO AMBIENCE PRIORITY", 0x8021),
        (ImageSize, "S 4:3", 10),
        (ImageSize, "S 5:4", 12),
        (ImageSize, "L 4:3", 14),
        (ImageSize, "L 5:4", 16),
        (ImageSize, "M 4:3", 18),
        (ImageSize, "M 5:4", 20),
    ] {
        assert_eq!(
            c.properties[&setting].values[&choice(name)],
            raw.to_le_bytes()
        );
    }
    assert_eq!(c.properties[&WhiteBalance].values.len(), 14);
    assert_eq!(c.properties[&ImageSize].values.len(), 15);
    for setting in [MonochromeWarmCool, MonochromeMagentaGreen] {
        for v in [-18, 0, 18] {
            assert_eq!(
                c.properties[&setting].values[&Value::Integer(v)],
                ((v * 10) as i16).to_le_bytes()
            );
        }
        assert!(
            !c.properties[&setting]
                .values
                .contains_key(&Value::Integer(19))
        );
    }
    assert!(
        !c.properties[&DynamicRange]
            .values
            .contains_key(&Value::Integer(0))
    );
    assert!(
        !c.properties[&DynamicRangePriority]
            .values
            .values()
            .any(|v| v == &[3, 0])
    );
    let mut b = snapshot(&c);
    for raw in [6, 7] {
        b.values.insert(Grain, vec![raw, 0]);
        assert_eq!(b.recipe(&c).settings[&Grain], choice("OFF"));
    }
    b.values.insert(Sharpness, 1234u16.to_le_bytes().to_vec());
    assert!(!b.recipe(&c).settings.contains_key(&Sharpness));
    assert_eq!(b.values[&Sharpness], 1234u16.to_le_bytes());
    assert_eq!(c.properties[&Grain].values.len(), 5);
    assert!(c.write_order.contains(&Grain));
    assert!(
        !c.properties[&Grain]
            .values
            .values()
            .any(|v| v == &[6, 0] || v == &[7, 0])
    );
}
#[test]
fn mono_and_priority_dependencies_follow_xt50_measurements() {
    use Setting::*;
    let c = caps("1.32");
    let mut b = snapshot(&c);
    for setting in [
        ColorChrome,
        ColorChromeBlue,
        WhiteBalanceRed,
        WhiteBalanceBlue,
    ] {
        let value = if matches!(setting, WhiteBalanceRed | WhiteBalanceBlue) {
            Value::Integer(2)
        } else {
            choice("STRONG")
        };
        assert!(plan(&c, &b, &recipe(setting, value)).is_ok(), "{setting:?}");
    }
    assert!(plan(&c, &b, &recipe(Color, Value::Integer(1))).is_err());
    for film in ["PROVIA", "Sepia"] {
        b.values.insert(
            FilmSimulation,
            c.properties[&FilmSimulation].values[&choice(film)].clone(),
        );
        assert!(plan(&c, &b, &recipe(MonochromeWarmCool, Value::Integer(1))).is_err());
    }
    b.values.insert(DynamicRangePriority, vec![2, 0]);
    for setting in [Highlight, Shadow] {
        assert!(plan(&c, &b, &recipe(setting, Value::HalfSteps(2))).is_err());
    }
}
#[test]
fn unresolved_bank_gates_and_live_mirror_are_not_writable() {
    use Setting::*;
    let c = caps("1.32");
    let mut b = snapshot(&c);
    for setting in [
        DynamicRange,
        DynamicRangePriority,
        ImageSize,
        Clarity,
        WhiteBalance,
        Kelvin,
        LensModulationOptimizer,
        ColorSpace,
    ] {
        let value = c.properties[&setting].values.keys().next().unwrap().clone();
        assert!(
            plan(&c, &b, &recipe(setting, value)).is_err(),
            "{setting:?}"
        );
        assert!(b.recipe(&c).settings.contains_key(&setting));
    }
    b.target = Target::Live;
    assert!(plan(&c, &b, &recipe(Sharpness, Value::Integer(1))).is_err());
    let c = caps("1.31");
    assert!(plan(&c, &snapshot(&c), &recipe(Sharpness, Value::Integer(1))).is_err());
}
#[test]
fn maps_do_not_grant_write_authorization() {
    struct NoIo;
    impl fujimod_ptp::Transport for NoIo {
        async fn send(&mut self, _: fujimod_ptp::Container<&[u8]>) -> fujimod_ptp::Result<()> {
            panic!("unqualified write sent a command")
        }
        async fn receive(&mut self) -> fujimod_ptp::Result<fujimod_ptp::Container<Vec<u8>>> {
            panic!("unqualified write read a response")
        }
    }
    futures_lite::future::block_on(async {
        let c = caps("1.32");
        let b = snapshot(&c);
        let mut s = fujimod_ptp::Session::attached(NoIo, 1);
        let e = apply(
            &mut s,
            &c,
            &b,
            &recipe(Setting::Sharpness, Value::Integer(1)),
            &WritePermit::approve(c.identity.clone()),
        )
        .await
        .unwrap_err();
        assert!(!e.mutation_attempted);
    });
}
