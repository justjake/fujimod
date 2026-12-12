use fujimod_fuji_ptp::{
    backup::{SettingsFile, xe5::Inspector},
    recipe::{Recipe, Setting, Value},
};
fn fixture() -> SettingsFile {
    let mut b = vec![0; 70524];
    b[..16].copy_from_slice(b"FUJIFILMX-BACKUP");
    b[16..20].copy_from_slice(b"0100");
    b[20..24].copy_from_slice(b"X-E5");
    b[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
    b[0xa0..0xa4].copy_from_slice(&(70524u32 - 0xa8).to_le_bytes());
    for i in 0..3 {
        b[1991 + i * 3] = 1;
        b[34704 + i * 2..34706 + i * 2].copy_from_slice(&5000u16.to_le_bytes());
        b[34722 + i] = 4;
        b[34728 + i] = 6;
        b[34731 + i] = 18;
        b[34737 + i] = 18;
        b[34752 + i] = 7;
        b[34758 + i] = 4;
        b[34764 + i] = 4;
        b[34770 + i] = 4;
        b[34782 + i] = 2;
        b[34864 + i] = 9;
        b[34870 + i] = 9;
    }
    SettingsFile::parse(b).unwrap()
}
fn recipe(pairs: &[(Setting, Value)]) -> Recipe {
    Recipe {
        settings: pairs.iter().cloned().collect(),
        ..Recipe::default()
    }
}
fn c(s: &str) -> Value {
    Value::Choice(s.into())
}
#[test]
fn geometry_and_inactive_fields() {
    let f = fixture();
    let i = Inspector::new(&f).unwrap();
    assert!(i.slot(0).is_err());
    assert!(i.slot(4).is_err());
    for slot in 1..=3 {
        let s = i.slot(slot).unwrap();
        assert_eq!(s.fields.len(), 18);
        assert_eq!(s.fields[0].offsets, vec![1991 + usize::from(slot - 1) * 3]);
        let l = i.inspect_look(slot).unwrap();
        assert!(!l.recipe.settings.contains_key(&Setting::Kelvin));
        assert!(!l.recipe.settings.contains_key(&Setting::MonochromeWarmCool));
        assert!(l.unresolved.is_empty());
    }
    let mut b = f.bytes().to_vec();
    b[20..24].copy_from_slice(b"X-T5");
    assert!(Inspector::new(&SettingsFile::parse(b).unwrap()).is_err());
}
#[test]
fn grouped_dependencies_and_checksum_preserve_opaque_bytes() {
    use Setting::*;
    let f = fixture();
    let i = Inspector::new(&f).unwrap();
    let r = recipe(&[
        (FilmSimulation, c("ACROS+R")),
        (MonochromeWarmCool, Value::Integer(-18)),
        (WhiteBalance, c("KELVIN")),
        (Kelvin, Value::Integer(10000)),
        (Shadow, Value::HalfSteps(7)),
    ]);
    let p = i.plan_recipe(2, &r).unwrap();
    assert_eq!(p.changes().len(), 5);
    assert_eq!(p.consequences().len(), 2);
    let out = p.apply(&f).unwrap();
    let l = Inspector::new(&out).unwrap().inspect_look(2).unwrap();
    for (k, v) in r.settings {
        assert_eq!(l.recipe.settings.get(&k), Some(&v));
    }
    let changed: Vec<_> = p
        .changes()
        .iter()
        .flat_map(|d| d.after.offsets.clone())
        .chain([0x120, 0x121])
        .collect();
    for (n, (&a, &b)) in f.bytes().iter().zip(out.bytes()).enumerate() {
        if !changed.contains(&n) {
            assert_eq!(a, b, "offset {n}");
        }
    }
    let delta: i32 = p
        .changes()
        .iter()
        .flat_map(|d| d.after.raw.iter().zip(&d.before.raw))
        .map(|(&a, &b)| i32::from(a) - i32::from(b))
        .sum();
    assert_eq!(
        u16::from_le_bytes(out.bytes()[0x120..0x122].try_into().unwrap()),
        delta as u16
    );
    assert!(p.apply(&out).is_err());
}
#[test]
fn bounds_unknowns_and_atomic_rejection() {
    use Setting::*;
    let f = fixture();
    let i = Inspector::new(&f).unwrap();
    for (s, v) in [
        (Color, Value::Integer(5)),
        (Clarity, Value::Integer(-6)),
        (NoiseReduction, Value::Integer(-5)),
        (Sharpness, Value::Integer(5)),
        (Highlight, Value::HalfSteps(9)),
        (WhiteBalanceRed, Value::Integer(-10)),
        (MonochromeWarmCool, Value::Integer(19)),
        (Kelvin, Value::Integer(5001)),
        (ImageQuality, c("FINE")),
        (FilmSimulation, c("unknown")),
    ] {
        assert!(i.plan_recipe(1, &recipe(&[(s, v)])).is_err(), "{s:?}");
    }
    assert!(
        i.plan_recipe(1, &recipe(&[(MonochromeWarmCool, Value::Integer(1))]))
            .is_err()
    );
    assert!(
        i.plan_recipe(1, &recipe(&[(Kelvin, Value::Integer(6000))]))
            .is_err()
    );
    assert!(
        i.plan_recipe(
            1,
            &recipe(&[(FilmSimulation, c("ACROS")), (Color, Value::Integer(1))])
        )
        .is_err()
    );
    let mut b = f.bytes().to_vec();
    b[1991] = 255;
    b[34716] = 255;
    b[34722] = 255;
    let unknown = SettingsFile::parse(b).unwrap();
    let i = Inspector::new(&unknown).unwrap();
    let l = i.inspect_look(1).unwrap();
    for s in [
        FilmSimulation,
        WhiteBalance,
        NoiseReduction,
        Color,
        WhiteBalanceRed,
        Kelvin,
    ] {
        assert!(l.unresolved.contains_key(&s));
    }
    assert!(
        i.plan_recipe(1, &recipe(&[(NoiseReduction, Value::Integer(0))]))
            .is_err()
    );
}
#[test]
fn off_preserves_opaque_size_noops_and_multislot() {
    use Setting::*;
    let mut b = fixture().into_bytes();
    b[34785] = 255;
    b[0x120..0x122].copy_from_slice(&65535u16.to_le_bytes());
    let f = SettingsFile::parse(b).unwrap();
    let i = Inspector::new(&f).unwrap();
    let off = recipe(&[(Grain, c("OFF"))]);
    let p = i.plan_recipe(1, &off).unwrap();
    assert!(p.changes().is_empty());
    assert_eq!(p.apply(&f).unwrap(), f);
    let r = recipe(&[(WhiteBalanceRed, Value::Integer(-9))]);
    let p = i.plan_recipes(&[(1, r.clone()), (3, r.clone())]).unwrap();
    let out = p.apply(&f).unwrap();
    assert_eq!(out.bytes()[34785], 255);
    assert_eq!(out.bytes()[34865], 9);
    assert_eq!(p.checksum_change(), Some((65535, 17)));
    assert!(i.plan_recipes(&[(1, r.clone()), (1, r)]).is_err());
}
#[test]
fn signed_limits_and_white_balance_codes() {
    use Setting::*;
    let f = fixture();
    let i = Inspector::new(&f).unwrap();
    for (name, code) in [
        ("AUTO", 0),
        ("DAYLIGHT", 3),
        ("SHADE", 4),
        ("FLUORESCENT_1", 5),
        ("FLUORESCENT_2", 6),
        ("FLUORESCENT_3", 7),
        ("INCANDESCENT", 8),
        ("UNDERWATER", 9),
        ("KELVIN", 10),
    ] {
        let out = i
            .plan_recipe(3, &recipe(&[(WhiteBalance, c(name))]))
            .unwrap()
            .apply(&f)
            .unwrap();
        assert_eq!(out.bytes()[34718], code);
    }
    for (s, lo, hi) in [
        (Color, -4, 4),
        (Sharpness, -4, 4),
        (NoiseReduction, -4, 4),
        (Clarity, -5, 5),
        (WhiteBalanceBlue, -9, 9),
    ] {
        for v in [lo, hi] {
            let out = i
                .plan_recipe(1, &recipe(&[(s, Value::Integer(v))]))
                .unwrap()
                .apply(&f)
                .unwrap();
            assert_eq!(
                Inspector::new(&out)
                    .unwrap()
                    .inspect_look(1)
                    .unwrap()
                    .recipe
                    .settings[&s],
                Value::Integer(v)
            );
        }
    }
}

#[test]
fn dynamic_range_uses_portable_integer_semantics() {
    use Setting::DynamicRange;
    let f = fixture();
    let i = Inspector::new(&f).unwrap();
    for (value, raw) in [
        (c("AUTO"), 0),
        (Value::Integer(100), 1),
        (Value::Integer(200), 2),
        (Value::Integer(400), 3),
    ] {
        let r = recipe(&[(DynamicRange, value.clone())]);
        assert!(r.to_json().is_ok());
        let out = i.plan_recipe(1, &r).unwrap().apply(&f).unwrap();
        assert_eq!(out.bytes()[34743], raw);
        let look = Inspector::new(&out).unwrap().inspect_look(1).unwrap();
        assert_eq!(look.recipe.settings[&DynamicRange], value);
        assert!(look.recipe.to_json().is_ok());
    }
    assert!(
        i.plan_recipe(1, &recipe(&[(DynamicRange, c("DR100"))]))
            .is_err()
    );
}
