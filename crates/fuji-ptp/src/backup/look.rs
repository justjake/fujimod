//! Decode observed X100VI backup encodings into the same values as PTP.
//! File codes differ from property values. See SETTINGS.md for evidence.
use super::{FileField, SettingsFile, slot_anchor};
use crate::recipe::{Recipe, Setting, Value};
use std::collections::BTreeMap;

/// A partial look. Unsupported codes stay available without being interpreted
/// as defaults. Review the result and run settings::plan before applying it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeLook {
    pub recipe: Recipe,
    /// Fields whose file values have no verified portable interpretation.
    pub unresolved: BTreeMap<Setting, Vec<u8>>,
}

impl NativeLook {
    pub(super) fn add(&mut self, field: Setting, raw: &[u8], decoded: Option<Value>) {
        if let Some(value) = decoded {
            self.recipe.settings.insert(field, value);
        } else {
            self.unresolved.insert(field, raw.to_vec());
        }
    }

    fn choice(&mut self, field: Setting, raw: u8, table: &[(u8, &str)]) {
        let decoded = table
            .iter()
            .find(|(b, _)| *b == raw)
            .map(|(_, name)| Value::Choice((*name).into()));
        self.add(field, &[raw], decoded);
    }

    fn white_balance(&mut self, bytes: &[u8], anchor: usize) {
        use Setting::*;
        let mode = bytes[anchor - 0x0f];
        let (name, index) = match mode {
            0 => ("AUTO", 0),
            3 => ("DAYLIGHT", 7),
            7 => ("FLUORESCENT_3", 11),
            10 => ("KELVIN", 6),
            _ => {
                self.add(WhiteBalance, &[mode], None);
                return;
            }
        };
        self.recipe
            .settings
            .insert(WhiteBalance, Value::Choice(name.into()));
        if mode == 10 {
            let data = &bytes[anchor - 0x74..anchor - 0x72];
            let kelvin = u16::from_le_bytes([data[0], data[1]]);
            self.add(
                Kelvin,
                data,
                (2500..=10000)
                    .contains(&kelvin)
                    .then_some(Value::Integer(kelvin.into())),
            );
        }
        let at = anchor - 0x0d + 4 * index;
        for (field, offset) in [(WhiteBalanceRed, at), (WhiteBalanceBlue, at + 2)] {
            let raw = bytes[offset];
            self.add(
                field,
                &[raw],
                (raw <= 18).then_some(Value::Integer(9 - i32::from(raw))),
            );
        }
    }
}

impl SettingsFile {
    /// Extract known fields of one custom slot. Does not infer inactive Kelvin,
    /// shifts for unknown modes or a default film when the byte is unrecognized.
    pub fn inspect_look(&self, firmware: &str, slot: u8) -> Result<NativeLook, String> {
        use Setting::*;
        use Value::{Choice, HalfSteps, Integer};
        self.qualify(firmware)?;
        let anchor = slot_anchor(slot)?;
        let mut result = NativeLook {
            recipe: Recipe {
                name: self.slot_name(anchor).unwrap_or_default(),
                ..Recipe::default()
            },
            unresolved: BTreeMap::new(),
        };
        let data = &self.bytes[anchor..];
        result.white_balance(&self.bytes, anchor);
        result.choice(
            FilmSimulation,
            data[0x64],
            &[
                (4, "Velvia"),
                (13, "PRO Neg. Std"),
                (15, "Classic Chrome"),
                (16, "Classic Neg."),
                (17, "Nostalgic Neg."),
                (18, "REALA ACE"),
                (19, "ETERNA"),
                (23, "ACROS+R"),
                (24, "ACROS+Ye"),
            ],
        );
        result.choice(
            ImageQuality,
            data[0x32],
            &[(2, "FINE+RAW"), (3, "NORMAL+RAW")],
        );
        result.choice(DynamicRangePriority, data[0x76], &[(4, "OFF")]);
        if data[0x76] == 4 {
            let dr = data[0x74];
            result.add(
                DynamicRange,
                &[dr],
                match dr {
                    1 => Some(Integer(100)),
                    2 => Some(Integer(200)),
                    3 => Some(Integer(400)),
                    _ => None,
                },
            );
        }
        let nr = data[0x2b];
        result.add(NoiseReduction, &[nr], (nr == 0).then_some(Integer(-4)));
        let clarity = data[0x2e];
        result.add(
            Clarity,
            &[clarity],
            (1..=11)
                .contains(&clarity)
                .then_some(Integer(i32::from(clarity) - 6)),
        );
        let byte =
            |field: FileField| -> Result<u8, String> { Ok(self.bytes[field.position(slot)?]) };
        let sharpness = byte(FileField::Sharpness)?;
        result.add(
            Sharpness,
            &[sharpness],
            (sharpness <= 8).then_some(Integer(4 - i32::from(sharpness))),
        );
        if data[0x76] == 4 {
            for (field, raw) in [
                (Highlight, byte(FileField::Highlight)?),
                (Shadow, byte(FileField::Shadow)?),
            ] {
                result.add(
                    field,
                    &[raw],
                    (raw <= 12).then_some(HalfSteps(i16::from(raw) - 4)),
                );
            }
        }
        // ACROS does not use color parameters. Preserve the original
        // backup bytes but omit inactive fields from the portable recipe.
        if !matches!(data[0x64], 23 | 24) {
            let color = data[0x77];
            result.add(
                Color,
                &[color],
                match color {
                    0 => Some(Integer(0)),
                    3..=6 | 8 => Some(Integer(7 - i32::from(color))),
                    _ => None,
                },
            );
            for (field, raw) in [
                (ColorChrome, byte(FileField::ColorChrome)?),
                (ColorChromeBlue, byte(FileField::ColorChromeBlue)?),
            ] {
                result.choice(field, raw, &[(0, "OFF"), (1, "WEAK"), (2, "STRONG")]);
            }
        }
        result.choice(
            SmoothSkin,
            byte(FileField::SmoothSkin)?,
            &[(0, "OFF"), (1, "WEAK")],
        );
        result.choice(
            ColorSpace,
            byte(FileField::ColorSpace)?,
            &[(0, "SRGB"), (1, "ADOBE_RGB")],
        );
        let grain = [byte(FileField::GrainStrength)?, byte(FileField::GrainSize)?];
        let setting = match grain {
            [2, _] => Some("OFF"),
            [1, 0] => Some("WEAK SMALL"),
            [1, 1] => Some("WEAK LARGE"),
            [0, 0] => Some("STRONG SMALL"),
            [0, 1] => Some("STRONG LARGE"),
            _ => None,
        };
        result.add(Grain, &grain, setting.map(|s| Choice(s.into())));
        Ok(result)
    }
}
