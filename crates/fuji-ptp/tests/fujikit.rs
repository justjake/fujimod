use fujimod_fuji_ptp::{
    fujikit::Document,
    recipe::{Setting, Value},
};
// Synthetic recipe using the public FujiKit Recipe.swift field/enum contract.
const ONE: &str = r#"{"name":"Test look","film_sim":"Classic Chrome","grain":"Weak Small","color_chrome":"Weak","color_chrome_fx_blue":"Off","white_balance":"Daylight","kelvin":0,"wb_shift_r":2,"wb_shift_b":-3,"dynamic_range":"DR200","highlight":-0.5,"shadow":1.5,"color":1,"sharpness":-1,"noise_reduction":-4,"clarity":0,"why":"Keep this note intact"}"#;
const EXPOSURE: &str =
    r#"{"aperture":"f/2.8","shutter":"1/250","iso":"A","exp_comp":"+⅔","nd":true}"#;
#[test]
fn single_maps_semantics_and_preserves_inactive_kelvin_and_notes() {
    let d = Document::from_json(ONE).unwrap();
    let l = d.looks()[0];
    assert_eq!(l.recipe.settings[&Setting::Highlight], Value::HalfSteps(-1));
    assert_eq!(l.recipe.settings[&Setting::Shadow], Value::HalfSteps(3));
    assert_eq!(
        l.recipe.settings[&Setting::Grain],
        Value::Choice("WEAK SMALL".into())
    );
    assert_eq!(
        l.recipe.settings[&Setting::DynamicRange],
        Value::Integer(200)
    );
    assert!(!l.recipe.settings.contains_key(&Setting::Kelvin));
    assert_eq!(l.inactive_kelvin, Some(0));
    assert_eq!(l.why.as_deref(), Some("Keep this note intact"));
    assert_eq!(Document::from_json(&d.to_json().unwrap()).unwrap(), d);
}
#[test]
fn list_day_and_moment_plans_roundtrip_all_metadata() {
    let list = format!("[{ONE},{ONE}]");
    let daylook = format!(
        "{},\"when\":\"Late sun\",\"exposure\":{EXPOSURE},\"tip\":\"Protect highlights\"}}",
        &ONE[..ONE.len() - 1]
    );
    let day = format!("{{\"summary\":\"A walking plan\",\"looks\":[{daylook}]}}");
    let moment = format!(
        "{{\"scene\":\"Test scene\",\"looks\":[{ONE}],\"exposure\":{EXPOSURE},\"focus_tip\":\"Focus near\",\"why\":\"Keep scene notes\"}}"
    );
    for text in [list, day, moment] {
        let document = Document::from_json(&text).unwrap();
        assert!(!document.looks().is_empty());
        assert_eq!(
            Document::from_json(&document.to_json().unwrap()).unwrap(),
            document
        );
    }
}
#[test]
fn kelvin_and_absent_why_remain_distinct() {
    let text = ONE
        .replace("\"Daylight\"", "\"Kelvin\"")
        .replace("\"kelvin\":0", "\"kelvin\":5600")
        .replace(",\"why\":\"Keep this note intact\"", "");
    let d = Document::from_json(&text).unwrap();
    assert_eq!(
        d.looks()[0].recipe.settings[&Setting::Kelvin],
        Value::Integer(5600)
    );
    assert_eq!(d.looks()[0].inactive_kelvin, None);
    assert_eq!(d.looks()[0].why, None);
    assert_eq!(Document::from_json(&d.to_json().unwrap()).unwrap(), d);
    let d = Document::from_json(&ONE.replace("\"kelvin\":0", "\"kelvin\":999")).unwrap();
    assert_eq!(d.looks()[0].inactive_kelvin, Some(999));
    assert_eq!(Document::from_json(&d.to_json().unwrap()).unwrap(), d);
}
#[test]
fn all_supported_film_names_roundtrip_without_alias_guessing() {
    for name in [
        "Provia",
        "Velvia",
        "Astia",
        "Classic Chrome",
        "Reala Ace",
        "Pro Neg Hi",
        "Pro Neg Std",
        "Classic Neg",
        "Nostalgic Neg",
        "Eterna",
        "Eterna Bleach Bypass",
        "Acros",
        "Acros+Ye",
        "Acros+R",
        "Acros+G",
        "Monochrome",
        "Monochrome+Ye",
        "Monochrome+R",
        "Monochrome+G",
        "Sepia",
    ] {
        let d = Document::from_json(&ONE.replace("Classic Chrome", name)).unwrap();
        assert_eq!(Document::from_json(&d.to_json().unwrap()).unwrap(), d);
    }
    assert!(Document::from_json(&ONE.replace("Classic Chrome", "classic chrome")).is_err());
}
#[test]
fn strict_unknown_duplicate_missing_and_numeric_errors() {
    for text in [
        ONE.replace("\"name\":", "\"extra\":1,\"name\":"),
        ONE.replace("\"name\":", "\"name\":\"duplicate\",\"name\":"),
        ONE.replace("\"highlight\":-0.5", "\"highlight\":0.25"),
        ONE.replace("\"color\":1", "\"color\":1.5"),
        ONE.replace("\"wb_shift_r\":2", "\"wb_shift_r\":10"),
        ONE.replace("\"clarity\":0,", ""),
        ONE.replace(
            "\"white_balance\":\"Daylight\"",
            "\"white_balance\":\"Unknown\"",
        ),
        ONE.replace("\"why\":\"Keep this note intact\"", "\"why\":null"),
    ] {
        assert!(Document::from_json(&text).is_err(), "accepted {text}");
    }
    let nested = format!(
        "{{\"scene\":\"x\",\"looks\":[{ONE}],\"exposure\":{},\"focus_tip\":\"x\",\"why\":\"x\"}}",
        EXPOSURE.replace("\"nd\":true", "\"nd\":true,\"nd\":false")
    );
    assert!(Document::from_json(&nested).is_err());
}
#[test]
fn export_rejects_unrepresentable_or_incomplete_recipes() {
    let Document::Recipe(mut l) = Document::from_json(ONE).unwrap() else {
        panic!()
    };
    l.recipe
        .settings
        .insert(Setting::ImageQuality, Value::Choice("FINE".into()));
    assert!(Document::Recipe(l.clone()).to_json().is_err());
    l.recipe.settings.remove(&Setting::ImageQuality);
    l.recipe
        .settings
        .insert(Setting::WhiteBalance, Value::Choice("UNDERWATER".into()));
    assert!(Document::Recipe(l.clone()).to_json().is_err());
    l.recipe
        .settings
        .insert(Setting::WhiteBalance, Value::Choice("DAYLIGHT".into()));
    l.recipe.settings.remove(&Setting::Color);
    assert!(Document::Recipe(l).to_json().is_err());
}
#[test]
fn bounded_input_and_unknown_nested_notes_fail() {
    assert!(Document::from_json(&" ".repeat(1024 * 1024 + 1)).is_err());
    let day = format!(
        "{{\"summary\":\"x\",\"looks\":[{},\"when\":\"x\",\"exposure\":{},\"tip\":\"x\",\"notes\":\"unmodeled\"}}]}}",
        &ONE[..ONE.len() - 1],
        EXPOSURE
    );
    assert!(Document::from_json(&day).is_err());
}

#[test]
fn transfer_fujikit_look_through_fujisync_qr_preserves_camera_settings() {
    use fujimod_fuji_ptp::fujisync;
    let file = Document::from_json(ONE).unwrap();
    let recipe = &file.looks()[0].recipe;
    let limits = fujisync::Limits {
        text_bytes: 2953,
        compressed_bytes: 2200,
        json_bytes: 32768,
    };
    let qr = fujisync::Document::from_recipe(recipe)
        .unwrap()
        .encode(limits)
        .unwrap();
    let scanned = fujisync::Document::decode(&qr, limits)
        .unwrap()
        .recipe()
        .unwrap();
    assert_eq!(scanned, *recipe);
}
