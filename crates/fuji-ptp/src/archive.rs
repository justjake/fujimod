//! Portable semantic backups of every custom slot. Deserialization grants no
//! write permission and never supplies PTP property addresses to an operation.
use crate::{
    recipe::{Change, Setting, Value},
    settings::{
        self, ApplyFailure, Capabilities, Identity, SavedSlot, Snapshot, Target, WritePermit,
    },
};
use fujimod_ptp::{Session, Transport};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    code: u16,
    width: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    name: String,
    values: BTreeMap<Setting, Value>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    version: u16,
    identity: Identity,
    layout: BTreeMap<Setting, Layout>,
    slots: BTreeMap<u8, Slot>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotDiff {
    pub slot: u8,
    pub old_name: String,
    pub new_name: String,
    pub settings: Vec<Change>,
}
impl Archive {
    pub fn identity(&self) -> &Identity {
        &self.identity
    }
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }
    /// Parse and fully validate against the caller's trusted capability map.
    pub fn from_json(text: &str, caps: &Capabilities) -> Result<Self, String> {
        if text.len() > 1024 * 1024 {
            return Err("slot archive exceeds 1 MiB".into());
        }
        let archive: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        archive.validate(caps)?;
        Ok(archive)
    }
    fn validate(&self, caps: &Capabilities) -> Result<(), String> {
        if self.version != 1 || self.identity != caps.identity || self.identity.serial.is_empty() {
            return Err("archive version or exact camera identity mismatch".into());
        }
        if caps.slots == 0
            || caps.slots > 7
            || self.slots.len() != usize::from(caps.slots)
            || (1..=caps.slots).any(|n| !self.slots.contains_key(&n))
        {
            return Err(
                "archive must contain exactly every custom slot C1 through the capability limit"
                    .into(),
            );
        }
        let expected: BTreeMap<_, _> = caps
            .properties
            .iter()
            .filter_map(|(setting, p)| p.slot_code.map(|code| (*setting, code)))
            .collect();
        if expected.len() != self.layout.len() {
            return Err("archive layout differs from target".into());
        }
        for (setting, layout) in &self.layout {
            if expected.get(setting) != Some(&layout.code) || !matches!(layout.width, 1 | 2 | 4 | 8)
            {
                return Err("archive property layout differs from target".into());
            }
        }
        for slot in self.slots.values() {
            if slot.name.len() > 14 || !slot.name.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
                return Err("archive name outside qualified 14-character ASCII limit".into());
            }
            if slot.values.len() != self.layout.len() {
                return Err("archive slot contains missing or opaque fields".into());
            }
            for (setting, value) in &slot.values {
                let property = caps
                    .properties
                    .get(setting)
                    .ok_or("unknown archived setting")?;
                let raw = property
                    .values
                    .get(value)
                    .ok_or("unknown archived setting encoding")?;
                let layout = self
                    .layout
                    .get(setting)
                    .ok_or("unknown archived layout field")?;
                settings::encoded(*setting, value, raw, layout.width)?;
            }
        }
        Ok(())
    }
    fn saved(&self, caps: &Capabilities, number: u8) -> Result<SavedSlot, String> {
        let slot = self.slots.get(&number).ok_or("archive slot missing")?;
        let mut values = BTreeMap::new();
        for (setting, value) in &slot.values {
            let property = &caps.properties[setting];
            values.insert(
                *setting,
                settings::encoded(
                    *setting,
                    value,
                    &property.values[value],
                    self.layout[setting].width,
                )?,
            );
        }
        Ok(SavedSlot {
            snapshot: Snapshot {
                identity: self.identity.clone(),
                target: Target::Slot(number),
                values,
            },
            name: slot.name.clone(),
        })
    }
    /// A pure offline plan. Both archives must contain the identical target layout.
    pub fn diff(&self, current: &Self, caps: &Capabilities) -> Result<Vec<SlotDiff>, String> {
        self.validate(caps)?;
        current.validate(caps)?;
        if self.layout != current.layout {
            return Err("archive wire widths differ from target".into());
        }
        let mut differences = Vec::new();
        for number in 1..=caps.slots {
            let source = self.saved(caps, number)?;
            let destination = current.saved(caps, number)?;
            let mut desired = settings::active_recipe(&source, caps)?;
            let old = destination.snapshot.recipe(caps);
            desired
                .settings
                .retain(|setting, value| old.settings.get(setting) != Some(value));
            settings::plan(caps, &destination.snapshot, &desired)?;
            differences.push(SlotDiff {
                slot: number,
                old_name: destination.name,
                new_name: source.name,
                settings: old.diff(&desired),
            });
        }
        Ok(differences)
    }
}
/// Reads each custom slot once. Unknown encodings and inconsistent layouts are
/// errors; no opaque value can enter a restorable semantic archive.
pub async fn capture<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
) -> Result<Archive, String> {
    if caps.slots == 0 || caps.slots > 7 {
        return Err("unsupported custom slot count".into());
    }
    let mut archive = Archive {
        version: 1,
        identity: caps.identity.clone(),
        layout: BTreeMap::new(),
        slots: BTreeMap::new(),
    };
    for number in 1..=caps.slots {
        let saved = settings::read_slot(s, caps, number).await?;
        let recipe = saved.snapshot.recipe(caps);
        if recipe.settings.len() != saved.snapshot.values.len() {
            return Err(format!("C{number} contains opaque encodings"));
        }
        let layout: BTreeMap<_, _> = saved
            .snapshot
            .values
            .iter()
            .map(|(setting, bytes)| {
                (
                    *setting,
                    Layout {
                        code: caps.properties[setting].slot_code.unwrap(),
                        width: bytes.len(),
                    },
                )
            })
            .collect();
        if number == 1 {
            archive.layout = layout;
        } else if archive.layout != layout {
            return Err("custom slots report different property layouts".into());
        }
        archive.slots.insert(
            number,
            Slot {
                name: saved.name,
                values: recipe.settings,
            },
        );
    }
    archive.validate(caps)?;
    Ok(archive)
}
/// Restore the approved archive against a previously persisted recovery archive.
/// All slots are compared before the first recipe/name write. Each copy verifies
/// its writes. On failure every attempted slot is restored in reverse order.
/// Copy semantics preserve inactive remembered settings at the destination.
pub async fn restore<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    desired: &Archive,
    recovery: &Archive,
    permit: &WritePermit,
) -> Result<Vec<SlotDiff>, ApplyFailure> {
    let fail = |cause| ApplyFailure {
        mutation_attempted: false,
        cause,
        rollback_errors: Vec::new(),
    };
    settings::write_authorized(caps, permit).map_err(fail)?;
    let differences = desired.diff(recovery, caps).map_err(fail)?;
    let current = capture(s, caps).await.map_err(fail)?;
    if current.layout != recovery.layout
        || current.slots.iter().any(|(n, slot)| {
            slot.name != recovery.slots[n].name || slot.values != recovery.slots[n].values
        })
    {
        return Err(fail("camera slots changed since recovery archive".into()));
    }
    let mut attempted = Vec::new();
    for change in &differences {
        if change.settings.is_empty() && change.old_name == change.new_name {
            continue;
        }
        let source = desired.saved(caps, change.slot).map_err(fail)?;
        let attempt = async {
            let destination = settings::read_slot(s, caps, change.slot)
                .await
                .map_err(fail)?;
            let expected = &recovery.slots[&change.slot];
            if destination.name != expected.name
                || destination.snapshot.recipe(caps).settings != expected.values
            {
                return Err(fail("slot changed during archive restore".into()));
            }
            settings::copy_slot(s, caps, &source, &destination, permit).await
        }
        .await;
        if let Err(mut error) = attempt {
            if error.mutation_attempted {
                attempted.push(change.slot);
            }
            error.mutation_attempted |= !attempted.is_empty();
            for number in attempted.into_iter().rev() {
                let original = recovery.saved(caps, number).map_err(fail)?;
                match settings::read_slot(s, caps, number).await {
                    Ok(current) => {
                        if let Err(e) =
                            settings::copy_slot(s, caps, &original, &current, permit).await
                        {
                            error.rollback_errors.push(format!("C{number}: {e}"));
                        }
                    }
                    Err(e) => error.rollback_errors.push(format!("C{number}: {e}")),
                }
            }
            return Err(error);
        }
        attempted.push(change.slot);
    }
    Ok(differences)
}
