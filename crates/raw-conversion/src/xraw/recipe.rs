use super::Imported;
use crate::profile::*;
use fujimod_fuji_ptp::recipe::{Recipe, Setting, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeIssueKind {
    UnsupportedXml,
    RawOnly,
    MissingGrainSize,
    MissingDependency,
    Unrepresentable,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeIssue {
    pub field: String,
    pub value: String,
    pub kind: RecipeIssueKind,
}
#[derive(Debug, Clone)]
pub struct RecipeReport {
    pub recipe: Recipe,
    pub issues: Vec<RecipeIssue>,
}
impl Imported {
    /// Extract exact semantic values. Issues must be reviewed before applying the
    /// partial recipe; this does not establish any destination camera capability.
    pub fn recipe(&self) -> RecipeReport {
        let mut report = RecipeReport {
            recipe: Recipe {
                name: self.label.clone(),
                ..Recipe::default()
            },
            issues: self
                .unsupported
                .iter()
                .map(|(field, value)| RecipeIssue {
                    field: field.clone(),
                    value: value.clone(),
                    kind: RecipeIssueKind::UnsupportedXml,
                })
                .collect(),
        };
        report
            .issues
            .extend(self.raw_only.iter().map(|(field, value)| RecipeIssue {
                field: field.clone(),
                value: value.clone(),
                kind: RecipeIssueKind::RawOnly,
            }));
        let s = &self.settings;
        macro_rules! put {
            ($key:ident, $value:expr) => {
                report.recipe.settings.insert(Setting::$key, $value);
            };
        }
        macro_rules! issue {
            ($field:literal, $value:expr, $kind:ident) => {
                report.issues.push(RecipeIssue {
                    field: $field.into(),
                    value: format!("{:?}", $value),
                    kind: RecipeIssueKind::$kind,
                })
            };
        }
        macro_rules! integer {
            ($field:ident, $key:ident) => {
                if let Some(v) = s.$field {
                    put!($key, Value::Integer(v));
                }
            };
        }
        macro_rules! strength {
            ($field:ident, $key:ident) => {
                if let Some(v) = s.$field {
                    put!(
                        $key,
                        choice(match v {
                            Strength::Off => "OFF",
                            Strength::Weak => "WEAK",
                            Strength::Strong => "STRONG",
                        })
                    );
                }
            };
        }
        if let Some(v) = s.film {
            put!(
                FilmSimulation,
                choice(match v {
                    Film::Provia => "PROVIA",
                    Film::Velvia => "Velvia",
                    Film::Astia => "Astia",
                    Film::ProNegHi => "PRO Neg. Hi",
                    Film::ProNegStd => "PRO Neg. Std",
                    Film::Monochrome => "Monochrome",
                    Film::MonochromeYe => "Monochrome+Ye",
                    Film::MonochromeR => "Monochrome+R",
                    Film::MonochromeG => "Monochrome+G",
                    Film::Sepia => "Sepia",
                    Film::ClassicChrome => "Classic Chrome",
                    Film::Acros => "ACROS",
                    Film::AcrosYe => "ACROS+Ye",
                    Film::AcrosR => "ACROS+R",
                    Film::AcrosG => "ACROS+G",
                    Film::Eterna => "ETERNA",
                    Film::ClassicNeg => "Classic Neg.",
                    Film::EternaBleachBypass => "ETERNA Bleach Bypass",
                    Film::NostalgicNeg => "Nostalgic Neg.",
                    Film::RealaAce => "REALA ACE",
                })
            );
        }
        if let Some(v) = s.white_balance {
            match v {
                WhiteBalance::AsShot
                | WhiteBalance::Custom1
                | WhiteBalance::Custom2
                | WhiteBalance::Custom3 => issue!("white_balance", v, RawOnly),
                _ => {
                    put!(
                        WhiteBalance,
                        choice(match v {
                            WhiteBalance::Auto => "AUTO",
                            WhiteBalance::AutoWhitePriority => "AUTO WHITE PRIORITY",
                            WhiteBalance::AutoAmbiencePriority => "AUTO AMBIENCE PRIORITY",
                            WhiteBalance::Daylight => "DAYLIGHT",
                            WhiteBalance::Shade => "SHADE",
                            WhiteBalance::Fluorescent1 => "FLUORESCENT_1",
                            WhiteBalance::Fluorescent2 => "FLUORESCENT_2",
                            WhiteBalance::Fluorescent3 => "FLUORESCENT_3",
                            WhiteBalance::Incandescent => "INCANDESCENT",
                            WhiteBalance::Underwater => "UNDERWATER",
                            WhiteBalance::Kelvin => "KELVIN",
                            WhiteBalance::AsShot
                            | WhiteBalance::Custom1
                            | WhiteBalance::Custom2
                            | WhiteBalance::Custom3 => unreachable!(),
                        })
                    );
                }
            }
        }
        if s.white_balance == Some(WhiteBalance::Kelvin) && s.color_temperature.is_none() {
            issue!(
                "color_temperature",
                "missing for KELVIN white balance",
                MissingDependency
            );
        }
        if let Some(v) = s.color_temperature {
            if s.white_balance != Some(WhiteBalance::Kelvin) {
                issue!("color_temperature", v, RawOnly);
            } else if let Ok(v) = i32::try_from(v) {
                put!(Kelvin, Value::Integer(v));
            } else {
                issue!("color_temperature", v, Unrepresentable);
            }
        }
        if let Some(v) = s.dynamic_range {
            if [100, 200, 400].contains(&v) {
                put!(DynamicRange, Value::Integer(v as i32));
            } else {
                issue!("dynamic_range", v, Unrepresentable);
            }
        }
        strength!(dynamic_range_priority, DynamicRangePriority);
        strength!(color_chrome, ColorChrome);
        strength!(color_chrome_blue, ColorChromeBlue);
        strength!(smooth_skin, SmoothSkin);
        match (s.grain, s.grain_size) {
            (Some(Strength::Off), size) => {
                put!(Grain, choice("OFF"));
                if let Some(v) = size {
                    issue!("grain_size", v, Unrepresentable);
                }
            }
            (Some(g), Some(size)) => {
                put!(
                    Grain,
                    choice(match (g, size) {
                        (Strength::Weak, GrainSize::Small) => "WEAK SMALL",
                        (Strength::Weak, GrainSize::Large) => "WEAK LARGE",
                        (Strength::Strong, GrainSize::Small) => "STRONG SMALL",
                        (Strength::Strong, GrainSize::Large) => "STRONG LARGE",
                        _ => unreachable!(),
                    })
                );
            }
            (Some(g), None) => issue!("grain", g, MissingGrainSize),
            (None, Some(size)) => issue!("grain_size", size, Unrepresentable),
            _ => {}
        }
        for (field, key, value) in [
            ("highlight", Setting::Highlight, s.highlight),
            ("shadow", Setting::Shadow, s.shadow),
        ] {
            if let Some(v) = value {
                let twice = v * 2.0;
                if twice.is_finite()
                    && twice.fract() == 0.0
                    && twice >= f64::from(i16::MIN)
                    && twice <= f64::from(i16::MAX)
                {
                    report
                        .recipe
                        .settings
                        .insert(key, Value::HalfSteps(twice as i16));
                } else {
                    report.issues.push(RecipeIssue {
                        field: field.into(),
                        value: v.to_string(),
                        kind: RecipeIssueKind::Unrepresentable,
                    });
                }
            }
        }
        integer!(white_balance_shift_red, WhiteBalanceRed);
        integer!(white_balance_shift_blue, WhiteBalanceBlue);
        integer!(color, Color);
        integer!(sharpness, Sharpness);
        integer!(noise_reduction, NoiseReduction);
        integer!(clarity, Clarity);
        integer!(monochrome_warm_cool, MonochromeWarmCool);
        integer!(monochrome_magenta_green, MonochromeMagentaGreen);
        if let Some(v) = s.shooting_condition {
            issue!("shooting_condition", v, RawOnly);
        }
        if let Some(v) = s.image_size {
            put!(
                ImageSize,
                choice(match v {
                    ImageSize::L3x2 => "L 3:2",
                    ImageSize::L16x9 => "L 16:9",
                    ImageSize::L1x1 => "L 1:1",
                    ImageSize::M3x2 => "M 3:2",
                    ImageSize::M16x9 => "M 16:9",
                    ImageSize::M1x1 => "M 1:1",
                    ImageSize::S3x2 => "S 3:2",
                    ImageSize::S16x9 => "S 16:9",
                    ImageSize::S1x1 => "S 1:1",
                })
            );
        }
        if let Some(v) = s.image_quality {
            put!(
                ImageQuality,
                choice(match v {
                    ImageQuality::Fine => "FINE",
                    ImageQuality::Normal => "NORMAL",
                })
            );
        }
        if let Some(v) = s.lens_modulation {
            put!(
                LensModulationOptimizer,
                choice(match v {
                    OnOff::On => "ON",
                    OnOff::Off => "OFF",
                })
            );
        }
        if let Some(v) = s.color_space {
            match v {
                ColorSpace::Srgb => {
                    put!(ColorSpace, choice("SRGB"));
                }
                _ => issue!("color_space", v, Unrepresentable),
            }
        }
        if let Some(v) = s.exposure_bias_mev {
            issue!("exposure_bias_mev", v, RawOnly);
        }
        report
    }
}
fn choice(value: &str) -> Value {
    Value::Choice(value.into())
}
