use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use fujimod_fuji_ptp::{
    fujisync::{Document, Error, Limits},
    recipe::{Recipe, Setting, Value},
};
use std::io::Write;
fn limits() -> Limits {
    Limits {
        text_bytes: 8192,
        compressed_bytes: 4096,
        json_bytes: 4096,
    }
}
fn pack(bytes: &[u8]) -> String {
    let mut e = GzEncoder::new(Vec::new(), Compression::default());
    e.write_all(bytes).unwrap();
    STANDARD.encode(e.finish().unwrap())
}
#[test]
fn external_python_gzip_vector_maps_semantics_and_preserves_ancillary() {
    // Independently generated with Python gzip.compress(..., mtime=0), standard
    // base64; JSON follows upstream RecipeQr.kt's abbreviated object schema.
    let text = "H4sIAAAAAAAC/x2PwQ6CMBBEf8XsFSQLCZhw8+DJ8AHGeMCyYBWRtCViCP/uLL103sykmS7UUknt9LT+N5jEibGjUEwD3NMcxA11D/TAo3Efv4t2F7BQuVDj4GbM4E6l12bjRkimNaagpUcP3HOSIzOqo0yzr2ZvYF4wn5HpAynuu9a3SgP1Ehlh4skrhbqjG6Z0gBzCVhYr04Ixx1T1TCUnxXYOMX4UJrethB/cJOv6BxsruQLrAAAA";
    let document = Document::decode(text, limits()).unwrap();
    let mut recipe = document.recipe().unwrap();
    assert_eq!(
        recipe.settings[&Setting::FilmSimulation],
        Value::Choice("ACROS+Ye".into())
    );
    assert_eq!(recipe.settings[&Setting::Highlight], Value::HalfSteps(-1));
    assert_eq!(recipe.settings[&Setting::Color], Value::Integer(2));
    assert_eq!(recipe.settings[&Setting::Kelvin], Value::Integer(5600));
    assert_eq!(
        recipe.settings[&Setting::Grain],
        Value::Choice("STRONG LARGE".into())
    );
    recipe.name = "Edited".into();
    let updated = document.with_recipe(&recipe).unwrap();
    for key in ["d", "p", "sg", "iMin", "ecMax", "future"] {
        assert_eq!(updated.fields()[key], document.fields()[key]);
    }
    assert_eq!(
        Document::decode(&updated.encode(limits()).unwrap(), limits())
            .unwrap()
            .recipe()
            .unwrap(),
        recipe
    );
}
#[test]
fn every_supported_field_exports_and_roundtrips() {
    let mut r = Recipe {
        name: "All".into(),
        ..Recipe::default()
    };
    for (s, v) in [
        (Setting::FilmSimulation, Value::Choice("PROVIA".into())),
        (Setting::DynamicRange, Value::Integer(400)),
        (Setting::DynamicRangePriority, Value::Choice("AUTO".into())),
        (Setting::Grain, Value::Choice("WEAK SMALL".into())),
        (Setting::ColorChrome, Value::Choice("OFF".into())),
        (Setting::ColorChromeBlue, Value::Choice("STRONG".into())),
        (Setting::SmoothSkin, Value::Choice("WEAK".into())),
        (
            Setting::WhiteBalance,
            Value::Choice("AUTO WHITE PRIORITY".into()),
        ),
        (Setting::Highlight, Value::HalfSteps(3)),
        (Setting::Shadow, Value::HalfSteps(-3)),
    ] {
        r.settings.insert(s, v);
    }
    for s in [
        Setting::Color,
        Setting::Sharpness,
        Setting::NoiseReduction,
        Setting::Clarity,
        Setting::MonochromeWarmCool,
        Setting::MonochromeMagentaGreen,
        Setting::WhiteBalanceRed,
        Setting::WhiteBalanceBlue,
    ] {
        r.settings.insert(s, Value::Integer(-2));
    }
    let d = Document::from_recipe(&r).unwrap();
    assert_eq!(d.fields()["e"]["drp"], "Auto");
    assert_eq!(d.fields()["w"]["m"], "awp");
    assert_eq!(d.recipe().unwrap(), r);
    r.settings
        .insert(Setting::ImageSize, Value::Choice("L".into()));
    assert!(matches!(Document::from_recipe(&r), Err(Error::Unmapped(_))));
}
#[test]
fn unknown_fields_remain_and_unknown_values_are_explicit() {
    let d = Document::from_json(
        br#"{"f":"fujisync.recipe","e":{"future":{"a":1}},"s":"Future Film"}"#,
        4096,
    )
    .unwrap();
    assert!(matches!(d.recipe(), Err(Error::Unmapped(_))));
    assert_eq!(
        Document::decode(&d.encode(limits()).unwrap(), limits()).unwrap(),
        d
    );
    let updated = d.with_recipe(&Recipe::default()).unwrap();
    assert_eq!(updated.fields()["e"]["future"], d.fields()["e"]["future"]);
}
#[test]
fn rejects_duplicates_alias_conflicts_bad_values_and_wrong_format() {
    for json in [
        r#"{"f":"other"}"#,
        r#"{"f":"fujisync.recipe","e":[]}"#,
        r#"{"f":"fujisync.recipe","n":"a","n":"b"}"#,
        r#"{"f":"fujisync.recipe","x":{"a":1,"a":2}}"#,
    ] {
        assert!(Document::from_json(json.as_bytes(), 4096).is_err());
    }
    for json in [
        r#"{"f":"fujisync.recipe","t":{"hl":"0.25"}}"#,
        r#"{"f":"fujisync.recipe","t":{"hl":"NaN"}}"#,
        r#"{"f":"fujisync.recipe","w":{"m":"0K"}}"#,
        r#"{"f":"fujisync.recipe","t":{"cl":"2","Color":"3"}}"#,
    ] {
        assert!(
            Document::from_json(json.as_bytes(), 4096)
                .unwrap()
                .recipe()
                .is_err()
        );
    }
}
#[test]
fn gzip_integrity_and_each_bound() {
    let d = Document::from_recipe(&Recipe::default()).unwrap();
    let text = d.encode(limits()).unwrap();
    assert_eq!(
        Document::decode(
            &text,
            Limits {
                text_bytes: text.len() - 1,
                ..limits()
            }
        ),
        Err(Error::Limit)
    );
    assert_eq!(
        Document::decode(
            &text,
            Limits {
                compressed_bytes: 1,
                ..limits()
            }
        ),
        Err(Error::Limit)
    );
    assert_eq!(
        Document::decode(
            &text,
            Limits {
                json_bytes: 1,
                ..limits()
            }
        ),
        Err(Error::Limit)
    );
    for l in [
        Limits {
            text_bytes: 1,
            ..limits()
        },
        Limits {
            compressed_bytes: 1,
            ..limits()
        },
        Limits {
            json_bytes: 1,
            ..limits()
        },
    ] {
        assert_eq!(d.encode(l), Err(Error::Limit));
    }
    let wire = STANDARD.decode(text).unwrap();
    for end in 0..wire.len() {
        assert!(Document::decode(&STANDARD.encode(&wire[..end]), limits()).is_err());
    }
    let mut bad = wire.clone();
    let crc = bad.len() - 8;
    bad[crc] ^= 1;
    assert!(Document::decode(&STANDARD.encode(bad), limits()).is_err());
    let mut trailing = wire.clone();
    trailing.extend_from_slice(&wire);
    assert!(Document::decode(&STANDARD.encode(trailing), limits()).is_err());
    assert!(Document::decode("not base64", limits()).is_err());
    let bomb = pack(&vec![b' '; 100_000]);
    assert_eq!(Document::decode(&bomb, limits()), Err(Error::Limit));
}
