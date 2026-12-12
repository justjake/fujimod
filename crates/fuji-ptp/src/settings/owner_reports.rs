//! Conservative bank maps from public owner reports, not a model-wide value sweep.
//! Evidence and scope: ../../BANK_REPORTS.md.
use super::Capabilities;
use crate::recipe::{Setting, Value};

pub(super) fn configure(caps: &mut Capabilities) -> Result<(), String> {
    use Setting::*;
    let gfx = match (
        caps.identity.model.as_str(),
        caps.identity.firmware.as_str(),
    ) {
        ("GFX100S", "2.13") => true,
        ("X-M5", "1.30") => false,
        _ => return Err("no matching owner-report bank profile".into()),
    };
    // These are observed values, not inferred ranges. GFX values combine the
    // published September 2.13 bank passes and accepted writes; exclude the
    // separate 1.32 report. X-M5 values are the menu-confirmed public summary.
    let allowed: &[(Setting, &[u16])] = if gfx {
        &[
            (ImageSize, &[14]),
            (ImageQuality, &[2]),
            (DynamicRange, &[100, 400, 65535]),
            (DynamicRangePriority, &[0, 2, 32768]),
            (FilmSimulation, &[1, 3, 11, 14]),
            (MonochromeWarmCool, &[0, 20]),
            (MonochromeMagentaGreen, &[0, 65526]),
            (Grain, &[1, 2, 3, 4, 5]),
            (ColorChrome, &[1, 2, 3]),
            (ColorChromeBlue, &[1, 2]),
            (SmoothSkin, &[1]),
            (WhiteBalance, &[2, 4, 32770, 32800]),
            (WhiteBalanceRed, &[0, 2, 4, 65534, 65535]),
            (WhiteBalanceBlue, &[0, 2, 65531, 65532, 65534]),
            (Highlight, &[0, 5, 10, 15, 65521]),
            (Shadow, &[0, 5, 65526, 65531]),
            (Color, &[0, 10, 30]),
            (Sharpness, &[0, 10, 30, 65516, 65526]),
            (NoiseReduction, &[8192, 12288, 32768]),
            (Clarity, &[0, 30, 65516]),
            (LensModulationOptimizer, &[1]),
            (ColorSpace, &[1]),
        ]
    } else {
        &[
            (FilmSimulation, &[1, 4, 11, 20]),
            (DynamicRange, &[400, 65535]),
            (DynamicRangePriority, &[0]),
            (Grain, &[1, 2, 3, 4, 5]),
            (ColorChrome, &[1, 2, 3]),
            (ColorChromeBlue, &[1, 2, 3]),
            (WhiteBalance, &[2, 4, 0x8006, 0x8007]),
            (Kelvin, &[5300]),
            (Highlight, &[65531]),
            (Color, &[65526, 20, 30]),
            (Sharpness, &[65516, 0, 10, 30]),
            (NoiseReduction, &[32768, 0]),
            (Clarity, &[65516, 0, 30]),
        ]
    };
    caps.slots = if gfx { 6 } else { 4 };
    caps.selector = Some(0xd18c);
    // All 23 bank properties were readable. Preserve opaque values in snapshots
    // even when the report does not establish a semantic mapping.
    for (setting, property) in &mut caps.properties {
        property.live_code = None;
        if !allowed.iter().any(|(known, _)| known == setting) {
            property.values.clear();
        }
    }
    for &(setting, raw_values) in allowed {
        let p = caps
            .properties
            .get_mut(&setting)
            .ok_or_else(|| format!("missing common property {setting:?}"))?;
        p.live_code = None;
        if setting == DynamicRange {
            p.values
                .insert(Value::Choice("AUTO".into()), vec![255, 255]);
        }
        if gfx && setting == ImageSize {
            p.values.clear();
            p.values.insert(Value::Choice("L 4:3".into()), vec![14, 0]);
        }
        if gfx && setting == WhiteBalance {
            p.values.insert(
                Value::Choice("AUTO WHITE PRIORITY".into()),
                0x8020u16.to_le_bytes().to_vec(),
            );
        }
        p.values.retain(|_, bytes| {
            bytes.len() == 2 && raw_values.contains(&u16::from_le_bytes([bytes[0], bytes[1]]))
        });
        if p.values.len() != raw_values.len() {
            return Err(format!(
                "common encodings do not cover owner report for {setting:?}"
            ));
        }
    }
    caps.write_order.retain(|setting| {
        allowed.iter().any(|(known, _)| known == setting)
            && !matches!(
                setting,
                FilmSimulation
                    | WhiteBalance
                    | Kelvin
                    | DynamicRange
                    | DynamicRangePriority
                    | Clarity
            )
    });
    // The common order already puts priority before DR and tones, and film
    // before dependent color/monochrome controls. Do not sort by property code.
    caps.qualification.clear();
    Ok(())
}
