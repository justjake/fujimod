use super::{Format, parse};
use crate::profile::*;
use quick_xml::{Reader, events::Event};
use std::collections::BTreeMap;

/// Apply a portable recipe to a caller-supplied X RAW Studio template.
/// This performs no I/O; see [`apply_settings`] for preservation and limits.
pub fn apply_recipe(
    xml: &str,
    format: Format,
    recipe: &fujimod_fuji_ptp::recipe::Recipe,
) -> Result<String, String> {
    apply_settings(xml, format, &crate::recipe::to_settings(recipe)?)
}

/// Replace explicitly requested existing XML properties, preserving all other
/// bytes, including unknown properties, comments, attributes and RejectedValue.
///
/// The template must pass the bounded XRFC parser. Missing target properties,
/// unsupported export tokens and invalid settings fail without producing output.
/// A template supplies the camera-specific structure; this does not establish
/// that a destination camera or X RAW Studio version supports the requested look.
/// No fields are inserted, no private template fields are removed, and neither
/// the template's device nor its label is changed. The caller controls sharing.
pub fn apply_settings(xml: &str, format: Format, settings: &Settings) -> Result<String, String> {
    parse(xml, format)?;
    settings.words()?;
    let mut replacements = properties(settings)?;
    if replacements.is_empty() {
        return Ok(xml.to_owned());
    }
    let content = xml.trim_start_matches('\u{feff}');
    let offset = xml.len() - content.len();
    let mut reader = Reader::from_str(content);
    let mut depth = 0usize;
    let mut current = None;
    let mut edits = Vec::new();
    loop {
        let start = reader.buffer_position() as usize + offset;
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let end = reader.buffer_position() as usize + offset;
        match event {
            Event::Start(e) => {
                if depth == 2 {
                    let name = e.name().as_ref().to_owned();
                    if let Some(value) = replacements.remove(&name) {
                        current = Some((end, name, value));
                    }
                }
                depth += 1;
            }
            Event::Empty(e) if depth == 2 => {
                let name = e.name().as_ref().to_owned();
                if let Some(value) = replacements.remove(&name) {
                    // Keep the exact opening spelling/attributes, replacing only '/>'.
                    let opening = xml
                        .get(start..end - 2)
                        .ok_or("invalid empty element span")?;
                    edits.push((start, end, format!("{opening}>{value}</{name}>")));
                }
            }
            Event::End(_) => {
                if depth == 3
                    && let Some((body_start, _, value)) = current.take()
                {
                    edits.push((body_start, start, value));
                }
                depth -= 1;
            }
            Event::Comment(_) | Event::PI(_) if current.is_some() => {
                return Err(
                    "cannot replace a value containing comments or processing instructions".into(),
                );
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !replacements.is_empty() {
        return Err(format!(
            "template lacks requested properties: {:?}",
            replacements.keys().collect::<Vec<_>>()
        ));
    }
    let mut out = xml.to_owned();
    for (start, end, value) in edits.into_iter().rev() {
        out.replace_range(start..end, &value);
    }
    let imported = parse(&out, format)?;
    // Validate dependencies using the resulting template and verify every
    // requested wire field survived XML source switches and inactive controls.
    let actual = imported.settings.words()?;
    for (field, value) in settings.words()? {
        // FileType defaults to JPEG even when this patch never names it.
        if field == Field::FileType && settings.output_format.is_none() {
            continue;
        }
        if !actual.contains(&(field, value)) {
            return Err(format!(
                "XML roundtrip did not preserve requested {field:?}"
            ));
        }
    }
    Ok(out)
}

fn properties(s: &Settings) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    macro_rules! put {
        ($key:literal, $value:expr) => {
            out.insert($key.to_owned(), $value.to_string());
        };
    }
    macro_rules! number {
        ($field:ident, $key:literal) => {
            if let Some(v) = s.$field {
                put!($key, v);
            }
        };
    }
    macro_rules! effect {
        ($field:ident, $key:literal) => {
            if let Some(v) = s.$field {
                put!(
                    $key,
                    match v {
                        Strength::Off => "OFF",
                        Strength::Weak => "WEAK",
                        Strength::Strong => "STRONG",
                    }
                );
            }
        };
    }
    macro_rules! switch {
        ($field:ident, $key:literal) => {
            if let Some(v) = s.$field {
                put!(
                    $key,
                    match v {
                        OnOff::On => "ON",
                        OnOff::Off => "OFF",
                    }
                );
            }
        };
    }
    switch!(shooting_condition, "ShootingCondition");
    switch!(lens_modulation, "LensModulationOpt");
    number!(dynamic_range, "DynamicRange");
    number!(white_balance_shift_red, "WBShiftR");
    number!(white_balance_shift_blue, "WBShiftB");
    number!(highlight, "HighlightTone");
    number!(shadow, "ShadowTone");
    number!(color, "Color");
    number!(sharpness, "Sharpness");
    number!(noise_reduction, "NoisReduction");
    number!(clarity, "Clarity");
    number!(monochrome_warm_cool, "BlackImageTone");
    number!(monochrome_magenta_green, "MonochromaticColor_RG");
    effect!(grain, "GrainEffect");
    effect!(color_chrome, "ChromeEffect");
    effect!(color_chrome_blue, "ColorChromeBlue");
    effect!(smooth_skin, "SmoothSkinEffect");
    if let Some(v) = s.grain_size {
        put!(
            "GrainEffectSize",
            match v {
                GrainSize::Small => "SMALL",
                GrainSize::Large => "LARGE",
            }
        );
    }
    if let Some(v) = s.dynamic_range_priority {
        put!(
            "WideDRange",
            match v {
                Strength::Off => "0",
                Strength::Weak => "P1",
                Strength::Strong => "P2",
            }
        );
    }
    if let Some(v) = s.color_space {
        put!(
            "ColorSpace",
            match v {
                ColorSpace::Srgb => "sRGB",
                ColorSpace::AdobeRgb => "AdobeRGB",
                ColorSpace::AdobeRgbCode2 =>
                    return Err("explicit D185 color-space code has no separate XML token".into()),
            }
        );
    }
    if let Some(v) = s.image_quality {
        put!(
            "ImageQuality",
            match v {
                ImageQuality::Fine => "Fine",
                ImageQuality::Normal => "Normal",
            }
        );
    }
    if let Some(v) = s.image_size {
        put!("ImageSize", format!("{v:?}"));
    }
    if let Some(v) = s.output_format {
        put!(
            "FileType",
            match v {
                crate::output::Format::Jpeg => "JPG",
                crate::output::Format::Tiff8 => "TIF",
                crate::output::Format::Tiff16 => "TIF_16BIT",
                crate::output::Format::Heif =>
                    return Err("HEIF XML token is not established".into()),
            }
        );
    }
    if let Some(v) = s.color_temperature {
        put!("WBColorTemp", format!("{v}K"));
    }
    if let Some(v) = s.white_balance {
        put!(
            "WBShootCond",
            if v == WhiteBalance::AsShot {
                "ON"
            } else {
                "OFF"
            }
        );
        put!(
            "WhiteBalance",
            match v {
                WhiteBalance::AsShot => "AsShot",
                WhiteBalance::Auto => "Auto",
                WhiteBalance::Custom1 => "Custom1",
                WhiteBalance::Custom2 => "Custom2",
                WhiteBalance::Custom3 => "Custom3",
                WhiteBalance::Daylight => "Daylight",
                WhiteBalance::Shade => "Shade",
                WhiteBalance::Fluorescent1 => "FLight1",
                WhiteBalance::Fluorescent2 => "FLight2",
                WhiteBalance::Fluorescent3 => "FLight3",
                WhiteBalance::Incandescent => "Incand",
                WhiteBalance::Underwater => "Uwater",
                WhiteBalance::Kelvin => "Temperature",
                WhiteBalance::AutoWhitePriority | WhiteBalance::AutoAmbiencePriority =>
                    return Err("auto-priority WB XML tokens are not established".into()),
            }
        );
    }
    if let Some(v) = s.film {
        put!(
            "FilmSimulation",
            match v {
                Film::Provia => "Provia",
                Film::Velvia => "Velvia",
                Film::Astia => "Astia",
                Film::ProNegHi => "NEGAhi",
                Film::ProNegStd => "NEGAStd",
                Film::ClassicChrome => "Classic",
                Film::ClassicNeg => "ClassicNEGA",
                Film::Monochrome => "BW",
                Film::MonochromeYe => "BYe",
                Film::MonochromeR => "BR",
                Film::MonochromeG => "BG",
                Film::Sepia => "Sepia",
                Film::Acros => "Acros",
                Film::AcrosYe => "AcrosYe",
                Film::AcrosR => "AcrosR",
                Film::AcrosG => "AcrosG",
                Film::Eterna => "Eterna",
                Film::NostalgicNeg => "NostalgicNEGA",
                Film::EternaBleachBypass | Film::RealaAce =>
                    return Err("film XML token is not established".into()),
            }
        );
    }
    if let Some(v) = s.exposure_bias_mev {
        let magnitude = v.unsigned_abs();
        let fraction = match magnitude % 1000 {
            0 => "00",
            333 => "33",
            667 => "67",
            _ => return Err("invalid exposure bias".into()),
        };
        put!(
            "ExposureBias",
            format!(
                "{}{}P{}",
                if v < 0 { "M" } else { "P" },
                magnitude / 1000,
                fraction
            )
        );
    }
    Ok(out)
}
