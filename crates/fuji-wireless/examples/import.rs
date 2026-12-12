//! Durable PC AUTO SAVE caller. See examples/README.md for usage and recovery.
#[path = "import/discovery.rs"]
mod discovery;
use fujimod_fuji_wireless::{
    Client, Error, PTP_PORT, Photo, Result, connect,
    discovery::Purpose,
    import::{self, Destination},
};
use fujimod_photo_metadata::{GeotagOptions, GeotagOutcome, Track};
use futures_lite::io::AssertAsync;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
fn err(e: impl std::fmt::Display) -> Error {
    Error::Destination(e.to_string())
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Identity {
    camera: String,
    photo: Photo,
}
#[derive(Clone, Serialize, Deserialize)]
struct State {
    identity: Identity,
    offset: u32,
    sha256: String,
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    identity: Identity,
    output: String,
    size: u64,
    sha256: String,
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn key(id: &Identity) -> Result<String> {
    Ok(digest(&serde_json::to_vec(id).map_err(err)?))
}
fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .take(80)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if name.is_empty() {
        "photo".into()
    } else {
        name
    }
}
fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        File::open(path).and_then(|f| f.sync_all()).map_err(err)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().ok_or_else(|| err("state parent missing"))?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    serde_json::to_writer(&mut temp, value).map_err(err)?;
    temp.as_file().sync_all().map_err(err)?;
    temp.persist(path).map_err(err)?;
    sync_directory(parent)
}
fn hash_prefix(file: &mut File, length: u64) -> Result<Sha256> {
    file.seek(SeekFrom::Start(0)).map_err(err)?;
    let mut digest = Sha256::new();
    let mut remaining = length;
    let mut buffer = [0; 65536];
    while remaining > 0 {
        let n = (remaining as usize).min(buffer.len());
        file.read_exact(&mut buffer[..n]).map_err(err)?;
        digest.update(&buffer[..n]);
        remaining -= n as u64;
    }
    Ok(digest)
}
struct Active {
    file: File,
    state: State,
    hasher: Sha256,
    key: String,
}
struct Disk {
    root: PathBuf,
    staging: PathBuf,
    active: Option<Active>,
    track: Option<Track>,
    options: GeotagOptions,
}
impl Disk {
    fn new(root: PathBuf, track: Option<Track>, options: GeotagOptions) -> Result<Self> {
        fs::create_dir_all(&root).map_err(err)?;
        let staging = root.join(".fujimod-import");
        fs::create_dir_all(&staging).map_err(err)?;
        Ok(Self {
            root,
            staging,
            active: None,
            track,
            options,
        })
    }
    fn receipt(&self, id: &Identity) -> Result<Receipt> {
        let k = key(id)?;
        let receipt: Receipt = serde_json::from_slice(
            &fs::read(self.staging.join(format!("{k}.saved.json"))).map_err(err)?,
        )
        .map_err(err)?;
        let expected = format!("{k}-{}", safe_name(&id.photo.filename));
        if receipt.identity != *id || receipt.output != expected {
            return Err(err("receipt identity mismatch"));
        }
        let metadata = fs::metadata(self.root.join(&receipt.output)).map_err(err)?;
        if !metadata.is_file() || metadata.len() != receipt.size {
            return Err(err("saved output size mismatch"));
        }
        Ok(receipt)
    }
}
impl Destination for Disk {
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        self.receipt(&Identity {
            camera: camera.into(),
            photo: photo.clone(),
        })
        .is_ok()
    }
    async fn resume(&mut self, camera: &str, photo: &Photo) -> Result<u32> {
        let identity = Identity {
            camera: camera.into(),
            photo: photo.clone(),
        };
        let k = key(&identity)?;
        let part = self.staging.join(format!("{k}.part"));
        let checkpoint = self.staging.join(format!("{k}.json"));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&part)
            .map_err(err)?;
        let state = match fs::read(&checkpoint) {
            Ok(bytes) => {
                let state: State = serde_json::from_slice(&bytes).map_err(err)?;
                if state.identity != identity || state.offset > photo.size {
                    return Err(err("invalid resume identity or offset"));
                }
                state
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State {
                identity,
                offset: 0,
                sha256: digest(&[]),
            },
            Err(e) => return Err(err(e)),
        };
        if file.metadata().map_err(err)?.len() < u64::from(state.offset) {
            return Err(err("partial file is shorter than checkpoint"));
        }
        let hasher = hash_prefix(&mut file, u64::from(state.offset))?;
        if format!("{:x}", hasher.clone().finalize()) != state.sha256 {
            return Err(err("partial file digest mismatch; preserve for inspection"));
        }
        file.set_len(u64::from(state.offset)).map_err(err)?;
        file.sync_all().map_err(err)?;
        let offset = state.offset;
        atomic_json(&checkpoint, &state)?;
        self.active = Some(Active {
            file,
            state,
            hasher,
            key: k,
        });
        Ok(offset)
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| err("no active transfer"))?;
        if offset != active.state.offset {
            return Err(err("nonsequential transfer"));
        }
        let end = offset
            .checked_add(u32::try_from(bytes.len()).map_err(err)?)
            .ok_or_else(|| err("offset overflow"))?;
        if end > active.state.identity.photo.size {
            return Err(err("transfer exceeds original size"));
        }
        active
            .file
            .seek(SeekFrom::Start(u64::from(offset)))
            .map_err(err)?;
        active.file.write_all(bytes).map_err(err)?;
        active.file.sync_all().map_err(err)?;
        active.hasher.update(bytes);
        let mut state = active.state.clone();
        state.offset = end;
        state.sha256 = format!("{:x}", active.hasher.clone().finalize());
        atomic_json(&self.staging.join(format!("{}.json", active.key)), &state)?;
        active.state = state;
        Ok(())
    }
    async fn complete(&mut self, camera: &str, photo: &Photo) -> Result<()> {
        let active = self
            .active
            .as_mut()
            .ok_or_else(|| err("no active transfer"))?;
        if active.state.identity.camera != camera
            || active.state.identity.photo != *photo
            || active.state.offset != photo.size
        {
            return Err(err("incomplete or changed original"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.root).map_err(err)?;
        active.file.seek(SeekFrom::Start(0)).map_err(err)?;
        let geotag_eligible = photo.size <= 256 * 1024 * 1024
            && photo
                .filename
                .rsplit_once('.')
                .is_some_and(|(_, extension)| {
                    matches!(
                        extension.to_ascii_lowercase().as_str(),
                        "jpg" | "jpeg" | "hif" | "heic" | "heif" | "raf" | "tif" | "tiff"
                    )
                });
        let mut hash = active.state.sha256.clone();
        if let Some(track) = &self.track
            && geotag_eligible
        {
            let mut bytes = Vec::new();
            active.file.read_to_end(&mut bytes).map_err(err)?;
            match track.geotag(&bytes, self.options) {
                Ok(GeotagOutcome::Written(out)) => {
                    hash = digest(&out);
                    temp.write_all(&out).map_err(err)?;
                }
                Ok(GeotagOutcome::Skipped(reason)) => {
                    eprintln!("{}: GPS skipped ({reason:?})", safe_name(&photo.filename));
                    temp.write_all(&bytes).map_err(err)?;
                }
                Err(e) => {
                    eprintln!(
                        "{}: GPS unavailable ({e}); preserving original",
                        safe_name(&photo.filename)
                    );
                    temp.write_all(&bytes).map_err(err)?;
                }
            }
        } else {
            std::io::copy(&mut active.file, &mut temp).map_err(err)?;
        }
        temp.as_file().sync_all().map_err(err)?;
        let size = temp.as_file().metadata().map_err(err)?.len();
        let changed = hash != active.state.sha256;
        let output = format!("{}-{}", active.key, safe_name(&photo.filename));
        let target = self.root.join(&output);
        match temp.persist_noclobber(&target) {
            Ok(_) => {}
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                let mut existing = File::open(&target).map_err(err)?;
                if existing.metadata().map_err(err)?.len() != size
                    || format!("{:x}", hash_prefix(&mut existing, size)?.finalize()) != hash
                {
                    return Err(err("output collision: refusing overwrite"));
                }
            }
            Err(e) => return Err(err(e)),
        }
        sync_directory(&self.root)?;
        let receipt = Receipt {
            identity: active.state.identity.clone(),
            output,
            size,
            sha256: hash,
        };
        atomic_json(
            &self.staging.join(format!("{}.saved.json", active.key)),
            &receipt,
        )?;
        let completed_key = active.key.clone();
        // Close the source first so cleanup works on Windows as well as Unix.
        self.active = None;
        if !changed {
            fs::remove_file(self.staging.join(format!("{completed_key}.part"))).map_err(err)?;
            fs::remove_file(self.staging.join(format!("{completed_key}.json"))).map_err(err)?;
            sync_directory(&self.staging)?;
        }
        Ok(())
    }
}
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    const NAME: &str = "FUJIMOD";
    if args == ["--register"] {
        let camera = discovery::wait(Purpose::Register, NAME)?;
        eprintln!("Answered registration from {camera} as {NAME}");
        return Ok(());
    }
    if (args.len() != 2 && args.len() != 5) || args[0] == "--register" {
        return Err("usage: import --register | (HOST:PORT | --listen) DIRECTORY [TRACK.gpx UTC_OFFSET_SECONDS CLOCK_CORRECTION_SECONDS]".into());
    }
    let (track, options) = if args.len() == 5 {
        (
            Some(Track::from_gpx(&fs::read(&args[2])?)?),
            GeotagOptions {
                fallback_utc_offset_seconds: Some(args[3].parse()?),
                clock_correction_seconds: args[4].parse()?,
                max_gap_seconds: 300,
                ..Default::default()
            },
        )
    } else {
        (None, GeotagOptions::default())
    };
    let mut disk = Disk::new(PathBuf::from(&args[1]), track, options)?;
    let addresses: Vec<_> = if args[0] == "--listen" {
        vec![(discovery::wait(Purpose::Import, NAME)?, PTP_PORT).into()]
    } else {
        args[0].to_socket_addrs()?.collect()
    };
    if addresses.is_empty() {
        return Err("no socket addresses".into());
    }
    let started = Instant::now();
    let stream = loop {
        let mut connected = None;
        for address in &addresses {
            if let Ok(s) = TcpStream::connect_timeout(address, Duration::from_secs(3)) {
                connected = Some(s);
                break;
            }
        }
        if let Some(s) = connected {
            break s;
        }
        if started.elapsed() > Duration::from_secs(600) {
            return Err("camera connection timed out".into());
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    futures_lite::future::block_on(async {
        let client = Client {
            name: NAME.into(),
            guid: *b"fujimod-import-1",
        };
        let (session, camera) = connect(AssertAsync::new(stream), &client).await?;
        let camera_id = camera.name;
        let result = import::receive(session, &camera_id, &mut disk, |p| {
            eprint!(
                "\rSaved {}/{}; {} / {} bytes",
                p.saved, p.total, p.bytes, p.size
            );
            true
        })
        .await?;
        eprintln!("\nImported {} photos", result.saved);
        Ok::<_, Error>(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn photo(name: &str, size: u32) -> Photo {
        Photo {
            filename: name.into(),
            capture_date: "20260101T000000".into(),
            size,
        }
    }
    #[test]
    fn interrupted_resume_checks_prefix_and_preserves_receipt_identity() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let p = photo("../../DCIM\\evil.jpg", 6);
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert_eq!(disk.resume("camera-a", &p).await.unwrap(), 0);
            disk.write(0, b"abc").await.unwrap();
            drop(disk);
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert_eq!(disk.resume("camera-a", &p).await.unwrap(), 3);
            disk.write(3, b"def").await.unwrap();
            disk.complete("camera-a", &p).await.unwrap();
            assert!(disk.saved("camera-a", &p));
            assert!(!disk.saved("camera-b", &p));
            let receipt = disk
                .receipt(&Identity {
                    camera: "camera-a".into(),
                    photo: p.clone(),
                })
                .unwrap();
            assert!(!receipt.output.contains('/') && !receipt.output.contains('\\'));
            assert_eq!(
                fs::read(dir.path().join(receipt.output)).unwrap(),
                b"abcdef"
            );
        });
    }
    #[test]
    fn corruption_and_collisions_fail_without_overwriting() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let p = photo("same.jpg", 3);
            let identity = Identity {
                camera: "c".into(),
                photo: p.clone(),
            };
            let k = key(&identity).unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            disk.resume("c", &p).await.unwrap();
            disk.write(0, b"abc").await.unwrap();
            drop(disk);
            fs::write(
                dir.path().join(".fujimod-import").join(format!("{k}.part")),
                b"bad",
            )
            .unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert!(disk.resume("c", &p).await.is_err());
            fs::write(
                dir.path().join(".fujimod-import").join(format!("{k}.part")),
                b"abc",
            )
            .unwrap();
            assert_eq!(disk.resume("c", &p).await.unwrap(), 3);
            let target = dir.path().join(format!("{k}-same.jpg"));
            fs::write(&target, b"existing").unwrap();
            assert!(disk.complete("c", &p).await.is_err());
            assert_eq!(fs::read(target).unwrap(), b"existing");
            assert!(!disk.saved("c", &p));
        });
    }
    #[test]
    fn uncommitted_tail_is_discarded_and_published_output_recovers() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let p = photo("image.jpg", 3);
            let identity = Identity {
                camera: "c".into(),
                photo: p.clone(),
            };
            let k = key(&identity).unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            disk.resume("c", &p).await.unwrap();
            disk.write(0, b"abc").await.unwrap();
            drop(disk);
            let part = dir.path().join(".fujimod-import").join(format!("{k}.part"));
            OpenOptions::new()
                .append(true)
                .open(&part)
                .unwrap()
                .write_all(b"uncommitted")
                .unwrap();
            let mut disk = Disk::new(dir.path().into(), None, GeotagOptions::default()).unwrap();
            assert_eq!(disk.resume("c", &p).await.unwrap(), 3);
            assert_eq!(fs::metadata(part).unwrap().len(), 3);
            fs::write(dir.path().join(format!("{k}-image.jpg")), b"abc").unwrap();
            disk.complete("c", &p).await.unwrap();
            assert!(disk.saved("c", &p));
        });
    }
    #[test]
    fn geotag_skip_keeps_original_and_original_size_receipt() {
        futures_lite::future::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let bytes = b"\xff\xd8\xff\xd9";
            let p = photo("image.jpg", bytes.len() as u32);
            let track = Track::new(vec![]).unwrap();
            let mut disk =
                Disk::new(dir.path().into(), Some(track), GeotagOptions::default()).unwrap();
            disk.resume("c", &p).await.unwrap();
            disk.write(0, bytes).await.unwrap();
            disk.complete("c", &p).await.unwrap();
            let receipt = disk
                .receipt(&Identity {
                    camera: "c".into(),
                    photo: p.clone(),
                })
                .unwrap();
            assert_eq!(receipt.identity.photo.size, p.size);
            assert_eq!(fs::read(dir.path().join(receipt.output)).unwrap(), bytes);
        });
    }
}

#[cfg(test)]
mod geotag_write_test {
    use super::*;
    #[test]
    fn rewritten_size_never_replaces_original_receipt_size() {
        futures_lite::future::block_on(async {
            use fujimod_photo_metadata::{CaptureTime, Location, TrackPoint};
            let dir = tempfile::tempdir().unwrap();
            let bytes = b"\xff\xd8\xff\xd9";
            let photo = Photo {
                filename: "image.jpg".into(),
                capture_date: String::new(),
                size: 4,
            };
            let track = Track::new(vec![TrackPoint {
                unix_seconds: 0,
                nanosecond: 0,
                location: Location {
                    latitude: 10.0,
                    longitude: 20.0,
                    altitude_meters: None,
                },
            }])
            .unwrap();
            let options = GeotagOptions {
                capture_time: Some(
                    CaptureTime::parse("1970:01:01 00:00:00", Some("+00:00"), None).unwrap(),
                ),
                ..Default::default()
            };
            let mut disk = Disk::new(dir.path().into(), Some(track), options).unwrap();
            disk.resume("c", &photo).await.unwrap();
            disk.write(0, bytes).await.unwrap();
            disk.complete("c", &photo).await.unwrap();
            let receipt = disk
                .receipt(&Identity {
                    camera: "c".into(),
                    photo: photo.clone(),
                })
                .unwrap();
            assert_eq!(receipt.identity.photo.size, 4);
            assert!(receipt.size > 4);
            let original_key = key(&receipt.identity).unwrap();
            assert_eq!(
                fs::read(disk.staging.join(format!("{original_key}.part"))).unwrap(),
                bytes
            );
            assert!(disk.saved("c", &photo));
        });
    }
}

#[cfg(test)]
mod efficient_receipts_test {
    use super::*;
    #[test]
    fn listing_uses_receipt_size_and_removes_duplicate_original() {
        futures_lite::future::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let photo = Photo {
                filename: "photo.jpg".into(),
                capture_date: String::new(),
                size: 3,
            };
            let id = Identity {
                camera: "camera".into(),
                photo: photo.clone(),
            };
            let k = key(&id).unwrap();
            let mut disk =
                Disk::new(directory.path().into(), None, GeotagOptions::default()).unwrap();
            disk.resume("camera", &photo).await.unwrap();
            disk.write(0, b"abc").await.unwrap();
            disk.complete("camera", &photo).await.unwrap();
            assert!(!disk.staging.join(format!("{k}.part")).exists());
            assert!(!disk.staging.join(format!("{k}.json")).exists());
            let receipt = disk.receipt(&id).unwrap();
            assert_eq!(receipt.sha256, digest(b"abc"));
            // Listing intentionally does not rehash unchanged-size files. A
            // full digest comparison is reserved for publication conflicts.
            fs::write(disk.root.join(&receipt.output), b"xyz").unwrap();
            assert!(disk.saved("camera", &photo));
            fs::write(disk.root.join(&receipt.output), b"longer").unwrap();
            assert!(!disk.saved("camera", &photo));
        });
    }
}
