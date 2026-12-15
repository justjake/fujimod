use fujimod_raw_conversion::profile::{Field, OnOff, Profile, Settings, WhiteBalance};

#[test]
fn optional_shooting_condition_is_independent_of_wb_source() {
    assert!(
        !Settings::default()
            .words()
            .unwrap()
            .iter()
            .any(|(f, _)| *f == Field::ShootingCondition)
    );
    for (value, code) in [(OnOff::On, 1), (OnOff::Off, 2)] {
        let settings = Settings {
            shooting_condition: Some(value),
            white_balance: Some(WhiteBalance::AsShot),
            ..Settings::default()
        };
        let words = settings.words().unwrap();
        assert!(words.contains(&(Field::ShootingCondition, code)));
        assert!(words.contains(&(Field::WhiteBalanceAsShot, 1)));
        assert!(!words.iter().any(|(f, _)| *f == Field::WhiteBalanceMode));
        let mut bytes = vec![0x55; 0x201 + 29 * 4];
        bytes[..2].copy_from_slice(&29u16.to_le_bytes());
        let profile = Profile(bytes.clone());
        let (patched, missing) = profile.patch(&[(Field::ShootingCondition, code)]);
        assert!(missing.is_empty());
        assert_eq!(patched.get(Field::ShootingCondition), Some(code));
        bytes[0x201..0x205].copy_from_slice(&code.to_le_bytes());
        assert_eq!(patched.0, bytes);
        assert_eq!(
            Settings::default().overlay(&settings).shooting_condition,
            Some(value)
        );
    }
    let absent = Profile(vec![0; 0x201]);
    assert_eq!(
        absent.patch(&[(Field::ShootingCondition, 1)]).1,
        [Field::ShootingCondition]
    );
}

#[test]
fn additional_wb_modes_select_explicit_source_and_roundtrip_json() {
    for (name, mode, code) in [
        ("CUSTOM_1", WhiteBalance::Custom1, 0x8008),
        ("CUSTOM_2", WhiteBalance::Custom2, 0x8009),
        ("CUSTOM_3", WhiteBalance::Custom3, 0x800a),
        (
            "AUTO_WHITE_PRIORITY",
            WhiteBalance::AutoWhitePriority,
            0x8020,
        ),
        (
            "AUTO_AMBIENCE_PRIORITY",
            WhiteBalance::AutoAmbiencePriority,
            0x8021,
        ),
    ] {
        let json = format!(
            r#"{{"white_balance":"{name}","shooting_condition":"OFF","white_balance_shift_red":-2}}"#
        );
        let settings: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(settings.white_balance, Some(mode));
        let words = settings.words().unwrap();
        assert!(words.contains(&(Field::WhiteBalanceAsShot, 2)));
        assert!(words.contains(&(Field::WhiteBalanceMode, code)));
        assert!(words.contains(&(Field::WhiteBalanceShiftRed, (-2i32) as u32)));
        assert_eq!(
            serde_json::from_str::<Settings>(&serde_json::to_string(&settings).unwrap()).unwrap(),
            settings
        );
        let invalid = Settings {
            color_temperature: Some(5000),
            ..settings
        };
        assert!(invalid.words().is_err());
    }
}

#[test]
fn portable_review_preserves_raw_only_controls_and_priority_modes() {
    use fujimod_fuji_ptp::recipe::{Setting, Value};
    use fujimod_raw_conversion::xraw::{self, RecipeIssueKind};
    let mut imported = xraw::parse(r#"<ConversionProfile application="XRFC" version="1.12.0.0"><PropertyGroup label="Test"></PropertyGroup></ConversionProfile>"#, xraw::Format::Fp3).unwrap();
    imported.settings.shooting_condition = Some(OnOff::Off);
    imported.settings.white_balance = Some(WhiteBalance::Custom2);
    let report = imported.recipe();
    assert_eq!(report.issues.len(), 2);
    assert!(
        report
            .issues
            .iter()
            .all(|issue| issue.kind == RecipeIssueKind::RawOnly)
    );
    assert!(!report.recipe.settings.contains_key(&Setting::WhiteBalance));
    for (mode, name) in [
        (WhiteBalance::AutoWhitePriority, "AUTO WHITE PRIORITY"),
        (WhiteBalance::AutoAmbiencePriority, "AUTO AMBIENCE PRIORITY"),
    ] {
        imported.settings.shooting_condition = None;
        imported.settings.white_balance = Some(mode);
        let report = imported.recipe();
        assert!(report.issues.is_empty());
        let settings = fujimod_raw_conversion::recipe::to_settings(&report.recipe).unwrap();
        assert_eq!(settings.white_balance, Some(mode));
        assert_eq!(
            report.recipe.settings[&Setting::WhiteBalance],
            Value::Choice(name.into())
        );
    }
}

#[test]
fn xraw_import_keeps_shooting_condition_separate_from_wb() {
    use fujimod_raw_conversion::xraw::{Format, parse};
    for (text, expected) in [("ON", OnOff::On), ("OFF", OnOff::Off)] {
        let xml = format!(
            r#"<ConversionProfile application="XRFC" version="1.12.0.0">
            <PropertyGroup label="Test">
                <ShootingCondition>{text}</ShootingCondition>
                <WBShootCond>ON</WBShootCond>
            </PropertyGroup>
        </ConversionProfile>"#
        );
        let settings = parse(&xml, Format::Fp3).unwrap().into_settings().unwrap();
        assert_eq!(settings.shooting_condition, Some(expected));
        assert_eq!(settings.white_balance, Some(WhiteBalance::AsShot));
    }
}
