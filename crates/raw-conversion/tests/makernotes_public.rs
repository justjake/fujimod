//! Optional offline comparisons against pinned public fixtures. No binary vendoring.
use fujimod_fuji_ptp::recipe::{Setting, Value};
use fujimod_raw_conversion::recipe::{
    ExtractionOptions, WbShiftScale, from_fujifilm_metadata_with_options as extract,
};
fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var_os("PUBLIC_JPEG_FIXTURES").expect("public fixture directory"),
    )
}
fn choice(s: &str) -> Value {
    Value::Choice(s.into())
}
#[test]
#[ignore = "set PUBLIC_JPEG_FIXTURES to the pinned public fixtures/jpeg directory"]
fn public_fixture_conformance() {
    use Setting::*;
    for (name, film, dr, shift) in [
        (
            "capture-derived-xt30-tid-215.jpg",
            Some("Astia"),
            Some(100),
            Some([0, 0]),
        ),
        (
            "capture-derived-xt30-tid-546.jpg",
            Some("Classic Chrome"),
            Some(400),
            Some([-4, 4]),
        ),
        (
            "capture-derived-xt50-tid-1133.jpg",
            Some("PROVIA"),
            Some(100),
            Some([-4, 4]),
        ),
        (
            "capture-derived-xt50-tid-1753.jpg",
            Some("Classic Chrome"),
            Some(100),
            Some([3, -2]),
        ),
        (
            "synthetic-be-acros-yellow.jpg",
            Some("ACROS+Ye"),
            None,
            Some([-2, 5]),
        ),
        (
            "synthetic-color-and-unknown.jpg",
            Some("REALA ACE"),
            None,
            None,
        ),
        (
            "synthetic-le-acros-red.jpg",
            Some("ACROS+R"),
            None,
            Some([3, -2]),
        ),
        ("synthetic-missing.jpg", None, None, None),
    ] {
        let bytes = std::fs::read(root().join(name)).unwrap();
        let m = fujimod_photo_metadata::read(&bytes).unwrap();
        let scale = if name == "synthetic-be-acros-yellow.jpg" {
            WbShiftScale::Direct
        } else {
            WbShiftScale::Times20
        };
        let r = extract(
            &m,
            ExtractionOptions {
                wb_shift_scale: scale,
            },
        );
        let s = &r.recipe.settings;
        assert_eq!(s.get(&FilmSimulation), film.map(choice).as_ref(), "{name}");
        assert_eq!(
            s.get(&DynamicRange),
            dr.map(Value::Integer).as_ref(),
            "{name}"
        );
        for (index, setting) in [WhiteBalanceRed, WhiteBalanceBlue].into_iter().enumerate() {
            assert_eq!(
                s.get(&setting),
                shift.map(|p| Value::Integer(p[index])).as_ref(),
                "{name}"
            );
        }
        if name.contains("acros") {
            assert!(!s.contains_key(&Color));
            assert!(!s.contains_key(&Highlight));
            assert!(!s.contains_key(&Shadow));
        }
        if name.contains("xt30-tid-546") {
            assert!(r.unmapped.contains(&0x1047));
            assert!(!s.contains_key(&Grain));
        }
    }
}
#[test]
#[ignore = "set PUBLIC_JPEG_FIXTURES; also place conformance/jpeg-extractor.json there"]
fn public_semantic_conformance_cases() {
    use Setting::*;
    let document: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root().join("jpeg-extractor.json")).unwrap())
            .unwrap();
    let cases = document["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 22);
    for case in cases {
        let mut m = fujimod_photo_metadata::Metadata {
            little_endian: true,
            image: Default::default(),
            exif: Default::default(),
            gps: Default::default(),
            recipe: Default::default(),
        };
        for tag in case["input"]["tags"].as_array().unwrap() {
            let id = u16::from_str_radix(&tag["tag"].as_str().unwrap()[2..], 16).unwrap();
            let kind = tag["type"].as_u64().unwrap() as u16;
            let vals = tag["value"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![tag["value"].clone()]);
            let bytes = if kind == 2 {
                tag["value"].as_str().unwrap().as_bytes().to_vec()
            } else {
                vals.iter()
                    .flat_map(|v| {
                        let n = v.as_i64().unwrap();
                        match kind {
                            1 | 6 | 7 => vec![n as u8],
                            3 | 8 => (n as u16).to_le_bytes().to_vec(),
                            4 | 9 => (n as u32).to_le_bytes().to_vec(),
                            _ => panic!("fixture type"),
                        }
                    })
                    .collect()
            };
            let count = if kind == 2 { bytes.len() } else { vals.len() };
            m.recipe.insert(
                id,
                fujimod_photo_metadata::Field {
                    tag: id,
                    kind,
                    count: count as u32,
                    bytes,
                },
            );
        }
        let policy = match case["input"]["extractor"]["wb_shift_scale"]
            .as_str()
            .unwrap()
        {
            "unknown" => WbShiftScale::Unknown,
            "direct" => WbShiftScale::Direct,
            "times20" => WbShiftScale::Times20,
            "heuristic" => WbShiftScale::Heuristic,
            _ => panic!(),
        };
        let r = extract(
            &m,
            ExtractionOptions {
                wb_shift_scale: policy,
            },
        );
        let s = &r.recipe.settings;
        let mut checked = false;
        for e in case["expected"]["extractor"].as_array().unwrap() {
            let p = e["path"].as_array().unwrap();
            if p[1] == "white_balance_shift" && p[2] == "value" {
                for (setting, key) in [(WhiteBalanceRed, "red"), (WhiteBalanceBlue, "blue")] {
                    assert_eq!(
                        s.get(&setting),
                        Some(&Value::Integer(e["equals"][key].as_i64().unwrap() as i32)),
                        "{}",
                        case["id"]
                    );
                }
                checked = true;
            }
            if p[1] == "white_balance_shift" && p[2] == "status" && e["equals"] != "decoded" {
                assert!(!s.contains_key(&WhiteBalanceRed));
                assert!(!s.contains_key(&WhiteBalanceBlue));
                checked = true;
            }
            if p[1] == "monochromatic_color_wc" && p[2] == "value" {
                assert_eq!(
                    s[&MonochromeWarmCool],
                    Value::Integer(e["equals"].as_i64().unwrap() as i32)
                );
            }
        }
        let id = case["id"].as_str().unwrap();
        if id.starts_with("drp-") {
            checked = true;
            if id == "drp-missing-is-not-off" {
                assert!(!s.contains_key(&DynamicRangePriority));
                assert_eq!(s[&DynamicRange], choice("AUTO"));
            } else {
                assert!(!s.contains_key(&DynamicRange));
                assert!(!s.contains_key(&Highlight));
                assert!(!s.contains_key(&Shadow));
                if id == "drp-auto-strength-is-observation" {
                    assert_eq!(s[&DynamicRangePriority], choice("AUTO"));
                } else {
                    assert!(!s.contains_key(&DynamicRangePriority));
                }
            }
        }
        if id == "grain-off-retains-inactive-size" {
            assert_eq!(s[&Grain], choice("OFF"));
            checked = true;
        }
        if id == "unknown-numeric-and-private-payloads" {
            assert!(s.is_empty());
            assert_eq!(r.unmapped, [0x1048, 0x104e]);
            checked = true;
        }
        assert!(checked, "uncompared case {id}");
    }
}
