//! Inspect a native settings file offline. No connection or restore operations.
use fujimod_fuji_ptp::backup::SettingsFile;
use std::{fs::File, io::Read};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str =
    "settings_file slot FIRMWARE FILE N | look FIRMWARE FILE N | diff FIRMWARE BEFORE AFTER";

fn load(path: &str) -> Result<SettingsFile> {
    let mut data = Vec::new();
    // Read one extra byte to detect files larger than the supported layout.
    File::open(path)?.take(70525).read_to_end(&mut data)?;
    Ok(SettingsFile::parse(data)?)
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
            let look = load(path)?.inspect_look(firmware, slot.parse()?)?;
            for (setting, raw) in look.unresolved {
                eprintln!("Unresolved {setting:?} {raw:02x?}");
            }
            println!("{}", serde_json::to_string_pretty(&look.recipe)?);
        }
        ["diff", firmware, before, after] => {
            for change in load(before)?.diff_fields(firmware, &load(after)?)? {
                println!("{change}");
            }
        }
        _ => return Err(HELP.into()),
    }
    Ok(())
}
