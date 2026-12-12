//! Inspect a native settings file offline. No connection or restore operations.
use fujimod_fuji_ptp::backup::{NativeLook, SettingsFile, legacy, xe5, xt5::Inspector};
use fujimod_fuji_ptp::recipe::{MAX_RECIPE_BYTES, Recipe};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "settings_file slot FIRMWARE FILE N | look FIRMWARE FILE N | diff FIRMWARE BEFORE AFTER\nsettings_file xt5-slot FILE N | xt5-look FILE N | xt5-checksum FILE | xt5-diff BEFORE AFTER\nsettings_file legacy-slot FILE N | legacy-look FILE N | legacy-checksum FILE | legacy-diff BEFORE AFTER\nsettings_file x100vi-plan FIRMWARE FILE N RECIPE [--output NEW_FILE]\nsettings_file legacy-plan FILE N RECIPE [--output NEW_FILE]\nsettings_file xe5-look FILE POSITION | xe5-plan FILE POSITION RECIPE [--output NEW_FILE]";

fn load(path: &str) -> Result<SettingsFile> {
    let mut data = Vec::new();
    // Read one extra byte to detect files larger than the supported layout.
    File::open(path)?.take(70525).read_to_end(&mut data)?;
    Ok(SettingsFile::parse(data)?)
}

fn print_look(look: NativeLook) -> Result<()> {
    for (setting, raw) in look.unresolved {
        eprintln!("Unresolved {setting:?} {raw:02x?}");
    }
    println!("{}", serde_json::to_string_pretty(&look.recipe)?);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["--help"] => println!("{HELP}"),
        ["slot", firmware, path, slot] => {
            println!("{}", load(path)?.inspect_slot(firmware, slot.parse()?)?);
        }
        ["look", firmware, path, slot] => {
            print_look(load(path)?.inspect_look(firmware, slot.parse()?)?)?;
        }
        ["xe5-look", path, position] => {
            print_look(xe5::Inspector::new(&load(path)?)?.inspect_look(position.parse()?)?)?;
        }
        [
            command @ ("legacy-plan" | "xe5-plan" | "x100vi-plan"),
            args @ ..,
        ] => {
            let (firmware, args) = match (*command, args) {
                ("x100vi-plan", [firmware, rest @ ..]) => (Some(*firmware), rest),
                _ => (None, args),
            };
            let [path, slot, recipe, rest @ ..] = args else {
                return Err(HELP.into());
            };
            let output = match rest {
                [] => None,
                ["--output", path] => Some(*path),
                _ => return Err(HELP.into()),
            };
            let source = load(path)?;
            let mut json = String::new();
            File::open(recipe)?
                .take(MAX_RECIPE_BYTES as u64 + 1)
                .read_to_string(&mut json)?;
            let recipe = Recipe::from_json(&json)?;
            if recipe.settings.is_empty() {
                return Err("empty recipe".into());
            }
            let edited = if let Some(firmware) = firmware {
                let plan = source.plan_recipe(firmware, slot.parse()?, &recipe)?;
                for dependency in plan.dependencies() {
                    println!("Requires {dependency:?}");
                }
                for change in plan.changes() {
                    println!("{change}");
                }
                output.map(|_| plan.apply(&source)).transpose()?
            } else if *command == "xe5-plan" {
                let plan = xe5::Inspector::new(&source)?.plan_recipe(slot.parse()?, &recipe)?;
                for change in plan.changes() {
                    println!(
                        "FS{} {:?} {:02x?} -> {:02x?}",
                        change.slot, change.before.setting, change.before.raw, change.after.raw
                    );
                }
                for effect in plan.consequences() {
                    println!("{effect:?}");
                }
                if let Some((old, new)) = plan.checksum_change() {
                    println!("Checksum {old:#06x} -> {new:#06x}");
                }
                output.map(|_| plan.apply(&source)).transpose()?
            } else {
                let plan = legacy::Inspector::new(&source)?.plan_recipe(slot.parse()?, &recipe)?;
                for change in plan.changes() {
                    if let legacy::Difference::Field {
                        slot,
                        before,
                        after,
                    } = change
                    {
                        println!("C{slot} {before} -> {after}");
                    }
                }
                for effect in plan.consequences() {
                    println!("{effect:?}");
                }
                if let Some((old, new)) = plan.checksum_change() {
                    println!("Checksum {old:#06x} -> {new:#06x}");
                }
                output.map(|_| plan.apply(&source)).transpose()?
            };
            if let (Some(path), Some(edited)) = (output, edited) {
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = options.open(path)?;
                file.write_all(edited.bytes())?;
                file.sync_all()?;
            }
        }
        ["legacy-slot", path, slot] => {
            println!(
                "{}",
                legacy::Inspector::new(&load(path)?)?.slot(slot.parse()?)?
            );
        }
        ["legacy-look", path, slot] => {
            print_look(legacy::Inspector::new(&load(path)?)?.inspect_look(slot.parse()?)?)?;
        }
        ["legacy-checksum", path] => {
            let sum = legacy::Inspector::new(&load(path)?)?
                .checksum()
                .ok_or("no checksum rule for this layout")?;
            println!("Stored {:#06x}, computed {:#06x}", sum.stored, sum.computed);
            if !sum.matches {
                return Err("checksum differs from the X-T3 sample rule".into());
            }
        }
        ["legacy-diff", before, after] => {
            let before = load(before)?;
            let after = load(after)?;
            for change in legacy::Inspector::new(&before)?.diff(&legacy::Inspector::new(&after)?)? {
                match change {
                    legacy::Difference::Field {
                        slot,
                        before,
                        after,
                    } => println!("C{slot} {before} -> {after}"),
                    legacy::Difference::Name {
                        slot,
                        before,
                        after,
                    } => println!("C{slot} name {before:?} -> {after:?}"),
                }
            }
        }
        ["xt5-look", path, slot] => {
            print_look(Inspector::new(&load(path)?)?.inspect_look(slot.parse()?)?)?;
        }
        ["diff", firmware, before, after] => {
            for change in load(before)?.diff_fields(firmware, &load(after)?)? {
                println!("{change}");
            }
        }
        ["xt5-slot", path, slot] => {
            println!("{}", Inspector::new(&load(path)?)?.slot(slot.parse()?)?);
        }
        ["xt5-checksum", path] => {
            let sum = Inspector::new(&load(path)?)?.checksum();
            println!("Stored {:#06x}, computed {:#06x}", sum.stored, sum.computed);
            if !sum.matches {
                return Err("checksum differs from the X-T5 sample rule".into());
            }
        }
        ["xt5-diff", before, after] => {
            let before = load(before)?;
            let after = load(after)?;
            for change in Inspector::new(&before)?.diff(&Inspector::new(&after)?)? {
                println!("C{} {} -> {}", change.slot, change.before, change.after);
            }
        }
        _ => return Err(HELP.into()),
    }
    Ok(())
}
