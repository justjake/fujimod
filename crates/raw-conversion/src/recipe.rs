//! Adapters between portable recipes, saved slots, photo metadata and RAW jobs.
mod makernotes;
use crate::profile::Settings;
use fujimod_fuji_ptp::{
    recipe::{Recipe, Setting, Value},
    settings::{Capabilities, Snapshot},
};
pub use makernotes::{ExtractionOptions, WbShiftScale, from_fujifilm_metadata_with_options};
use std::collections::BTreeMap;

/// Converts semantic values, never copying slot wire codes into D185 blindly.
/// Unsupported values fail rather than silently losing fields.
pub fn to_settings(recipe: &Recipe) -> Result<Settings, String> {
    use Setting::*;
    let mut json = serde_json::Map::new();
    for (setting, value) in &recipe.settings {
        let key = match setting {
            FilmSimulation => "film",
            DynamicRange => "dynamic_range",
            DynamicRangePriority => "dynamic_range_priority",
            WhiteBalance => "white_balance",
            Kelvin => "color_temperature",
            WhiteBalanceRed => "white_balance_shift_red",
            WhiteBalanceBlue => "white_balance_shift_blue",
            Highlight => "highlight",
            Shadow => "shadow",
            Color => "color",
            Sharpness => "sharpness",
            NoiseReduction => "noise_reduction",
            Clarity => "clarity",
            Grain => "grain",
            ColorChrome => "color_chrome",
            ColorChromeBlue => "color_chrome_blue",
            MonochromeWarmCool => "monochrome_warm_cool",
            MonochromeMagentaGreen => "monochrome_magenta_green",
            ImageSize => "image_size",
            ImageQuality => "image_quality",
            SmoothSkin => "smooth_skin",
            LensModulationOptimizer => "lens_modulation",
            ColorSpace => "color_space",
        };
        let converted = match value {
            Value::Integer(value) => serde_json::json!(value),
            Value::HalfSteps(value) => serde_json::json!(f64::from(*value) / 2.0),
            Value::Choice(value) => {
                let choice = match value.as_str() {
                    "PRO Neg. Hi" => "PRO_NEG_HI",
                    "PRO Neg. Std" => "PRO_NEG_STD",
                    "Classic Chrome" => "CLASSIC_CHROME",
                    "Classic Neg." => "CLASSIC_NEG",
                    "Nostalgic Neg." => "NOSTALGIC_NEG",
                    "ETERNA Bleach Bypass" => "ETERNA_BLEACH_BYPASS",
                    "AUTO WHITE PRIORITY" => "AUTO_WHITE_PRIORITY",
                    "AUTO AMBIENCE PRIORITY" => "AUTO_AMBIENCE_PRIORITY",
                    "REALA ACE" => "REALA_ACE",
                    "Monochrome+Ye" => "MONOCHROME_YE",
                    "Monochrome+R" => "MONOCHROME_R",
                    "Monochrome+G" => "MONOCHROME_G",
                    "ACROS+Ye" => "ACROS_YE",
                    "ACROS+R" => "ACROS_R",
                    "ACROS+G" => "ACROS_G",
                    "WEAK SMALL" | "WEAK LARGE" => "WEAK",
                    "STRONG SMALL" | "STRONG LARGE" => "STRONG",
                    "L 3:2" => "L_3_2",
                    "L 16:9" => "L_16_9",
                    "L 1:1" => "L_1_1",
                    "M 3:2" => "M_3_2",
                    "M 16:9" => "M_16_9",
                    "M 1:1" => "M_1_1",
                    "S 3:2" => "S_3_2",
                    "S 16:9" => "S_16_9",
                    "S 1:1" => "S_1_1",
                    "FINE+RAW" => "FINE",
                    "NORMAL+RAW" => "NORMAL",
                    other => other,
                }
                .to_ascii_uppercase();
                if *setting == Grain && value.ends_with(" SMALL") {
                    json.insert("grain_size".into(), serde_json::json!("SMALL"));
                }
                if *setting == Grain && value.ends_with(" LARGE") {
                    json.insert("grain_size".into(), serde_json::json!("LARGE"));
                }
                serde_json::json!(choice)
            }
        };
        json.insert(key.into(), converted);
    }
    let settings: Settings =
        serde_json::from_value(serde_json::Value::Object(json)).map_err(|e| e.to_string())?;
    settings.words()?;
    Ok(settings)
}

/// Convert an inspected native backup only when all reported fields have
/// known meanings. For partial extraction, review the raw fields and pass
/// an explicit edited recipe to `to_settings` instead.
pub fn from_native_look(look: &fujimod_fuji_ptp::backup::NativeLook) -> Result<Settings, String> {
    if !look.unresolved.is_empty() {
        return Err(format!(
            "unresolved backup settings: {:?}",
            look.unresolved.keys().collect::<Vec<_>>()
        ));
    }
    to_settings(&look.recipe)
}

/// Decode every saved value before applying it to a RAW profile. Unknown values
/// are returned as an error instead of silently omitted from the look.
pub fn from_snapshot(snapshot: &Snapshot, caps: &Capabilities) -> Result<Settings, String> {
    if snapshot.identity != caps.identity {
        return Err("snapshot capability identity mismatch".into());
    }
    let mut recipe = snapshot.recipe(caps);
    if recipe.settings.len() != snapshot.values.len() {
        return Err("snapshot contains settings without a semantic decoding".into());
    }
    let values = recipe.settings.clone();
    recipe.settings.retain(|setting, _| {
        caps.properties[setting]
            .requires
            .iter()
            .all(|(dependency, allowed)| {
                values
                    .get(dependency)
                    .is_some_and(|value| allowed.contains(value))
            })
    });
    to_settings(&recipe)
}

/// Caller-qualified EXIF mappings: MakerNote values are not PTP property codes.
#[derive(Debug, Clone, Default)]
pub struct MetadataMapping {
    pub fields: BTreeMap<u16, (Setting, BTreeMap<i64, Value>)>,
}
#[derive(Debug, Clone)]
pub struct ExtractedRecipe {
    pub recipe: Recipe,
    pub unmapped: Vec<u16>,
}
pub fn from_metadata(
    metadata: &fujimod_photo_metadata::Metadata,
    mapping: &MetadataMapping,
) -> ExtractedRecipe {
    let mut recipe = Recipe::default();
    let mut unmapped = Vec::new();
    for (tag, (setting, values)) in &mapping.fields {
        if !metadata.recipe.contains_key(tag) {
            continue;
        }
        match metadata
            .recipe_integer(*tag)
            .and_then(|raw| values.get(&raw))
        {
            Some(value) => {
                recipe.settings.insert(*setting, value.clone());
            }
            None => unmapped.push(*tag),
        }
    }
    ExtractedRecipe { recipe, unmapped }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Field, Film};
    #[test]
    fn recipe_values_reach_raw_words() {
        let recipe = Recipe {
            name: "synthetic".into(),
            settings: BTreeMap::from([
                (
                    Setting::FilmSimulation,
                    Value::Choice("Classic Chrome".into()),
                ),
                (Setting::Highlight, Value::HalfSteps(-3)),
                (Setting::Grain, Value::Choice("WEAK LARGE".into())),
                (Setting::WhiteBalanceBlue, Value::Integer(-4)),
            ]),
        };
        let settings = to_settings(&recipe).unwrap();
        assert_eq!(settings.film, Some(Film::ClassicChrome));
        let words = settings.words().unwrap();
        assert!(words.contains(&(Field::Highlight, (-15i32) as u32)));
        assert!(words.contains(&(Field::Grain, 4)));
        assert!(words.contains(&(Field::WhiteBalanceShiftBlue, (-4i32) as u32)));
    }
    #[test]
    fn metadata_unknown_values_remain_visible() {
        let metadata = fujimod_photo_metadata::Metadata {
            little_endian: true,
            image: BTreeMap::new(),
            exif: BTreeMap::new(),
            gps: BTreeMap::new(),
            recipe: BTreeMap::from([(
                0x1401,
                fujimod_photo_metadata::Field {
                    tag: 0x1401,
                    kind: 3,
                    count: 1,
                    bytes: vec![0, 7],
                },
            )]),
        };
        let mapping = MetadataMapping {
            fields: BTreeMap::from([(
                0x1401,
                (
                    Setting::FilmSimulation,
                    BTreeMap::from([(0x700, Value::Choice("Classic Chrome".into()))]),
                ),
            )]),
        };
        assert_eq!(from_metadata(&metadata, &mapping).recipe.settings.len(), 1);
        let mut mapping = mapping;
        mapping.fields.get_mut(&0x1401).unwrap().1.clear();
        assert_eq!(from_metadata(&metadata, &mapping).unmapped, [0x1401]);
    }
}

impl MetadataMapping {
    /// Documented Fujifilm MakerNote values; no inference from PTP codes.
    /// Unlisted values (including older ambiguous "Low") stay unknown.
    pub fn documented_fujifilm() -> Self {
        use Setting::*;
        let choice = |name: &str| Value::Choice(name.into());
        let mut fields = BTreeMap::new();
        fields.insert(
            0x1401,
            (
                FilmSimulation,
                [
                    (0x000, "PROVIA"),
                    (0x120, "Astia"),
                    (0x200, "Velvia"),
                    (0x400, "Velvia"),
                    (0x500, "PRO Neg. Std"),
                    (0x501, "PRO Neg. Hi"),
                    (0x600, "Classic Chrome"),
                    (0x700, "ETERNA"),
                    (0x800, "Classic Neg."),
                    (0x900, "ETERNA Bleach Bypass"),
                    (0xa00, "Nostalgic Neg."),
                    (0xb00, "REALA ACE"),
                ]
                .into_iter()
                .map(|(raw, name)| (raw, choice(name)))
                .collect(),
            ),
        );
        fields.insert(
            0x1001,
            (
                Sharpness,
                [
                    (0, -4),
                    (1, -3),
                    (2, -2),
                    (0x82, -1),
                    (3, 0),
                    (0x84, 1),
                    (4, 2),
                    (5, 3),
                    (6, 4),
                ]
                .into_iter()
                .map(|(raw, value)| (raw, Value::Integer(value)))
                .collect(),
            ),
        );
        fields.insert(
            0x1002,
            (
                WhiteBalance,
                [
                    (0, "AUTO"),
                    (1, "AUTO WHITE PRIORITY"),
                    (2, "AUTO AMBIENCE PRIORITY"),
                    (0x100, "DAYLIGHT"),
                    (0x200, "SHADE"),
                    (0x300, "FLUORESCENT_1"),
                    (0x301, "FLUORESCENT_2"),
                    (0x302, "FLUORESCENT_3"),
                    (0x400, "INCANDESCENT"),
                    (0x600, "UNDERWATER"),
                    (0xff0, "KELVIN"),
                ]
                .into_iter()
                .map(|(raw, name)| (raw, choice(name)))
                .collect(),
            ),
        );
        fields.insert(
            0x1003,
            (
                Color,
                [
                    (0, 0),
                    (0x80, 1),
                    (0x100, 2),
                    (0xc0, 3),
                    (0xe0, 4),
                    (0x180, -1),
                    (0x400, -2),
                    (0x4c0, -3),
                    (0x4e0, -4),
                ]
                .into_iter()
                .map(|(raw, value)| (raw, Value::Integer(value)))
                .collect(),
            ),
        );
        for (tag, setting) in [(0x1040, Shadow), (0x1041, Highlight)] {
            fields.insert(
                tag,
                (
                    setting,
                    (-4i16..=8)
                        .map(|half| (-i64::from(half) * 8, Value::HalfSteps(half)))
                        .collect(),
                ),
            );
        }
        Self { fields }
    }
}
/// Extract only explicit documented values. Monochrome/ACROS are recorded in
/// Saturation, which takes precedence over the color-film FilmMode tag.
pub fn from_fujifilm_metadata(metadata: &fujimod_photo_metadata::Metadata) -> ExtractedRecipe {
    let mut result = from_metadata(metadata, &MetadataMapping::documented_fujifilm());
    let mono = match metadata.recipe_integer(0x1003) {
        Some(0x300) => Some("Monochrome"),
        Some(0x301) => Some("Monochrome+R"),
        Some(0x302) => Some("Monochrome+Ye"),
        Some(0x303) => Some("Monochrome+G"),
        Some(0x310) => Some("Sepia"),
        Some(0x500) => Some("ACROS"),
        Some(0x501) => Some("ACROS+R"),
        Some(0x502) => Some("ACROS+Ye"),
        Some(0x503) => Some("ACROS+G"),
        _ => None,
    };
    if let Some(film) = mono {
        result
            .recipe
            .settings
            .insert(Setting::FilmSimulation, Value::Choice(film.into()));
        result.recipe.settings.remove(&Setting::Color);
        result
            .unmapped
            .retain(|tag| *tag != 0x1003 && *tag != 0x1401);
    }
    makernotes::extend(metadata, &mut result);
    result
}

#[cfg(test)]
mod documented_metadata_tests {
    use super::*;
    #[test]
    fn distinguishes_eterna_from_classic_chrome_and_acros_filters() {
        let mut m = fujimod_photo_metadata::Metadata {
            little_endian: true,
            image: BTreeMap::new(),
            exif: BTreeMap::new(),
            gps: BTreeMap::new(),
            recipe: BTreeMap::new(),
        };
        let field = |tag, value: u16| fujimod_photo_metadata::Field {
            tag,
            kind: 3,
            count: 1,
            bytes: value.to_le_bytes().to_vec(),
        };
        m.recipe.insert(0x1003, field(0x1003, 0));
        m.recipe.insert(0x1401, field(0x1401, 0x700));
        assert_eq!(
            from_fujifilm_metadata(&m).recipe.settings[&Setting::FilmSimulation],
            Value::Choice("ETERNA".into())
        );
        m.recipe.insert(0x1401, field(0x1401, 0x600));
        assert_eq!(
            from_fujifilm_metadata(&m).recipe.settings[&Setting::FilmSimulation],
            Value::Choice("Classic Chrome".into())
        );
        m.recipe.insert(0x1003, field(0x1003, 0x502));
        assert_eq!(
            from_fujifilm_metadata(&m).recipe.settings[&Setting::FilmSimulation],
            Value::Choice("ACROS+Ye".into())
        );
        m.recipe.insert(0x1003, field(0x1003, 0xffff));
        assert_eq!(from_fujifilm_metadata(&m).unmapped, [0x1003, 0x1401]);
        assert!(
            !from_fujifilm_metadata(&m)
                .recipe
                .settings
                .contains_key(&Setting::FilmSimulation)
        );
        assert!(
            !from_fujifilm_metadata(&m)
                .recipe
                .settings
                .contains_key(&Setting::WhiteBalance)
        );
    }
}
