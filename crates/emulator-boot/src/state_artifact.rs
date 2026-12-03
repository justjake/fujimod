//! Board diagnostics: readable JSON plus lossless binary payloads in the same
//! directory. These artifacts are observations, not portable VM snapshots.
use fujimod_emulator::board::Board;
use fujimod_emulator_devices::state::export::{self, Encoding, Reference, Sink};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
};

struct Writer {
    data: BufWriter<File>,
    data_path: PathBuf,
    json_temp: PathBuf,
    owns_json_temp: bool,
    name: String,
    length: u64,
    committed: bool,
}

impl Writer {
    fn new(path: &Path) -> Result<Self, String> {
        let directory = directory(path);
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("diagnostic JSON needs a UTF-8 file name")?;
        // Never overwrite a payload referenced by the previous JSON artifact.
        // Distinct writers can share a directory without sharing a data file.
        for number in 1u64.. {
            let name = format!("{stem}-data-{number:06}.bin");
            let data_path = directory.join(&name);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&data_path)
            {
                Ok(data) => {
                    return Ok(Self {
                        data: BufWriter::new(data),
                        data_path,
                        json_temp: directory.join(format!(".{stem}-{number:06}.json.tmp")),
                        owns_json_temp: false,
                        name,
                        length: 0,
                        committed: false,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("{}: {error}", data_path.display())),
            }
        }
        Err("diagnostic artifact number overflow".into())
    }

    fn commit(&mut self, path: &Path, value: &Value) -> Result<(), String> {
        self.data.flush().map_err(|error| error.to_string())?;
        self.data
            .get_ref()
            .sync_all()
            .map_err(|error| error.to_string())?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.json_temp)
            .map_err(|error| format!("{}: {error}", self.json_temp.display()))?;
        self.owns_json_temp = true;
        let mut json = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut json, value).map_err(|error| error.to_string())?;
        json.write_all(b"\n").map_err(|error| error.to_string())?;
        json.flush().map_err(|error| error.to_string())?;
        json.get_ref()
            .sync_all()
            .map_err(|error| error.to_string())?;
        std::fs::rename(&self.json_temp, path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        self.owns_json_temp = false;
        self.committed = true;
        Ok(())
    }
}

impl Sink for Writer {
    fn store(&mut self, encoding: Encoding, bytes: &[u8]) -> Result<Reference, String> {
        let end = self
            .length
            .checked_add(bytes.len() as u64)
            .ok_or("diagnostic binary size overflow")?;
        self.data
            .write_all(bytes)
            .map_err(|error| format!("{}: {error}", self.data_path.display()))?;
        let reference = Reference {
            path: self.name.clone(),
            offset: self.length,
            length: bytes.len(),
            encoding,
        };
        self.length = end;
        Ok(reference)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if !self.committed || self.length == 0 {
            let _ = std::fs::remove_file(&self.data_path);
        }
        if self.owns_json_temp {
            let _ = std::fs::remove_file(&self.json_temp);
        }
    }
}

fn directory(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Atomically replace the JSON only after every binary payload is written.
/// Older payload files are retained: readers of the old JSON stay valid.
pub fn write_with(
    path: &Path,
    export: impl FnOnce(&mut dyn Sink) -> Result<Value, String>,
) -> Result<Value, String> {
    let mut writer = Writer::new(path)?;
    let value = export(&mut writer)?;
    let value = export::compact(value, &mut writer)?;
    writer.commit(path, &value)?;
    Ok(value)
}

pub fn write_board(path: &Path, board: &Board) -> Result<Value, String> {
    write_with(path, |sink| board.export_state(sink))
}

/// Compatibility for a runner that already owns its diagnostic JSON value.
pub fn write_value(path: &Path, value: Value) -> Result<Value, String> {
    write_with(path, |sink| export::compact(value, sink))
}

/// Lazily load selected fields. Open data files are reused across references.
/// Prefer this to expanding a whole flash overlay back into JSON numbers.
pub struct Reader {
    directory: PathBuf,
    files: BTreeMap<String, File>,
}
impl Reader {
    pub fn new(json_path: &Path) -> Result<Self, String> {
        Ok(Self {
            directory: directory(json_path)
                .canonicalize()
                .map_err(|error| error.to_string())?,
            files: BTreeMap::new(),
        })
    }

    pub fn bytes(&mut self, reference: &Reference) -> Result<Vec<u8>, String> {
        let mut components = Path::new(&reference.path).components();
        if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
            return Err("diagnostic payload path must be a file in the JSON directory".into());
        }
        if !self.files.contains_key(&reference.path) {
            let path = self
                .directory
                .join(&reference.path)
                .canonicalize()
                .map_err(|error| error.to_string())?;
            if path.parent() != Some(self.directory.as_path()) {
                return Err("diagnostic payload resolves outside the JSON directory".into());
            }
            let file = File::open(path).map_err(|error| error.to_string())?;
            if !file
                .metadata()
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err("diagnostic payload is not a regular file".into());
            }
            self.files.insert(reference.path.clone(), file);
        }
        let file = self.files.get_mut(&reference.path).unwrap();
        let size = file.metadata().map_err(|error| error.to_string())?.len();
        let end = reference
            .offset
            .checked_add(reference.length as u64)
            .ok_or("diagnostic payload range overflow")?;
        if end > size {
            return Err("diagnostic payload extends beyond its file".into());
        }
        file.seek(SeekFrom::Start(reference.offset))
            .map_err(|error| error.to_string())?;
        let mut bytes = vec![0; reference.length];
        file.read_exact(&mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }

    pub fn expand(&mut self, value: Value) -> Result<Value, String> {
        export::expand(value, &mut |reference| self.bytes(reference))
    }
}

/// Read all fields, including legacy inline artifacts. This can allocate large
/// arrays; use `Reader::expand` on a selected field for routine inspection.
pub fn read(path: &Path) -> Result<Value, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let value = serde_json::from_reader(BufReader::new(file)).map_err(|error| error.to_string())?;
    Reader::new(path)?.expand(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "fujimod-state-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn json(&self) -> PathBuf {
            self.0.join("board-state.json")
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn binary_artifact_round_trip_and_selected_reads() {
        let dir = Directory::new();
        let original = json!({"flash":vec![239u8;4096],"pixels":vec![42u8;2048],"inline":vec![7u8;128],"register":123});
        let value = write_value(&dir.json(), original.clone()).unwrap();
        assert!(std::fs::metadata(dir.json()).unwrap().len() < 2500);
        let reference: Reference =
            serde_json::from_value(value["flash"]["$binary"].clone()).unwrap();
        let mut reader = Reader::new(&dir.json()).unwrap();
        assert_eq!(reader.bytes(&reference).unwrap(), vec![239u8; 4096]);
        assert_eq!(
            reader.expand(value["pixels"].clone()).unwrap(),
            original["pixels"]
        );
        assert_eq!(read(&dir.json()).unwrap(), original);
    }

    #[test]
    fn replacing_metadata_preserves_old_payloads_and_failed_exports() {
        let dir = Directory::new();
        let first = write_value(&dir.json(), json!(vec![1u8; 256])).unwrap();
        let before = std::fs::read(dir.json()).unwrap();
        let count = std::fs::read_dir(&dir.0).unwrap().count();
        let failure = write_with(&dir.json(), |sink| {
            export::bytes(sink, &[9; 256])?;
            Err("device export failed".into())
        });
        assert!(failure.is_err());
        assert_eq!(std::fs::read(dir.json()).unwrap(), before);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), count);
        write_value(&dir.json(), json!(vec![2u8; 256])).unwrap();
        assert_eq!(
            Reader::new(&dir.json()).unwrap().expand(first).unwrap(),
            json!(vec![1u8; 256])
        );
        assert_eq!(read(&dir.json()).unwrap(), json!(vec![2u8; 256]));
    }

    #[test]
    fn inline_legacy_values_need_no_binary_file() {
        let dir = Directory::new();
        let value = json!({"registers":[1,2,3]});
        write_value(&dir.json(), value.clone()).unwrap();
        assert_eq!(read(&dir.json()).unwrap(), value);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn reader_refuses_traversal_and_truncated_or_overflowing_ranges() {
        let dir = Directory::new();
        let value = write_value(&dir.json(), json!(vec![0u8; 256])).unwrap();
        let reference: Reference = serde_json::from_value(value["$binary"].clone()).unwrap();
        let mut reader = Reader::new(&dir.json()).unwrap();
        for path in ["../secret", "/secret", "a/b", ""] {
            assert!(
                reader
                    .bytes(&Reference {
                        path: path.into(),
                        ..reference.clone()
                    })
                    .is_err()
            );
        }
        assert!(
            reader
                .bytes(&Reference {
                    length: 257,
                    ..reference.clone()
                })
                .is_err()
        );
        assert!(
            reader
                .bytes(&Reference {
                    offset: u64::MAX,
                    ..reference
                })
                .is_err()
        );
    }
}
