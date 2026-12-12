use fujimod_fuji_ptp::recipe::{Setting, Value};
use fujimod_raw_conversion::{
    profile::*,
    xraw::{self, Format, RecipeIssueKind},
};
fn imported(body: &str) -> xraw::Imported {
    xraw::parse(&format!(r#"<ConversionProfile application="XRFC" version="1.12.0.0"><PropertyGroup label="Studio">{body}</PropertyGroup></ConversionProfile>"#), Format::Fp3).unwrap()
}
#[test]
fn exact_xml_and_unknown_controls() {
    let p = imported(
        "<FilmSimulation>Acros</FilmSimulation><HighlightTone>-1.5</HighlightTone><GrainEffect>WEAK</GrainEffect><GrainEffectSize>LARGE</GrainEffectSize><BlackImageTone>0</BlackImageTone><NewControl>future</NewControl><SerialNumber>private</SerialNumber><SourceFileName>private.raf</SourceFileName>",
    );
    let r = p.recipe();
    assert_eq!(r.recipe.name, "Studio");
    assert_eq!(
        r.recipe.settings[&Setting::FilmSimulation],
        Value::Choice("ACROS".into())
    );
    assert_eq!(r.recipe.settings[&Setting::Highlight], Value::HalfSteps(-3));
    assert_eq!(
        r.recipe.settings[&Setting::Grain],
        Value::Choice("WEAK LARGE".into())
    );
    assert_eq!(
        r.recipe.settings[&Setting::MonochromeWarmCool],
        Value::Integer(0)
    );
    assert_eq!(r.issues.len(), 1);
    assert_eq!(r.issues[0].field, "NewControl");
    assert_eq!(r.issues[0].value, "future");
    assert_eq!(r.issues[0].kind, RecipeIssueKind::UnsupportedXml);
    assert!(!format!("{r:?}").contains("private"));
}
#[test]
fn all_exact_settings_round_trip() {
    let mut p = imported("");
    p.settings = Settings {
        film: Some(Film::AcrosYe),
        image_size: Some(ImageSize::M16x9),
        image_quality: Some(ImageQuality::Fine),
        dynamic_range: Some(200),
        dynamic_range_priority: Some(Strength::Off),
        grain: Some(Strength::Strong),
        grain_size: Some(GrainSize::Small),
        color_chrome: Some(Strength::Weak),
        color_chrome_blue: Some(Strength::Strong),
        smooth_skin: Some(Strength::Off),
        white_balance: Some(WhiteBalance::Kelvin),
        color_temperature: Some(5500),
        white_balance_shift_red: Some(2),
        white_balance_shift_blue: Some(-4),
        highlight: Some(-1.5),
        shadow: Some(2.5),
        color: Some(1),
        sharpness: Some(-2),
        noise_reduction: Some(-4),
        clarity: Some(3),
        lens_modulation: Some(OnOff::On),
        color_space: Some(ColorSpace::Srgb),
        monochrome_warm_cool: Some(1),
        monochrome_magenta_green: Some(-2),
        ..Settings::default()
    };
    let r = p.recipe();
    assert!(r.issues.is_empty());
    assert_eq!(r.recipe.settings.len(), 23);
    assert_eq!(
        fujimod_raw_conversion::recipe::to_settings(&r.recipe).unwrap(),
        p.settings
    );
}
#[test]
fn lossy_raw_and_incomplete_fields() {
    let mut p = imported(
        "<GrainEffect>WEAK</GrainEffect><WhiteBalance>AsShot</WhiteBalance><ExposureBias>P1P33</ExposureBias><HighlightTone>0.25</HighlightTone>",
    );
    p.settings.shadow = Some(f64::NAN);
    p.settings.color_space = Some(ColorSpace::AdobeRgbCode2);
    let r = p.recipe();
    assert!(r.recipe.settings.is_empty());
    assert_eq!(r.issues.len(), 6);
    assert!(
        r.issues
            .iter()
            .any(|i| i.field == "grain" && i.kind == RecipeIssueKind::MissingGrainSize)
    );
    assert!(
        r.issues
            .iter()
            .any(|i| i.field == "white_balance" && i.kind == RecipeIssueKind::RawOnly)
    );
}
#[test]
fn dormant_grain_size_is_reported() {
    for strength in [None, Some(Strength::Off)] {
        let mut p = imported("");
        p.settings.grain = strength;
        p.settings.grain_size = Some(GrainSize::Large);
        let r = p.recipe();
        assert_eq!(r.issues.len(), 1);
        assert_eq!(r.issues[0].field, "grain_size");
        assert_eq!(
            r.recipe.settings.contains_key(&Setting::Grain),
            strength.is_some()
        );
    }
}
#[test]
fn inactive_raw_controls_are_visible_without_blocking_raw_jobs() {
    let p = imported(
        "<FileType>JPG</FileType><RotationAngle>0</RotationAngle><HDR>OFF</HDR><WhiteBalance>AsShot</WhiteBalance><WBColorTemp>5500K</WBColorTemp>",
    );
    let r = p.recipe();
    assert_eq!(r.issues.len(), 5);
    assert!(r.issues.iter().all(|i| i.kind == RecipeIssueKind::RawOnly));
    assert!(p.into_settings().is_ok());
}

#[test]
fn color_profile_dormant_zero_monochrome_remains_a_valid_raw_job() {
    let p = imported(
        "<FilmSimulation>Classic</FilmSimulation><BlackImageTone>0</BlackImageTone><MonochromaticColor_RG>0</MonochromaticColor_RG>",
    );
    let r = p.recipe();
    assert_eq!(r.issues.len(), 2);
    assert!(r.issues.iter().all(|i| i.kind == RecipeIssueKind::RawOnly));
    assert!(!r.recipe.settings.contains_key(&Setting::MonochromeWarmCool));
    assert!(p.into_settings().is_ok());
}
#[test]
fn remembered_kelvin_is_inactive_and_required_kelvin_is_not_defaulted() {
    let p = imported("<WhiteBalance>Auto</WhiteBalance><WBColorTemp>5500K</WBColorTemp>");
    let r = p.recipe();
    assert!(!r.recipe.settings.contains_key(&Setting::Kelvin));
    assert_eq!(r.issues[0].field, "WBColorTemp");
    assert_eq!(r.issues[0].kind, RecipeIssueKind::RawOnly);
    assert!(p.into_settings().is_ok());
    let r = imported("<WhiteBalance>Temperature</WhiteBalance>").recipe();
    assert!(!r.recipe.settings.contains_key(&Setting::Kelvin));
    assert_eq!(r.issues[0].kind, RecipeIssueKind::MissingDependency);
}

#[test]
fn xraw_output_type_survives_raw_import_but_is_not_a_bank_setting() {
    use fujimod_raw_conversion::output::Format as Output;
    for (token, target) in [
        ("JPG", Output::Jpeg),
        ("TIF", Output::Tiff8),
        ("TIF_16BIT", Output::Tiff16),
    ] {
        let profile = imported(&format!("<FileType>{token}</FileType>"));
        let recipe = profile.recipe();
        assert!(recipe.recipe.settings.is_empty());
        assert_eq!(recipe.issues[0].kind, RecipeIssueKind::RawOnly);
        assert_eq!(profile.into_settings().unwrap().output_format, Some(target));
    }
    assert!(
        imported("<FileType>UNKNOWN</FileType>")
            .into_settings()
            .is_err()
    );
}
