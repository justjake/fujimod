//! Offline diagnostics around the strict planner. Never authorizes a write.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewIssue {
    IdentityMismatch,
    MissingSerialIdentity,
    UnqualifiedBody,
    MissingQualification,
    InvalidTarget,
    InvalidWriteOrder,
    FilmMustBeFirst,
    UnsupportedSetting {
        setting: Setting,
    },
    UnwritableSetting {
        setting: Setting,
    },
    UnavailableTarget {
        setting: Setting,
    },
    UnsupportedValue {
        setting: Setting,
        requested: Value,
        allowed: Vec<Value>,
    },
    MissingRecovery {
        setting: Setting,
    },
    InvalidEncoding {
        setting: Setting,
    },
    OpaqueRecovery {
        setting: Setting,
    },
    MissingRequirement {
        setting: Setting,
        dependency: Setting,
        actual: Option<Value>,
        allowed: Vec<Value>,
    },
    /// The exact planner failure remains available even if a future planner
    /// check has not yet acquired a more detailed diagnostic above.
    PlanRejected {
        reason: String,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedChange {
    pub setting: Setting,
    pub before: Option<Value>,
    pub after: Value,
    pub bytes: Vec<u8>,
    /// Added by film-switch preservation, not explicitly requested.
    pub implicit: bool,
    /// Written even though the semantic value already matched.
    pub reapplied: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omission {
    pub setting: Setting,
    pub known_value: Option<Value>,
    pub reapplied: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyConsequence {
    pub setting: Setting,
    pub dependency: Setting,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub allowed: Vec<Value>,
    /// None means the dependency is unknown, not proven inactive.
    pub was_satisfied: Option<bool>,
    pub will_be_satisfied: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    /// Exactly `plan(caps, before, desired).is_ok()`; not write authorization.
    pub can_plan: bool,
    pub issues: Vec<ReviewIssue>,
    /// Complete, ordered plan only; empty when the full plan fails.
    pub planned_changes: Vec<PlannedChange>,
    /// Snapshot fields omitted from the request, including unknown remembered values.
    pub omissions: Vec<Omission>,
    pub consequences: Vec<DependencyConsequence>,
}
impl Review {
    /// Offline compatibility only: no live identity/mode/stale-state verification
    /// or user write approval has occurred.
    pub fn is_compatible(&self) -> bool {
        self.can_plan && self.issues.is_empty()
    }
}

pub fn review(caps: &Capabilities, before: &Snapshot, desired: &Recipe) -> Review {
    use ReviewIssue::*;
    let original_plan = plan(caps, before, desired);
    let previous = before.recipe(caps).settings;
    let mut resulting = previous.clone();
    resulting.extend(desired.settings.clone());
    let film_changes = desired
        .settings
        .get(&Setting::FilmSimulation)
        .is_some_and(|v| previous.get(&Setting::FilmSimulation) != Some(v));
    let mut effective = desired.settings.clone();
    let mut issues = Vec::new();
    if caps.identity != before.identity {
        issues.push(IdentityMismatch);
    }
    if caps.identity.serial.is_empty() {
        issues.push(MissingSerialIdentity);
    }
    if Capabilities::documented(caps.identity.clone()).is_err() || caps.identity.model == "GFX100RF"
    {
        issues.push(UnqualifiedBody);
    }
    if caps.qualification.trim().is_empty() {
        issues.push(MissingQualification);
    }
    if match before.target {
        Target::Slot(n) => n == 0 || n > caps.slots || caps.selector.is_none(),
        Target::Live => caps.properties.values().all(|p| p.live_code.is_none()),
    } {
        issues.push(InvalidTarget);
    }
    let unique: BTreeSet<_> = caps.write_order.iter().copied().collect();
    if unique.len() != caps.write_order.len() {
        issues.push(InvalidWriteOrder);
    }
    if film_changes && caps.write_order.first() != Some(&Setting::FilmSimulation) {
        issues.push(FilmMustBeFirst);
    }
    // Collect every expansion/recovery error, rather than stopping at the first
    // opaque field as effective_recipe must do for execution.
    if film_changes {
        for setting in before.values.keys().filter(|s| unique.contains(s)) {
            let Some(property) = caps.properties.get(setting) else {
                issues.push(UnsupportedSetting { setting: *setting });
                continue;
            };
            if applies(property, &previous) && !previous.contains_key(setting) {
                issues.push(OpaqueRecovery { setting: *setting });
            }
            if applies(property, &resulting) && !effective.contains_key(setting) {
                if let Some(value) = previous.get(setting) {
                    effective.insert(*setting, value.clone());
                } else {
                    issues.push(OpaqueRecovery { setting: *setting });
                }
            }
        }
    }
    for (setting, value) in &effective {
        if !unique.contains(setting) {
            issues.push(UnwritableSetting { setting: *setting });
        }
        let Some(property) = caps.properties.get(setting) else {
            issues.push(UnsupportedSetting { setting: *setting });
            continue;
        };
        if code(property, before.target).is_err() {
            issues.push(UnavailableTarget { setting: *setting });
        }
        let raw = property.values.get(value);
        if raw.is_none() {
            issues.push(UnsupportedValue {
                setting: *setting,
                requested: value.clone(),
                allowed: property.values.keys().cloned().collect(),
            });
        }
        if let Some(old) = before.values.get(setting) {
            if let Some(raw) = raw {
                match encoded(*setting, value, raw, old.len()) {
                    Err(_) => issues.push(InvalidEncoding { setting: *setting }),
                    Ok(raw) if (raw != *old || film_changes) && !previous.contains_key(setting) => {
                        issues.push(OpaqueRecovery { setting: *setting })
                    }
                    _ => {}
                }
            }
        } else {
            issues.push(MissingRecovery { setting: *setting });
        }
        for (dependency, allowed) in &property.requires {
            let actual = resulting.get(dependency);
            if !actual.is_some_and(|v| allowed.contains(v)) {
                issues.push(MissingRequirement {
                    setting: *setting,
                    dependency: *dependency,
                    actual: actual.cloned(),
                    allowed: allowed.iter().cloned().collect(),
                });
            }
        }
    }
    let mut consequences = Vec::new();
    for (setting, property) in &caps.properties {
        for (dependency, allowed) in &property.requires {
            let old = previous.get(dependency);
            let new = resulting.get(dependency);
            if old != new {
                consequences.push(DependencyConsequence {
                    setting: *setting,
                    dependency: *dependency,
                    before: old.cloned(),
                    after: new.cloned(),
                    allowed: allowed.iter().cloned().collect(),
                    was_satisfied: old.map(|v| allowed.contains(v)),
                    will_be_satisfied: new.map(|v| allowed.contains(v)),
                });
            }
        }
    }
    let can_plan = original_plan.is_ok();
    let planned_changes = match original_plan {
        Ok(writes) => writes
            .into_iter()
            .map(|(setting, bytes)| {
                let after = effective[&setting].clone();
                PlannedChange {
                    setting,
                    before: previous.get(&setting).cloned(),
                    reapplied: previous.get(&setting) == Some(&after),
                    after,
                    bytes,
                    implicit: !desired.settings.contains_key(&setting),
                }
            })
            .collect(),
        Err(reason) => {
            issues.push(PlanRejected { reason });
            Vec::new()
        }
    };
    let omissions = before
        .values
        .keys()
        .filter(|s| !desired.settings.contains_key(s))
        .map(|setting| Omission {
            setting: *setting,
            known_value: previous.get(setting).cloned(),
            reapplied: planned_changes.iter().any(|p| p.setting == *setting),
        })
        .collect();
    // Multiple checks can discover the same opaque recovery problem.
    let mut deduplicated = Vec::new();
    for issue in issues {
        if !deduplicated.contains(&issue) {
            deduplicated.push(issue);
        }
    }
    Review {
        can_plan,
        issues: deduplicated,
        planned_changes,
        omissions,
        consequences,
    }
}
