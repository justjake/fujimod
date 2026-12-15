use fujimod_fuji_ptp::recipe::{Setting, Value};
use fujimod_photo_metadata::{Field, Metadata};
use fujimod_raw_conversion::recipe::{
    ExtractionOptions, WbShiftScale, from_fujifilm_metadata, from_fujifilm_metadata_with_options,
    to_settings,
};
use std::collections::BTreeMap;
fn metadata() -> Metadata {
    Metadata {
        little_endian: false,
        image: BTreeMap::new(),
        exif: BTreeMap::new(),
        gps: BTreeMap::new(),
        recipe: BTreeMap::new(),
    }
}
fn scalar(m: &mut Metadata, tag: u16, value: i32) {
    m.recipe.insert(
        tag,
        Field {
            tag,
            kind: 9,
            count: 1,
            bytes: value.to_le_bytes().to_vec(),
        },
    );
}
fn byte(m: &mut Metadata, tag: u16, value: i8) {
    m.recipe.insert(
        tag,
        Field {
            tag,
            kind: 1,
            count: 1,
            bytes: vec![value as u8],
        },
    );
}
fn choice(s: &str) -> Value {
    Value::Choice(s.into())
}
#[test]
fn extended_color_recipe_reaches_raw_settings() {
    let mut m = metadata();
    for (tag, value) in [
        (0x1401, 0x600),
        (0x1003, 0x4c0),
        (0x1002, 0xff0),
        (0x1005, 6500),
        (0x100e, 0x2e0),
        (0x100f, -3000),
        (0x1047, 32),
        (0x104c, 32),
        (0x1048, 64),
        (0x104e, 32),
        (0x1045, 1),
        (0x104a, 32),
        (0x1402, 1),
        (0x1403, 200),
        (0x1400, 3),
    ] {
        scalar(&mut m, tag, value);
    }
    m.recipe.insert(
        0x100a,
        Field {
            tag: 0x100a,
            kind: 9,
            count: 2,
            bytes: [40i32.to_le_bytes(), (-100i32).to_le_bytes()].concat(),
        },
    );
    let out = from_fujifilm_metadata_with_options(
        &m,
        ExtractionOptions {
            wb_shift_scale: WbShiftScale::Times20,
        },
    );
    assert!(out.unmapped.is_empty(), "{:?}", out.unmapped);
    assert_eq!(out.recipe.settings[&Setting::Grain], choice("WEAK LARGE"));
    let raw = to_settings(&out.recipe).unwrap();
    assert_eq!(raw.white_balance_shift_red, Some(2));
    assert_eq!(raw.white_balance_shift_blue, Some(-5));
    assert_eq!(raw.color_temperature, Some(6500));
    assert_eq!(raw.clarity, Some(-3));
    assert_eq!(raw.noise_reduction, Some(-4));
    assert_eq!(raw.color, Some(-3));
    assert_eq!(raw.dynamic_range, Some(200));
}
#[test]
fn grain_combinations_are_exact_and_unknowns_never_become_off() {
    for (strength, size, name) in [
        (0, 0, "OFF"),
        (32, 16, "WEAK SMALL"),
        (32, 32, "WEAK LARGE"),
        (64, 16, "STRONG SMALL"),
        (64, 32, "STRONG LARGE"),
    ] {
        let mut m = metadata();
        scalar(&mut m, 0x1047, strength);
        scalar(&mut m, 0x104c, size);
        let out = from_fujifilm_metadata(&m);
        assert_eq!(out.recipe.settings[&Setting::Grain], choice(name));
        assert!(out.unmapped.is_empty());
        to_settings(&out.recipe).unwrap();
    }
    for (strength, size) in [(32, 0), (64, 99), (16, 32), (7, 16)] {
        let mut m = metadata();
        scalar(&mut m, 0x1047, strength);
        scalar(&mut m, 0x104c, size);
        let out = from_fujifilm_metadata(&m);
        assert_eq!(out.unmapped, [0x1047, 0x104c]);
        assert!(!out.recipe.settings.contains_key(&Setting::Grain));
    }
    let mut m = metadata();
    scalar(&mut m, 0x1047, 32);
    assert_eq!(from_fujifilm_metadata(&m).unmapped, [0x1047]);
    scalar(&mut m, 0x1047, 48);
    assert_eq!(
        from_fujifilm_metadata(&m).recipe.settings[&Setting::Grain],
        choice("STRONG SMALL")
    );
}
#[test]
fn monochrome_signed_bytes_and_simulation_precedence() {
    let mut m = metadata();
    scalar(&mut m, 0x1401, 0x600);
    scalar(&mut m, 0x1003, 0x503);
    byte(&mut m, 0x1049, -9);
    byte(&mut m, 0x104b, 18);
    let out = from_fujifilm_metadata(&m);
    assert_eq!(
        out.recipe.settings[&Setting::FilmSimulation],
        choice("ACROS+G")
    );
    let raw = to_settings(&out.recipe).unwrap();
    assert_eq!(raw.monochrome_warm_cool, Some(-9));
    assert_eq!(raw.monochrome_magenta_green, Some(18));
    scalar(&mut m, 0x1003, 0);
    assert_eq!(from_fujifilm_metadata(&m).unmapped, [0x1049, 0x104b]);
}
#[test]
fn invalid_values_are_reported_not_rounded_or_defaulted() {
    let mut m = metadata();
    for (tag, value) in [
        (0x1002, 0xff0),
        (0x1005, 6501),
        (0x100f, 1550),
        (0x100b, 0x40),
        (0x1048, 3),
        (0x1402, 0x200),
        (0x1403, 230),
        (0x1443, 9),
        (0x1444, 3),
    ] {
        scalar(&mut m, tag, value);
    }
    m.recipe.insert(
        0x100a,
        Field {
            tag: 0x100a,
            kind: 9,
            count: 2,
            bytes: [1i32.to_le_bytes(), 20i32.to_le_bytes()].concat(),
        },
    );
    scalar(&mut m, 0x1438, 999);
    let out = from_fujifilm_metadata(&m);
    assert_eq!(
        out.unmapped,
        [
            0x1002, 0x1005, 0x100a, 0x100b, 0x100f, 0x1048, 0x1402, 0x1403, 0x1443, 0x1444
        ]
    );
    assert!(out.recipe.settings.is_empty());
}
#[test]
fn dynamic_range_uses_context_and_fixed_priority() {
    let mut m = metadata();
    scalar(&mut m, 0x1402, 0);
    scalar(&mut m, 0x140b, 400);
    scalar(&mut m, 0x1403, 200);
    let out = from_fujifilm_metadata(&m);
    assert_eq!(out.recipe.settings[&Setting::DynamicRange], choice("AUTO"));
    assert_eq!(out.unmapped, [0x1403]);
    scalar(&mut m, 0x1443, 1);
    scalar(&mut m, 0x1445, 2);
    let out = from_fujifilm_metadata(&m);
    assert_eq!(
        out.recipe.settings[&Setting::DynamicRangePriority],
        choice("STRONG")
    );
    assert!(!out.recipe.settings.contains_key(&Setting::DynamicRange));
    scalar(&mut m, 0x1040, -16);
    scalar(&mut m, 0x1041, 16);
    scalar(&mut m, 0x1443, 0);
    scalar(&mut m, 0x1444, 3);
    let out = from_fujifilm_metadata(&m);
    assert_eq!(
        out.recipe.settings[&Setting::DynamicRangePriority],
        choice("AUTO")
    );
    for setting in [Setting::DynamicRange, Setting::Highlight, Setting::Shadow] {
        assert!(!out.recipe.settings.contains_key(&setting));
    }
    assert!(!out.unmapped.contains(&0x1444));
}

#[test]
fn x100_legacy_nr_sentinel_and_white_priority_modes() {
    let mut m = metadata();
    scalar(&mut m, 0x100b, 0x100);
    scalar(&mut m, 0x100e, 0);
    scalar(&mut m, 0x1401, 0x400);
    scalar(&mut m, 0x1003, 0);
    for (code, name) in [
        (0, "AUTO"),
        (1, "AUTO WHITE PRIORITY"),
        (2, "AUTO AMBIENCE PRIORITY"),
    ] {
        scalar(&mut m, 0x1002, code);
        let out = from_fujifilm_metadata(&m);
        assert!(out.unmapped.is_empty());
        assert_eq!(
            out.recipe.settings[&Setting::NoiseReduction],
            Value::Integer(0)
        );
        assert_eq!(out.recipe.settings[&Setting::WhiteBalance], choice(name));
        assert_eq!(
            out.recipe.settings[&Setting::FilmSimulation],
            choice("Velvia")
        );
    }
    m.recipe.remove(&0x100e);
    assert!(
        !from_fujifilm_metadata(&m)
            .recipe
            .settings
            .contains_key(&Setting::NoiseReduction)
    );
}

#[test]
fn explicit_wb_policy_and_safe_default() {
    for (pair, scale, expected) in [
        ([60, -40], WbShiftScale::Times20, Some([3, -2])),
        ([-2, 5], WbShiftScale::Direct, Some([-2, 5])),
        ([0, 0], WbShiftScale::Unknown, None),
        ([9, 180], WbShiftScale::Heuristic, None),
        ([21, 0], WbShiftScale::Times20, None),
        ([200, 0], WbShiftScale::Times20, None),
    ] {
        let mut m = metadata();
        m.recipe.insert(
            0x100a,
            Field {
                tag: 0x100a,
                kind: 9,
                count: 2,
                bytes: pair.into_iter().flat_map(i32::to_le_bytes).collect(),
            },
        );
        let default = from_fujifilm_metadata(&m);
        let options = from_fujifilm_metadata_with_options(&m, ExtractionOptions::default());
        assert_eq!(default.recipe.settings, options.recipe.settings);
        assert_eq!(default.unmapped, options.unmapped);
        assert_eq!(default.unmapped, [0x100a]);
        let out = from_fujifilm_metadata_with_options(
            &m,
            ExtractionOptions {
                wb_shift_scale: scale,
            },
        );
        for (index, setting) in [Setting::WhiteBalanceRed, Setting::WhiteBalanceBlue]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                out.recipe.settings.get(&setting),
                expected.map(|p| Value::Integer(p[index])).as_ref()
            );
        }
    }
}
#[test]
fn color_film_needs_saturation_and_toning_uses_first_signed_byte() {
    let mut m = metadata();
    scalar(&mut m, 0x1401, 0x600);
    assert!(
        !from_fujifilm_metadata(&m)
            .recipe
            .settings
            .contains_key(&Setting::FilmSimulation)
    );
    scalar(&mut m, 0x1003, 0xffff);
    assert_eq!(from_fujifilm_metadata(&m).unmapped, [0x1003, 0x1401]);
    scalar(&mut m, 0x1003, 0);
    assert_eq!(
        from_fujifilm_metadata(&m).recipe.settings[&Setting::FilmSimulation],
        choice("Classic Chrome")
    );
    scalar(&mut m, 0x1003, 0x502);
    scalar(&mut m, 0x1049, 238);
    scalar(&mut m, 0x104b, 18);
    let out = from_fujifilm_metadata(&m);
    assert_eq!(
        out.recipe.settings[&Setting::MonochromeWarmCool],
        Value::Integer(-18)
    );
    assert_eq!(
        out.recipe.settings[&Setting::FilmSimulation],
        choice("ACROS+Ye")
    );
}
