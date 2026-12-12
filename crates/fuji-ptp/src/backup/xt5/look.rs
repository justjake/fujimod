//! Semantic interpretation of the pinned helios sample map; no write qualification.
use super::Inspector;
use crate::{
    backup::NativeLook,
    recipe::{Recipe, Setting, Value},
};
use std::collections::BTreeMap;
fn choice(name: &str) -> Value {
    Value::Choice(name.into())
}
impl Inspector<'_> {
    /// Partial active look, with ambiguous or unknown encodings in `unresolved`.
    /// Missing C7 trailer flags cannot be inferred from another slot or firmware.
    pub fn inspect_look(&self, slot: u8) -> Result<NativeLook, String> {
        use Setting::*;
        use Value::{HalfSteps, Integer};
        let anchor = Self::anchor(slot)?;
        let bytes = self.file.bytes();
        let b = &bytes[anchor..];
        let mut out = NativeLook {
            recipe: Recipe {
                name: self.name(slot)?,
                ..Recipe::default()
            },
            unresolved: BTreeMap::new(),
        };
        let film = super::film_name(b[0x4c]);
        out.add(FilmSimulation, &[b[0x4c]], film.map(choice));
        let mono = matches!(b[0x4c],6|9..=12|21..=24);
        let wb = bytes[anchor - 0x18];
        let mode = match wb {
            0 => Some("AUTO"),
            1 => Some("AUTO WHITE PRIORITY"),
            2 => Some("AUTO AMBIENCE PRIORITY"),
            3 => Some("DAYLIGHT"),
            4 => Some("SHADE"),
            5 => Some("FLUORESCENT_1"),
            6 => Some("FLUORESCENT_2"),
            7 => Some("FLUORESCENT_3"),
            8 => Some("INCANDESCENT"),
            9 => Some("UNDERWATER"),
            10 => Some("KELVIN"),
            _ => None,
        };
        // File code 11 says only Custom, not which portable custom WB bank.
        out.add(WhiteBalance, &[wb], mode.map(choice));
        for (setting, at) in [(WhiteBalanceRed, 6), (WhiteBalanceBlue, 8)] {
            out.add(
                setting,
                &[b[at]],
                (mode.is_some() && b[at] <= 18).then_some(Integer(9 - i32::from(b[at]))),
            );
        }
        if wb == 10 {
            let raw = &bytes[anchor - 0x74..anchor - 0x72];
            let k = u16::from_le_bytes([raw[0], raw[1]]);
            out.add(
                Kelvin,
                raw,
                (2500..=10000).contains(&k).then_some(Integer(k.into())),
            );
        }
        let quality_raw = [b[0x29], bytes[anchor - 0x4c]];
        let quality = super::image_quality(quality_raw[0], quality_raw[1]);
        out.add(ImageQuality, &quality_raw, quality.map(choice));
        let priority_raw = match bytes.get(anchor + 0x3b9) {
            Some(flag) => vec![b[0x5e], *flag],
            None => vec![b[0x5e]],
        };
        let priority = match priority_raw.as_slice() {
            [4, 0] => Some("OFF"),
            [3, 0] => Some("WEAK"),
            [2, 1] => Some("STRONG"),
            [0, 1] => Some("AUTO"),
            _ => None,
        };
        out.add(DynamicRangePriority, &priority_raw, priority.map(choice));
        if priority == Some("OFF") {
            out.add(
                DynamicRange,
                &[b[0x5c]],
                match b[0x5c] {
                    0 => Some(choice("AUTO")),
                    1 => Some(Integer(100)),
                    2 => Some(Integer(200)),
                    3 => Some(Integer(400)),
                    _ => None,
                },
            );
            for (setting, at) in [(Highlight, 0x63), (Shadow, 0x65)] {
                out.add(
                    setting,
                    &[b[at]],
                    (b[at] <= 12).then_some(HalfSteps(i16::from(b[at]) - 4)),
                );
            }
        } else if priority.is_none() {
            for (setting, at) in [(DynamicRange, 0x5c), (Highlight, 0x63), (Shadow, 0x65)] {
                out.add(setting, &[b[at]], None);
            }
        }
        for (setting, at, lo, hi, bias, reverse) in [
            (Sharpness, 0x61, 0, 8, 4, true),
            (NoiseReduction, 0x22, 0, 8, 4, false),
        ] {
            let raw = b[at];
            let value = if reverse {
                bias - i32::from(raw)
            } else {
                i32::from(raw) - bias
            };
            out.add(
                setting,
                &[raw],
                (lo..=hi).contains(&raw).then_some(Integer(value)),
            );
        }
        if b[0xeb] == 0 && matches!(quality, Some("FINE" | "NORMAL" | "FINE+RAW" | "NORMAL+RAW")) {
            out.add(
                Clarity,
                &[b[0x25]],
                (1..=11)
                    .contains(&b[0x25])
                    .then_some(Integer(i32::from(b[0x25]) - 6)),
            );
        } else if b[0xeb] > 1 || quality.is_none() {
            out.add(Clarity, &[b[0xeb], b[0x25]], None);
        }
        if film.is_some() && !mono {
            out.add(
                Color,
                &[b[0x5f]],
                (3..=11)
                    .contains(&b[0x5f])
                    .then_some(Integer(7 - i32::from(b[0x5f]))),
            );
            for (setting, at) in [(ColorChrome, 0x67), (ColorChromeBlue, 0x68)] {
                out.add(
                    setting,
                    &[b[at]],
                    ["OFF", "WEAK", "STRONG"]
                        .get(usize::from(b[at]))
                        .map(|v| choice(v)),
                );
            }
        } else if mono {
            for (setting, at) in [(MonochromeWarmCool, 0x5a), (MonochromeMagentaGreen, 0x58)] {
                out.add(
                    setting,
                    &[b[at]],
                    (9..=27)
                        .contains(&b[at])
                        .then_some(Integer(i32::from(b[at]) - 18)),
                );
            }
        } else {
            for (setting, at) in [
                (Color, 0x5f),
                (ColorChrome, 0x67),
                (ColorChromeBlue, 0x68),
                (MonochromeWarmCool, 0x5a),
                (MonochromeMagentaGreen, 0x58),
            ] {
                out.add(setting, &[b[at]], None);
            }
        }
        let grain = match (b[0x69], b[0x6a]) {
            (2, _) => Some("OFF"),
            (1, 0) => Some("WEAK SMALL"),
            (1, 1) => Some("WEAK LARGE"),
            (0, 0) => Some("STRONG SMALL"),
            (0, 1) => Some("STRONG LARGE"),
            _ => None,
        };
        out.add(Grain, &[b[0x69], b[0x6a]], grain.map(choice));
        out.add(
            SmoothSkin,
            &[b[0x6b]],
            ["OFF", "WEAK", "STRONG"]
                .get(usize::from(b[0x6b]))
                .map(|v| choice(v)),
        );
        let size = ["L", "M", "S"].get(usize::from(b[0x26]));
        let ratio = match b[0x28] {
            1 => Some("3:2"),
            2 => Some("16:9"),
            3 => Some("1:1"),
            _ => None,
        };
        out.add(
            ImageSize,
            &[b[0x26], b[0x28]],
            size.zip(ratio).map(|(s, r)| choice(&format!("{s} {r}"))),
        );
        Ok(out)
    }
}
