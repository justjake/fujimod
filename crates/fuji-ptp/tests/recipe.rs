use fujimod_fuji_ptp::recipe::*;
use std::collections::BTreeMap;
#[test]
fn partial_recipe_diff_and_json_roundtrip() {
    let old = Recipe {
        name: "old".into(),
        settings: BTreeMap::from([
            (Setting::Color, Value::Integer(2)),
            (Setting::Shadow, Value::HalfSteps(3)),
        ]),
    };
    let new = Recipe {
        name: "new".into(),
        settings: BTreeMap::from([(Setting::Color, Value::Integer(-1))]),
    };
    let differences = old.diff(&new);
    assert_eq!(differences.len(), 1);
    assert_eq!(differences[0].before, Some(Value::Integer(2)));
    assert_eq!(
        serde_json::from_str::<Recipe>(&serde_json::to_string(&old).unwrap()).unwrap(),
        old
    );
}

#[test]
fn portable_files_are_typed_and_do_not_implicitly_qualify_a_body() {
    let recipe = Recipe {
        name: "夜景".into(),
        settings: BTreeMap::from([
            (Setting::FilmSimulation, Value::Choice("Future Film".into())),
            (Setting::Highlight, Value::HalfSteps(-3)),
            (Setting::WhiteBalanceRed, Value::Integer(2)),
        ]),
    };
    let text = recipe.to_json().unwrap();
    assert_eq!(Recipe::from_json(&text).unwrap(), recipe);
    assert!(!text.contains("serial"));
    for input in [
        r#"{"name":"A","name":"B","settings":{}}"#,
        r#"{"name":"","settings":{"Color":{"Integer":1},"Color":{"Integer":2}}}"#,
        r#"{"name":"","settings":{"Color":{"Integer":1,"Integer":2}}}"#,
        r#"{"name":"","settings":{"Grain":{"Choice":""}}}"#,
        r#"{"name":"","settings":{"WhiteBalance":{"Integer":2}}}"#,
        r#"{"name":"","settings":{"Shadow":{"Integer":1}}}"#,
        r#"{"name":"","settings":{"NoiseReduction":{"HalfSteps":0}}}"#,
        r#"{"name":"","settings":{"Unknown":{"Choice":"AUTO"}}}"#,
        r#"{"name":"","settings":{},"slot":1}"#,
        r#"{"name":"\u0000","settings":{}}"#,
    ] {
        assert!(Recipe::from_json(input).is_err(), "{input}");
    }
    assert!(Recipe::from_json(&" ".repeat(MAX_RECIPE_BYTES + 1)).is_err());
    assert!(
        Recipe {
            name: "x".repeat(MAX_RECIPE_BYTES),
            ..recipe
        }
        .to_json()
        .is_err()
    );
}

#[test]
fn every_documented_camera_setting_uses_a_portable_type() {
    use fujimod_fuji_ptp::settings::{Capabilities, Identity};
    for (body, firmware) in [
        ("X100VI", "1.32"),
        ("X-T5", "4.20"),
        ("X-T30 II", "2.04"),
        ("X-H2", "5.20"),
    ] {
        let caps = Capabilities::documented(Identity {
            model: body.into(),
            firmware: firmware.into(),
            serial: "test".into(),
        })
        .unwrap();
        for (setting, property) in caps.properties {
            for value in property.values.into_keys() {
                let recipe = Recipe {
                    name: String::new(),
                    settings: BTreeMap::from([(setting, value)]),
                };
                let text = recipe.to_json().unwrap();
                assert_eq!(Recipe::from_json(&text).unwrap(), recipe);
            }
        }
    }
}
