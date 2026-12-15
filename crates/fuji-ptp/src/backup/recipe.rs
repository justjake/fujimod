//! Portable recipe edits restricted to verified X100VI native byte mappings.
use super::{FileChange, FileEdit, FileField, SettingsFile, slot_anchor};
use crate::recipe::{Recipe, Setting, Value};

/// Existing selectors that must remain true for requested fields to be active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeDependency {
    DynamicRangePriorityOff,
    ColorFilm { film: String },
}
/// Offline review bound to exact original bytes. Debug excludes body identity.
#[derive(Clone)]
pub struct RecipePlan {
    original: SettingsFile,
    firmware: String,
    edits: Vec<FileEdit>,
    changes: Vec<FileChange>,
    dependencies: Vec<RecipeDependency>,
}
impl std::fmt::Debug for RecipePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecipePlan")
            .field("edits", &self.edits)
            .field("changes", &self.changes)
            .field("dependencies", &self.dependencies)
            .finish_non_exhaustive()
    }
}
impl RecipePlan {
    pub fn edits(&self) -> &[FileEdit] {
        &self.edits
    }
    pub fn changes(&self) -> &[FileChange] {
        &self.changes
    }
    pub fn dependencies(&self) -> &[RecipeDependency] {
        &self.dependencies
    }
    /// Explicitly produce a new in-memory file. No I/O or restore authorization.
    pub fn apply(&self, original: &SettingsFile) -> Result<SettingsFile, String> {
        if original != &self.original {
            return Err("recipe plan source bytes changed".into());
        }
        original.edit(&self.firmware, &self.edits)
    }
}
impl SettingsFile {
    /// Plan only edit-safe mappings; readable-but-unqualified fields are errors.
    /// Recipe names are metadata and do not rename native slots.
    pub fn plan_recipe(
        &self,
        firmware: &str,
        slot: u8,
        recipe: &Recipe,
    ) -> Result<RecipePlan, String> {
        self.qualify(firmware)?;
        let anchor = slot_anchor(slot)?;
        let look = self.inspect_look(firmware, slot)?;
        let mut edits = Vec::new();
        let mut dependencies = Vec::new();
        for (&setting, value) in &recipe.settings {
            use Setting::*;
            let fail = || format!("{setting:?}: unsupported native recipe edit {value:?}");
            let mapped: Vec<(FileField, u8)> = match (setting, value) {
                (Sharpness, Value::Integer(v)) if (-4..=4).contains(v) => {
                    vec![(FileField::Sharpness, (4 - v) as u8)]
                }
                (Highlight | Shadow, Value::HalfSteps(v)) if (-4..=8).contains(v) => {
                    if self.bytes[anchor + 0x76] != 4 {
                        return Err(format!("{setting:?}: requires known D-Range Priority OFF"));
                    }
                    if !dependencies.contains(&RecipeDependency::DynamicRangePriorityOff) {
                        dependencies.push(RecipeDependency::DynamicRangePriorityOff);
                    }
                    vec![(
                        if setting == Highlight {
                            FileField::Highlight
                        } else {
                            FileField::Shadow
                        },
                        (v + 4) as u8,
                    )]
                }
                (ColorChrome | ColorChromeBlue, Value::Choice(v)) => {
                    let film = match look.recipe.settings.get(&FilmSimulation) {
                        Some(Value::Choice(film)) if !film.starts_with("ACROS") => film.clone(),
                        _ => {
                            return Err(format!("{setting:?}: requires a known active color film"));
                        }
                    };
                    let dependency = RecipeDependency::ColorFilm { film };
                    if !dependencies.contains(&dependency) {
                        dependencies.push(dependency);
                    }
                    let raw = match v.as_str() {
                        "OFF" => 0,
                        "WEAK" => 1,
                        "STRONG" => 2,
                        _ => return Err(fail()),
                    };
                    vec![(
                        if setting == ColorChrome {
                            FileField::ColorChrome
                        } else {
                            FileField::ColorChromeBlue
                        },
                        raw,
                    )]
                }
                (SmoothSkin, Value::Choice(v)) => vec![(
                    FileField::SmoothSkin,
                    match v.as_str() {
                        "OFF" => 0,
                        "WEAK" => 1,
                        _ => return Err(fail()),
                    },
                )],
                (ColorSpace, Value::Choice(v)) => vec![(
                    FileField::ColorSpace,
                    match v.as_str() {
                        "SRGB" => 0,
                        "ADOBE_RGB" => 1,
                        _ => return Err(fail()),
                    },
                )],
                (Grain, Value::Choice(v)) => match v.as_str() {
                    "OFF" => vec![(FileField::GrainStrength, 2)],
                    "WEAK SMALL" => vec![(FileField::GrainStrength, 1), (FileField::GrainSize, 0)],
                    "WEAK LARGE" => vec![(FileField::GrainStrength, 1), (FileField::GrainSize, 1)],
                    "STRONG SMALL" => {
                        vec![(FileField::GrainStrength, 0), (FileField::GrainSize, 0)]
                    }
                    "STRONG LARGE" => {
                        vec![(FileField::GrainStrength, 0), (FileField::GrainSize, 1)]
                    }
                    _ => return Err(fail()),
                },
                _ => return Err(fail()),
            };
            if !look.recipe.settings.contains_key(&setting) {
                return Err(format!(
                    "{setting:?}: original value is unknown or inactive"
                ));
            }
            for (field, raw) in mapped {
                let before = self.inspect_field(firmware, slot, field)?;
                if !before.editable {
                    return Err(format!("{setting:?}: original mapped byte is unknown"));
                }
                if before.raw != raw {
                    edits.push(FileEdit { slot, field, raw });
                }
            }
        }
        let changes = self.plan_edit(firmware, &edits)?;
        Ok(RecipePlan {
            original: self.clone(),
            firmware: firmware.into(),
            edits,
            changes,
            dependencies,
        })
    }
}
