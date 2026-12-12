//! Capability-driven live and custom-slot settings, with explicit write authorization.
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
impl Snapshot {
    pub fn recipe(&self, caps: &Capabilities) -> Recipe {
        let settings = self
            .values
            .iter()
            .filter_map(|(key, raw)| {
                if *key == Setting::Grain && matches!(raw.as_slice(), [6, 0] | [7, 0]) {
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
        let raw = encoded(*setting, value, raw, old.len())?;
        for (dependency, allowed) in &property.requires {
            if !resulting
                .get(dependency)
                .is_some_and(|v| allowed.contains(v))
            {
                return Err(format!("unsatisfied prerequisite for {setting:?}"));
            }
        }
        if *old != raw {
            writes.push((*setting, raw));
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
    write_authorized(caps, permit).map_err(failure)?;
    if permit.identity != before.identity {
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
        if let Err(cause) = put_setting(s, setting, code, &bytes).await {
            let mut rollback_errors = Vec::new();
            for (setting, code) in attempted.iter().rev() {
                if let Err(error) = put_setting(s, *setting, *code, &before.values[setting]).await {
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
            ("X100VI", "1.31" | "1.32")
                | ("X-T5", "4.00" | "4.20")
                | ("X-H2", "5.20")
                | ("X-T30 II", "2.04")
                | ("GFX100RF", _)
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
            (MonochromeWarmCool, 0xd193, 0xd104),
            (MonochromeMagentaGreen, 0xd194, 0xd031),
            (ImageSize, 0xd18e, 0xd1a5),
            (ImageQuality, 0xd18f, 0xd018),
            (SmoothSkin, 0xd198, 0xd189),
            (LensModulationOptimizer, 0xd1a3, 0xd34d),
            (ColorSpace, 0xd1a4, 0xd00a),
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
        let mut write_order: Vec<_> = codes.into_iter().map(|(setting, _, _)| setting).collect();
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
        Ok(Self {
            identity,
            slots: 7,
            selector: Some(0xd18c),
            required_usb_mode: 6,
            properties,
            write_order,
            qualification: String::new(),
        })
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
    Capabilities::documented(caps.identity.clone())?;
    if caps.identity.model == "GFX100RF" {
        return Err(
            "GFX100RF measurements lack exact firmware qualification; read-only profile".into(),
        );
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
        cause,
        rollback_errors: Vec::new(),
    };
    write_authorized(caps, permit).map_err(fail)?;
    if name.len() > 14 || !name.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err(fail(
            "slot names must be at most 14 printable ASCII characters".into(),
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
            cause,
            rollback_errors,
        });
    }
    Ok(())
}
pub(crate) fn active_recipe(slot: &SavedSlot, caps: &Capabilities) -> Result<Recipe, String> {
    let mut recipe = slot.snapshot.recipe(caps);
    if recipe.settings.len() != slot.snapshot.values.len() {
        return Err("slot contains unknown encodings".into());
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
    let mut desired = active_recipe(source, caps).map_err(|cause| ApplyFailure {
        cause,
        rollback_errors: Vec::new(),
    })?;
    let current = destination.snapshot.recipe(caps);
    desired
        .settings
        .retain(|setting, value| current.settings.get(setting) != Some(value));
    apply(s, caps, &destination.snapshot, &desired, permit).await?;
    let Target::Slot(slot) = destination.snapshot.target else {
        return Err(ApplyFailure {
            cause: "destination is not a slot".into(),
            rollback_errors: Vec::new(),
        });
    };
    let now = read_slot(s, caps, slot)
        .await
        .map_err(|cause| ApplyFailure {
            cause,
            rollback_errors: Vec::new(),
        })?;
    if now.name == source.name {
        return Ok(());
    }
    rename_slot(s, caps, &now, &source.name, permit).await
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
        if slot.name.len() > 14 || !slot.name.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            return Err(fail(
                "copy/swap requires names within the qualified 14-character ASCII limit".into(),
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
        return Err(error);
    }
    Ok(())
}

async fn put_setting<T: Transport>(
    s: &mut Session<T>,
    setting: Setting,
    code: u16,
    bytes: &[u8],
) -> Result<(), String> {
    if setting != Setting::Grain || !matches!(bytes, [1, 0] | [6, 0] | [7, 0]) {
        return put(s, code, bytes).await;
    }
    s.call(ptp::SET_DEVICE_PROP_VALUE, &[code.into()], Some(&[1, 0]))
        .await
        .map_err(|e| e.to_string())?;
    let readback = get(s, code).await?;
    if !matches!(readback.as_slice(), [1, 0] | [6, 0] | [7, 0]) {
        return Err("grain OFF readback mismatch".into());
    }
    Ok(())
}
