//! X RAW Studio FP1/FP2/FP3 XML import. Unknown controls remain visible;
//! converting a profile to a job refuses unsupported active controls.
mod recipe;
mod template;
pub use recipe::{RecipeIssue, RecipeIssueKind, RecipeReport};
pub use template::{apply_recipe, apply_settings};

use crate::profile::*;
use quick_xml::{Reader, events::Event};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Fp1,
    Fp2,
    Fp3,
}
#[derive(Debug, Clone)]
pub struct Imported {
    pub format: Format,
    pub application_version: String,
    pub device: String,
    pub label: String,
    pub settings: Settings,
    /// Field names and text that were not applied. Private serial/source fields are excluded.
    pub unsupported: BTreeMap<String, String>,
    /// Recognized RAW-only or inactive controls omitted from Settings.
    pub raw_only: BTreeMap<String, String>,
}
impl Imported {
    pub fn into_settings(self) -> Result<Settings, String> {
        if !self.unsupported.is_empty() {
            return Err(format!(
                "unsupported X RAW Studio fields: {:?}",
                self.unsupported.keys().collect::<Vec<_>>()
            ));
        }
        self.settings.words()?;
        Ok(self.settings)
    }
}
/// `format` comes from the caller's file extension; FP2 and FP3 share XML versions.
pub fn parse(xml: &str, format: Format) -> Result<Imported, String> {
    if xml.len() > 1024 * 1024 {
        return Err("profile XML exceeds 1 MiB".into());
    }
    let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));
    reader.config_mut().trim_text(false);
    reader.config_mut().expand_empty_elements = true;
    let mut stack: Vec<String> = Vec::new();
    let mut fields = BTreeMap::new();
    let mut version = String::new();
    let mut device = String::new();
    let mut label = String::new();
    let mut roots = 0;
    let mut groups = 0;
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => {
                let name = e.name().as_ref().to_owned();
                if stack.is_empty() {
                    roots += 1;
                    if name != "ConversionProfile" || roots != 1 {
                        return Err("expected one ConversionProfile root".into());
                    }
                    let mut app = None;
                    for a in e.attributes() {
                        let a = a.map_err(|e| e.to_string())?;
                        let value = a
                            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            .map_err(|e| e.to_string())?
                            .into_owned();
                        match a.key.as_ref() {
                            "application" => app = Some(value),
                            "version" => version = value,
                            _ => {}
                        }
                    }
                    if app.as_deref() != Some("XRFC") {
                        return Err("not an XRFC profile".into());
                    }
                } else if stack.len() == 1 {
                    groups += 1;
                    if name != "PropertyGroup" || groups != 1 {
                        return Err("expected one PropertyGroup".into());
                    }
                    for a in e.attributes() {
                        let a = a.map_err(|e| e.to_string())?;
                        let value = a
                            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            .map_err(|e| e.to_string())?
                            .into_owned();
                        match a.key.as_ref() {
                            "device" => device = value,
                            "label" => label = value,
                            _ => {}
                        }
                    }
                } else if stack.len() == 2
                    && name != "RejectedValue"
                    && fields.insert(name.clone(), String::new()).is_some()
                {
                    return Err("duplicate profile property".into());
                }
                if stack.len() >= 3 && stack[2] != "RejectedValue" {
                    return Err("nested profile property is not supported".into());
                }
                stack.push(name);
            }
            Event::Text(e) => {
                if stack.len() == 3 && stack[2] != "RejectedValue" {
                    let text = e.xml10_content();
                    let text = quick_xml::escape::unescape(&text).map_err(|e| e.to_string())?;
                    fields
                        .get_mut(&stack[2])
                        .ok_or("unexpected XML text")?
                        .push_str(&text);
                }
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::DocType(_) => return Err("DOCTYPE is not allowed".into()),
            Event::Eof => break,
            Event::GeneralRef(e) => {
                let escaped = format!("&{};", e.as_ref());
                let value = quick_xml::escape::unescape(&escaped).map_err(|e| e.to_string())?;
                if stack.len() == 3 && stack[2] != "RejectedValue" {
                    fields
                        .get_mut(&stack[2])
                        .ok_or("unexpected XML reference")?
                        .push_str(&value);
                }
            }
            Event::CData(_) => {
                return Err("unsupported XML text construct".into());
            }
            _ => {}
        }
    }
    if roots != 1 || groups != 1 || !stack.is_empty() {
        return Err("incomplete profile XML".into());
    }
    if !matches!(version.as_str(), "1.10.0.0" | "1.11.0.0" | "1.12.0.0") {
        return Err("unsupported XRFC version".into());
    }
    for value in fields.values_mut() {
        *value = value.trim().to_owned();
    }
    let mut settings = Settings::default();
    let mut unsupported = BTreeMap::new();
    let mut raw_only = BTreeMap::new();
    let as_shot = fields.get("WBShootCond").is_some_and(|s| s == "ON")
        || fields.get("WhiteBalance").is_some_and(|s| s == "AsShot");
    let uses_kelvin = !as_shot
        && fields
            .get("WhiteBalance")
            .is_some_and(|s| s == "Temperature");
    for (name, value) in fields {
        if value.is_empty() {
            continue;
        }
        let integer = || value.parse::<i32>().map_err(|_| format!("invalid {name}"));
        match name.as_str() {
            "SerialNumber"
            | "SourceFileName"
            | "TetherRAWConditonCode"
            | "Editable"
            | "Fileerror"
            | "StructVer"
            | "IOPCode" => {}
            "FilmSimulation" => settings.film = Some(film(&value)?),
            "WhiteBalance" if as_shot => settings.white_balance = Some(WhiteBalance::AsShot),
            "WhiteBalance" => {
                settings.white_balance = Some(match value.as_str() {
                    "AsShot" => WhiteBalance::AsShot,
                    "Auto" => WhiteBalance::Auto,
                    "Custom1" => WhiteBalance::Custom1,
                    "Custom2" => WhiteBalance::Custom2,
                    "Custom3" => WhiteBalance::Custom3,
                    "Daylight" => WhiteBalance::Daylight,
                    "Shade" => WhiteBalance::Shade,
                    "FLight1" => WhiteBalance::Fluorescent1,
                    "FLight2" => WhiteBalance::Fluorescent2,
                    "FLight3" => WhiteBalance::Fluorescent3,
                    "Incand" => WhiteBalance::Incandescent,
                    "Uwater" => WhiteBalance::Underwater,
                    "Temperature" => WhiteBalance::Kelvin,
                    _ => return Err("unsupported white balance".into()),
                })
            }
            "WBShootCond" => {
                if as_shot {
                    settings.white_balance = Some(WhiteBalance::AsShot);
                } else if value != "OFF" {
                    return Err("invalid WBShootCond".into());
                }
            }
            "WBColorTemp" => {
                let kelvin = value
                    .strip_suffix('K')
                    .ok_or("invalid Kelvin unit")?
                    .parse::<u32>()
                    .map_err(|_| "invalid Kelvin")?;
                if kelvin != 0 && uses_kelvin {
                    settings.color_temperature = Some(kelvin);
                } else {
                    raw_only.insert(name, value);
                }
            }
            "WBShiftR" => settings.white_balance_shift_red = Some(integer()?),
            "WBShiftB" => settings.white_balance_shift_blue = Some(integer()?),
            "HighlightTone" => {
                settings.highlight = Some(value.parse().map_err(|_| "invalid highlight")?)
            }
            "ShadowTone" => settings.shadow = Some(value.parse().map_err(|_| "invalid shadow")?),
            "Color" => settings.color = Some(integer()?),
            "Sharpness" => settings.sharpness = Some(integer()?),
            "NoisReduction" => settings.noise_reduction = Some(integer()?),
            "Clarity" => settings.clarity = Some(integer()?),
            "BlackImageTone" => {
                let n = integer()?;
                settings.monochrome_warm_cool = Some(n);
            }
            "MonochromaticColor_RG" => {
                let n = integer()?;
                settings.monochrome_magenta_green = Some(n);
            }
            "DynamicRange" => {
                settings.dynamic_range = Some(value.parse().map_err(|_| "invalid dynamic range")?)
            }
            "WideDRange" => {
                settings.dynamic_range_priority = Some(match value.as_str() {
                    "0" | "OFF" => Strength::Off,
                    "P1" => Strength::Weak,
                    "P2" => Strength::Strong,
                    _ => return Err("unsupported D range priority".into()),
                })
            }
            "GrainEffect" => settings.grain = Some(strength(&value)?),
            "GrainEffectSize" => {
                settings.grain_size = Some(match value.as_str() {
                    "SMALL" => GrainSize::Small,
                    "LARGE" => GrainSize::Large,
                    _ => return Err("invalid grain size".into()),
                })
            }
            "ChromeEffect" => settings.color_chrome = Some(strength(&value)?),
            "ColorChromeBlue" => settings.color_chrome_blue = Some(strength(&value)?),
            "SmoothSkinEffect" => settings.smooth_skin = Some(strength(&value)?),
            "LensModulationOpt" => {
                settings.lens_modulation = Some(match value.as_str() {
                    "ON" => OnOff::On,
                    "OFF" => OnOff::Off,
                    _ => return Err("invalid lens modulation".into()),
                })
            }
            "ColorSpace" => {
                settings.color_space = Some(match value.as_str() {
                    "sRGB" => ColorSpace::Srgb,
                    "AdobeRGB" => ColorSpace::AdobeRgb,
                    _ => return Err("unsupported color space".into()),
                })
            }
            "ImageSize" => {
                settings.image_size = Some(match value.as_str() {
                    "L3x2" => ImageSize::L3x2,
                    "L16x9" => ImageSize::L16x9,
                    "L1x1" => ImageSize::L1x1,
                    "M3x2" => ImageSize::M3x2,
                    "M16x9" => ImageSize::M16x9,
                    "M1x1" => ImageSize::M1x1,
                    "S3x2" => ImageSize::S3x2,
                    "S16x9" => ImageSize::S16x9,
                    "S1x1" => ImageSize::S1x1,
                    _ => return Err("unsupported image size".into()),
                })
            }
            "ImageQuality" => {
                settings.image_quality = Some(match value.as_str() {
                    "Fine" => ImageQuality::Fine,
                    "Normal" => ImageQuality::Normal,
                    _ => return Err("unsupported image quality".into()),
                })
            }
            "ExposureBias" => settings.exposure_bias_mev = Some(exposure(&value)?),
            // libfuji fp/src/data.c, fp_file_type. These are XRFC tokens,
            // independent of both file extensions and the job JSON names.
            "FileType" => {
                use crate::output::Format as Output;
                settings.output_format = Some(match value.as_str() {
                    "JPG" => Output::Jpeg,
                    "TIF" => Output::Tiff8,
                    "TIF_16BIT" => Output::Tiff16,
                    _ => {
                        unsupported.insert(name, value);
                        continue;
                    }
                });
                raw_only.insert(name, value);
            }
            "RotationAngle" if value == "0" => {
                raw_only.insert(name, value);
            }
            "ShootingCondition" => {
                settings.shooting_condition = Some(match value.as_str() {
                    "ON" => OnOff::On,
                    "OFF" => OnOff::Off,
                    _ => return Err("invalid shooting condition".into()),
                })
            }
            "DigitalTeleConv" | "PortraitEnhancer" | "HDR" if value == "OFF" => {
                raw_only.insert(name, value);
            }
            _ => {
                unsupported.insert(name, value);
            }
        }
    }
    // These controls are dormant on color films. Preserve their original text
    // for review without making an otherwise valid RAW job fail validation.
    if !settings.film.is_some_and(Film::monochromatic) {
        if settings.monochrome_warm_cool == Some(0) {
            settings.monochrome_warm_cool = None;
            raw_only.insert("BlackImageTone".into(), "0".into());
        }
        if settings.monochrome_magenta_green == Some(0) {
            settings.monochrome_magenta_green = None;
            raw_only.insert("MonochromaticColor_RG".into(), "0".into());
        }
    }
    Ok(Imported {
        format,
        application_version: version,
        device,
        label,
        settings,
        unsupported,
        raw_only,
    })
}
fn strength(s: &str) -> Result<Strength, String> {
    match s {
        "OFF" => Ok(Strength::Off),
        "WEAK" => Ok(Strength::Weak),
        "STRONG" => Ok(Strength::Strong),
        _ => Err("invalid effect strength".into()),
    }
}
fn film(s: &str) -> Result<Film, String> {
    Ok(match s {
        "Provia" => Film::Provia,
        "Velvia" => Film::Velvia,
        "Astia" => Film::Astia,
        "Classic" => Film::ClassicChrome,
        "ClassicNEGA" => Film::ClassicNeg,
        "NEGAStd" => Film::ProNegStd,
        "NEGAhi" => Film::ProNegHi,
        "Acros" => Film::Acros,
        "AcrosYe" => Film::AcrosYe,
        "AcrosR" => Film::AcrosR,
        "AcrosG" => Film::AcrosG,
        "Eterna" => Film::Eterna,
        "BW" => Film::Monochrome,
        "BYe" => Film::MonochromeYe,
        "BR" => Film::MonochromeR,
        "BG" => Film::MonochromeG,
        "Sepia" => Film::Sepia,
        "NostalgicNEGA" => Film::NostalgicNeg,
        _ => return Err(format!("unsupported film simulation {s}")),
    })
}
fn exposure(s: &str) -> Result<i32, String> {
    if s == "0" {
        return Ok(0);
    }
    let sign = match s.as_bytes().first() {
        Some(b'P') => 1,
        Some(b'M') => -1,
        _ => return Err("invalid exposure bias".into()),
    };
    let (whole, fraction) = s[1..].split_once('P').ok_or("invalid exposure bias")?;
    let whole: i32 = whole.parse().map_err(|_| "invalid exposure bias")?;
    if !(0..=3).contains(&whole) {
        return Err("exposure bias outside range".into());
    }
    let fraction = match fraction {
        "0" | "00" => 0,
        "33" => 333,
        "67" => 667,
        _ => return Err("invalid exposure fraction".into()),
    };
    Ok(sign * (whole * 1000 + fraction))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn xml(fields: &str) -> String {
        format!(
            r#"<?xml version="1.0"?><ConversionProfile application="XRFC" version="1.12.0.0"><PropertyGroup device="Synthetic" label="test">{fields}</PropertyGroup></ConversionProfile>"#
        )
    }
    #[test]
    fn imports_three_extensions_with_actual_xrfc_vocabulary() {
        for format in [Format::Fp1, Format::Fp2, Format::Fp3] {
            let imported=parse(&xml("<FilmSimulation>Classic</FilmSimulation><HighlightTone>-1.5</HighlightTone><WBShiftR>2</WBShiftR><WBShiftB>-4</WBShiftB><WBShootCond>ON</WBShootCond><WhiteBalance>INVALID</WhiteBalance><WBColorTemp>0K</WBColorTemp><ColorChromeBlue/><ExposureBias>P0P33</ExposureBias><RejectedValue><HighlightTone>0</HighlightTone></RejectedValue>"),format).unwrap();
            assert_eq!(imported.format, format);
            let settings = imported.into_settings().unwrap();
            assert_eq!(settings.film, Some(Film::ClassicChrome));
            assert_eq!(settings.white_balance_shift_red, Some(2));
            assert_eq!(settings.white_balance_shift_blue, Some(-4));
            assert_eq!(settings.white_balance, Some(WhiteBalance::AsShot));
            assert_eq!(settings.exposure_bias_mev, Some(333));
        }
    }
    #[test]
    fn refuses_unknown_active_fields_and_malformed_inputs() {
        let imported = parse(&xml("<NewControl>ON</NewControl>"), Format::Fp3).unwrap();
        assert!(imported.into_settings().is_err());
        assert!(
            parse(
                &xml("<Clarity>1</Clarity><Clarity>2</Clarity>"),
                Format::Fp1
            )
            .is_err()
        );
        assert!(parse("<!DOCTYPE x><ConversionProfile/>", Format::Fp1).is_err());
        assert!(
            parse(
                &xml("<ExposureBias>P999999999999P00</ExposureBias>"),
                Format::Fp1
            )
            .is_err()
        );
        let input = xml("<FilmSimulation>Provia</FilmSimulation>");
        for end in 0..input.len() {
            assert!(parse(&input[..end], Format::Fp1).is_err());
        }
    }
    #[test]
    fn does_not_import_private_metadata_or_substitute_films() {
        let imported=parse(&xml("<SerialNumber>synthetic</SerialNumber><SourceFileName>synthetic.RAF</SourceFileName><FilmSimulation>NostalgicNEGA</FilmSimulation>"),Format::Fp2).unwrap();
        assert!(imported.unsupported.is_empty());
        assert_eq!(imported.settings.film, Some(Film::NostalgicNeg));
        assert!(
            parse(
                &xml("<FilmSimulation>Unknown</FilmSimulation>"),
                Format::Fp2
            )
            .is_err()
        );
    }
}
