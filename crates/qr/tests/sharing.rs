use fujimod_qr::{Document, Error, Kind, MAX_JSON};

const RECIPE: &str = r#"{"name":"Street","film_simulation":"Classic Chrome"}"#;
const SETTINGS: &str =
    r#"{"screen":{"framing_guideline":"golden_ratio"},"metadata":{"name":"Studio"}}"#;
// Synthetic inputs encoded with the reference heatshrink CLI (-e -w 9 -l 4)
// at 7d419e1fa4830d0b919b9b6a91fe2fb786cf3280 and unpadded URL-safe base64.
const RECIPE_LINK: &str = "https://fujimod.com/recipe#?v1=vcit1httlkU6kVTulystlukilkis1ptltr9ztNtutssN0tNvtwNFQwJG5ggNjkFDtFyt4VlfQA";
const SETTINGS_LINK: &str = "https://fujimod.com/settings#?v1=vciudjuVlstukU6AkbNcrDbbTbrPX7PdbTZLLbAJGygoMis9vtgFjbq-DI3S02-RX2WSK22W6WGyAYNhC87cFwhEdTul1sgOHfQ&id=kit_1-A";
fn settings(id: &str) -> Kind {
    Kind::Settings { id: id.into() }
}
#[test]
fn reference_links_and_renderable_symbols() {
    for (kind, raw, url) in [
        (Kind::Recipe, RECIPE, RECIPE_LINK),
        (settings("kit_1-A"), SETTINGS, SETTINGS_LINK),
    ] {
        let received = Document::parse(url).unwrap();
        assert_eq!(received.kind(), &kind);
        assert_eq!(received.json(), raw);
        let document = Document::new(kind, raw).unwrap();
        assert_eq!(document.link().unwrap(), url);
        let symbol = document.symbol().unwrap();
        assert!((21..=177).contains(&symbol.size()));
        assert!(symbol.get_module(0, 0));
    }
}

#[test]
fn reference_across_compression_windows() {
    let raw = RECIPE.replace("Street", &"Street-".repeat(100));
    let url = "https://fujimod.com/recipe#?v1=vcit1httlkU6kVTulystluktAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwG8BvAbwGSRSyRWa02y21-52m23W2WG6Wm326RTqRUMCRuYIDY5BQ7RcrfbbLIr6A";
    assert_eq!(Document::parse(url).unwrap().json(), raw);
    assert_eq!(
        Document::new(Kind::Recipe, &raw).unwrap().link().unwrap(),
        url
    );
}
#[test]
fn settings_fingerprint_tracks_exact_id_and_json_bytes() {
    let document = Document::parse(SETTINGS_LINK).unwrap();
    assert_eq!(
        document
            .settings_fingerprint()
            .unwrap()
            .map(|v| format!("{v:02x}"))
            .concat(),
        "629fce6fc64fdd4870787ea592629e5cd15060d4419593d3b9aeabf265850108"
    );
    assert_eq!(
        Document::parse(RECIPE_LINK).unwrap().settings_fingerprint(),
        None
    );
    assert_ne!(
        document.settings_fingerprint(),
        Document::new(settings("changed"), SETTINGS)
            .unwrap()
            .settings_fingerprint()
    );
    assert_ne!(
        document.settings_fingerprint(),
        Document::new(settings("kit_1-A"), &SETTINGS.replace("Studio", "Street"))
            .unwrap()
            .settings_fingerprint()
    );
}
#[test]
fn minification_preserves_utf8_escapes_and_key_order() {
    let raw = r#"{ "z" : "a \" b \\ c", "a" : { "name" : "写真 ☀" } }"#;
    let d = Document::new(Kind::Recipe, raw).unwrap();
    assert_eq!(
        Document::parse(&d.link().unwrap()).unwrap().json(),
        r#"{"z":"a \" b \\ c","a":{"name":"写真 ☀"}}"#
    );
}
#[test]
fn scanner_requires_a_fujimod_link_even_for_valid_recipe_data() {
    let (_, payload) = RECIPE_LINK.split_once("v1=").unwrap();
    let unrelated = format!("https://example.org/recipe#?v1={payload}");
    for input in [RECIPE, SETTINGS, payload, &unrelated] {
        assert!(matches!(Document::parse(input), Err(Error::Link)));
    }
}

#[test]
fn checked_bounds_and_malformed_links() {
    let max = format!(r#"{{"x":"{}"}}"#, "a".repeat(MAX_JSON - 8));
    let d = Document::new(Kind::Recipe, &max).unwrap();
    assert_eq!(Document::parse(&d.link().unwrap()).unwrap().json(), max);
    assert!(matches!(
        Document::new(Kind::Recipe, &max.replacen('a', "aa", 1)),
        Err(Error::Size)
    ));
    for bad in ["[]", "null", "{", r#"{"a":1 2}"#] {
        assert!(Document::new(Kind::Recipe, bad).is_err());
    }
    for id in ["", "a.", "a b", "-?", "📷", &"x".repeat(65)] {
        assert!(Document::new(settings(id), SETTINGS).is_err());
    }
    for bad in [
        RECIPE_LINK.replace("v1", "v2"),
        RECIPE_LINK.replace("https:", "http:"),
        RECIPE_LINK.replace("com/", "com.evil/"),
        format!("{RECIPE_LINK}="),
        format!("{RECIPE_LINK}&id=A"),
        SETTINGS_LINK.replace("&id=kit_1-A", ""),
        format!("{SETTINGS_LINK}&id=a"),
        String::from("https://fujimod.com/recipe#?v1="),
    ] {
        assert!(Document::parse(&bad).is_err());
    }
    for end in 0..RECIPE_LINK.len() {
        assert!(
            Document::parse(&RECIPE_LINK[..end]).is_err(),
            "truncated at {end}"
        );
    }
}
