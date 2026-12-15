//! Exact MakerNote encodings, separate from PTP slot/RAW-profile wire values.
use super::{ExtractedRecipe, Setting, Value};
use fujimod_photo_metadata::Metadata;

pub(super) fn extend(m: &Metadata, out: &mut ExtractedRecipe) {
    use Setting::*;
    const TAGS: &[u16] = &[
        0x1005, 0x100a, 0x100b, 0x100e, 0x100f, 0x1045, 0x1047, 0x1048, 0x1049, 0x104a, 0x104b,
        0x104c, 0x104e, 0x1400, 0x1402, 0x1403, 0x140b, 0x1443, 0x1444, 0x1445,
    ];
    out.unmapped
        .extend(TAGS.iter().filter(|tag| m.recipe.contains_key(tag)));
    // X100 stores 0x100 ("not applicable") in the legacy NR field
    // alongside the real numeric setting in 0x100e.
    if m.recipe_integer(0x100b) == Some(0x100) {
        out.unmapped.retain(|&tag| tag != 0x100b);
    }
    let mut apply = |tags: &[u16], setting, value| {
        out.recipe.settings.insert(setting, value);
        out.unmapped.retain(|tag| !tags.contains(tag));
    };
    for (tag, setting) in [
        (0x1048, ColorChrome),
        (0x104e, ColorChromeBlue),
        (0x104a, SmoothSkin),
    ] {
        if let Some(name) = match m.recipe_integer(tag) {
            Some(0) => Some("OFF"),
            Some(32) => Some("WEAK"),
            Some(64) => Some("STRONG"),
            _ => None,
        } {
            apply(&[tag], setting, choice(name));
        }
    }
    if let Some(v @ 0..=1) = m.recipe_integer(0x1045) {
        apply(
            &[0x1045],
            LensModulationOptimizer,
            choice(if v == 0 { "OFF" } else { "ON" }),
        );
    }
    if let Some(raw) = m.recipe_integer(0x100f)
        && (-5000..=5000).contains(&raw)
        && raw % 1000 == 0
    {
        apply(&[0x100f], Clarity, Value::Integer((raw / 1000) as i32));
    }
    let noise = match m.recipe_integer(0x100e) {
        Some(0) => Some(0),
        Some(0x100) => Some(2),
        Some(0x180) => Some(1),
        Some(0x1c0) => Some(3),
        Some(0x1e0) => Some(4),
        Some(0x200) => Some(-2),
        Some(0x280) => Some(-1),
        Some(0x2c0) => Some(-3),
        Some(0x2e0) => Some(-4),
        _ => None,
    };
    if let Some(v) = noise {
        apply(&[0x100e], NoiseReduction, Value::Integer(v));
    }
    if m.recipe_integer(0x1002) == Some(0xff0)
        && let Some(k) = m.recipe_integer(0x1005)
        && (2500..=10000).contains(&k)
        && k % 10 == 0
    {
        apply(&[0x1005], Kelvin, Value::Integer(k as i32));
    }
    let mono = matches!(
        m.recipe_integer(0x1003),
        Some(0x300..=0x303 | 0x500..=0x503)
    );
    if mono {
        for (tag, setting) in [
            (0x1049, MonochromeWarmCool),
            (0x104b, MonochromeMagentaGreen),
        ] {
            if let Some(f) = m.recipe.get(&tag)
                && f.count == 1
                && matches!(
                    (f.kind, f.bytes.len()),
                    (1 | 6 | 7, 1) | (3 | 8, 2) | (4 | 9, 4)
                )
            {
                let value = i32::from(f.bytes[0] as i8);
                if (-18..=18).contains(&value) {
                    apply(&[tag], setting, Value::Integer(value));
                }
            }
        }
    }
    let size = m.recipe_integer(0x104c);
    let size_present = m.recipe.contains_key(&0x104c);
    let grain = match (m.recipe_integer(0x1047), size, size_present) {
        (Some(0), None, false) | (Some(0), Some(0 | 16 | 32), true) => Some("OFF"),
        (Some(16), None, false) | (Some(16 | 32), Some(16), true) => Some("WEAK SMALL"),
        (Some(48), None, false) | (Some(48 | 64), Some(16), true) => Some("STRONG SMALL"),
        (Some(32), Some(32), true) => Some("WEAK LARGE"),
        (Some(64), Some(32), true) => Some("STRONG LARGE"),
        _ => None,
    };
    if let Some(v) = grain {
        apply(&[0x1047, 0x104c], Grain, choice(v));
    }
    // Preserve the selector; rendered automatic results are not recipe choices.
    let priority = match m.recipe_integer(0x1443) {
        Some(0) => Some("AUTO"),
        Some(1) => match m.recipe_integer(0x1445) {
            Some(1) => Some("WEAK"),
            Some(2) => Some("STRONG"),
            _ => None,
        },
        _ => None,
    };
    if let Some(name) = priority {
        apply(
            &[0x1443, 0x1444, 0x1445],
            DynamicRangePriority,
            choice(name),
        );
    }
    if m.recipe.contains_key(&0x1443) {
        // Priority controls these parameters. Even an unknown priority mode
        // must not turn its rendered values into independent recipe settings.
        for setting in [DynamicRange, Highlight, Shadow] {
            out.recipe.settings.remove(&setting);
        }
        out.unmapped.retain(|tag| ![0x1040, 0x1041].contains(tag));
    } else {
        let selector = m.recipe_integer(0x1402);
        if selector == Some(0) {
            apply(&[0x1402, 0x1400, 0x140b], DynamicRange, choice("AUTO"));
        } else {
            let actual = match selector {
                Some(1) => m.recipe_integer(0x1403).map(|v| (v, 0x1403)),
                Some(0x100) => Some((100, 0x1402)),
                Some(0x201) => Some((400, 0x1402)),
                _ => None,
            };
            if let Some((v @ (100 | 200 | 400), tag)) = actual {
                apply(&[0x1402, tag], DynamicRange, Value::Integer(v as i32));
                if matches!(
                    (m.recipe_integer(0x1400), v),
                    (Some(1), 100) | (Some(3), 200 | 400)
                ) {
                    out.unmapped.retain(|t| *t != 0x1400);
                }
            }
        }
    }
    // A Kelvin selection without a qualified temperature is incomplete, not
    // permission to substitute a familiar default temperature.
    if m.recipe_integer(0x1002) == Some(0xff0) && !out.recipe.settings.contains_key(&Kelvin) {
        out.recipe.settings.remove(&WhiteBalance);
        out.unmapped.push(0x1002);
    }
    if !matches!(
        m.recipe_integer(0x1003),
        Some(
            0
            | 0x80
            | 0x100
            | 0xc0
            | 0xe0
            | 0x180
            | 0x400
            | 0x4c0
            | 0x4e0
            | 0x300..=0x303
            | 0x310
            | 0x500..=0x503,
        )
    ) {
        out.recipe.settings.remove(&FilmSimulation);
        if m.recipe.contains_key(&0x1401) {
            out.unmapped.push(0x1401);
        }
    }
    out.unmapped.sort_unstable();
    out.unmapped.dedup();
}
fn choice(value: &str) -> Value {
    Value::Choice(value.into())
}

/// The caller chooses scale from external evidence; models are not guessed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WbShiftScale {
    #[default]
    Unknown,
    Direct,
    Times20,
    /// Explicit convenience policy, not evidence of a camera's encoding.
    Heuristic,
}
#[derive(Debug, Clone, Copy, Default)]
pub struct ExtractionOptions {
    pub wb_shift_scale: WbShiftScale,
}

/// Extract with explicit WB interpretation and conservative color-film intent.
/// Unknown/missing Saturation cannot rule out a monochrome override. Custom WB
/// slots remain unmapped because their measured calibration is not in these tags.
pub fn from_fujifilm_metadata_with_options(
    m: &Metadata,
    options: ExtractionOptions,
) -> ExtractedRecipe {
    let mut out = super::from_fujifilm_metadata(m);
    use Setting::*;
    if let Some(f) = m.recipe.get(&0x100a)
        && f.kind == 9
        && f.count == 2
        && f.bytes.len() == 8
    {
        let pair = [
            i32::from_le_bytes(f.bytes[..4].try_into().unwrap()),
            i32::from_le_bytes(f.bytes[4..].try_into().unwrap()),
        ];
        let divisor = match options.wb_shift_scale {
            WbShiftScale::Unknown => None,
            WbShiftScale::Direct => Some(1),
            WbShiftScale::Times20 => Some(20),
            WbShiftScale::Heuristic => Some(if pair.iter().any(|n| !(-9..=9).contains(n)) {
                20
            } else {
                1
            }),
        };
        if let Some(d) = divisor
            && pair
                .iter()
                .all(|n| n % d == 0 && (-9..=9).contains(&(n / d)))
        {
            out.recipe
                .settings
                .insert(WhiteBalanceRed, Value::Integer(pair[0] / d));
            out.recipe
                .settings
                .insert(WhiteBalanceBlue, Value::Integer(pair[1] / d));
            out.unmapped.retain(|&tag| tag != 0x100a);
        }
    }
    out.unmapped.sort_unstable();
    out.unmapped.dedup();
    out
}
