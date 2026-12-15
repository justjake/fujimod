//! Capability-driven live and custom-slot settings, with explicit write authorization.
mod bank_read;
mod owner_reports;
mod review;
mod xs20;
pub use bank_read::{BankRead, read_advertised_slot};
mod xt50;
pub use review::{DependencyConsequence, Omission, PlannedChange, Review, ReviewIssue, review};

use crate::recipe::{Recipe, Setting, Value};
use fujimod_ptp::{self as ptp, DeviceInfo, Session, Transport};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub model: String,
    pub firmware: String,
    pub serial: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Live,
    Slot(u8),
}
#[derive(Debug, Clone)]
pub struct Property {
    pub slot_code: Option<u16>,
    pub live_code: Option<u16>,
    /// Exact allowed semantic-to-wire encodings for this body and firmware.
    pub values: BTreeMap<Value, Vec<u8>>,
    /// Prerequisites, checked against the resulting recipe before any write.
    pub requires: BTreeMap<Setting, BTreeSet<Value>>,
}
#[derive(Debug, Clone)]
pub struct Capabilities {
    pub identity: Identity,
    pub slots: u8,
    pub selector: Option<u16>,
    pub required_usb_mode: u64,
    pub properties: BTreeMap<Setting, Property>,
    /// Dependency order, including every writable setting exactly once.
    pub write_order: Vec<Setting>,
    /// Caller-provided qualification reference; empty means read-only.
    pub qualification: String,
}
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub identity: Identity,
    pub target: Target,
    pub values: BTreeMap<Setting, Vec<u8>>,
}
/// Construct only after the caller has persisted its recovery snapshot and approved the diff.
#[derive(Debug)]
pub struct WritePermit {
    identity: Identity,
}
impl WritePermit {
    pub fn approve(identity: Identity) -> Self {
        Self { identity }
    }
}
#[derive(Debug)]
pub struct ApplyFailure {
    /// A recipe/name write was attempted, even if recovery later succeeded.
    /// False means callers must not restore over a rejected/stale destination.
    pub mutation_attempted: bool,
    pub cause: String,
    pub rollback_errors: Vec<String>,
}
impl std::fmt::Display for ApplyFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}; rollback errors: {:?}",
            self.cause, self.rollback_errors
        )
    }
}
impl std::error::Error for ApplyFailure {}

pub(crate) async fn get<T: Transport>(s: &mut Session<T>, code: u16) -> Result<Vec<u8>, String> {
    s.call(ptp::GET_DEVICE_PROP_VALUE, &[code.into()], None)
        .await
        .map(|r| r.data)
        .map_err(|e| e.to_string())
}
pub(crate) async fn put<T: Transport>(
    s: &mut Session<T>,
    code: u16,
    bytes: &[u8],
) -> Result<(), String> {
    s.call(ptp::SET_DEVICE_PROP_VALUE, &[code.into()], Some(bytes))
        .await
        .map_err(|e| e.to_string())?;
    if get(s, code).await? != bytes {
        return Err(format!("property {code:#06x} read-back mismatch"));
    }
    Ok(())
}
pub(crate) async fn check<T: Transport>(
    s: &mut Session<T>,
    identity: &Identity,
    mode: u64,
) -> Result<(), String> {
    let reply = s
        .call(ptp::GET_DEVICE_INFO, &[], None)
        .await
        .map_err(|e| e.to_string())?;
    let info = DeviceInfo::parse(&reply.data).map_err(|e| e.to_string())?;
    if info.manufacturer != "FUJIFILM"
        || info.model != identity.model
        || info.device_version != identity.firmware
        || info.serial_number != identity.serial
    {
        return Err("camera identity differs from qualification/snapshot".into());
    }
    let bytes = get(s, 0xd16e).await?;
    if !matches!(bytes.len(), 1 | 2 | 4 | 8)
        || bytes
            .iter()
            .rev()
            .fold(0u64, |v, b| (v << 8) | u64::from(*b))
            != mode
    {
        return Err("camera USB mode differs from qualification".into());
    }
    Ok(())
}
fn code(p: &Property, target: Target) -> Result<u16, String> {
    match target {
        Target::Live => p.live_code,
        Target::Slot(_) => p.slot_code,
    }
    .ok_or("setting is unavailable for this target".into())
}
async fn select<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    target: Target,
) -> Result<(), String> {
    if let Target::Slot(slot) = target {
        if slot == 0 || slot > caps.slots {
            return Err("slot outside capability range".into());
        }
        let selector = caps.selector.ok_or("slot selection unavailable")?;
        let old = get(s, selector).await?;
        if !matches!(old.len(), 1 | 2 | 4) {
            return Err("unsupported selector width".into());
        }
        put(s, selector, &u32::from(slot).to_le_bytes()[..old.len()]).await?;
    }
    Ok(())
}
pub async fn read<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    target: Target,
) -> Result<Snapshot, String> {
    if target == Target::Live && caps.properties.values().all(|p| p.live_code.is_none()) {
        return Err("live settings are not qualified for this body".into());
    }
    let mode = if target == Target::Live && caps.identity.model == "GFX100RF" {
        5
    } else {
        caps.required_usb_mode
    };
    check(s, &caps.identity, mode).await?;
    select(s, caps, target).await?;
    let mut values = BTreeMap::new();
    for (setting, property) in &caps.properties {
        if let Ok(code) = code(property, target) {
            values.insert(*setting, get(s, code).await?);
        }
    }
    Ok(Snapshot {
        identity: caps.identity.clone(),
        target,
        values,
    })
}
/// The two camera-reported profile keys are observations, not write authorization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityKeys {
    pub primary: String,
    pub secondary: String,
}
/// Read the documented X-H2 key pair without changing slot selection.
/// A matching key does not qualify another firmware or supply property mappings.
pub async fn discover_capability_keys<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
) -> Result<CapabilityKeys, String> {
    if caps.identity.model != "X-H2" || caps.identity.firmware != "5.20" {
        return Err("capability key discovery is documented only for X-H2 5.20".into());
    }
    check(s, &caps.identity, caps.required_usb_mode).await?;
    let primary = get(s, 0xd186).await?;
    let secondary = get(s, 0xd187).await?;
    Ok(CapabilityKeys {
        primary: ptp::Reader::new(&primary)
            .string()
            .map_err(|e| e.to_string())?,
        secondary: ptp::Reader::new(&secondary)
            .string()
            .map_err(|e| e.to_string())?,
    })
}

impl Snapshot {
    pub fn recipe(&self, caps: &Capabilities) -> Recipe {
        let settings = self
            .values
            .iter()
            .filter_map(|(key, raw)| {
                if *key == Setting::Grain
                    && caps
                        .properties
                        .get(key)
                        .is_some_and(|p| !p.values.is_empty())
                    && matches!(raw.as_slice(), [6, 0] | [7, 0])
                {
                    return Some((*key, Value::Choice("OFF".into())));
                }
                caps.properties
                    .get(key)?
                    .values
                    .iter()
                    .find(|(value, bytes)| {
                        encoded(*key, value, bytes, raw.len()).is_ok_and(|bytes| bytes == *raw)
                    })
                    .map(|(value, _)| (*key, value.clone()))
            })
            .collect();
        Recipe {
            name: String::new(),
            settings,
        }
    }
}
fn applies(property: &Property, values: &BTreeMap<Setting, Value>) -> bool {
    property.requires.iter().all(|(dependency, allowed)| {
        values
            .get(dependency)
            .is_some_and(|value| allowed.contains(value))
    })
}
/// Expand a film change to preserve every known, active writable look field.
/// Film selection can reset tone/color even when the desired value matched the
/// old value. Reapplying dependent values must therefore not be optimized away.
fn effective_recipe(
    caps: &Capabilities,
    before: &Snapshot,
    desired: &Recipe,
) -> Result<(Recipe, bool), String> {
    let previous = before.recipe(caps);
    let film_changes = desired
        .settings
        .get(&Setting::FilmSimulation)
        .is_some_and(|film| previous.settings.get(&Setting::FilmSimulation) != Some(film));
    let mut result = desired.clone();
    if film_changes {
        let mut final_values = previous.settings.clone();
        final_values.extend(desired.settings.clone());
        for setting in before.values.keys() {
            if *setting == Setting::FilmSimulation || !caps.write_order.contains(setting) {
                continue;
            }
            let property = caps
                .properties
                .get(setting)
                .ok_or("unknown snapshot property")?;
            if !applies(property, &final_values) {
                continue;
            }
            if !result.settings.contains_key(setting) {
                result.settings.insert(
                    *setting,
                    previous
                        .settings
                        .get(setting)
                        .ok_or("film change cannot preserve an opaque active setting")?
                        .clone(),
                );
            }
        }
    }
    Ok((result, film_changes))
}
/// Plan all writes before touching the device. Film changes include dependent
/// values even when their bytes matched before the film switch.
pub fn plan(
    caps: &Capabilities,
    before: &Snapshot,
    desired: &Recipe,
) -> Result<Vec<(Setting, Vec<u8>)>, String> {
    plan_inner(caps, before, desired, true)
}
fn plan_inner(
    caps: &Capabilities,
    before: &Snapshot,
    desired: &Recipe,
    require_recoverable: bool,
) -> Result<Vec<(Setting, Vec<u8>)>, String> {
    if caps.identity != before.identity {
        return Err("snapshot identity mismatch".into());
    }
    let previous = before.recipe(caps).settings;
    let (effective, film_changes) = effective_recipe(caps, before, desired)?;
    if require_recoverable && film_changes {
        for setting in before.values.keys() {
            if caps.write_order.contains(setting)
                && applies(
                    caps.properties
                        .get(setting)
                        .ok_or("unknown snapshot property")?,
                    &previous,
                )
                && !previous.contains_key(setting)
            {
                return Err(format!(
                    "film change cannot recover opaque active {setting:?}"
                ));
            }
        }
    }
    let unique: BTreeSet<_> = caps.write_order.iter().copied().collect();
    if unique.len() != caps.write_order.len()
        || !effective.settings.keys().all(|s| unique.contains(s))
    {
        return Err("invalid capability write order".into());
    }
    if film_changes && caps.write_order.first() != Some(&Setting::FilmSimulation) {
        return Err("film must precede settings it can reset".into());
    }
    let mut resulting = before.recipe(caps).settings;
    resulting.extend(effective.settings.clone());
    let mut writes = Vec::new();
    for setting in &caps.write_order {
        let Some(value) = effective.settings.get(setting) else {
            continue;
        };
        let property = caps.properties.get(setting).ok_or("unsupported setting")?;
        code(property, before.target)?;
        let raw = property
            .values
            .get(value)
            .ok_or("unsupported setting value")?;
        let old = before.values.get(setting).ok_or("missing recovery value")?;
        let raw = encoded(*setting, value, raw, old.len())?;
        if !applies(property, &resulting) {
            return Err(format!("unsatisfied prerequisite for {setting:?}"));
        }
        if *old != raw || film_changes {
            if require_recoverable && !previous.contains_key(setting) {
                return Err(format!("cannot recover opaque original {setting:?}"));
            }
            writes.push((*setting, raw));
        }
    }
    Ok(writes)
}
fn expected(caps: &Capabilities, before: &Snapshot, desired: &Recipe) -> Result<Snapshot, String> {
    let (effective, _) = effective_recipe(caps, before, desired)?;
    let mut values = before.values.clone();
    for (setting, value) in effective.settings {
        let property = caps.properties.get(&setting).ok_or("unsupported setting")?;
        let raw = property
            .values
            .get(&value)
            .ok_or("unsupported setting value")?;
        values.insert(
            setting,
            encoded(
                setting,
                &value,
                raw,
                before
                    .values
                    .get(&setting)
                    .ok_or("missing recovery value")?
                    .len(),
            )?,
        );
    }
    Ok(Snapshot {
        identity: before.identity.clone(),
        target: before.target,
        values,
    })
}
fn verify(caps: &Capabilities, want: &Snapshot, actual: &Snapshot) -> Result<(), String> {
    let semantic = want.recipe(caps).settings;
    let actual_semantic = actual.recipe(caps).settings;
    for (setting, bytes) in &want.values {
        let property = caps
            .properties
            .get(setting)
            .ok_or("unknown expected setting")?;
        // Unknown dependencies do not prove a field inactive: preserve/check its
        // bytes unless a known gate positively makes it inapplicable.
        if property.requires.iter().any(|(dependency, allowed)| {
            semantic
                .get(dependency)
                .is_some_and(|value| !allowed.contains(value))
        }) {
            continue;
        }
        let same = if *setting == Setting::Grain {
            semantic.get(setting) == actual_semantic.get(setting) && semantic.contains_key(setting)
        } else {
            actual.values.get(setting) == Some(bytes)
        };
        if !same {
            return Err(format!("final verification mismatch for {setting:?}"));
        }
    }
    Ok(())
}
async fn execute<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    target: Target,
    writes: &[(Setting, Vec<u8>)],
    grain: Option<u8>,
) -> Result<(), String> {
    for (setting, bytes) in writes {
        put_setting(
            s,
            *setting,
            code(&caps.properties[setting], target)?,
            bytes,
            grain,
        )
        .await?;
    }
    Ok(())
}
// In these measured bank profiles OFF retains the last grain size. Sending
// the saved 6/7 directly is refused. See XT50.md and BANK_REPORTS.md.
fn remembered_grain(caps: &Capabilities, source: &Snapshot) -> Option<u8> {
    if !matches!(source.target, Target::Slot(_))
        || !matches!(
            (
                caps.identity.model.as_str(),
                caps.identity.firmware.as_str()
            ),
            ("X-T50", "1.32") | ("X-M5", "1.30") | ("GFX100S", "2.13")
        )
    {
        return None;
    }
    match source.values.get(&Setting::Grain)?.as_slice() {
        [size @ (6 | 7), 0] => Some(*size),
        _ => None,
    }
}

async fn recover_snapshot<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    before: &Snapshot,
) -> Vec<String> {
    let current = match read(s, caps, before.target).await {
        Ok(snapshot) => snapshot,
        Err(error) => return vec![error],
    };
    let mut errors = Vec::new();
    let mut desired = before.recipe(caps);
    let all = desired.settings.clone();
    // Unknown unrelated values are never written. Known values can still be
    // recovered, and final verification checks opaque active bytes unchanged.
    desired.settings.retain(|setting, _| {
        caps.write_order.contains(setting) && applies(&caps.properties[setting], &all)
    });
    match plan_inner(caps, &current, &desired, false) {
        Ok(writes) => {
            for (setting, bytes) in writes {
                match code(&caps.properties[&setting], before.target) {
                    Ok(code) => {
                        if let Err(error) =
                            put_setting(s, setting, code, &bytes, remembered_grain(caps, before))
                                .await
                        {
                            errors.push(error);
                        }
                    }
                    Err(error) => errors.push(error),
                }
            }
        }
        Err(error) => errors.push(error),
    }
    match read(s, caps, before.target).await {
        Ok(actual) => {
            if remembered_grain(caps, before).is_some()
                && remembered_grain(caps, before) != remembered_grain(caps, &actual)
            {
                errors.push("recovery changed remembered grain size".into());
            }
            if let Err(error) = verify(caps, before, &actual) {
                errors.push(format!("recovery {error}"));
            }
        }
        Err(error) => errors.push(format!("recovery verification: {error}")),
    }
    errors
}
/// Rechecks before writes and verifies the complete resulting active state.
/// Recovery uses forward dependency order, then verifies the recovered state.
pub async fn apply<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    before: &Snapshot,
    desired: &Recipe,
    permit: &WritePermit,
) -> Result<(), ApplyFailure> {
    apply_recipe(s, caps, before, desired, permit, None).await
}

async fn apply_recipe<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    before: &Snapshot,
    desired: &Recipe,
    permit: &WritePermit,
    grain: Option<u8>,
) -> Result<(), ApplyFailure> {
    let failure = |cause| ApplyFailure {
        mutation_attempted: false,
        cause,
        rollback_errors: Vec::new(),
    };
    write_authorized(caps, permit).map_err(failure)?;
    if permit.identity != before.identity {
        return Err(failure(
            "write not authorized for this qualification".into(),
        ));
    }
    let writes = plan(caps, before, desired).map_err(failure)?;
    let want = expected(caps, before, desired).map_err(failure)?;
    let current = read(s, caps, before.target).await.map_err(failure)?;
    if current.values != before.values {
        return Err(failure("settings changed since snapshot".into()));
    }
    if writes.is_empty() {
        return Ok(());
    }
    let result = async {
        execute(s, caps, before.target, &writes, grain).await?;
        let actual = read(s, caps, before.target).await?;
        verify(caps, &want, &actual)
    }
    .await;
    if let Err(cause) = result {
        return Err(ApplyFailure {
            mutation_attempted: true,
            cause,
            rollback_errors: recover_snapshot(s, caps, before).await,
        });
    }
    Ok(())
}

fn documented_requirements(setting: Setting) -> BTreeMap<Setting, BTreeSet<Value>> {
    use Setting::*;
    let choice = |name: &str| Value::Choice(name.into());
    let mut requires = BTreeMap::new();
    if matches!(setting, DynamicRange | Highlight | Shadow) {
        requires.insert(DynamicRangePriority, BTreeSet::from([choice("OFF")]));
    }
    if setting == Kelvin {
        requires.insert(WhiteBalance, BTreeSet::from([choice("KELVIN")]));
    }
    if matches!(setting, Color | ColorChrome | ColorChromeBlue) {
        requires.insert(
            FilmSimulation,
            [
                "PROVIA",
                "Velvia",
                "Astia",
                "PRO Neg. Hi",
                "PRO Neg. Std",
                "Classic Chrome",
                "ETERNA",
                "Classic Neg.",
                "ETERNA Bleach Bypass",
                "Nostalgic Neg.",
                "REALA ACE",
            ]
            .into_iter()
            .map(choice)
            .collect(),
        );
    }
    if matches!(setting, MonochromeWarmCool | MonochromeMagentaGreen) {
        requires.insert(
            FilmSimulation,
            [
                "Monochrome",
                "Monochrome+Ye",
                "Monochrome+R",
                "Monochrome+G",
                "ACROS",
                "ACROS+Ye",
                "ACROS+R",
                "ACROS+G",
            ]
            .into_iter()
            .map(choice)
            .collect(),
        );
    }
    requires
}

/// Return controls gated off by another field present in a recorded look.
/// Absent prerequisites remain undecided. The target review still uses the
/// actual camera's capability map and snapshot, including custom requirements.
pub fn inactive_look_fields(look: &Recipe) -> Vec<Setting> {
    look.settings
        .keys()
        .copied()
        .filter(|&setting| {
            documented_requirements(setting)
                .iter()
                .any(|(key, allowed)| {
                    look.settings
                        .get(key)
                        .is_some_and(|value| !allowed.contains(value))
                })
        })
        .collect()
}

// Shared identifiers only. A body profile determines which bank and live
// properties exist and which value encodings it can interpret.
const SETTING_CODES: &[(Setting, u16, crate::controls::Control)] = {
    use crate::controls::Control;
    use Setting::*;
    &[
        (FilmSimulation, 0xd192, Control::FilmSimulation),
        (DynamicRangePriority, 0xd191, Control::WideDynamicRange),
        (WhiteBalance, 0xd199, Control::WhiteBalance),
        (Kelvin, 0xd19c, Control::ColorTemperature),
        (DynamicRange, 0xd190, Control::DynamicRange),
        (Highlight, 0xd19d, Control::HighlightTone),
        (Shadow, 0xd19e, Control::ShadowTone),
        (Color, 0xd19f, Control::ColorMode),
        (Sharpness, 0xd1a0, Control::Sharpness),
        (Clarity, 0xd1a2, Control::Clarity),
        (WhiteBalanceRed, 0xd19a, Control::WhiteBalanceTune1),
        (WhiteBalanceBlue, 0xd19b, Control::WhiteBalanceTune2),
        (Grain, 0xd195, Control::GrainEffect),
        (ColorChrome, 0xd196, Control::ColorChrome),
        (ColorChromeBlue, 0xd197, Control::ColorChromeBlue),
        (NoiseReduction, 0xd1a1, Control::NoiseReduction),
        (MonochromeWarmCool, 0xd193, Control::MonochromeWarmCool),
        (
            MonochromeMagentaGreen,
            0xd194,
            Control::MonochromeMagentaGreen,
        ),
        (ImageSize, 0xd18e, Control::FujiImageSize),
        (ImageQuality, 0xd18f, Control::ImageQuality),
        (SmoothSkin, 0xd198, Control::SmoothSkin),
        (
            LensModulationOptimizer,
            0xd1a3,
            Control::LensModulationOptimizer,
        ),
        (ColorSpace, 0xd1a4, Control::ColorSpace),
    ]
};

impl Capabilities {
    /// Public protocol profile, initially read-only. This is a documented wire map,
    /// not a claim that this SDK has been tested on a camera. Qualification is
    /// supplied explicitly by the application before authorizing writes.
    pub fn documented(identity: Identity) -> Result<Self, String> {
        if !matches!(
            (identity.model.as_str(), identity.firmware.as_str()),
            ("X100VI", "1.31" | "1.32")
                | ("X-T5", "4.00" | "4.20")
                | ("X-H2", "5.20")
                | ("X-E5", "1.12")
                | ("X-T50", "1.31" | "1.32")
                | ("X-M5", "1.30")
                | ("GFX100S", "2.13")
                | ("X-T30 II", "2.04")
                | ("GFX100RF", _)
        ) {
            return Err("no documented settings profile for this model/firmware".into());
        }
        use Setting::*;
        let mut properties = BTreeMap::new();
        let choice = |name: &str| Value::Choice(name.into());
        for &(setting, slot_code, live_code) in SETTING_CODES {
            let mut values: BTreeMap<Value, Vec<u8>> = BTreeMap::new();
            let mut insert = |value, raw: i16| {
                values.insert(value, raw.to_le_bytes().to_vec());
            };
            match setting {
                FilmSimulation => {
                    for (i, name) in [
                        "PROVIA",
                        "Velvia",
                        "Astia",
                        "PRO Neg. Hi",
                        "PRO Neg. Std",
                        "Monochrome",
                        "Monochrome+Ye",
                        "Monochrome+R",
                        "Monochrome+G",
                        "Sepia",
                        "Classic Chrome",
                        "ACROS",
                        "ACROS+Ye",
                        "ACROS+R",
                        "ACROS+G",
                        "ETERNA",
                        "Classic Neg.",
                        "ETERNA Bleach Bypass",
                        "Nostalgic Neg.",
                        "REALA ACE",
                    ]
                    .iter()
                    .enumerate()
                    {
                        insert(choice(name), i as i16 + 1);
                    }
                }
                DynamicRangePriority => {
                    for (name, raw) in [
                        ("OFF", 0),
                        ("WEAK", 1),
                        ("STRONG", 2),
                        ("AUTO", 0x8000u16 as i16),
                    ] {
                        insert(choice(name), raw);
                    }
                }
                WhiteBalance => {
                    for (name, raw) in [
                        ("AUTO", 2u16),
                        ("DAYLIGHT", 4),
                        ("KELVIN", 0x8007),
                        ("SHADE", 0x8006),
                        ("FLUORESCENT_1", 0x8001),
                        ("FLUORESCENT_2", 0x8002),
                        ("FLUORESCENT_3", 0x8003),
                        ("INCANDESCENT", 6),
                        ("UNDERWATER", 8),
                    ] {
                        insert(choice(name), raw as i16);
                    }
                }
                Kelvin => {
                    for kelvin in (2500..=10000).step_by(10) {
                        insert(Value::Integer(kelvin), kelvin as i16);
                    }
                }
                DynamicRange => {
                    for value in [100, 200, 400] {
                        insert(Value::Integer(value), value as i16);
                    }
                }
                Highlight | Shadow => {
                    for half in -4..=8 {
                        insert(Value::HalfSteps(half), half * 5);
                    }
                }
                Color | Sharpness | Clarity => {
                    let limit = if setting == Clarity { 5 } else { 4 };
                    for value in -limit..=limit {
                        insert(Value::Integer(value), (value * 10) as i16);
                    }
                }
                WhiteBalanceRed | WhiteBalanceBlue => {
                    for value in -9..=9 {
                        insert(Value::Integer(value), value as i16);
                    }
                }
                ColorChrome | ColorChromeBlue | SmoothSkin => {
                    for (name, raw) in [("OFF", 1), ("WEAK", 2), ("STRONG", 3)] {
                        insert(choice(name), raw);
                    }
                }
                Grain => {
                    for (name, raw) in [
                        ("OFF", 1),
                        ("WEAK SMALL", 2),
                        ("STRONG SMALL", 3),
                        ("WEAK LARGE", 4),
                        ("STRONG LARGE", 5),
                    ] {
                        insert(choice(name), raw);
                    }
                }
                NoiseReduction => {
                    for (value, raw) in (-4..=4).zip([
                        0x8000u16, 0x7000, 0x4000, 0x3000, 0x2000, 0x1000, 0, 0x6000, 0x5000,
                    ]) {
                        insert(Value::Integer(value), raw as i16);
                    }
                }
                MonochromeWarmCool | MonochromeMagentaGreen => {
                    for value in -18..=18 {
                        insert(Value::Integer(value), (value * 10) as i16);
                    }
                }
                ImageSize => {
                    for (label, raw) in [
                        ("L 3:2", 7),
                        ("L 16:9", 8),
                        ("L 1:1", 9),
                        ("M 3:2", 4),
                        ("M 16:9", 5),
                        ("M 1:1", 6),
                        ("S 3:2", 1),
                        ("S 16:9", 2),
                        ("S 1:1", 3),
                    ] {
                        insert(choice(label), raw);
                    }
                }
                ImageQuality => {
                    for (label, raw) in [
                        ("FINE", 2),
                        ("NORMAL", 3),
                        ("FINE+RAW", 4),
                        ("NORMAL+RAW", 5),
                        ("RAW", 1),
                    ] {
                        insert(choice(label), raw);
                    }
                }
                LensModulationOptimizer => {
                    insert(choice("ON"), 1);
                    insert(choice("OFF"), 2);
                }
                ColorSpace => {
                    insert(choice("SRGB"), 1);
                }
            }
            let requires = documented_requirements(setting);
            properties.insert(
                setting,
                Property {
                    slot_code: Some(slot_code),
                    live_code: Some(live_code as u16),
                    values,
                    requires,
                },
            );
        }
        let mut write_order: Vec<_> = SETTING_CODES
            .iter()
            .map(|&(setting, _, _)| setting)
            .collect();
        if identity.model == "X-E5" {
            // FujiKit (MIT), becd89398116602c0a6151a02d1cdb528f758c91:
            // docs/COMPATIBILITY.md, SlotWrite/USBQualification.swift testLook /
            // coverageLooks, SlotEncoder.swift and FujiCodes.swift. Only the
            // reported 1.12 qualification values, not the X100VI numeric ranges.
            write_order = vec![
                FilmSimulation,
                DynamicRangePriority,
                DynamicRange,
                Grain,
                ColorChrome,
                ColorChromeBlue,
                SmoothSkin,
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
            ];
            properties.retain(|setting, _| write_order.contains(setting));
            for property in properties.values_mut() {
                property.live_code = None;
            }
            let wb = &mut properties.get_mut(&WhiteBalance).unwrap().values;
            // The nine exercised Recipe.WhiteBalance cases include Ambience,
            // not Underwater (which exists only in the upstream raw code table).
            wb.remove(&choice("UNDERWATER"));
            wb.insert(
                choice("AUTO AMBIENCE PRIORITY"),
                0x8021u16.to_le_bytes().to_vec(),
            );
            for (setting, value) in [
                (DynamicRangePriority, choice("OFF")),
                (DynamicRange, Value::Integer(100)),
                (SmoothSkin, choice("OFF")),
                (Kelvin, Value::Integer(5600)),
                (WhiteBalanceRed, Value::Integer(2)),
                (WhiteBalanceBlue, Value::Integer(-3)),
                (Highlight, Value::HalfSteps(-1)),
                (Shadow, Value::HalfSteps(2)),
                (Color, Value::Integer(1)),
                (Sharpness, Value::Integer(-1)),
                (NoiseReduction, Value::Integer(-2)),
                (Clarity, Value::Integer(0)),
            ] {
                properties
                    .get_mut(&setting)
                    .unwrap()
                    .values
                    .retain(|key, _| key == &value);
            }
            // FujiKit excludes WB shifts as well as color/chrome under every
            // monochrome film (including Sepia). Do not widen that tested path.
            let color_requires = documented_requirements(Color);
            for setting in [WhiteBalanceRed, WhiteBalanceBlue] {
                properties.get_mut(&setting).unwrap().requires = color_requires.clone();
            }
        }
        if identity.model == "X-T30 II" {
            write_order.retain(|setting| {
                matches!(
                    setting,
                    FilmSimulation
                        | DynamicRange
                        | Grain
                        | ColorChrome
                        | ColorChromeBlue
                        | WhiteBalance
                        | WhiteBalanceRed
                        | WhiteBalanceBlue
                        | Kelvin
                        | Highlight
                        | Shadow
                        | Color
                        | Sharpness
                        | NoiseReduction
                        | Clarity
                )
            });
            for property in properties.values_mut() {
                property.live_code = None;
            }
            properties
                .get_mut(&FilmSimulation)
                .unwrap()
                .values
                .retain(|_, raw| {
                    matches!(
                        raw.as_slice(),
                        [1, 0] | [2, 0] | [11, 0] | [17, 0] | [18, 0]
                    )
                });
            properties
                .get_mut(&DynamicRange)
                .unwrap()
                .values
                .insert(choice("AUTO"), 65535u16.to_le_bytes().to_vec());
        }
        if matches!(identity.model.as_str(), "X-H2" | "X-T30 II" | "GFX100RF") {
            let wb = &mut properties.get_mut(&WhiteBalance).unwrap().values;
            wb.insert(
                choice("AUTO WHITE PRIORITY"),
                0x8020u16.to_le_bytes().to_vec(),
            );
            wb.insert(
                choice("AUTO AMBIENCE PRIORITY"),
                0x8021u16.to_le_bytes().to_vec(),
            );
            if identity.model == "X-H2" {
                for (name, code) in [
                    ("CUSTOM 1", 0x8008u16),
                    ("CUSTOM 2", 0x8009),
                    ("CUSTOM 3", 0x800a),
                ] {
                    wb.insert(choice(name), code.to_le_bytes().to_vec());
                }
            }
        }
        if identity.model == "GFX100RF" {
            // Measurements omit firmware identity and conflict with X-series film codes.
            // Keep this a read-only measurement map, with no inherited write capability.
            write_order.clear();
            let films = &mut properties.get_mut(&FilmSimulation).unwrap().values;
            for (name, code) in [
                ("Monochrome", 4u16),
                ("Sepia", 5),
                ("PRO Neg. Hi", 6),
                ("PRO Neg. Std", 7),
                ("Monochrome+Ye", 8),
                ("Monochrome+R", 9),
                ("Monochrome+G", 10),
            ] {
                films.insert(choice(name), code.to_le_bytes().to_vec());
            }
            for setting in [ImageSize, ImageQuality, LensModulationOptimizer, ColorSpace] {
                properties.remove(&setting);
            }
            for setting in [MonochromeWarmCool, MonochromeMagentaGreen] {
                properties
                    .get_mut(&setting)
                    .unwrap()
                    .values
                    .remove(&Value::Integer(0));
            }
            properties.remove(&Clarity); // JPEG/HEIF gate has no undisputed slot selector.
        }
        let mut caps = Self {
            identity,
            slots: 7,
            selector: Some(0xd18c),
            required_usb_mode: 6,
            properties,
            write_order,
            qualification: String::new(),
        };
        match caps.identity.model.as_str() {
            "X-T50" => xt50::configure(&mut caps)?,
            "X-M5" | "GFX100S" => owner_reports::configure(&mut caps)?,
            _ => {}
        }
        Ok(caps)
    }
}

/// Numeric wire widths are learned from the camera; preserve signed extension.
pub(crate) fn encoded(
    setting: Setting,
    value: &Value,
    raw: &[u8],
    width: usize,
) -> Result<Vec<u8>, String> {
    if raw.len() == width {
        return Ok(raw.to_vec());
    }
    if !matches!(raw.len(), 1 | 2 | 4 | 8) || !matches!(width, 1 | 2 | 4 | 8) {
        return Err("unsupported wire width".into());
    }
    let negative = setting != Setting::NoiseReduction
        && (matches!(value,Value::Integer(v) if *v < 0)
            || matches!(value,Value::HalfSteps(v) if *v < 0));
    let fill = if negative { 0xff } else { 0 };
    if width < raw.len() && raw[width..].iter().any(|b| *b != fill) {
        return Err("value does not fit camera wire width".into());
    }
    let mut output = raw[..raw.len().min(width)].to_vec();
    output.resize(width, fill);
    Ok(output)
}

#[derive(Debug, Clone)]
pub struct SavedSlot {
    pub snapshot: Snapshot,
    pub name: String,
}
impl SavedSlot {
    /// Export only active semantic values. Keep inactive remembered values
    /// and their original bytes in the recovery archive.
    pub fn portable_recipe(&self, caps: &Capabilities) -> Result<Recipe, String> {
        if self.snapshot.identity != caps.identity
            || !matches!(self.snapshot.target, Target::Slot(n) if n > 0 && n <= caps.slots)
            || self
                .snapshot
                .values
                .keys()
                .any(|key| !caps.properties.contains_key(key))
        {
            return Err("slot does not match the supplied capability map".into());
        }
        let mut recipe = active_recipe(self, caps)?;
        recipe.name.clone_from(&self.name);
        Ok(recipe)
    }
}
pub async fn read_slot<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    slot: u8,
) -> Result<SavedSlot, String> {
    let snapshot = read(s, caps, Target::Slot(slot)).await?;
    let raw = get(s, 0xd18d).await?;
    let name = ptp::Reader::new(&raw).string().map_err(|e| e.to_string())?;
    Ok(SavedSlot { snapshot, name })
}
pub(crate) fn write_authorized(caps: &Capabilities, permit: &WritePermit) -> Result<(), String> {
    if Capabilities::documented(caps.identity.clone())?
        .write_order
        .is_empty()
    {
        return Err(format!(
            "{} {} read-only profile",
            caps.identity.model, caps.identity.firmware
        ));
    }
    if caps.qualification.trim().is_empty()
        || permit.identity != caps.identity
        || caps.identity.serial.is_empty()
    {
        return Err("write needs a qualified documented body and nonempty serial identity".into());
    }
    Ok(())
}
pub async fn rename_slot<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    before: &SavedSlot,
    name: &str,
    permit: &WritePermit,
) -> Result<(), ApplyFailure> {
    let fail = |cause| ApplyFailure {
        mutation_attempted: false,
        cause,
        rollback_errors: Vec::new(),
    };
    write_authorized(caps, permit).map_err(fail)?;
    if [name, before.name.as_str()]
        .iter()
        .any(|value| value.len() > 14 || !value.bytes().all(|b| (0x20..=0x7e).contains(&b)))
    {
        return Err(fail(
            "new and recovery names must be at most 14 printable ASCII characters".into(),
        ));
    }
    let Target::Slot(slot) = before.snapshot.target else {
        return Err(fail("rename requires a slot".into()));
    };
    let now = read_slot(s, caps, slot).await.map_err(fail)?;
    if now.name != before.name
        || now.snapshot.values != before.snapshot.values
        || now.snapshot.identity != before.snapshot.identity
    {
        return Err(fail("slot changed since snapshot".into()));
    }
    let mut bytes = Vec::new();
    ptp::write_string(&mut bytes, name);
    if let Err(cause) = put(s, 0xd18d, &bytes).await {
        let mut original = Vec::new();
        ptp::write_string(&mut original, &before.name);
        let rollback_errors = put(s, 0xd18d, &original).await.err().into_iter().collect();
        return Err(ApplyFailure {
            mutation_attempted: true,
            cause,
            rollback_errors,
        });
    }
    Ok(())
}
pub(crate) fn active_recipe(slot: &SavedSlot, caps: &Capabilities) -> Result<Recipe, String> {
    let mut recipe = slot.snapshot.recipe(caps);
    for setting in slot.snapshot.values.keys() {
        if !recipe.settings.contains_key(setting)
            && !caps.properties.get(setting).is_some_and(|p| {
                p.requires.iter().any(|(dependency, allowed)| {
                    recipe
                        .settings
                        .get(dependency)
                        .is_some_and(|v| !allowed.contains(v))
                })
            })
        {
            return Err("slot contains unknown active encodings".into());
        }
    }
    let all = recipe.settings.clone();
    recipe.settings.retain(|setting, _| {
        caps.properties[setting]
            .requires
            .iter()
            .all(|(dependency, allowed)| {
                all.get(dependency)
                    .is_some_and(|value| allowed.contains(value))
            })
    });
    Ok(recipe)
}
async fn transfer_slot<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    source: &SavedSlot,
    destination: &SavedSlot,
    permit: &WritePermit,
) -> Result<(), ApplyFailure> {
    let fail = |cause| ApplyFailure {
        mutation_attempted: false,
        cause,
        rollback_errors: Vec::new(),
    };
    let Target::Slot(slot) = destination.snapshot.target else {
        return Err(fail("destination is not a slot".into()));
    };
    let mut desired = active_recipe(source, caps).map_err(fail)?;
    let current = destination.snapshot.recipe(caps);
    // Unchanged read-only fields need no write; film-dependent values are expanded
    // again by plan, including values that appeared unchanged before the switch.
    desired
        .settings
        .retain(|setting, value| current.settings.get(setting) != Some(value));
    let changed = !plan(caps, &destination.snapshot, &desired)
        .map_err(fail)?
        .is_empty();
    let want = expected(caps, &destination.snapshot, &desired).map_err(fail)?;
    apply_recipe(
        s,
        caps,
        &destination.snapshot,
        &desired,
        permit,
        remembered_grain(caps, &source.snapshot),
    )
    .await?;
    let after = |cause| ApplyFailure {
        mutation_attempted: changed,
        cause,
        rollback_errors: Vec::new(),
    };
    let now = read_slot(s, caps, slot).await.map_err(after)?;
    verify(caps, &want, &now.snapshot).map_err(after)?;
    if now.name != destination.name {
        return Err(after("slot name changed before rename".into()));
    }
    if now.name == source.name {
        return Ok(());
    }
    rename_slot(s, caps, &now, &source.name, permit)
        .await
        .map_err(|mut error| {
            error.mutation_attempted |= changed;
            error
        })
}
/// Copies the source's active recipe and name. Inapplicable remembered controls
/// remain at their destination values; they are not part of the active look.
pub async fn copy_slot<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    source: &SavedSlot,
    destination: &SavedSlot,
    permit: &WritePermit,
) -> Result<(), ApplyFailure> {
    let fail = |cause| ApplyFailure {
        mutation_attempted: false,
        cause,
        rollback_errors: Vec::new(),
    };
    write_authorized(caps, permit).map_err(fail)?;
    if source.snapshot.identity != caps.identity || destination.snapshot.identity != caps.identity {
        return Err(fail("slot identity mismatch".into()));
    }
    active_recipe(source, caps).map_err(fail)?;
    active_recipe(destination, caps).map_err(fail)?;
    for slot in [source, destination] {
        if source.name != destination.name
            && (slot.name.len() > 14 || !slot.name.bytes().all(|b| (0x20..=0x7e).contains(&b)))
        {
            return Err(fail(
                "copy/swap rename requires names within the qualified 14-character ASCII limit"
                    .into(),
            ));
        }
    }
    let Target::Slot(target) = destination.snapshot.target else {
        return Err(fail("copy destination is not a slot".into()));
    };
    let current = read_slot(s, caps, target).await.map_err(fail)?;
    if current.name != destination.name || current.snapshot.values != destination.snapshot.values {
        return Err(fail("destination changed since snapshot".into()));
    }

    if let Err(mut error) = transfer_slot(s, caps, source, destination, permit).await {
        if !error.mutation_attempted {
            return Err(error);
        }
        if let Target::Slot(slot) = destination.snapshot.target {
            match read_slot(s, caps, slot).await {
                Ok(current) => {
                    if let Err(rollback) =
                        transfer_slot(s, caps, destination, &current, permit).await
                    {
                        error.rollback_errors.push(rollback.to_string());
                    }
                }
                Err(e) => error.rollback_errors.push(e),
            }
        }
        return Err(error);
    }
    Ok(())
}
pub async fn swap_slots<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    a: &SavedSlot,
    b: &SavedSlot,
    permit: &WritePermit,
) -> Result<(), ApplyFailure> {
    if a.snapshot.target == b.snapshot.target {
        return Err(ApplyFailure {
            mutation_attempted: false,
            cause: "swap requires two distinct slots".into(),
            rollback_errors: Vec::new(),
        });
    }
    copy_slot(s, caps, a, b, permit).await?;
    if let Err(mut error) = copy_slot(s, caps, b, a, permit).await {
        if let Target::Slot(slot) = b.snapshot.target {
            match read_slot(s, caps, slot).await {
                Ok(current) => {
                    if let Err(rollback) = transfer_slot(s, caps, b, &current, permit).await {
                        error.rollback_errors.push(rollback.to_string());
                    }
                }
                Err(e) => error.rollback_errors.push(e),
            }
        }
        error.mutation_attempted = true; // The first slot copy succeeded.
        return Err(error);
    }
    Ok(())
}

async fn put_setting<T: Transport>(
    s: &mut Session<T>,
    setting: Setting,
    code: u16,
    bytes: &[u8],
    grain: Option<u8>,
) -> Result<(), String> {
    if setting != Setting::Grain || !matches!(bytes, [1, 0] | [6, 0] | [7, 0]) {
        return put(s, code, bytes).await;
    }
    // Even a refused seed may have changed the property. Always attempt to
    // return to OFF after a camera-level refusal or a readback mismatch.
    let seed_result = if let Some(size) = grain {
        let seed = if size == 6 { 2 } else { 5 };
        put(s, code, &[seed, 0]).await
    } else {
        Ok(())
    };
    s.call(ptp::SET_DEVICE_PROP_VALUE, &[code.into()], Some(&[1, 0]))
        .await
        .map_err(|e| e.to_string())?;
    let readback = get(s, code).await?;
    seed_result?;
    if let Some(size) = grain {
        if readback != [size, 0] {
            return Err("grain OFF remembered size mismatch".into());
        }
    } else if !matches!(readback.as_slice(), [1, 0] | [6, 0] | [7, 0]) {
        return Err("grain OFF readback mismatch".into());
    }
    Ok(())
}
