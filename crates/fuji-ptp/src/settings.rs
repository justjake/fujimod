//! Capability-driven live and custom-slot settings, with explicit write authorization.
use crate::recipe::{Recipe, Setting, Value};
use fujimod_ptp::{self as ptp, DeviceInfo, Session, Transport};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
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
    check(s, &caps.identity, caps.required_usb_mode).await?;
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
impl Snapshot {
    pub fn recipe(&self, caps: &Capabilities) -> Recipe {
        let settings = self
            .values
            .iter()
            .filter_map(|(key, raw)| {
                caps.properties
                    .get(key)?
                    .values
                    .iter()
                    .find(|(_, bytes)| *bytes == raw)
                    .map(|(value, _)| (*key, value.clone()))
            })
            .collect();
        Recipe {
            name: String::new(),
            settings,
        }
    }
}
/// Plan all writes before touching the device. Unknown values and unsatisfied gates fail closed.
pub fn plan(
    caps: &Capabilities,
    before: &Snapshot,
    desired: &Recipe,
) -> Result<Vec<(Setting, Vec<u8>)>, String> {
    if caps.identity != before.identity {
        return Err("snapshot identity mismatch".into());
    }
    let unique: BTreeSet<_> = caps.write_order.iter().copied().collect();
    if unique.len() != caps.write_order.len()
        || !desired.settings.keys().all(|s| unique.contains(s))
    {
        return Err("invalid capability write order".into());
    }
    let mut resulting = before.recipe(caps).settings;
    resulting.extend(desired.settings.clone());
    let mut writes = Vec::new();
    for setting in &caps.write_order {
        let Some(value) = desired.settings.get(setting) else {
            continue;
        };
        let property = caps.properties.get(setting).ok_or("unsupported setting")?;
        code(property, before.target)?;
        let raw = property
            .values
            .get(value)
            .ok_or("unsupported setting value")?;
        let old = before.values.get(setting).ok_or("missing recovery value")?;
        if raw.len() != old.len() {
            return Err("wire width differs from snapshot".into());
        }
        for (dependency, allowed) in &property.requires {
            if !resulting
                .get(dependency)
                .is_some_and(|v| allowed.contains(v))
            {
                return Err(format!("unsatisfied prerequisite for {setting:?}"));
            }
        }
        if old != raw {
            writes.push((*setting, raw.clone()));
        }
    }
    Ok(writes)
}
/// Rechecks the snapshot before writes. On any failure, attempts recovery and reports every recovery failure.
pub async fn apply<T: Transport>(
    s: &mut Session<T>,
    caps: &Capabilities,
    before: &Snapshot,
    desired: &Recipe,
    permit: &WritePermit,
) -> Result<(), ApplyFailure> {
    let failure = |cause| ApplyFailure {
        cause,
        rollback_errors: Vec::new(),
    };
    if caps.qualification.trim().is_empty() || permit.identity != before.identity {
        return Err(failure(
            "write not authorized for this qualification".into(),
        ));
    }
    let writes = plan(caps, before, desired).map_err(failure)?;
    let current = read(s, caps, before.target).await.map_err(failure)?;
    if current.values != before.values {
        return Err(failure("settings changed since snapshot".into()));
    }
    let mut attempted = Vec::new();
    for (setting, bytes) in writes {
        let code = code(&caps.properties[&setting], before.target).map_err(failure)?;
        attempted.push((setting, code));
        if let Err(cause) = put(s, code, &bytes).await {
            let mut rollback_errors = Vec::new();
            for (setting, code) in attempted.iter().rev() {
                if let Err(error) = put(s, *code, &before.values[setting]).await {
                    rollback_errors.push(error);
                }
            }
            return Err(ApplyFailure {
                cause,
                rollback_errors,
            });
        }
    }
    Ok(())
}

impl Capabilities {
    /// Public protocol profile, initially read-only. This is a documented wire map,
    /// not a claim that this SDK has been tested on a camera. Qualification is
    /// supplied explicitly by the application before authorizing writes.
    pub fn documented(identity: Identity) -> Result<Self, String> {
        if !matches!(
            (identity.model.as_str(), identity.firmware.as_str()),
            ("X100VI", "1.31" | "1.32") | ("X-T5", "4.00")
        ) {
            return Err("no documented settings profile for this model/firmware".into());
        }
        use Setting::*;
        let codes = [
            (FilmSimulation, 0xd192, 0xd001),
            (DynamicRangePriority, 0xd191, 0xd02e),
            (WhiteBalance, 0xd199, 0x5005),
            (Kelvin, 0xd19c, 0xd017),
            (DynamicRange, 0xd190, 0xd007),
            (Highlight, 0xd19d, 0xd320),
            (Shadow, 0xd19e, 0xd321),
            (Color, 0xd19f, 0xd008),
            (Sharpness, 0xd1a0, 0x5015),
            (Clarity, 0xd1a2, 0xd032),
            (WhiteBalanceRed, 0xd19a, 0xd00b),
            (WhiteBalanceBlue, 0xd19b, 0xd00c),
            (Grain, 0xd195, 0xd023),
            (ColorChrome, 0xd196, 0xd029),
            (ColorChromeBlue, 0xd197, 0xd030),
            (NoiseReduction, 0xd1a1, 0xd01c),
        ];
        let mut properties = BTreeMap::new();
        let choice = |name: &str| Value::Choice(name.into());
        let color_films: BTreeSet<_> = [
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
        .collect();
        for (setting, slot_code, live_code) in codes {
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
                    insert(choice("OFF"), 0);
                }
                WhiteBalance => {
                    for (name, raw) in [("AUTO", 2), ("DAYLIGHT", 4), ("KELVIN", 0x8007u16 as i16)]
                    {
                        insert(choice(name), raw);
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
                ColorChrome | ColorChromeBlue => {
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
                _ => unreachable!(),
            }
            let mut requires = BTreeMap::new();
            if matches!(setting, DynamicRange | Highlight | Shadow) {
                requires.insert(DynamicRangePriority, BTreeSet::from([choice("OFF")]));
            }
            if setting == Kelvin {
                requires.insert(WhiteBalance, BTreeSet::from([choice("KELVIN")]));
            }
            if matches!(setting, Color | ColorChrome | ColorChromeBlue) {
                requires.insert(FilmSimulation, color_films.clone());
            }
            properties.insert(
                setting,
                Property {
                    slot_code: Some(slot_code),
                    live_code: Some(live_code),
                    values,
                    requires,
                },
            );
        }
        Ok(Self {
            identity,
            slots: 7,
            selector: Some(0xd18c),
            required_usb_mode: 6,
            properties,
            write_order: codes.into_iter().map(|(setting, _, _)| setting).collect(),
            qualification: String::new(),
        })
    }
}
