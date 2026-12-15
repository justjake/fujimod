//! FujiKit JSON interchange, independently implemented from its public schema:
//! <https://github.com/maam00/fujikit/blob/becd89398116602c0a6151a02d1cdb528f758c91/Sources/FujiKit/Recipe.swift>.
//! Notes and dial suggestions remain document metadata, never camera writes.
use crate::recipe::{Recipe, Setting, Value};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use std::collections::BTreeMap;
pub type Result<T> = std::result::Result<T, String>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub recipe: Recipe,
    pub why: Option<String>,
    /// FujiKit carries Kelvin even for other white-balance modes. Preserve that
    /// inactive value here so it cannot accidentally become a camera write.
    pub inactive_kelvin: Option<i32>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exposure {
    pub aperture: String,
    pub shutter: String,
    pub iso: String,
    pub exp_comp: String,
    pub nd: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayLook {
    pub look: Look,
    pub when: String,
    pub exposure: Exposure,
    pub tip: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Document {
    Recipe(Look),
    List(Vec<Look>),
    DayPlan {
        summary: String,
        looks: Vec<DayLook>,
    },
    MomentPlan {
        scene: String,
        looks: Vec<Look>,
        exposure: Exposure,
        focus_tip: String,
        why: String,
    },
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    name: String,
    film_sim: String,
    grain: String,
    color_chrome: String,
    color_chrome_fx_blue: String,
    white_balance: String,
    kelvin: i32,
    wb_shift_r: i32,
    wb_shift_b: i32,
    dynamic_range: String,
    highlight: f64,
    shadow: f64,
    color: i32,
    sharpness: i32,
    noise_reduction: i32,
    clarity: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    why: Option<String>,
}
const FILMS: &[(&str, &str)] = &[
    ("Provia", "PROVIA"),
    ("Velvia", "Velvia"),
    ("Astia", "Astia"),
    ("Classic Chrome", "Classic Chrome"),
    ("Reala Ace", "REALA ACE"),
    ("Pro Neg Hi", "PRO Neg. Hi"),
    ("Pro Neg Std", "PRO Neg. Std"),
    ("Classic Neg", "Classic Neg."),
    ("Nostalgic Neg", "Nostalgic Neg."),
    ("Eterna", "ETERNA"),
    ("Eterna Bleach Bypass", "ETERNA Bleach Bypass"),
    ("Acros", "ACROS"),
    ("Acros+Ye", "ACROS+Ye"),
    ("Acros+R", "ACROS+R"),
    ("Acros+G", "ACROS+G"),
    ("Monochrome", "Monochrome"),
    ("Monochrome+Ye", "Monochrome+Ye"),
    ("Monochrome+R", "Monochrome+R"),
    ("Monochrome+G", "Monochrome+G"),
    ("Sepia", "Sepia"),
];
const WB: &[(&str, &str)] = &[
    ("Auto", "AUTO"),
    ("Auto Ambience", "AUTO AMBIENCE PRIORITY"),
    ("Daylight", "DAYLIGHT"),
    ("Shade", "SHADE"),
    ("Fluorescent 1", "FLUORESCENT_1"),
    ("Fluorescent 2", "FLUORESCENT_2"),
    ("Fluorescent 3", "FLUORESCENT_3"),
    ("Incandescent", "INCANDESCENT"),
    ("Kelvin", "KELVIN"),
];
const GRAIN: &[(&str, &str)] = &[
    ("Off", "OFF"),
    ("Weak Small", "WEAK SMALL"),
    ("Strong Small", "STRONG SMALL"),
    ("Weak Large", "WEAK LARGE"),
    ("Strong Large", "STRONG LARGE"),
];
const EFFECT: &[(&str, &str)] = &[("Off", "OFF"), ("Weak", "WEAK"), ("Strong", "STRONG")];
fn choice(table: &[(&str, &str)], name: &str, reverse: bool) -> Result<String> {
    table
        .iter()
        .find_map(|(a, b)| {
            if (!reverse && *a == name) || (reverse && *b == name) {
                Some(if reverse { *a } else { *b }.to_owned())
            } else {
                None
            }
        })
        .ok_or_else(|| format!("unsupported choice {name:?}"))
}
fn half(value: f64) -> Result<i16> {
    let twice = value * 2.0;
    if !twice.is_finite() || twice.fract() != 0.0 || !(-4.0..=8.0).contains(&twice) {
        return Err("highlight/shadow must be -2..4 in half steps".into());
    }
    Ok(twice as i16)
}
impl Wire {
    fn into_look(self) -> Result<Look> {
        let mut settings = BTreeMap::new();
        for (setting, name, table) in [
            (Setting::FilmSimulation, self.film_sim.as_str(), FILMS),
            (Setting::WhiteBalance, self.white_balance.as_str(), WB),
            (Setting::Grain, self.grain.as_str(), GRAIN),
            (Setting::ColorChrome, self.color_chrome.as_str(), EFFECT),
            (
                Setting::ColorChromeBlue,
                self.color_chrome_fx_blue.as_str(),
                EFFECT,
            ),
        ] {
            settings.insert(setting, Value::Choice(choice(table, name, false)?));
        }
        let dr = match self.dynamic_range.as_str() {
            "DR100" => 100,
            "DR200" => 200,
            "DR400" => 400,
            _ => return Err("unsupported dynamic range".into()),
        };
        settings.insert(Setting::DynamicRange, Value::Integer(dr));
        settings.insert(Setting::Highlight, Value::HalfSteps(half(self.highlight)?));
        settings.insert(Setting::Shadow, Value::HalfSteps(half(self.shadow)?));
        for (setting, value, limit) in [
            (Setting::WhiteBalanceRed, self.wb_shift_r, 9),
            (Setting::WhiteBalanceBlue, self.wb_shift_b, 9),
            (Setting::Color, self.color, 4),
            (Setting::Sharpness, self.sharpness, 4),
            (Setting::NoiseReduction, self.noise_reduction, 4),
            (Setting::Clarity, self.clarity, 5),
        ] {
            if !(-limit..=limit).contains(&value) {
                return Err(format!("{setting:?} outside semantic range"));
            }
            settings.insert(setting, Value::Integer(value));
        }
        let inactive_kelvin = if self.white_balance == "Kelvin" {
            if !(2500..=10000).contains(&self.kelvin) {
                return Err("Kelvin outside 2500..10000".into());
            }
            settings.insert(Setting::Kelvin, Value::Integer(self.kelvin));
            None
        } else {
            Some(self.kelvin)
        };
        Ok(Look {
            recipe: Recipe {
                name: self.name,
                settings,
            },
            why: self.why,
            inactive_kelvin,
        })
    }
    fn from_look(look: &Look) -> Result<Self> {
        let mut settings = look.recipe.settings.clone();
        let mut get = |setting| {
            settings
                .remove(&setting)
                .ok_or_else(|| format!("missing required {setting:?}"))
        };
        let mut text = |setting, table| match get(setting)? {
            Value::Choice(name) => choice(table, &name, true),
            _ => Err(format!("expected choice for {setting:?}")),
        };
        let film_sim = text(Setting::FilmSimulation, FILMS)?;
        let white_balance = text(Setting::WhiteBalance, WB)?;
        let grain = text(Setting::Grain, GRAIN)?;
        let color_chrome = text(Setting::ColorChrome, EFFECT)?;
        let color_chrome_fx_blue = text(Setting::ColorChromeBlue, EFFECT)?;
        let mut integer = |setting| match settings.remove(&setting) {
            Some(Value::Integer(n)) => Ok(n),
            _ => Err(format!("missing/incompatible integer {setting:?}")),
        };
        let dynamic_range = match integer(Setting::DynamicRange)? {
            100 => "DR100",
            200 => "DR200",
            400 => "DR400",
            _ => return Err("unsupported dynamic range".into()),
        }
        .to_owned();
        let wb_shift_r = integer(Setting::WhiteBalanceRed)?;
        let wb_shift_b = integer(Setting::WhiteBalanceBlue)?;
        let color = integer(Setting::Color)?;
        let sharpness = integer(Setting::Sharpness)?;
        let noise_reduction = integer(Setting::NoiseReduction)?;
        let clarity = integer(Setting::Clarity)?;
        let kelvin = if white_balance == "Kelvin" {
            if look.inactive_kelvin.is_some() {
                return Err("active and inactive Kelvin both supplied".into());
            }
            integer(Setting::Kelvin)?
        } else {
            look.inactive_kelvin
                .ok_or("inactive Kelvin must be explicitly supplied")?
        };
        let mut tone = |setting| match settings.remove(&setting) {
            Some(Value::HalfSteps(n)) => Ok(f64::from(n) / 2.0),
            _ => Err(format!("missing/incompatible half steps {setting:?}")),
        };
        let highlight = tone(Setting::Highlight)?;
        let shadow = tone(Setting::Shadow)?;
        if !settings.is_empty() {
            return Err(format!(
                "FujiKit cannot express settings: {:?}",
                settings.keys().collect::<Vec<_>>()
            ));
        }
        let wire = Self {
            name: look.recipe.name.clone(),
            film_sim,
            grain,
            color_chrome,
            color_chrome_fx_blue,
            white_balance,
            kelvin,
            wb_shift_r,
            wb_shift_b,
            dynamic_range,
            highlight,
            shadow,
            color,
            sharpness,
            noise_reduction,
            clarity,
            why: look.why.clone(),
        };
        // Apply identical semantic validation on export, without losing metadata.
        wire.clone().into_look()?;
        Ok(wire)
    }
}
fn object(value: Json) -> Result<Map<String, Json>> {
    match value {
        Json::Object(map) => Ok(map),
        _ => Err("expected JSON object".into()),
    }
}
fn take<T: serde::de::DeserializeOwned>(map: &mut Map<String, Json>, key: &str) -> Result<T> {
    serde_json::from_value(map.remove(key).ok_or_else(|| format!("missing {key}"))?)
        .map_err(|e| format!("{key}: {e}"))
}
fn no_extra(map: &Map<String, Json>) -> Result<()> {
    if map.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "unknown fields: {:?}",
            map.keys().collect::<Vec<_>>()
        ))
    }
}
fn look(value: Json) -> Result<Look> {
    let map = object(value)?;
    if map.get("why") == Some(&Json::Null) {
        return Err("why must be a string or absent".into());
    }
    serde_json::from_value::<Wire>(Json::Object(map))
        .map_err(|e| e.to_string())?
        .into_look()
}
impl Document {
    /// Parse at most 1 MiB. Unknown/duplicate fields, unsupported choices and
    /// fractional integer fields fail instead of being silently discarded.
    pub fn from_json(text: &str) -> Result<Self> {
        if text.len() > 1024 * 1024 {
            return Err("recipe file exceeds 1 MiB".into());
        }
        let value = crate::strict_json::parse(text.as_bytes()).map_err(|e| e.to_string())?;
        if let Json::Array(values) = value {
            return values
                .into_iter()
                .map(look)
                .collect::<Result<Vec<_>>>()
                .map(Self::List);
        }
        let mut map = object(value)?;
        if map.contains_key("summary") {
            let summary = take(&mut map, "summary")?;
            let values: Vec<Json> = take(&mut map, "looks")?;
            no_extra(&map)?;
            let looks = values
                .into_iter()
                .map(|v| {
                    let mut m = object(v)?;
                    let when = take(&mut m, "when")?;
                    let exposure = take(&mut m, "exposure")?;
                    let tip = take(&mut m, "tip")?;
                    Ok(DayLook {
                        look: look(Json::Object(m))?,
                        when,
                        exposure,
                        tip,
                    })
                })
                .collect::<Result<_>>()?;
            return Ok(Self::DayPlan { summary, looks });
        }
        if map.contains_key("scene") {
            let scene = take(&mut map, "scene")?;
            let values: Vec<Json> = take(&mut map, "looks")?;
            let exposure = take(&mut map, "exposure")?;
            let focus_tip = take(&mut map, "focus_tip")?;
            let why = take(&mut map, "why")?;
            no_extra(&map)?;
            return Ok(Self::MomentPlan {
                scene,
                looks: values.into_iter().map(look).collect::<Result<_>>()?,
                exposure,
                focus_tip,
                why,
            });
        }
        look(Json::Object(map)).map(Self::Recipe)
    }
    pub fn to_json(&self) -> Result<String> {
        let value = |l: &Look| serde_json::to_value(Wire::from_look(l)?).map_err(|e| e.to_string());
        let list = |looks: &[Look]| looks.iter().map(value).collect::<Result<Vec<_>>>();
        let json = match self {
            Self::Recipe(l) => value(l)?,
            Self::List(looks) => Json::Array(list(looks)?),
            Self::DayPlan { summary, looks } => {
                let looks = looks
                    .iter()
                    .map(|l| {
                        let mut m = object(value(&l.look)?)?;
                        m.insert("when".into(), Json::String(l.when.clone()));
                        m.insert("tip".into(), Json::String(l.tip.clone()));
                        m.insert(
                            "exposure".into(),
                            serde_json::to_value(&l.exposure).map_err(|e| e.to_string())?,
                        );
                        Ok(Json::Object(m))
                    })
                    .collect::<Result<Vec<_>>>()?;
                serde_json::json!({"summary":summary,"looks":looks})
            }
            Self::MomentPlan {
                scene,
                looks,
                exposure,
                focus_tip,
                why,
            } => {
                serde_json::json!({"scene":scene,"looks":list(looks)?,"exposure":exposure,"focus_tip":focus_tip,"why":why})
            }
        };
        let text = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
        if text.len() > 1024 * 1024 {
            return Err("recipe file exceeds 1 MiB".into());
        }
        Ok(text)
    }
    /// Borrow every look without dropping document notes or exposure advice.
    pub fn looks(&self) -> Vec<&Look> {
        match self {
            Self::Recipe(l) => vec![l],
            Self::List(v) | Self::MomentPlan { looks: v, .. } => v.iter().collect(),
            Self::DayPlan { looks, .. } => looks.iter().map(|l| &l.look).collect(),
        }
    }
}
