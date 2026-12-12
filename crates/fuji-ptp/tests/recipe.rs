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
