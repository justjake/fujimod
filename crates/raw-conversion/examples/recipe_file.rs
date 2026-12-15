//! Offline extraction. Stdout contains only the selected JSON after validation.
use fujimod_raw_conversion::{
    look::{Source, Unresolved},
    recipe,
    xraw::Format,
};
use std::{fs::File, io::Read};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "recipe_file [--accept-partial] [--raw-settings] [--wb-shift-scale unknown|direct|times20|heuristic] FORMAT FILE [ARGS]\nFormats: photo, fp1, fp2, fp3, portable, fujikit FILE LOOK, x100vi FILE FIRMWARE SLOT, xt5 FILE SLOT, legacy FILE SLOT (X100F or X-T3), xe5-dial FILE POSITION";

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if args.is_empty() || args == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let (source, file, partial, raw) = parse_args(&args)?;
    let limit = if matches!(source, Source::Photo | Source::PhotoWithOptions(_)) {
        256 * 1024 * 1024
    } else {
        1024 * 1024
    };
    let mut bytes = Vec::new();
    File::open(file)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("input too large".into());
    }
    let imported = source.read(&bytes)?;
    for issue in imported.unresolved() {
        match issue {
            Unresolved::MakerNote(tag) => eprintln!("Unresolved MakerNote {tag:#06x}"),
            Unresolved::Profile(i) => eprintln!("Profile field {:?} ({:?})", i.field, i.kind),
            Unresolved::Inactive(s, _) => eprintln!("Inactive setting {s:?}"),
            Unresolved::NativeSetting(s) => eprintln!("Unresolved setting {s:?}"),
        }
    }
    let look = if partial && !imported.known().settings.is_empty() {
        imported.known().clone()
    } else {
        imported.into_recipe()?
    };
    let json = if raw {
        serde_json::to_string_pretty(&recipe::to_settings(&look)?)?
    } else {
        look.to_json()?
    };
    println!("{json}");
    Ok(())
}

fn parse_args<'a>(args: &[&'a str]) -> Result<(Source<'a>, &'a str, bool, bool)> {
    let mut args = args;
    let mut partial = false;
    let mut raw = false;
    let mut scale = None;
    while let Some((flag, rest)) = args.split_first() {
        match *flag {
            "--accept-partial" if !partial => partial = true,
            "--raw-settings" if !raw => raw = true,
            "--wb-shift-scale" if scale.is_none() => {
                let Some((value, after)) = rest.split_first() else {
                    return Err("missing WB shift scale".into());
                };
                scale = Some(match *value {
                    "unknown" => recipe::WbShiftScale::Unknown,
                    "direct" => recipe::WbShiftScale::Direct,
                    "times20" => recipe::WbShiftScale::Times20,
                    "heuristic" => recipe::WbShiftScale::Heuristic,
                    _ => return Err("invalid WB shift scale".into()),
                });
                args = after;
                continue;
            }
            _ => break,
        }
        args = rest;
    }
    let [format, file, extra @ ..] = args else {
        return Err(HELP.into());
    };
    if scale.is_some() && *format != "photo" {
        return Err("--wb-shift-scale applies only to photo inputs".into());
    }
    let source = match (*format, extra) {
        ("photo", []) => match scale {
            Some(wb_shift_scale) => {
                Source::PhotoWithOptions(recipe::ExtractionOptions { wb_shift_scale })
            }
            None => Source::Photo,
        },
        ("portable", []) => Source::Portable,
        ("fp1", []) => Source::XRaw(Format::Fp1),
        ("fp2", []) => Source::XRaw(Format::Fp2),
        ("fp3", []) => Source::XRaw(Format::Fp3),
        ("fujikit", [index]) => Source::FujiKit {
            look: index.parse()?,
        },
        ("x100vi", [firmware, slot]) => Source::X100viBackup {
            firmware,
            slot: slot.parse()?,
        },
        ("xe5-dial", [position]) => Source::Xe5Dial {
            position: position.parse()?,
        },
        ("legacy", [slot]) => Source::LegacyBackup {
            slot: slot.parse()?,
        },
        ("xt5", [slot]) => Source::Xt5Backup {
            slot: slot.parse()?,
        },
        _ => return Err(HELP.into()),
    };
    Ok((source, file, partial, raw))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scale_is_explicit_photo_only_and_validated() {
        assert!(matches!(
            parse_args(&["photo", "input.jpg"]).unwrap().0,
            Source::Photo
        ));
        for (name, expected) in [
            ("unknown", recipe::WbShiftScale::Unknown),
            ("direct", recipe::WbShiftScale::Direct),
            ("times20", recipe::WbShiftScale::Times20),
            ("heuristic", recipe::WbShiftScale::Heuristic),
        ] {
            let (source, file, partial, raw) = parse_args(&[
                "--accept-partial",
                "--wb-shift-scale",
                name,
                "--raw-settings",
                "photo",
                "input.jpg",
            ])
            .unwrap();
            assert!(
                matches!(source,Source::PhotoWithOptions(options) if options.wb_shift_scale==expected)
            );
            assert_eq!(file, "input.jpg");
            assert!(partial && raw);
        }
        for args in [
            vec!["--wb-shift-scale"],
            vec!["--wb-shift-scale", "auto", "photo", "x"],
            vec!["--wb-shift-scale", "direct", "fp3", "x"],
            vec![
                "--wb-shift-scale",
                "direct",
                "--wb-shift-scale",
                "times20",
                "photo",
                "x",
            ],
        ] {
            assert!(parse_args(&args).is_err());
        }
    }
}
