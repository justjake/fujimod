use fujimod_fuji_ptp::{
    recipe::{Recipe, Setting, Value},
    settings::*,
};
use std::collections::BTreeMap;
fn setup() -> (Capabilities, Snapshot) {
    let mut c = Capabilities::documented(Identity {
        model: "X100VI".into(),
        firmware: "1.31".into(),
        serial: "do-not-emit-serial".into(),
    })
    .unwrap();
    c.qualification = "synthetic test".into();
    let values = BTreeMap::from([
        (Setting::FilmSimulation, Value::Choice("PROVIA".into())),
        (Setting::DynamicRangePriority, Value::Choice("OFF".into())),
        (Setting::Color, Value::Integer(0)),
        (Setting::Highlight, Value::HalfSteps(0)),
        (Setting::Sharpness, Value::Integer(0)),
        (Setting::WhiteBalance, Value::Choice("AUTO".into())),
        (Setting::Kelvin, Value::Integer(5600)),
    ]);
    c.properties.retain(|s, _| values.contains_key(s));
    c.write_order.retain(|s| values.contains_key(s));
    let b = Snapshot {
        identity: c.identity.clone(),
        target: Target::Slot(1),
        values: values
            .iter()
            .map(|(s, v)| (*s, c.properties[s].values[v].clone()))
            .collect(),
    };
    (c, b)
}
fn recipe(values: Vec<(Setting, Value)>) -> Recipe {
    Recipe {
        name: "portable".into(),
        settings: values.into_iter().collect(),
    }
}
#[test]
fn collects_all_value_and_dynamic_requirement_problems() {
    use Setting::*;
    let (c, b) = setup();
    let r = recipe(vec![
        (Sharpness, Value::Integer(99)),
        (Color, Value::Integer(99)),
        (Kelvin, Value::Integer(6000)),
        (FilmSimulation, Value::Choice("ACROS".into())),
        (DynamicRangePriority, Value::Choice("STRONG".into())),
        (Highlight, Value::HalfSteps(2)),
    ]);
    let result = review(&c, &b, &r);
    assert!(!result.can_plan);
    assert!(!result.is_compatible());
    for setting in [Sharpness, Color] {
        assert!(
            result
                .issues
                .iter()
                .any(|i| matches!(i,ReviewIssue::UnsupportedValue {setting:s,..} if *s==setting))
        );
    }
    for (setting, dependency) in [
        (Kelvin, WhiteBalance),
        (Color, FilmSimulation),
        (Highlight, DynamicRangePriority),
    ] {
        assert!(result.issues.iter().any(|i|matches!(i,ReviewIssue::MissingRequirement {setting:s,dependency:d,..} if (*s,*d)==(setting,dependency))));
    }
    assert!(result.planned_changes.is_empty());
    assert!(!format!("{result:?}").contains("do-not-emit-serial"));
}
#[test]
fn film_preservation_omissions_and_dependency_consequences_are_visible() {
    use Setting::*;
    let (c, b) = setup();
    let r = recipe(vec![(FilmSimulation, Value::Choice("ACROS".into()))]);
    let result = review(&c, &b, &r);
    assert!(result.can_plan);
    assert!(result.is_compatible());
    let p = result
        .planned_changes
        .iter()
        .find(|p| p.setting == Sharpness)
        .unwrap();
    assert!(p.implicit && p.reapplied);
    assert!(
        result
            .omissions
            .iter()
            .any(|o| o.setting == Sharpness && o.reapplied)
    );
    assert!(
        result
            .omissions
            .iter()
            .any(|o| o.setting == Color && !o.reapplied)
    );
    assert!(result.consequences.iter().any(|c| c.setting == Color
        && c.was_satisfied == Some(true)
        && c.will_be_satisfied == Some(false)));
    assert_eq!(
        result
            .planned_changes
            .iter()
            .map(|p| (p.setting, p.bytes.clone()))
            .collect::<Vec<_>>(),
        plan(&c, &b, &r).unwrap()
    );
}
#[test]
fn plan_equivalence_survives_context_and_recovery_failures() {
    let (base, before) = setup();
    for variant in 0..9 {
        let mut c = base.clone();
        let mut b = before.clone();
        let r = recipe(vec![(Setting::Sharpness, Value::Integer(2))]);
        match variant {
            0 => c.qualification.clear(),
            1 => b.target = Target::Slot(0),
            2 => b.identity.serial = "different".into(),
            3 => {
                b.values.remove(&Setting::Sharpness);
            }
            4 => {
                b.values.insert(Setting::Sharpness, vec![255, 127]);
            }
            5 => c.properties.get_mut(&Setting::Sharpness).unwrap().slot_code = None,
            6 => c.write_order.push(Setting::Sharpness),
            7 => {
                c.identity.firmware = "unknown".into();
                b.identity = c.identity.clone();
            }
            _ => {
                c.identity.serial.clear();
                b.identity = c.identity.clone();
            }
        }
        let result = review(&c, &b, &r);
        assert_eq!(result.can_plan, plan(&c, &b, &r).is_ok(), "{variant}");
        assert!(!result.is_compatible(), "{variant}");
        assert!(!result.issues.is_empty());
    }
}
#[test]
fn recovery_errors_and_missing_dependency_are_all_collected() {
    let (mut c, mut b) = setup();
    for s in [Setting::Sharpness, Setting::Color] {
        b.values.insert(s, vec![255, 127]);
    }
    let r = recipe(vec![(
        Setting::FilmSimulation,
        Value::Choice("Classic Chrome".into()),
    )]);
    let result = review(&c, &b, &r);
    for setting in [Setting::Sharpness, Setting::Color] {
        assert!(
            result
                .issues
                .contains(&ReviewIssue::OpaqueRecovery { setting })
        );
    }
    b.values.remove(&Setting::WhiteBalance);
    c.properties.remove(&Setting::SmoothSkin);
    let r = recipe(vec![
        (Setting::Kelvin, Value::Integer(5600)),
        (Setting::SmoothSkin, Value::Choice("OFF".into())),
    ]);
    let result = review(&c, &b, &r);
    assert!(result.issues.contains(&ReviewIssue::UnsupportedSetting {
        setting: Setting::SmoothSkin
    }));
    assert!(result.issues.iter().any(|i| matches!(
        i,
        ReviewIssue::MissingRequirement {
            setting: Setting::Kelvin,
            actual: None,
            ..
        }
    )));
}
