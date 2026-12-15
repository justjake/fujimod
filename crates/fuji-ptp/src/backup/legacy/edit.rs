//! Offline editing only. No camera transport or restore permission is involved.
use super::{Difference, Inspector, Layout, SettingsFile, decode};
use crate::recipe::{Recipe, Setting, Value};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotEdit {
    pub slot: u8,
    pub setting: Setting,
    pub value: Value,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEdit {
    pub slot: u8,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Consequence {
    /// Stored color bytes are unchanged unless explicitly edited; the final
    /// film determines whether they are active.
    FilmChanged { slot: u8 },
    /// This map does not describe per-mode shifts. Their bytes are preserved,
    /// but selecting a different WB may select different stored shifts.
    WhiteBalanceChanged { slot: u8 },
}
/// An immutable review tied to exact source bytes. Debug omits source/candidate
/// bytes and body identity. Applying returns a new in-memory SettingsFile only.
#[derive(Clone)]
pub struct EditPlan {
    original: SettingsFile,
    candidate: SettingsFile,
    changes: Vec<Difference>,
    checksum_change: Option<(u16, u16)>,
    consequences: Vec<Consequence>,
}
impl std::fmt::Debug for EditPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditPlan")
            .field("changes", &self.changes)
            .field("checksum_change", &self.checksum_change)
            .field("consequences", &self.consequences)
            .finish_non_exhaustive()
    }
}
impl EditPlan {
    pub fn changes(&self) -> &[Difference] {
        &self.changes
    }
    pub fn checksum_change(&self) -> Option<(u16, u16)> {
        self.checksum_change
    }
    pub fn consequences(&self) -> &[Consequence] {
        &self.consequences
    }
    /// Explicitly materialize the reviewed result. An unrelated or stale source
    /// is rejected even if its model, size, identity and checksum still match.
    pub fn apply(&self, source: &SettingsFile) -> Result<SettingsFile, String> {
        if source != &self.original {
            return Err("edit plan source bytes changed".into());
        }
        Ok(self.candidate.clone())
    }
}
impl Inspector<'_> {
    /// A recipe's name is descriptive metadata; use NameEdit to rename a slot.
    pub fn plan_recipe(&self, slot: u8, recipe: &Recipe) -> Result<EditPlan, String> {
        self.anchor(slot)?;
        let edits: Vec<_> = recipe
            .settings
            .iter()
            .map(|(setting, value)| SlotEdit {
                slot,
                setting: *setting,
                value: value.clone(),
            })
            .collect();
        self.plan_edits(&edits)
    }
    pub fn plan_edits(&self, edits: &[SlotEdit]) -> Result<EditPlan, String> {
        self.plan_with_names(edits, &[])
    }
    pub fn plan_with_names(
        &self,
        edits: &[SlotEdit],
        names: &[NameEdit],
    ) -> Result<EditPlan, String> {
        if self.checksum().is_some_and(|c| !c.matches) {
            return Err("X-T3 source checksum does not match published layout".into());
        }
        let mut bytes = self.file.bytes().to_vec();
        let mut seen = BTreeSet::new();
        let mut consequences = vec![];
        for edit in edits {
            if !seen.insert((edit.slot, edit.setting)) {
                return Err("duplicate slot setting edit".into());
            }
            let position = self
                .positions(edit.slot)?
                .into_iter()
                .find(|(s, _)| *s == edit.setting)
                .map(|(_, at)| at)
                .ok_or("setting has no documented native mapping")?;
            let old = bytes[position];
            if decode(self.layout, edit.setting, old).is_none()
                && !(edit.setting == Setting::Grain && old <= 2)
            {
                return Err(format!(
                    "cannot replace unknown original {:?} in C{}",
                    edit.setting, edit.slot
                ));
            }
            // Invert only exact semantic values; never round, clamp or fit a
            // formula across the non-linear color codes.
            let raw = (0..=u8::MAX)
                .find(|raw| decode(self.layout, edit.setting, *raw).as_ref() == Some(&edit.value))
                .ok_or_else(|| format!("unsupported native value for {:?}", edit.setting))?;
            bytes[position] = raw;
            if old != raw {
                match edit.setting {
                    Setting::FilmSimulation => {
                        consequences.push(Consequence::FilmChanged { slot: edit.slot })
                    }
                    Setting::WhiteBalance => {
                        consequences.push(Consequence::WhiteBalanceChanged { slot: edit.slot })
                    }
                    _ => {}
                }
            }
        }
        // Dependencies are checked only after the whole proposed group exists.
        // A known exact no-op remains valid even on an inactive stored field.
        for edit in edits {
            let fields = self.positions(edit.slot)?;
            let at = |setting| fields.iter().find(|(s, _)| *s == setting).unwrap().1;
            if bytes[at(edit.setting)] == self.file.bytes()[at(edit.setting)] {
                continue;
            }
            if edit.setting == Setting::Kelvin && bytes[at(Setting::WhiteBalance)] != 8 {
                return Err("Kelvin edit requires final white balance KELVIN".into());
            }
            if edit.setting == Setting::Color {
                let film = bytes[at(Setting::FilmSimulation)];
                if decode(self.layout, Setting::FilmSimulation, film).is_none()
                    || matches!(film,5|7..=10|14..=17)
                {
                    return Err("Color edit requires a known final color film".into());
                }
            }
        }
        let mut named = BTreeSet::new();
        for edit in names {
            let anchor = self.anchor(edit.slot)?;
            if self.layout != Layout::XT3 {
                return Err("X100F has no documented slot name field".into());
            }
            if !named.insert(edit.slot) {
                return Err("duplicate slot name edit".into());
            }
            if edit.name.len() > 15 || !edit.name.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
                return Err("X-T3 name must be at most 15 printable ASCII bytes".into());
            }
            let old = self.slot(edit.slot)?.name.unwrap();
            if old == edit.name {
                continue;
            }
            let start = anchor + 67;
            let clear = (old.len().max(edit.name.len()) + 1).min(16);
            bytes[start..start + clear].fill(0);
            bytes[start..start + edit.name.len()].copy_from_slice(edit.name.as_bytes());
        }
        let checksum_change =
            self.checksum().map(|old| {
                let value = self.file.bytes().iter().zip(&bytes).fold(
                    old.stored,
                    |sum, (before, after)| {
                        sum.wrapping_sub(u16::from(*before))
                            .wrapping_add(u16::from(*after))
                    },
                );
                bytes[176..178].copy_from_slice(&value.to_le_bytes());
                (old.stored, value)
            });
        let candidate = SettingsFile::parse(bytes)?;
        let reader = Inspector::new(&candidate)?;
        if reader.checksum().is_some_and(|c| !c.matches) {
            return Err("edited checksum verification failed".into());
        }
        let changes = self.diff(&reader)?;
        Ok(EditPlan {
            original: self.file.clone(),
            candidate,
            changes,
            checksum_change,
            consequences,
        })
    }
}
