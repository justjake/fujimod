//! X-E5 FS dial arrays: independent encoding of published numeric facts.
//! See XE5_DIAL.md for evidence and checksum limits. USB approval is separate.
use super::{NativeLook, SettingsFile};
use crate::recipe::{Recipe, Setting, Value};
use Setting::*;
use std::collections::{BTreeMap, BTreeSet};

const FIELDS: &[(Setting, usize, usize)] = &[
    (FilmSimulation, 1991, 3),
    (Kelvin, 34704, 2),
    (WhiteBalance, 34716, 1),
    (NoiseReduction, 34722, 1),
    (Clarity, 34728, 1),
    (MonochromeWarmCool, 34731, 1),
    (MonochromeMagentaGreen, 34737, 1),
    (DynamicRange, 34743, 1),
    (Color, 34752, 1),
    (Sharpness, 34758, 1),
    (Highlight, 34764, 1),
    (Shadow, 34770, 1),
    (ColorChrome, 34776, 1),
    (ColorChromeBlue, 34779, 1),
    (Grain, 34782, 1),
    (SmoothSkin, 34788, 1),
    (WhiteBalanceRed, 34864, 1),
    (WhiteBalanceBlue, 34870, 1),
];
const FILMS: &[(u8, &str)] = &[
    (1, "PROVIA"),
    (2, "Astia"),
    (4, "Velvia"),
    (6, "Sepia"),
    (9, "Monochrome"),
    (10, "Monochrome+R"),
    (11, "Monochrome+Ye"),
    (12, "Monochrome+G"),
    (13, "PRO Neg. Std"),
    (14, "PRO Neg. Hi"),
    (15, "Classic Chrome"),
    (16, "Classic Neg."),
    (17, "Nostalgic Neg."),
    (18, "REALA ACE"),
    (19, "ETERNA"),
    (20, "ETERNA Bleach Bypass"),
    (22, "ACROS"),
    (23, "ACROS+R"),
    (24, "ACROS+Ye"),
    (25, "ACROS+G"),
];
const WB: &[(u8, &str)] = &[
    (0, "AUTO"),
    (3, "DAYLIGHT"),
    (4, "SHADE"),
    (5, "FLUORESCENT_1"),
    (6, "FLUORESCENT_2"),
    (7, "FLUORESCENT_3"),
    (8, "INCANDESCENT"),
    (9, "UNDERWATER"),
    (10, "KELVIN"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub setting: Setting,
    pub offsets: Vec<usize>,
    pub raw: Vec<u8>,
    pub value: Option<Value>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotReadout {
    pub slot: u8,
    pub fields: Vec<Field>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub slot: u8,
    pub before: Field,
    pub after: Field,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Consequence {
    FilmChanged { slot: u8 },
    WhiteBalanceChanged { slot: u8 },
}
/// Validates the model and exact observed file geometry, not firmware or checksum.
pub struct Inspector<'a> {
    file: &'a SettingsFile,
}
impl<'a> Inspector<'a> {
    pub fn new(file: &'a SettingsFile) -> Result<Self, String> {
        if file.model() != "X-E5" || file.bytes().len() != 70524 {
            return Err("requires X-E5 70524-byte backup layout".into());
        }
        Ok(Self { file })
    }
    pub fn slot(&self, slot: u8) -> Result<SlotReadout, String> {
        if !(1..=3).contains(&slot) {
            return Err("FS dial slot must be 1..=3".into());
        }
        let i = usize::from(slot - 1);
        let fields = FIELDS
            .iter()
            .map(|&(setting, base, stride)| {
                let at = base + i * stride;
                let offsets = match setting {
                    Kelvin => vec![at, at + 1],
                    Grain => vec![at, 34785 + i],
                    _ => vec![at],
                };
                let raw: Vec<_> = offsets.iter().map(|&p| self.file.bytes()[p]).collect();
                let value = decode(setting, &raw);
                Field {
                    setting,
                    offsets,
                    raw,
                    value,
                }
            })
            .collect();
        Ok(SlotReadout { slot, fields })
    }
    pub fn inspect_look(&self, slot: u8) -> Result<NativeLook, String> {
        let fields = self.slot(slot)?.fields;
        let film = self.file.bytes()[1991 + usize::from(slot - 1) * 3];
        let wb = self.file.bytes()[34716 + usize::from(slot - 1)];
        let mut look = NativeLook {
            recipe: Recipe::default(),
            unresolved: BTreeMap::new(),
        };
        for field in fields {
            match field.setting {
                Kelvin if wb != 10 && WB.iter().any(|(v, _)| *v == wb) => continue,
                MonochromeWarmCool | MonochromeMagentaGreen if !mono(film) && known_film(film) => {
                    continue;
                }
                Color if mono(film) || film == 6 => continue,
                _ => {}
            }
            let active = match field.setting {
                Kelvin | WhiteBalanceRed | WhiteBalanceBlue => WB.iter().any(|(v, _)| *v == wb),
                Color | MonochromeWarmCool | MonochromeMagentaGreen => known_film(film),
                _ => true,
            };
            look.add(
                field.setting,
                &field.raw,
                if active { field.value } else { None },
            );
        }
        Ok(look)
    }
    pub fn plan_recipe(&self, slot: u8, recipe: &Recipe) -> Result<EditPlan, String> {
        self.plan_recipes(&[(slot, recipe.clone())])
    }
    /// Grouped atomic edits. Recipe names are metadata, not mapped FS names.
    pub fn plan_recipes(&self, recipes: &[(u8, Recipe)]) -> Result<EditPlan, String> {
        let mut seen = BTreeSet::new();
        let mut bytes = self.file.bytes().to_vec();
        let mut changes = Vec::new();
        let mut consequences = Vec::new();
        for (slot, recipe) in recipes {
            if !seen.insert(*slot) {
                return Err("duplicate FS slot".into());
            }
            let fields = self.slot(*slot)?.fields;
            for (&setting, value) in &recipe.settings {
                let before = fields
                    .iter()
                    .find(|f| f.setting == setting)
                    .ok_or_else(|| format!("{setting:?} has no FS dial mapping"))?;
                if before.value.is_none() {
                    return Err(format!("FS{slot} {setting:?}: original value is unknown"));
                }
                let raw = encode(setting, value, &before.raw)
                    .ok_or_else(|| format!("FS{slot} {setting:?}: unsupported value {value:?}"))?;
                if raw == before.raw {
                    continue;
                }
                for (&offset, &value) in before.offsets.iter().zip(&raw) {
                    bytes[offset] = value;
                }
                let after = Field {
                    raw,
                    value: Some(value.clone()),
                    ..before.clone()
                };
                changes.push(Difference {
                    slot: *slot,
                    before: before.clone(),
                    after,
                });
                match setting {
                    FilmSimulation => consequences.push(Consequence::FilmChanged { slot: *slot }),
                    WhiteBalance => {
                        consequences.push(Consequence::WhiteBalanceChanged { slot: *slot })
                    }
                    _ => {}
                }
            }
        }
        // Validate dependencies against the complete candidate, never field order.
        for change in &changes {
            let i = usize::from(change.slot - 1);
            let film = bytes[1991 + i * 3];
            let wb = bytes[34716 + i];
            let valid = match change.after.setting {
                MonochromeWarmCool | MonochromeMagentaGreen => mono(film),
                Color => known_film(film) && !mono(film) && film != 6,
                Kelvin => wb == 10,
                WhiteBalanceRed | WhiteBalanceBlue => WB.iter().any(|(v, _)| *v == wb),
                _ => true,
            };
            if !valid {
                return Err(format!(
                    "FS{} {:?}: final film or WB does not activate this field",
                    change.slot, change.after.setting
                ));
            }
        }
        let old = u16::from_le_bytes(self.file.bytes()[0x120..0x122].try_into().unwrap());
        let delta: i32 = changes
            .iter()
            .flat_map(|c| c.after.raw.iter().zip(&c.before.raw))
            .map(|(&a, &b)| i32::from(a) - i32::from(b))
            .sum();
        let new = old.wrapping_add(delta as u16);
        bytes[0x120..0x122].copy_from_slice(&new.to_le_bytes());
        let candidate = SettingsFile::parse(bytes)?;
        Ok(EditPlan {
            original: self.file.clone(),
            candidate,
            changes,
            consequences,
            checksum_change: (old != new).then_some((old, new)),
        })
    }
}
fn mono(f: u8) -> bool {
    matches!(f,9..=12|22..=25)
}
fn known_film(f: u8) -> bool {
    FILMS.iter().any(|(v, _)| *v == f)
}
fn choice(raw: u8, table: &[(u8, &str)]) -> Option<Value> {
    table
        .iter()
        .find(|(v, _)| *v == raw)
        .map(|(_, s)| Value::Choice((*s).into()))
}
fn decode(setting: Setting, raw: &[u8]) -> Option<Value> {
    let b = raw[0];
    let n = i32::from(b);
    match setting {
        FilmSimulation => choice(b, FILMS),
        WhiteBalance => choice(b, WB),
        DynamicRange => match b {
            0 => Some(Value::Choice("AUTO".into())),
            1..=3 => Some(Value::Integer([100, 200, 400][usize::from(b - 1)])),
            _ => None,
        },
        ColorChrome | ColorChromeBlue | SmoothSkin => {
            choice(b, &[(0, "OFF"), (1, "WEAK"), (2, "STRONG")])
        }
        Grain => {
            let s = match (b, raw[1]) {
                (2, _) => "OFF",
                (0, 0) => "STRONG SMALL",
                (0, 1) => "STRONG LARGE",
                (1, 0) => "WEAK SMALL",
                (1, 1) => "WEAK LARGE",
                _ => return None,
            };
            Some(Value::Choice(s.into()))
        }
        Kelvin => {
            let v = u16::from_le_bytes([b, raw[1]]);
            ((2500..=10000).contains(&v) && v.is_multiple_of(10))
                .then_some(Value::Integer(v.into()))
        }
        NoiseReduction if b <= 8 => Some(Value::Integer(n - 4)),
        Clarity if (1..=11).contains(&b) => Some(Value::Integer(n - 6)),
        Color if (3..=11).contains(&b) => Some(Value::Integer(7 - n)),
        Sharpness if b <= 8 => Some(Value::Integer(4 - n)),
        Highlight | Shadow if b <= 12 => Some(Value::HalfSteps(i16::from(b) - 4)),
        MonochromeWarmCool | MonochromeMagentaGreen if b <= 36 => Some(Value::Integer(18 - n)),
        WhiteBalanceRed | WhiteBalanceBlue if b <= 18 => Some(Value::Integer(9 - n)),
        _ => None,
    }
}
fn encode(setting: Setting, value: &Value, old: &[u8]) -> Option<Vec<u8>> {
    if setting == Kelvin {
        if let Value::Integer(v) = value {
            let raw = u16::try_from(*v).ok()?.to_le_bytes().to_vec();
            return (decode(setting, &raw).as_ref() == Some(value)).then_some(raw);
        }
        return None;
    }
    if setting == Grain {
        for raw in [
            vec![2, old[1]],
            vec![0, 0],
            vec![0, 1],
            vec![1, 0],
            vec![1, 1],
        ] {
            if decode(setting, &raw).as_ref() == Some(value) {
                return Some(raw);
            }
        }
        return None;
    }
    (0..=255)
        .find(|&b| decode(setting, &[b]).as_ref() == Some(value))
        .map(|b| vec![b])
}
/// Review object contains no I/O; Debug omits original bytes and body identity.
#[derive(Clone)]
pub struct EditPlan {
    original: SettingsFile,
    candidate: SettingsFile,
    changes: Vec<Difference>,
    consequences: Vec<Consequence>,
    checksum_change: Option<(u16, u16)>,
}
impl std::fmt::Debug for EditPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditPlan")
            .field("changes", &self.changes)
            .field("consequences", &self.consequences)
            .field("checksum_change", &self.checksum_change)
            .finish_non_exhaustive()
    }
}
impl EditPlan {
    pub fn changes(&self) -> &[Difference] {
        &self.changes
    }
    pub fn consequences(&self) -> &[Consequence] {
        &self.consequences
    }
    pub fn checksum_change(&self) -> Option<(u16, u16)> {
        self.checksum_change
    }
    pub fn apply(&self, source: &SettingsFile) -> Result<SettingsFile, String> {
        if source != &self.original {
            return Err("edit plan source bytes changed".into());
        }
        Ok(self.candidate.clone())
    }
}
