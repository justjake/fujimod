//! X-T50 bank profile. Protocol facts: zgrimz/fujifilm-ptp-reference,
//! d78c79b7558169bace8cace483daf6975eb148aa, docs/03-encodings.md and
//! docs/04-custom-slots.md (CC BY 4.0). See ../../XT50.md for scope.
use super::Capabilities;
use crate::recipe::{Setting, Value};

/// Refine the common bank map, without granting write authorization.
pub(super) fn configure(caps: &mut Capabilities) -> Result<(), String> {
    if caps.identity.model != "X-T50" || !matches!(caps.identity.firmware.as_str(), "1.31" | "1.32")
    {
        return Err("X-T50 profile requires firmware 1.31 or 1.32".into());
    }
    use Setting::*;
    caps.slots = 7;
    caps.selector = Some(0xd18c);
    caps.required_usb_mode = 6;
    caps.qualification.clear();
    // The captured optional live mirror is not a verified standalone live edit.
    for property in caps.properties.values_mut() {
        property.live_code = None;
    }
    // Check the required common map before refining it.
    for setting in [
        DynamicRange,
        WhiteBalance,
        ImageSize,
        ColorSpace,
        ColorChrome,
        ColorChromeBlue,
    ] {
        if !caps.properties.contains_key(&setting) {
            return Err(format!("missing common X-T50 property {setting:?}"));
        }
    }
    let choice = |name: &str| Value::Choice(name.into());
    caps.properties
        .get_mut(&DynamicRange)
        .unwrap()
        .values
        .insert(choice("AUTO"), 0xffffu16.to_le_bytes().to_vec());
    let wb = &mut caps.properties.get_mut(&WhiteBalance).unwrap().values;
    for (name, raw) in [
        ("AUTO WHITE PRIORITY", 0x8020u16),
        ("AUTO AMBIENCE PRIORITY", 0x8021),
        ("CUSTOM 1", 0x8008),
        ("CUSTOM 2", 0x8009),
        ("CUSTOM 3", 0x800a),
    ] {
        wb.insert(choice(name), raw.to_le_bytes().to_vec());
    }
    let sizes = &mut caps.properties.get_mut(&ImageSize).unwrap().values;
    for (name, raw) in [
        ("S 4:3", 10u16),
        ("S 5:4", 12),
        ("L 4:3", 14),
        ("L 5:4", 16),
        ("M 4:3", 18),
        ("M 5:4", 20),
    ] {
        sizes.insert(choice(name), raw.to_le_bytes().to_vec());
    }
    caps.properties
        .get_mut(&ColorSpace)
        .unwrap()
        .values
        .insert(choice("ADOBE RGB"), 2u16.to_le_bytes().to_vec());
    // Controlled ACROS writes accepted both chrome controls. Only Color was
    // refused; do not inherit another writer's broader monochrome exclusion.
    for setting in [ColorChrome, ColorChromeBlue] {
        caps.properties.get_mut(&setting).unwrap().requires.clear();
    }
    // Keep all 23 readable properties. Fields with unobservable bank-state
    // gates or recovery that the generic planner cannot express stay read-only.
    caps.write_order = if caps.identity.firmware == "1.32" {
        vec![
            FilmSimulation,
            ImageQuality,
            Grain,
            MonochromeWarmCool,
            MonochromeMagentaGreen,
            ColorChrome,
            ColorChromeBlue,
            SmoothSkin,
            WhiteBalanceRed,
            WhiteBalanceBlue,
            Highlight,
            Shadow,
            Color,
            Sharpness,
            NoiseReduction,
        ]
    } else {
        // 1.31's public save is one state with an optional live mirror, not a
        // qualification of the later measured state gates and value domains.
        Vec::new()
    };
    Ok(())
}
