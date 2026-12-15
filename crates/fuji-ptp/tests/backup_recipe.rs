use fujimod_fuji_ptp::{
    backup::{FileField, SettingsFile},
    recipe::{Recipe, Setting, Value},
};
fn file() -> SettingsFile {
    let mut b = vec![0; 70524];
    b[..16].copy_from_slice(b"FUJIFILMX-BACKUP");
    b[16..20].copy_from_slice(b"0100");
    b[20..26].copy_from_slice(b"X100VI");
    b[0x98..0x9c].copy_from_slice(&0xa8u32.to_le_bytes());
    b[0xa0..0xa4].copy_from_slice(&(70524u32 - 0xa8).to_le_bytes());
    for s in 0..7 {
        let a = 0xf800 + s * 0x400;
        b[a + 0x64] = 15;
        b[a + 0x76] = 4;
        b[a + 0x79] = 4;
        b[a + 0x7b] = 4;
        b[a + 0x7d] = 4;
        b[a + 0x81] = 2;
    }
    SettingsFile::parse(b).unwrap()
}
fn recipe(p: &[(Setting, Value)]) -> Recipe {
    Recipe {
        settings: p.iter().cloned().collect(),
        ..Recipe::default()
    }
}
fn c(s: &str) -> Value {
    Value::Choice(s.into())
}
#[test]
fn plans_atomic_supported_subset_and_preserves_bytes() {
    use Setting::*;
    let f = file();
    let r = recipe(&[
        (Sharpness, Value::Integer(-4)),
        (Highlight, Value::HalfSteps(-3)),
        (Shadow, Value::HalfSteps(8)),
        (ColorChrome, c("STRONG")),
        (ColorChromeBlue, c("WEAK")),
        (Grain, c("WEAK LARGE")),
        (ColorSpace, c("ADOBE_RGB")),
    ]);
    let p = f.plan_recipe("1.31", 7, &r).unwrap();
    assert_eq!(p.edits().len(), 8);
    assert_eq!(p.changes().len(), 8);
    assert_eq!(p.dependencies().len(), 2);
    let out = p.apply(&f).unwrap();
    out.verify_edit(&f, "1.31").unwrap();
    let look = out.inspect_look("1.31", 7).unwrap();
    for (s, v) in r.settings {
        assert_eq!(look.recipe.settings.get(&s), Some(&v));
    }
    for (at, (&a, &b)) in f.bytes().iter().zip(out.bytes()).enumerate() {
        if ![0x108, 0x109].contains(&at) && !p.changes().iter().any(|c| c.after.offset == at) {
            assert_eq!(a, b);
        }
    }
    assert!(p.apply(&out).is_err());
}
#[test]
fn rejects_unqualified_unsupported_unknown_and_inactive_even_noops() {
    use Setting::*;
    let f = file();
    assert!(f.plan_recipe("1.30", 1, &Recipe::default()).is_err());
    assert!(f.plan_recipe("1.31", 0, &Recipe::default()).is_err());
    for (s, v) in [
        (FilmSimulation, c("Classic Chrome")),
        (SmoothSkin, c("STRONG")),
        (DynamicRange, Value::Integer(100)),
        (WhiteBalance, c("AUTO")),
        (Sharpness, Value::Integer(5)),
        (Highlight, Value::HalfSteps(9)),
    ] {
        assert!(
            f.plan_recipe("1.31", 1, &recipe(&[(s, v), (ColorSpace, c("ADOBE_RGB"))]))
                .is_err()
        );
    }
    for (offset, raw, s, v) in [
        (0x76, 2, Highlight, Value::HalfSteps(0)),
        (0x64, 23, ColorChrome, c("OFF")),
        (0x64, 255, ColorChromeBlue, c("OFF")),
        (0x79, 255, Sharpness, Value::Integer(0)),
    ] {
        let mut b = f.bytes().to_vec();
        b[0xf800 + offset] = raw;
        let f = SettingsFile::parse(b).unwrap();
        assert!(f.plan_recipe("1.31", 1, &recipe(&[(s, v)])).is_err());
    }
}
#[test]
fn off_preserves_unknown_size_and_noops() {
    let mut b = file().into_bytes();
    b[0xf882] = 255;
    let f = SettingsFile::parse(b).unwrap();
    let r = recipe(&[(Setting::Grain, c("OFF"))]);
    let p = f.plan_recipe("1.31", 1, &r).unwrap();
    assert!(p.edits().is_empty());
    assert_eq!(p.apply(&f).unwrap(), f);
    assert!(
        f.plan_recipe("1.31", 1, &recipe(&[(Setting::Grain, c("WEAK SMALL"))]))
            .is_err()
    );
    let p = f
        .plan_recipe(
            "1.31",
            1,
            &recipe(&[(Setting::Sharpness, Value::Integer(4))]),
        )
        .unwrap();
    assert_eq!(p.edits()[0].field, FileField::Sharpness);
}

#[test]
fn smooth_skin_only_verified_off_and_weak() {
    let f = file();
    for name in ["OFF", "WEAK"] {
        let p = f
            .plan_recipe("1.31", 1, &recipe(&[(Setting::SmoothSkin, c(name))]))
            .unwrap();
        let out = p.apply(&f).unwrap();
        assert_eq!(
            out.inspect_look("1.31", 1).unwrap().recipe.settings[&Setting::SmoothSkin],
            c(name)
        );
    }
    assert!(
        f.plan_recipe("1.31", 1, &recipe(&[(Setting::SmoothSkin, c("STRONG"))]))
            .is_err()
    );
}
