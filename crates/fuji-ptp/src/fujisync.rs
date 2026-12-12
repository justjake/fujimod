//! FujiSync QR text: standard base64 of one gzip-compressed JSON object.
//! Independently implemented from ILFforever/FujiSync revision
//! ec570e91c2713332480a28cd5765d7df26c8e4a9, RecipeQr.kt,
//! FujiFilmSimulation.kt and RecipeEditorScreen.kt. No image/QR raster codec.
use crate::recipe::{Recipe, Setting, Value};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use serde_json::{Map, Value as Json};
use std::io::{Read, Write};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Limit,
    Invalid(&'static str),
    Unmapped(String),
}
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub text_bytes: usize,
    pub compressed_bytes: usize,
    pub json_bytes: usize,
}
/// Retains every ancillary/unknown JSON field, including nested map entries.
/// Conversion to Recipe is explicit and fails on unsupported recognized values.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    fields: Map<String, Json>,
}
const FORMAT: &str = "fujisync.recipe";
const FIELDS: &[(Setting, &str, &str, &str)] = &[
    (
        Setting::DynamicRangePriority,
        "e",
        "drp",
        "D Range Priority",
    ),
    (Setting::DynamicRange, "e", "dr", "Dynamic Range"),
    (Setting::Grain, "e", "gr", "Grain Effect"),
    (Setting::ColorChrome, "e", "cc", "Color Chrome"),
    (Setting::ColorChromeBlue, "e", "ccb", "Color Chrome FX Blue"),
    (Setting::SmoothSkin, "e", "ss", "Smooth Skin"),
    (Setting::Highlight, "t", "hl", "Highlight Tone"),
    (Setting::Shadow, "t", "sh", "Shadow Tone"),
    (Setting::Color, "t", "cl", "Color"),
    (Setting::Sharpness, "t", "sp", "Sharpness"),
    (Setting::NoiseReduction, "t", "nr", "High ISO NR"),
    (Setting::Clarity, "t", "cy", "Clarity"),
    (Setting::MonochromeWarmCool, "t", "mw", "Mono WC"),
    (Setting::MonochromeMagentaGreen, "t", "mm", "Mono MG"),
    (Setting::WhiteBalance, "w", "m", "White Balance"),
    (Setting::WhiteBalanceRed, "w", "r", "WB Shift R"),
    (Setting::WhiteBalanceBlue, "w", "b", "WB Shift B"),
];
const FILMS: &[(&str, &str)] = &[
    ("Provia / Standard", "PROVIA"),
    ("Velvia / Vivid", "Velvia"),
    ("Astia / Soft", "Astia"),
    ("Pro Neg Hi", "PRO Neg. Hi"),
    ("Pro Neg Std", "PRO Neg. Std"),
    ("Monochrome", "Monochrome"),
    ("Monochrome + Y", "Monochrome+Ye"),
    ("Monochrome + R", "Monochrome+R"),
    ("Monochrome + G", "Monochrome+G"),
    ("Sepia", "Sepia"),
    ("Classic Chrome", "Classic Chrome"),
    ("Acros", "ACROS"),
    ("Acros + Y", "ACROS+Ye"),
    ("Acros + R", "ACROS+R"),
    ("Acros + G", "ACROS+G"),
    ("Eterna", "ETERNA"),
    ("Classic Neg", "Classic Neg."),
    ("Eterna Bleach Bypass", "ETERNA Bleach Bypass"),
    ("Nostalgic Neg", "Nostalgic Neg."),
    ("Reala Ace", "REALA ACE"),
];
const EFFECTS: &[(&str, &str, &str)] = &[
    ("0", "Off", "OFF"),
    ("Auto", "Auto", "AUTO"),
    ("-", "—", "—"),
    ("w", "Weak", "WEAK"),
    ("s", "Strong", "STRONG"),
    ("ws", "Weak Small", "WEAK SMALL"),
    ("wl", "Weak Large", "WEAK LARGE"),
    ("ss", "Strong Small", "STRONG SMALL"),
    ("sl", "Strong Large", "STRONG LARGE"),
];
const WB: &[(&str, &str, &str)] = &[
    ("a", "Auto", "AUTO"),
    ("awp", "Auto White Priority", "AUTO WHITE PRIORITY"),
    ("ap", "Ambience Priority", "AUTO AMBIENCE PRIORITY"),
    ("d", "Daylight", "DAYLIGHT"),
    ("i", "Incandescent", "INCANDESCENT"),
    ("uw", "Underwater", "UNDERWATER"),
    ("f1", "Fluorescent 1", "FLUORESCENT_1"),
    ("f2", "Fluorescent 2", "FLUORESCENT_2"),
    ("f3", "Fluorescent 3", "FLUORESCENT_3"),
    ("sh", "Shade", "SHADE"),
    ("ct", "Color Temperature", "KELVIN"),
];
fn string(value: &Json) -> Result<&str, Error> {
    value.as_str().ok_or(Error::Invalid("expected string"))
}
fn lookup(table: &[(&str, &str, &str)], text: &str) -> Result<Value, Error> {
    table
        .iter()
        .find(|(short, long, _)| text == *short || text == *long)
        .map(|(_, _, semantic)| Value::Choice((*semantic).into()))
        .ok_or_else(|| Error::Unmapped(text.into()))
}
fn parse_value(setting: Setting, group: &str, text: &str) -> Result<Value, Error> {
    if setting == Setting::WhiteBalance {
        return lookup(WB, text);
    }
    if setting == Setting::DynamicRange {
        return match text {
            "100" | "DR100%" => Ok(Value::Integer(100)),
            "200" | "DR200%" => Ok(Value::Integer(200)),
            "400" | "DR400%" => Ok(Value::Integer(400)),
            "dra" | "DR Auto" => Ok(Value::Choice("AUTO".into())),
            _ => Err(Error::Unmapped(text.into())),
        };
    }
    if group == "e" {
        return lookup(EFFECTS, text);
    }
    if matches!(setting, Setting::Highlight | Setting::Shadow) {
        let number: f64 = text.parse().map_err(|_| Error::Unmapped(text.into()))?;
        let half = number * 2.0;
        if !half.is_finite()
            || half.fract() != 0.0
            || half < f64::from(i16::MIN)
            || half > f64::from(i16::MAX)
        {
            return Err(Error::Unmapped(text.into()));
        }
        return Ok(Value::HalfSteps(half as i16));
    }
    text.parse()
        .map(Value::Integer)
        .map_err(|_| Error::Unmapped(text.into()))
}
fn print_value(setting: Setting, group: &str, value: &Value) -> Result<String, Error> {
    if setting == Setting::DynamicRange {
        return match value {
            Value::Integer(n @ (100 | 200 | 400)) => Ok(n.to_string()),
            Value::Choice(s) if s == "AUTO" => Ok("dra".into()),
            _ => Err(Error::Unmapped(format!("{setting:?}"))),
        };
    }
    if setting == Setting::WhiteBalance || group == "e" {
        let table = if setting == Setting::WhiteBalance {
            WB
        } else {
            EFFECTS
        };
        if let Value::Choice(s) = value
            && let Some((short, _, _)) = table.iter().find(|(_, _, semantic)| *semantic == s)
        {
            return Ok((*short).into());
        }
    } else if matches!(setting, Setting::Highlight | Setting::Shadow) {
        if let Value::HalfSteps(n) = value {
            return Ok((f64::from(*n) / 2.0).to_string());
        }
    } else if let Value::Integer(n) = value {
        return Ok(n.to_string());
    }
    Err(Error::Unmapped(format!("{setting:?}")))
}
impl Document {
    pub fn fields(&self) -> &Map<String, Json> {
        &self.fields
    }
    /// Decode without discarding unknown values or applying UI fallback defaults.
    pub fn decode(text: &str, limits: Limits) -> Result<Self, Error> {
        if text.len() > limits.text_bytes {
            return Err(Error::Limit);
        }
        let wire = STANDARD
            .decode(text)
            .map_err(|_| Error::Invalid("base64"))?;
        if wire.len() > limits.compressed_bytes {
            return Err(Error::Limit);
        }
        let mut decoder = GzDecoder::new(wire.as_slice());
        let mut json = Vec::new();
        loop {
            let mut buffer = [0u8; 4096];
            let n = decoder
                .read(&mut buffer)
                .map_err(|_| Error::Invalid("gzip"))?;
            if n == 0 {
                break;
            }
            if json
                .len()
                .checked_add(n)
                .is_none_or(|n| n > limits.json_bytes)
            {
                return Err(Error::Limit);
            }
            json.extend_from_slice(&buffer[..n]);
        }
        if !decoder.into_inner().is_empty() {
            return Err(Error::Invalid("trailing gzip data"));
        }
        Self::from_json(&json, limits.json_bytes)
    }
    pub fn from_json(json: &[u8], max_bytes: usize) -> Result<Self, Error> {
        if json.len() > max_bytes {
            return Err(Error::Limit);
        }
        let value =
            crate::strict_json::parse(json).map_err(|_| Error::Invalid("JSON or duplicate key"))?;
        let Json::Object(fields) = value else {
            return Err(Error::Invalid("object"));
        };
        if fields.get("f").and_then(Json::as_str) != Some(FORMAT) {
            return Err(Error::Invalid("format"));
        }
        for group in ["e", "t", "w"] {
            if let Some(value) = fields.get(group)
                && !value.is_object()
            {
                return Err(Error::Invalid("settings map"));
            }
        }
        Ok(Self { fields })
    }
    pub fn encode(&self, limits: Limits) -> Result<String, Error> {
        let mut json = Bounded {
            data: Vec::new(),
            limit: limits.json_bytes,
        };
        serde_json::to_writer(&mut json, &self.fields).map_err(|_| Error::Limit)?;
        let mut gzip = GzEncoder::new(
            Bounded {
                data: Vec::new(),
                limit: limits.compressed_bytes,
            },
            Compression::default(),
        );
        gzip.write_all(&json.data).map_err(|_| Error::Limit)?;
        let wire = gzip.finish().map_err(|_| Error::Limit)?.data;
        let len = wire
            .len()
            .checked_add(2)
            .and_then(|n| (n / 3).checked_mul(4))
            .ok_or(Error::Limit)?;
        if len > limits.text_bytes {
            return Err(Error::Limit);
        }
        Ok(STANDARD.encode(wire))
    }
    pub fn recipe(&self) -> Result<Recipe, Error> {
        let mut recipe = Recipe::default();
        if let Some(name) = self.fields.get("n") {
            recipe.name = string(name)?.into();
        }
        if let Some(sim) = self.fields.get("s") {
            let sim = string(sim)?;
            let semantic = FILMS
                .iter()
                .find(|(label, _)| *label == sim)
                .ok_or_else(|| Error::Unmapped(sim.into()))?
                .1;
            recipe
                .settings
                .insert(Setting::FilmSimulation, Value::Choice(semantic.into()));
        }
        for &(setting, group, key, long) in FIELDS {
            let Some(map) = self.fields.get(group).and_then(Json::as_object) else {
                continue;
            };
            if map.contains_key(key) && map.contains_key(long) {
                return Err(Error::Invalid("ambiguous setting aliases"));
            }
            if let Some(value) = map.get(key).or_else(|| map.get(long)) {
                let text = string(value)?;
                if setting == Setting::WhiteBalance && text.ends_with('K') {
                    let kelvin: i32 = text[..text.len() - 1]
                        .parse()
                        .map_err(|_| Error::Invalid("kelvin"))?;
                    if kelvin <= 0 {
                        return Err(Error::Invalid("kelvin"));
                    }
                    recipe
                        .settings
                        .insert(Setting::Kelvin, Value::Integer(kelvin));
                    recipe
                        .settings
                        .insert(setting, Value::Choice("KELVIN".into()));
                } else {
                    recipe
                        .settings
                        .insert(setting, parse_value(setting, group, text)?);
                }
            }
        }
        Ok(recipe)
    }
    pub fn from_recipe(recipe: &Recipe) -> Result<Self, Error> {
        let mut fields = Map::new();
        fields.insert("f".into(), Json::String(FORMAT.into()));
        Self { fields }.with_recipe(recipe)
    }
    /// Replace modeled settings while preserving ancillary fields and unrecognized
    /// map keys. Unsupported recipe settings return an error instead of vanishing.
    pub fn with_recipe(&self, recipe: &Recipe) -> Result<Self, Error> {
        let mut result = self.clone();
        result
            .fields
            .insert("n".into(), Json::String(recipe.name.clone()));
        result.fields.remove("s");
        for &(_, group, key, long) in FIELDS {
            let map = result
                .fields
                .entry(group)
                .or_insert_with(|| Json::Object(Map::new()))
                .as_object_mut()
                .ok_or(Error::Invalid("settings map"))?;
            map.remove(key);
            map.remove(long);
        }
        for (&setting, value) in &recipe.settings {
            if setting == Setting::Kelvin {
                continue;
            }
            if setting == Setting::FilmSimulation {
                let Value::Choice(sim) = value else {
                    return Err(Error::Unmapped("film simulation".into()));
                };
                let label = FILMS
                    .iter()
                    .find(|(_, semantic)| *semantic == sim)
                    .ok_or_else(|| Error::Unmapped(sim.clone()))?
                    .0;
                result.fields.insert("s".into(), Json::String(label.into()));
                continue;
            }
            let &(_, group, key, _) = FIELDS
                .iter()
                .find(|(s, _, _, _)| *s == setting)
                .ok_or_else(|| Error::Unmapped(format!("{setting:?}")))?;
            let text = print_value(setting, group, value)?;
            result
                .fields
                .get_mut(group)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(key.into(), Json::String(text));
        }
        if let Some(value) = recipe.settings.get(&Setting::Kelvin) {
            if recipe.settings.get(&Setting::WhiteBalance) != Some(&Value::Choice("KELVIN".into()))
            {
                return Err(Error::Invalid("kelvin requires KELVIN white balance"));
            }
            let Value::Integer(k) = value else {
                return Err(Error::Invalid("kelvin integer"));
            };
            if *k <= 0 {
                return Err(Error::Invalid("kelvin"));
            }
            result
                .fields
                .get_mut("w")
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("m".into(), Json::String(format!("{k}K")));
        }
        Ok(result)
    }
}
struct Bounded {
    data: Vec<u8>,
    limit: usize,
}
impl Write for Bounded {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self
            .data
            .len()
            .checked_add(b.len())
            .is_none_or(|n| n > self.limit)
        {
            return Err(std::io::Error::other("limit"));
        }
        self.data.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
