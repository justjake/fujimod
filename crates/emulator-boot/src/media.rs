//! Explicit SD card media for native emulator sessions.
use fujimod_emulator_devices::parts::sd_card::{Card, Options, SECTOR};
use fujimod_emulator_session::Session;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write as _},
    path::{Path, PathBuf},
};

/// Bounds backing storage even when the image describes a large sparse volume.
const MAX_NONZERO_SECTORS: usize = 1 << 21;
const SCAN_CHUNK: usize = 4 << 20;
/// Total bytes of caller files on the in-memory volume. An X-Processor 5 update file is about
/// 105 MiB, and the stock updater reads it from this volume.
const MAX_FILE_BYTES: u64 = 256 << 20;

/// Load an image into an independent sparse medium. The source is opened read-only.
pub fn read_image(path: &Path) -> Result<Card, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let length = file
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if length == 0 || length % SECTOR as u64 != 0 {
        return Err(format!(
            "{}: {length} bytes is not a whole number of 512-byte sectors",
            path.display()
        ));
    }
    let sectors = u32::try_from(length / SECTOR as u64).map_err(|_| {
        format!(
            "{}: {length} bytes is over the 2 TiB card limit",
            path.display()
        )
    })?;
    let mut card = Card::new(Options {
        sectors,
        max_dirty_sectors: MAX_NONZERO_SECTORS,
    })
    .map_err(|e| format!("{}: card of {length} bytes refused: {e}", path.display()))?;
    let mut buffer = vec![0u8; SCAN_CHUNK];
    let mut offset = 0u64;
    let mut kept = 0usize;
    while offset < length {
        // A sparse image (a 128 GB card holding a few megabytes) is mostly holes: go to the
        // next stored bytes instead of reading the zeros between them.
        match next_data(&file, offset) {
            Some(data) if data >= length => break,
            Some(data) if data > offset => {
                offset = data - data % SECTOR as u64;
                file.seek(SeekFrom::Start(offset))
                    .map_err(|e| format!("{}: {e}", path.display()))?;
            }
            _ => {}
        }
        let size = (length - offset).min(SCAN_CHUNK as u64) as usize;
        file.read_exact(&mut buffer[..size])
            .map_err(|e| format!("{}: {e}", path.display()))?;
        for (index, sector) in buffer[..size].chunks(SECTOR).enumerate() {
            if sector.iter().any(|byte| *byte != 0) {
                kept += 1;
                if kept > MAX_NONZERO_SECTORS {
                    return Err(format!(
                        "{}: more than {MAX_NONZERO_SECTORS} nonzero sectors",
                        path.display()
                    ));
                }
                card.write_bytes(offset + (index * SECTOR) as u64, sector)?;
            }
        }
        offset += size as u64;
    }
    Ok(card)
}

/// The contents of one file a host puts on an SD card: a host file, or bytes the
/// host already holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardFile {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

impl From<PathBuf> for CardFile {
    fn from(path: PathBuf) -> Self {
        Self::Path(path)
    }
}

impl From<Vec<u8>> for CardFile {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}

/// One card a host puts in an SD slot before the camera starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardInsert {
    /// Whether the card is in the slot at power-on.
    pub present: bool,
    /// Whether the card's write-protect contact is asserted.
    pub write_protected: bool,
    /// A raw card image, opened read-only; `files` are merged into it.
    pub image: Option<PathBuf>,
    /// Files by their path on the card.
    pub files: Vec<(String, CardFile)>,
}

impl Default for CardInsert {
    fn default() -> Self {
        Self {
            present: true,
            write_protected: false,
            image: None,
            files: Vec::new(),
        }
    }
}

impl CardInsert {
    /// A present, writable card holding these files.
    pub fn with_files(files: Vec<(String, CardFile)>) -> Self {
        Self {
            files,
            ..Self::default()
        }
    }

    /// Whether the card changes nothing the run would build: present,
    /// writable, with no image and no files.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The offset of the first stored byte at or after `offset`: the file's length when only a hole
/// follows, `None` when the file system cannot say (the caller then reads everything).
#[cfg(target_os = "macos")]
fn next_data(file: &File, offset: u64) -> Option<u64> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn lseek(descriptor: i32, offset: i64, whence: i32) -> i64;
    }
    const SEEK_DATA: i32 = 4;
    // SAFETY: lseek takes no pointers; the descriptor is open for the life of `file`. The
    // caller seeks explicitly before its next read, so the moved position is not relied on.
    let found = unsafe { lseek(file.as_raw_fd(), i64::try_from(offset).ok()?, SEEK_DATA) };
    if found >= 0 {
        return u64::try_from(found).ok();
    }
    // ENXIO: no data after `offset`.
    (std::io::Error::last_os_error().raw_os_error() == Some(6))
        .then(|| file.metadata().map(|m| m.len()).ok())
        .flatten()
}
#[cfg(not(target_os = "macos"))]
fn next_data(_file: &File, _offset: u64) -> Option<u64> {
    None
}

/// Read caller-supplied SD card files before editing the selected medium.
pub fn read_files(files: &[(String, CardFile)]) -> Result<Vec<(String, Vec<u8>)>, String> {
    read_files_within(files, MAX_FILE_BYTES)
}

fn read_files_within(
    files: &[(String, CardFile)],
    bound: u64,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut total = 0u64;
    let mut seen = std::collections::BTreeSet::new();
    files
        .iter()
        .map(|(name, source)| {
            if !seen.insert(name.to_ascii_uppercase()) {
                return Err(format!("SD card file {name} is named twice"));
            }
            let bytes = match source {
                CardFile::Bytes(bytes) => {
                    if bytes.len() as u64 > bound - total {
                        return Err(format!("SD card files exceed {} MiB total", bound >> 20));
                    }
                    bytes.clone()
                }
                CardFile::Path(path) => {
                    let mut file =
                        File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
                    let mut bytes = Vec::new();
                    Read::by_ref(&mut file)
                        .take(bound - total + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    bytes
                }
            };
            total += bytes.len() as u64;
            if total > bound {
                return Err(format!("SD card files exceed {} MiB total", bound >> 20));
            }
            Ok((name.clone(), bytes))
        })
        .collect()
}

/// Load an image or merge files into the primary modeled SD card slot.
pub fn attach(
    session: &mut Session,
    image: Option<&Path>,
    files: &[(String, CardFile)],
) -> Result<(), String> {
    if image.is_none() && files.is_empty() {
        return Ok(());
    }
    let slot = session
        .contacts
        .keys()
        .next()
        .cloned()
        .ok_or("board has no modeled SD card slot")?;
    let medium = image.map(read_image).transpose()?;
    session.install_card_files(&slot, medium, &read_files(files)?)
}

/// Put a host's card into a board's one modeled SD slot after it opens: its
/// image and files, then its presence and write protection.
pub fn insert(session: &mut Session, card: &CardInsert) -> Result<(), String> {
    attach(session, card.image.as_deref(), &card.files)?;
    if card.present && !card.write_protected {
        return Ok(());
    }
    let slot = session
        .contacts
        .keys()
        .next()
        .cloned()
        .ok_or("board has no modeled SD card slot")?;
    let medium = session.card_medium(&slot)?;
    session
        .insert_card(&slot, medium, card.present, card.write_protected)
        .map(|_| ())
}

/// Write every sector of `current` that differs from `original` (the medium loaded from `path`)
/// back into the image file at its own offset. The file keeps its length: it is opened for
/// writing without creating or truncating it, and both media must have the file's size.
/// Returns the number of sectors written.
pub fn write_back(path: &Path, original: &Card, current: &Card) -> Result<usize, String> {
    let error = |e: std::io::Error| format!("{}: {e}", path.display());
    if current.sectors() != original.sectors() {
        return Err(format!(
            "{}: the card has {} sectors and the image {}; not written back",
            path.display(),
            current.sectors(),
            original.sectors()
        ));
    }
    let length = std::fs::metadata(path).map_err(error)?.len();
    if length != u64::from(original.sectors()) * SECTOR as u64 {
        return Err(format!(
            "{}: the image changed size during the run; not written back",
            path.display()
        ));
    }
    let mut changed: Vec<u32> = original
        .nonzero_sectors()
        .map(|(lba, _)| lba)
        .chain(current.nonzero_sectors().map(|(lba, _)| lba))
        .collect();
    changed.sort_unstable();
    changed.dedup();
    changed.retain(|&lba| original.sector(lba).ok() != current.sector(lba).ok());
    if changed.is_empty() {
        return Ok(0);
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(error)?;
    for &lba in &changed {
        file.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .map_err(error)?;
        file.write_all(current.sector(lba)?).map_err(error)?;
    }
    file.sync_all().map_err(error)?;
    Ok(changed.len())
}

/// Write `card` into a new image file at `path`: the file has the card's size and holds every
/// nonzero sector at its own offset, the rest left sparse. An existing file is replaced.
/// Returns the number of sectors written.
pub fn save(path: &Path, card: &Card) -> Result<usize, String> {
    let error = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = File::create(path).map_err(error)?;
    file.set_len(u64::from(card.sectors()) * SECTOR as u64)
        .map_err(error)?;
    let mut written = 0;
    for (lba, sector) in card.nonzero_sectors() {
        file.seek(SeekFrom::Start(u64::from(lba) * SECTOR as u64))
            .map_err(error)?;
        file.write_all(sector).map_err(error)?;
        written += 1;
    }
    file.sync_all().map_err(error)?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caller_files_are_read_up_to_the_total_bound() {
        let directory =
            std::env::temp_dir().join(format!("media-read-files-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let (first, second) = (directory.join("a.bin"), directory.join("b.bin"));
        std::fs::write(&first, vec![0x11u8; 3 << 20]).unwrap();
        std::fs::write(&second, vec![0x22u8; 2 << 20]).unwrap();
        let files = [
            ("A.BIN".to_string(), CardFile::from(first)),
            ("B.BIN".to_string(), CardFile::from(second)),
        ];
        let read = read_files_within(&files, 5 << 20).unwrap();
        assert_eq!(
            read.iter()
                .map(|(name, bytes)| (name.as_str(), bytes.len()))
                .collect::<Vec<_>>(),
            [("A.BIN", 3 << 20), ("B.BIN", 2 << 20)]
        );
        let error = read_files_within(&files, (5 << 20) - 1).unwrap_err();
        assert_eq!(error, "SD card files exceed 4 MiB total");
        // An X-Processor 5 update file (about 105 MiB) fits the shipped bound.
        const _: () = assert!(MAX_FILE_BYTES >= 128 << 20);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn save_replaces_the_file_with_the_card_size_and_its_nonzero_sectors() {
        let directory = std::env::temp_dir().join(format!("media-save-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("card.img");
        std::fs::write(&path, vec![0xeeu8; 16 * SECTOR]).unwrap();
        let mut card = Card::new(Options {
            sectors: 0x40_0000,
            max_dirty_sectors: 8,
        })
        .unwrap();
        card.write_bytes(3 * SECTOR as u64, &[0x33u8; SECTOR])
            .unwrap();
        card.write_bytes(7 * SECTOR as u64, &[0x77u8; SECTOR])
            .unwrap();
        card.write_bytes(7 * SECTOR as u64, &[0u8; SECTOR]).unwrap();
        assert_eq!(save(&path, &card).unwrap(), 1);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 2 << 30);
        let mut saved = vec![0u8; 16 * SECTOR];
        File::open(&path).unwrap().read_exact(&mut saved).unwrap();
        let mut expected = vec![0u8; 16 * SECTOR];
        expected[3 * SECTOR..4 * SECTOR].fill(0x33);
        assert_eq!(saved, expected);
        // The saved image reads back as the same card.
        assert_eq!(
            read_image(&path).unwrap().sector(3).unwrap(),
            card.sector(3).unwrap()
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn write_back_writes_only_changed_sectors_and_keeps_the_length() {
        let directory =
            std::env::temp_dir().join(format!("media-write-back-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("card.img");
        // The smallest SDHC card the model accepts: 2 GiB, sparse on the host.
        let length = 2u64 << 30;
        let mut file = File::create(&path).unwrap();
        file.set_len(length).unwrap();
        for (lba, byte) in [(0u64, 1u8), (5, 5), (9, 9)] {
            file.seek(SeekFrom::Start(lba * SECTOR as u64)).unwrap();
            file.write_all(&[byte]).unwrap();
        }
        drop(file);
        let original = read_image(&path).unwrap();
        let mut current = original.clone();
        current
            .write_bytes(5 * SECTOR as u64, &[0u8; SECTOR])
            .unwrap();
        current
            .write_bytes(20 * SECTOR as u64, &[0x20u8; SECTOR])
            .unwrap();
        assert_eq!(write_back(&path, &original, &current).unwrap(), 2);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), length);
        let mut written = vec![0u8; 32 * SECTOR];
        File::open(&path).unwrap().read_exact(&mut written).unwrap();
        assert_eq!(written[0], 1);
        assert_eq!(written[5 * SECTOR], 0);
        assert_eq!(written[9 * SECTOR], 9);
        assert!(
            written[20 * SECTOR..21 * SECTOR]
                .iter()
                .all(|byte| *byte == 0x20)
        );
        assert_eq!(write_back(&path, &current, &current).unwrap(), 0);
        let small = Card::new(Options {
            sectors: 0x40_0400,
            max_dirty_sectors: 8,
        })
        .unwrap();
        assert!(
            write_back(&path, &original, &small)
                .unwrap_err()
                .contains("sectors")
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
