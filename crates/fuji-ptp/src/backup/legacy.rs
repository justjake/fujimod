//! X100F and X-T3 sample-layout inspection and reviewed offline editing. Firmware was not recorded
//! by the public layout source. Numeric protocol facts are independently encoded
//! from grawji 7cd98fe46b48ee0112b784b12019fbfd78a77838; see LEGACY_BACKUP.md.
mod edit;
use super::{NativeLook, SettingsFile};
use crate::recipe::{Recipe, Setting, Value};
pub use edit::{Consequence, EditPlan, NameEdit, SlotEdit};
use std::collections::BTreeMap;

pub const SOURCE: &str = "https://github.com/p5k369/grawji/blob/7cd98fe46b48ee0112b784b12019fbfd78a77838/src/grawji/camera/backup_recipe.py";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    X100F,
    XT3,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub setting: Setting,
    pub offset: usize,
    pub raw: u8,
    pub meaning: Option<String>,
}
impl std::fmt::Display for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?}: {} (raw {:#04x}, @{:#x})",
            self.setting,
            self.meaning.as_deref().unwrap_or("Unknown"),
            self.raw,
            self.offset
        )
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub number: u8,
    /// X100F has no name location in the published layout.
    pub name: Option<String>,
    pub fields: Vec<Field>,
}
impl std::fmt::Display for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "C{}{}",
            self.number,
            self.name
                .as_ref()
                .map(|s| format!(": {s}"))
                .unwrap_or_default()
        )?;
        for field in &self.fields {
            writeln!(f, "  {field}")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checksum {
    pub stored: u16,
    pub computed: u16,
    /// Agreement with one published sample-layout rule, not authenticity.
    pub matches: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Difference {
    Field {
        slot: u8,
        before: Field,
        after: Field,
    },
    Name {
        slot: u8,
        before: Option<String>,
        after: Option<String>,
    },
}
/// Immutable inspector. Model and exact size must both match the published
/// body; no generation-based aliasing or device restore authorization.
pub struct Inspector<'a> {
    file: &'a SettingsFile,
    layout: Layout,
}
impl<'a> Inspector<'a> {
    pub fn new(file: &'a SettingsFile) -> Result<Self, String> {
        let layout = match (file.model(), file.bytes().len()) {
            ("X100F", 5660) => Layout::X100F,
            ("X-T3", 33404) => Layout::XT3,
            _ => return Err("not a documented X100F/X-T3 sample layout".into()),
        };
        Ok(Self { file, layout })
    }
    pub fn layout(&self) -> Layout {
        self.layout
    }
    pub fn firmware_evidence(&self) -> &'static str {
        "Unrecorded in public layout source; sample layout only"
    }
    fn anchor(&self, slot: u8) -> Result<usize, String> {
        if !(1..=7).contains(&slot) {
            return Err("slot outside C1-C7".into());
        }
        Ok(match self.layout {
            Layout::X100F => 3909,
            Layout::XT3 => 31658,
        } + usize::from(slot - 1) * 256)
    }
    fn positions(&self, slot: u8) -> Result<Vec<(Setting, usize)>, String> {
        use Setting::*;
        let a = self.anchor(slot)?;
        let fields = match self.layout {
            Layout::X100F => vec![
                (FilmSimulation, a),
                (WhiteBalance, a - 33),
                (Kelvin, a - 32),
                (NoiseReduction, a - 7),
                (DynamicRange, a + 3),
                (Color, a + 7),
                (Sharpness, a + 9),
                (Highlight, a + 10),
                (Shadow, a + 11),
                (Grain, a + 12),
            ],
            Layout::XT3 => vec![
                (FilmSimulation, a),
                (WhiteBalance, a - 34),
                (Kelvin, a - 33),
                (NoiseReduction, a - 8),
                (DynamicRange, a + 4),
                (Color, a + 9),
                (Sharpness, a + 11),
                (Highlight, a + 12),
                (Shadow, a + 13),
                (ColorChrome, a + 14),
                (Grain, a + 15),
            ],
        };
        Ok(fields)
    }
    pub fn slot(&self, slot: u8) -> Result<Slot, String> {
        let a = self.anchor(slot)?;
        let name = if self.layout == Layout::XT3 {
            let bytes = &self.file.bytes()[a + 67..a + 83];
            let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
            if !bytes[..end].iter().all(|b| (0x20..=0x7e).contains(b)) {
                return Err("unrecognized X-T3 slot name encoding".into());
            }
            Some(String::from_utf8(bytes[..end].to_vec()).unwrap())
        } else {
            None
        };
        let fields = self
            .positions(slot)?
            .into_iter()
            .map(|(setting, offset)| {
                let raw = self.file.bytes()[offset];
                let meaning = if setting == Setting::Grain {
                    match raw {
                        0 => Some("STRONG (size unspecified)".into()),
                        1 => Some("WEAK (size unspecified)".into()),
                        2 => Some("OFF".into()),
                        _ => None,
                    }
                } else {
                    decode(self.layout, setting, raw).map(|v| match v {
                        Value::Choice(v) => v,
                        Value::Integer(v) => v.to_string(),
                        Value::HalfSteps(v) => format!("{:.1}", f32::from(v) / 2.0),
                    })
                };
                Field {
                    setting,
                    offset,
                    raw,
                    meaning,
                }
            })
            .collect();
        Ok(Slot {
            number: slot,
            name,
            fields,
        })
    }
    /// Only active mapped fields. Strength-only grain has no guessed size;
    /// unknown Kelvin indices and film codes remain explicit unresolved bytes.
    pub fn inspect_look(&self, slot: u8) -> Result<NativeLook, String> {
        let slot = self.slot(slot)?;
        let mut result = NativeLook {
            recipe: Recipe {
                name: slot.name.unwrap_or_default(),
                settings: BTreeMap::new(),
            },
            unresolved: BTreeMap::new(),
        };
        let film = slot
            .fields
            .iter()
            .find(|f| f.setting == Setting::FilmSimulation)
            .unwrap()
            .raw;
        let wb = slot
            .fields
            .iter()
            .find(|f| f.setting == Setting::WhiteBalance)
            .unwrap()
            .raw;
        for field in slot.fields {
            if field.setting == Setting::Kelvin && wb != 8 {
                continue;
            }
            if field.setting == Setting::Color && matches!(film,5|7..=10|14..=17) {
                continue;
            }
            let value = if field.setting == Setting::Color
                && decode(self.layout, Setting::FilmSimulation, film).is_none()
            {
                None
            } else {
                decode(self.layout, field.setting, field.raw)
            };
            result.add(field.setting, &[field.raw], value);
        }
        Ok(result)
    }
    /// X100F has no published whole-file checksum rule here: None is not proof
    /// that the camera has no integrity checks. No checksum is ever rewritten.
    pub fn checksum(&self) -> Option<Checksum> {
        if self.layout != Layout::XT3 {
            return None;
        }
        let b = self.file.bytes();
        let stored = u16::from_le_bytes([b[176], b[177]]);
        let computed = b
            .iter()
            .enumerate()
            .skip(0xa8)
            .filter(|(at, _)| !(176..178).contains(at) && !(0x7af6..0x7afa).contains(at))
            .fold(0xff56u16, |sum, (_, byte)| {
                sum.wrapping_add(u16::from(*byte))
            });
        Some(Checksum {
            stored,
            computed,
            matches: stored == computed,
        })
    }
    /// Mapped field/name differences only, not a complete-file or integrity diff.
    pub fn diff(&self, other: &Self) -> Result<Vec<Difference>, String> {
        if self.layout != other.layout {
            return Err("different native backup layouts".into());
        }
        let mut changes = vec![];
        for number in 1..=7 {
            let before = self.slot(number)?;
            let after = other.slot(number)?;
            if before.name != after.name {
                changes.push(Difference::Name {
                    slot: number,
                    before: before.name,
                    after: after.name,
                });
            }
            for (before, after) in before.fields.into_iter().zip(after.fields) {
                if before.raw != after.raw {
                    changes.push(Difference::Field {
                        slot: number,
                        before,
                        after,
                    });
                }
            }
        }
        Ok(changes)
    }
}
fn decode(layout: Layout, setting: Setting, raw: u8) -> Option<Value> {
    use Setting::*;
    let choice = |name: &str| Some(Value::Choice(name.into()));
    match setting {
        FilmSimulation => choice(match raw {
            0 => "PROVIA",
            1 => "Astia",
            3 => "Velvia",
            5 => "Sepia",
            7 => "Monochrome",
            8 => "Monochrome+R",
            9 => "Monochrome+Ye",
            10 => "Monochrome+G",
            11 => "PRO Neg. Std",
            12 => "PRO Neg. Hi",
            13 => "Classic Chrome",
            14 => "ACROS",
            15 => "ACROS+R",
            16 => "ACROS+Ye",
            17 => "ACROS+G",
            18 if layout == Layout::XT3 => "ETERNA",
            _ => return None,
        }),
        WhiteBalance => choice(match raw {
            0 => "AUTO",
            1 => "DAYLIGHT",
            2 => "SHADE",
            3 => "FLUORESCENT_1",
            4 => "FLUORESCENT_2",
            5 => "FLUORESCENT_3",
            6 => "INCANDESCENT",
            7 => "UNDERWATER",
            8 => "KELVIN",
            _ => return None,
        }),
        // Only this index/temperature pair is explicitly measured by the source.
        Kelvin if raw == 10 => Some(Value::Integer(5000)),
        NoiseReduction if raw <= 8 => Some(Value::Integer(i32::from(raw) - 4)),
        DynamicRange => match raw {
            0 => choice("AUTO"),
            1..=3 => Some(Value::Integer([100, 200, 400][usize::from(raw - 1)])),
            _ => None,
        },
        Color => Some(Value::Integer(match raw {
            0 => 0,
            3 => 4,
            4 => 3,
            5 => 2,
            6 => 1,
            8 => -1,
            7 => -2,
            9 => -3,
            10 => -4,
            _ => return None,
        })),
        Sharpness if raw <= 8 => Some(Value::Integer(4 - i32::from(raw))),
        Highlight | Shadow if raw <= 6 => Some(Value::HalfSteps((4 - i16::from(raw)) * 2)),
        Grain if raw == 2 => choice("OFF"),
        ColorChrome => choice(match raw {
            0 => "OFF",
            1 => "WEAK",
            2 => "STRONG",
            _ => return None,
        }),
        _ => None,
    }
}
