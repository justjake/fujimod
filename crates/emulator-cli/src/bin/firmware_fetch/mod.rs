use super::Command;
use fujimod_emulator_boot::firmware_file::read_encoded;
use fujimod_emulator_camera::{Library, RECORD_DIRECTORY, RECORD_FILE};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    io::{self, Seek as _, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;

const USAGE: &str = "Usage: fujimod-emulator firmware fetch --library DIR ID...";
const DOWNLOADS: &str = include_str!("../../../../../configurations/firmware-downloads.json");

pub(super) struct Arguments {
    library: PathBuf,
    ids: BTreeSet<String>,
}

pub(super) fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Option<Command>, String> {
    match args.next().as_deref().and_then(|arg| arg.to_str()) {
        Some("--help" | "-h") => return Ok(None),
        Some("fetch") => {}
        _ => return Err(USAGE.into()),
    }
    let mut library = None;
    let mut ids = BTreeSet::new();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(None),
            Some("--library") if library.is_none() => {
                let dir = args
                    .next()
                    .filter(|dir| !dir.is_empty() && !dir.to_string_lossy().starts_with('-'))
                    .ok_or("--library needs a directory")?;
                library = Some(PathBuf::from(dir));
            }
            Some("--library") => return Err("duplicate option: --library".into()),
            Some(id) if !id.is_empty() && !id.starts_with('-') => {
                ids.insert(id.to_owned());
            }
            _ => return Err(USAGE.into()),
        }
    }
    let library = library.ok_or(USAGE)?;
    if ids.is_empty() {
        return Err(USAGE.into());
    }
    Ok(Some(Command::FirmwareFetch(Arguments { library, ids })))
}

#[derive(Deserialize)]
struct Downloads {
    updates: BTreeMap<String, String>,
    boot_roms: BTreeMap<String, String>,
}

pub(super) fn run(arguments: Arguments) -> Result<(), String> {
    let downloads: Downloads =
        serde_json::from_str(DOWNLOADS).map_err(|error| error.to_string())?;
    let library = Library::new(arguments.library).map_err(|error| error.to_string())?;
    for id in arguments.ids {
        let firmware = library.firmware(&id).map_err(|error| error.to_string())?;
        let identity = firmware
            .update
            .as_ref()
            .ok_or_else(|| format!("{id} has no catalog update identity"))?;
        let rom = firmware.boot_rom.as_ref().and_then(|rom| {
            downloads
                .boot_roms
                .get(&rom.content.sha256)
                .map(|url| (&rom.content, url))
        });
        let has_update = library.files(&id, false).is_ok();
        if has_update && rom.is_none() {
            println!("{id}: verified existing update");
            continue;
        }

        let directory = format!(
            "{RECORD_DIRECTORY}/{}/{}",
            firmware.body_id, firmware.version
        );
        let record_path = library
            .source_record_path(&id)
            .map(Path::to_owned)
            .unwrap_or_else(|| library.path().join(&directory).join(RECORD_FILE));
        let mut record = match fs::read(&record_path) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
                .map_err(|error| format!("{}: {error}", record_path.display()))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => json!({ "id": id }),
            Err(error) => return Err(at(&record_path, error)),
        };
        if record["id"].as_str() != Some(id.as_str()) {
            return Err(format!(
                "{} belongs to another firmware",
                record_path.display()
            ));
        }
        let mut changed = !has_update;
        if has_update {
            println!("{id}: verified existing update");
        } else {
            let url = downloads
                .updates
                .get(&id)
                .ok_or_else(|| format!("{id} has no public update download"))?;
            // An older record keeps referring to its bytes until the new record is published.
            let relative_update = format!("{directory}/original/{}.DAT", identity.sha256);
            let update_path = library.path().join(&relative_update);
            download(url, identity.size, &identity.sha256, &update_path)?;
            record["source"] = json!({
                "path": relative_update,
                "size": identity.size,
                "sha256": identity.sha256,
            });
            println!("{id}: downloaded and verified {}", update_path.display());
        }
        if let Some((content, url)) = rom {
            // Firmwares that share a ROM all name the same verified file.
            let relative_rom = format!("{RECORD_DIRECTORY}/boot-rom/{}.bin", content.sha256);
            let rom_path = library.path().join(&relative_rom);
            let matches = read_encoded(&rom_path, content.size).is_ok_and(|bytes| {
                bytes.len() as u64 == content.size
                    && format!("{:x}", Sha256::digest(bytes)) == content.sha256
            });
            if !matches {
                download(url, content.size, &content.sha256, &rom_path)?;
                println!("{id}: downloaded and verified {}", rom_path.display());
            }
            let source = json!({
                "content": content,
                "source": {
                    "path": relative_rom,
                    "size": content.size,
                    "sha256": content.sha256,
                },
            });
            if record["boot_rom"] != source {
                record["boot_rom"] = source;
                changed = true;
            }
        }
        if !changed {
            continue;
        }
        let mut record_file = temporary(&record_path)?;
        serde_json::to_writer_pretty(&mut record_file, &record)
            .map_err(|error| format!("{}: {error}", record_path.display()))?;
        record_file
            .write_all(b"\n")
            .map_err(|error| at(&record_path, error))?;
        publish(record_file, &record_path)?;
    }
    Ok(())
}

fn download(url: &str, size: u64, sha256: &str, path: &Path) -> Result<(), String> {
    let response = ureq::get(url)
        .set("User-Agent", "fujimod-emulator")
        .timeout(Duration::from_secs(180))
        .call()
        .map_err(|error| format!("{url}: {error}"))?;
    write_verified(response.into_reader(), size, sha256, path)
        .map_err(|error| format!("{url}: {error}"))
}

fn write_verified(
    reader: impl io::Read,
    size: u64,
    sha256: &str,
    path: &Path,
) -> Result<(), String> {
    let mut file = temporary(path)?;
    let received = io::copy(&mut reader.take(size.saturating_add(1)), &mut file)
        .map_err(|error| at(path, error))?;
    if received != size {
        return Err(format!("expected {size} bytes, read {received}"));
    }
    file.rewind().map_err(|error| at(path, error))?;
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest).map_err(|error| at(path, error))?;
    let actual = format!("{:x}", digest.finalize());
    if actual != sha256 {
        return Err(format!("expected SHA-256 {sha256}, read {actual}"));
    }
    publish(file, path)
}

fn temporary(path: &Path) -> Result<NamedTempFile, String> {
    let parent = path.parent().expect("the library path has a directory");
    fs::create_dir_all(parent).map_err(|error| at(parent, error))?;
    NamedTempFile::new_in(parent).map_err(|error| at(parent, error))
}

fn publish(file: NamedTempFile, path: &Path) -> Result<(), String> {
    file.persist(path).map_err(|error| at(path, error.error))?;
    Ok(())
}

fn at(path: &Path, error: io::Error) -> String {
    format!("{}: {error}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invalid_download_never_replaces_the_existing_file() {
        let library = tempfile::tempdir().unwrap();
        let path = library.path().join("original").join("update.dat");
        let expected = b"verified update";
        let sha256 = format!("{:x}", Sha256::digest(expected));
        let size = expected.len() as u64;
        write_verified(&expected[..], size, &sha256, &path).unwrap();

        for invalid in [b"short".as_slice(), b"corrupt update!", b"verified update!"] {
            assert!(write_verified(invalid, size, &sha256, &path).is_err());
            assert_eq!(fs::read(&path).unwrap(), expected);
        }
    }
}
