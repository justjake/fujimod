//! Portable recipe values. A capability map translates these into body-specific properties.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Setting {
    FilmSimulation,
    DynamicRange,
    DynamicRangePriority,
    WhiteBalance,
    Kelvin,
    WhiteBalanceRed,
    WhiteBalanceBlue,
    Highlight,
    Shadow,
    Color,
    Sharpness,
    NoiseReduction,
    Clarity,
    Grain,
    ColorChrome,
    ColorChromeBlue,
    MonochromeWarmCool,
    MonochromeMagentaGreen,
    ImageSize,
    ImageQuality,
    SmoothSkin,
    LensModulationOptimizer,
    ColorSpace,
}

/// Semantic values are deliberately distinct from camera wire codes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Value {
    Choice(String),
    Integer(i32),
    /// Twice the displayed value, allowing exact half steps without floats.
    HalfSteps(i16),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub name: String,
    pub settings: BTreeMap<Setting, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub setting: Setting,
    pub before: Option<Value>,
    pub after: Value,
}

/// Maximum size of one portable JSON recipe, including whitespace.
pub const MAX_RECIPE_BYTES: usize = 1024 * 1024;

impl Recipe {
    /// Read a portable SDK recipe. Reject duplicate keys at any depth. The
    /// target camera's capability map decides which exact values it supports.
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > MAX_RECIPE_BYTES {
            return Err("recipe exceeds 1 MiB".into());
        }
        let document = crate::strict_json::parse(text.as_bytes()).map_err(|e| e.to_string())?;
        let recipe: Self = serde_json::from_value(document).map_err(|e| e.to_string())?;
        recipe.validate()?;
        Ok(recipe)
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        if text.len() > MAX_RECIPE_BYTES {
            return Err("recipe exceeds 1 MiB".into());
        }
        Ok(text)
    }

    /// Portable types only. A partial recipe carries no defaults, target slot,
    /// wire codes or authorization to apply it.
    fn validate(&self) -> Result<(), String> {
        use Setting::*;
        if self.name.contains('\0') {
            return Err("NUL in recipe name".into());
        }
        for (setting, value) in &self.settings {
            let valid = match setting {
                Highlight | Shadow => matches!(value, Value::HalfSteps(_)),
                // The X-T30 II also reports automatic DR as a separate choice.
                DynamicRange => {
                    matches!(value, Value::Integer(_))
                        || matches!(value, Value::Choice(name) if name == "AUTO")
                }
                Kelvin
                | WhiteBalanceRed
                | WhiteBalanceBlue
                | Color
                | Sharpness
                | NoiseReduction
                | Clarity
                | MonochromeWarmCool
                | MonochromeMagentaGreen => matches!(value, Value::Integer(_)),
                FilmSimulation
                | DynamicRangePriority
                | WhiteBalance
                | Grain
                | ColorChrome
                | ColorChromeBlue
                | ImageSize
                | ImageQuality
                | SmoothSkin
                | LensModulationOptimizer
                | ColorSpace => {
                    matches!(value, Value::Choice(s) if !s.is_empty() && !s.contains('\0'))
                }
            };
            if !valid {
                return Err(format!("invalid portable value for {setting:?}"));
            }
        }
        Ok(())
    }

    /// Missing requested fields mean "leave unchanged", never reset to defaults.
    pub fn diff(&self, desired: &Recipe) -> Vec<Change> {
        desired
            .settings
            .iter()
            .filter_map(|(setting, after)| {
                let before = self.settings.get(setting);
                (before != Some(after)).then(|| Change {
                    setting: *setting,
                    before: before.cloned(),
                    after: after.clone(),
                })
            })
            .collect()
    }
}
