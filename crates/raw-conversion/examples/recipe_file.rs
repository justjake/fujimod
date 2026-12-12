//! Offline extraction. Stdout contains only the selected JSON after validation.
use fujimod_raw_conversion::{
    look::{Source, Unresolved},
    recipe,
    xraw::Format,
};
use std::{fs::File, io::Read};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "recipe_file [--accept-partial] [--raw-settings] FORMAT FILE [ARGS]\nFormats: photo, fp1, fp2, fp3, portable, fujikit FILE LOOK, x100vi FILE FIRMWARE SLOT, xt5 FILE SLOT";

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if args.is_empty() || args == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let mut args = args.as_slice();
    let mut partial = false;
    let mut raw = false;
    while let Some((flag, rest)) = args.split_first() {
        match *flag {
            "--accept-partial" if !partial => partial = true,
            "--raw-settings" if !raw => raw = true,
            _ => break,
        }
        args = rest;
    }
    let [format, file, extra @ ..] = args else {
        return Err(HELP.into());
    };
    let source = match (*format, extra) {
        ("photo", []) => Source::Photo,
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
        ("xt5", [slot]) => Source::Xt5Backup {
            slot: slot.parse()?,
        },
        _ => return Err(HELP.into()),
    };
    let limit = if matches!(source, Source::Photo) {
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
