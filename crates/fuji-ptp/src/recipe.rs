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

impl Recipe {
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
