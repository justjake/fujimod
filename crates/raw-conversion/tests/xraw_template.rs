use fujimod_raw_conversion::{
    profile::*,
    xraw::{self, Format},
};
fn xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><ConversionProfile application="XRFC" version="1.12.0.0"><PropertyGroup label="A &amp; B" device="Camera">{body}</PropertyGroup></ConversionProfile>"#
    )
}

#[test]
fn preserves_unknown_fields_attributes_and_nested_rejections_exactly() {
    let source = xml(
        "<!--keep--><HighlightTone unit='step'>0</HighlightTone><Unknown>future &amp; text</Unknown><RejectedValue><HighlightTone>4</HighlightTone></RejectedValue><Color>2</Color>",
    );
    let settings = Settings {
        highlight: Some(-1.5),
        ..Settings::default()
    };
    let output = xraw::apply_settings(&source, Format::Fp3, &settings).unwrap();
    assert_eq!(output, source.replace("unit='step'>0", "unit='step'>-1.5"));
    let parsed = xraw::parse(&output, Format::Fp3).unwrap();
    assert_eq!(parsed.settings.highlight, Some(-1.5));
    assert_eq!(parsed.settings.color, Some(2));
    assert_eq!(parsed.unsupported["Unknown"], "future & text");
    assert_eq!(
        xraw::apply_settings(&source, Format::Fp3, &Settings::default()).unwrap(),
        source
    );
}

#[test]
fn portable_recipe_edits_only_named_fields_and_empty_elements() {
    use fujimod_fuji_ptp::recipe::{Recipe, Setting, Value};
    let source = xml("<HighlightTone/><Color>2</Color><FileType>TIF_16BIT</FileType>");
    let mut recipe = Recipe::default();
    recipe
        .settings
        .insert(Setting::Highlight, Value::HalfSteps(-3));
    let output = xraw::apply_recipe(&source, Format::Fp3, &recipe).unwrap();
    assert_eq!(
        output,
        source.replace("<HighlightTone/>", "<HighlightTone>-1.5</HighlightTone>")
    );
    assert_eq!(
        xraw::parse(&output, Format::Fp3)
            .unwrap()
            .settings
            .output_format,
        Some(fujimod_raw_conversion::output::Format::Tiff16)
    );
}

#[test]
fn custom_modes_and_as_shot_transitions_roundtrip() {
    let source = xml(
        "<WBShootCond>ON</WBShootCond><WhiteBalance>INVALID</WhiteBalance><WBColorTemp>5600K</WBColorTemp><WBShiftR>0</WBShiftR>",
    );
    for (mode, token) in [
        (WhiteBalance::Custom1, "Custom1"),
        (WhiteBalance::Custom2, "Custom2"),
        (WhiteBalance::Custom3, "Custom3"),
    ] {
        let output = xraw::apply_settings(
            &source,
            Format::Fp3,
            &Settings {
                white_balance: Some(mode),
                ..Settings::default()
            },
        )
        .unwrap();
        assert!(output.contains(&format!("<WhiteBalance>{token}</WhiteBalance>")));
        assert!(output.contains("<WBShootCond>OFF</WBShootCond>"));
        assert_eq!(
            xraw::parse(&output, Format::Fp3)
                .unwrap()
                .settings
                .white_balance,
            Some(mode)
        );
    }
    let kelvin = xraw::apply_settings(
        &source,
        Format::Fp3,
        &Settings {
            white_balance: Some(WhiteBalance::Kelvin),
            color_temperature: Some(5000),
            ..Settings::default()
        },
    )
    .unwrap();
    let shot = xraw::apply_settings(
        &kelvin,
        Format::Fp3,
        &Settings {
            white_balance: Some(WhiteBalance::AsShot),
            ..Settings::default()
        },
    )
    .unwrap();
    assert!(shot.contains("<WBColorTemp>5000K</WBColorTemp>"));
    assert_eq!(
        xraw::parse(&shot, Format::Fp3)
            .unwrap()
            .settings
            .white_balance,
        Some(WhiteBalance::AsShot)
    );
}

#[test]
fn rejects_missing_duplicate_nested_or_unverified_targets() {
    let edit = Settings {
        highlight: Some(1.0),
        ..Settings::default()
    };
    for body in [
        "<RejectedValue><HighlightTone>0</HighlightTone></RejectedValue>",
        "<HighlightTone>0</HighlightTone><HighlightTone>1</HighlightTone>",
        "<HighlightTone><Value>0</Value></HighlightTone>",
        "<HighlightTone><!--preserve-->0</HighlightTone>",
    ] {
        assert!(xraw::apply_settings(&xml(body), Format::Fp3, &edit).is_err());
    }
    for mode in [
        WhiteBalance::AutoWhitePriority,
        WhiteBalance::AutoAmbiencePriority,
    ] {
        assert!(
            xraw::apply_settings(
                &xml("<WhiteBalance>Auto</WhiteBalance><WBShootCond>OFF</WBShootCond>"),
                Format::Fp3,
                &Settings {
                    white_balance: Some(mode),
                    ..Settings::default()
                }
            )
            .is_err()
        );
    }
    assert!(
        xraw::apply_settings(
            &xml("<HighlightTone>0</HighlightTone>"),
            Format::Fp3,
            &Settings {
                highlight: Some(f64::NAN),
                ..Settings::default()
            }
        )
        .is_err()
    );
}

#[test]
fn escaped_values_and_bom_keep_exact_offsets() {
    let source = format!(
        "\u{feff}{}",
        xml("<HighlightTone> &#49; </HighlightTone><Unknown> a &lt; b &amp; c &#x3E; d </Unknown>")
    );
    let parsed = xraw::parse(&source, Format::Fp3).unwrap();
    assert_eq!(parsed.settings.highlight, Some(1.0));
    assert_eq!(parsed.unsupported["Unknown"], "a < b & c > d");
    let output = xraw::apply_settings(
        &source,
        Format::Fp3,
        &Settings {
            highlight: Some(2.0),
            ..Settings::default()
        },
    )
    .unwrap();
    assert_eq!(output, source.replace(" &#49; ", "2"));
    assert!(xraw::parse(&xml("<Unknown>&external;</Unknown>"), Format::Fp3).is_err());
}
