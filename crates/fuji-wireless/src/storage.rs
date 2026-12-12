//! Resumable file destination for PC AUTO SAVE and gallery downloads.
//! These operations use blocking filesystem calls. Run on a worker thread.
//! Give each store an application-controlled directory on a local filesystem.
pub mod library;
use crate::{Error, Photo, Result, import::Destination};
use fujimod_photo_metadata::{GeotagOptions, GeotagOutcome, SkipReason, Track};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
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
    let bytes = serde_json::to_vec(value).map_err(err)?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(err("import record too large"));
    }
    temp.write_all(&bytes).map_err(err)?;
    temp.as_file().sync_all().map_err(err)?;
    temp.persist(path).map_err(err)?;
    sync_directory(parent)
}
fn open_private(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        options.mode(0o600).custom_flags(flags.bits() as i32);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0).custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path).map_err(err)?;
    let metadata = file.metadata().map_err(err)?;
    if !metadata.is_file() {
        return Err(err("invalid staging file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(err("linked staging file"));
        }
    }
    Ok(file)
}

const MAX_RECORD: u64 = 64 * 1024;
fn read_record<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() <= MAX_RECORD => {}
        Ok(_) => return Err(err("invalid import record")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(err(e)),
    }
    serde_json::from_reader(File::open(path).map_err(err)?.take(MAX_RECORD + 1))
        .map(Some)
        .map_err(err)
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
/// Result of attempting to tag an individual file. Every variant except
/// `Written` leaves the original bytes intact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tagging {
    Disabled,
    AboveLimit,
    UnsupportedExtension,
    Written,
    Skipped(SkipReason),
    Unavailable(fujimod_photo_metadata::Error),
}

/// A committed receipt. The camera identity always describes the original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Publication {
    pub camera: String,
    pub photo: Photo,
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
}

type Callback<'a> = Box<dyn FnMut(&Publication, &Tagging) + Send + 'a>;

/// A single writer with one resumable transfer at a time. Call `resume`
/// again after a failed write. Geotagging is opt-in.
pub struct Disk<'a> {
    root: PathBuf,
    staging: PathBuf,
    active: Option<Active>,
    track: Option<Track>,
    options: GeotagOptions,
    max_tag_bytes: u32,
    use_camera_dates: bool,
    published: Option<Callback<'a>>,
    _lock: File,
}
impl<'a> Disk<'a> {
    /// Open or create a private destination. Reject an already active store.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(err)?;
        let staging = root.join(".fujimod-import");
        fs::create_dir_all(&staging).map_err(err)?;
        if !fs::symlink_metadata(&staging).map_err(err)?.is_dir() {
            return Err(err("invalid import staging directory"));
        }
        let lock = open_private(&staging.join("writer.lock"))?;
        #[cfg(unix)]
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
            .map_err(err)?;
        Ok(Self {
            _lock: lock,
            max_tag_bytes: 0,
            use_camera_dates: false,
            published: None,
            root,
            staging,
            active: None,
            track: None,
            options: GeotagOptions::default(),
        })
    }
    /// Limit eligible input file size. Rewriting also needs memory for the output.
    pub fn with_geotagging(mut self, track: Track, options: GeotagOptions, max_bytes: u32) -> Self {
        self.track = Some(track);
        self.options = options;
        self.max_tag_bytes = max_bytes;
        self
    }
    /// Trust original PTP capture dates for files missing DateTimeOriginal.
    /// Leave this off for cameras reporting placeholder dates. A date without
    /// a zone still requires an explicit UTC offset in the geotagging options.
    pub fn with_camera_date_fallback(mut self) -> Self {
        self.use_camera_dates = true;
        self
    }
    /// Invoked after durable publication, once per newly saved file.
    pub fn on_published(
        mut self,
        callback: impl FnMut(&Publication, &Tagging) + Send + 'a,
    ) -> Self {
        self.published = Some(Box::new(callback));
        self
    }
    fn publication(&self, receipt: Receipt) -> Publication {
        Publication {
            camera: receipt.identity.camera,
            photo: receipt.identity.photo,
            path: self.root.join(receipt.output),
            size: receipt.size,
            sha256: receipt.sha256,
        }
    }
    /// Look up a previously published file without reading its contents.
    /// A missing receipt or deleted file returns None. Invalid records are errors.
    pub fn lookup(&self, camera: &str, photo: &Photo) -> Result<Option<Publication>> {
        let id = Identity {
            camera: camera.into(),
            photo: photo.clone(),
        };
        self.find(&id)
            .map(|r| r.map(|receipt| self.publication(receipt)))
    }
    fn find(&self, id: &Identity) -> Result<Option<Receipt>> {
        let k = key(id)?;
        let Some(receipt): Option<Receipt> =
            read_record(&self.staging.join(format!("{k}.saved.json")))?
        else {
            return Ok(None);
        };
        let expected = format!("{k}-{}", safe_name(&id.photo.filename));
        if receipt.identity != *id
            || receipt.output != expected
            || receipt.sha256.len() != 64
            || !receipt.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(err("receipt identity mismatch"));
        }
        let metadata = match fs::symlink_metadata(self.root.join(&receipt.output)) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(err(e)),
        };
        if !metadata.is_file() || metadata.len() != receipt.size {
            return Err(err("saved output size mismatch"));
        }
        Ok(Some(receipt))
    }
}
impl Destination for Disk<'_> {
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        matches!(self.lookup(camera, photo), Ok(Some(_)))
    }
    async fn resume(&mut self, camera: &str, photo: &Photo) -> Result<u32> {
        let identity = Identity {
            camera: camera.into(),
            photo: photo.clone(),
        };
        self.active = None;
        if self.find(&identity)?.is_some() {
            return Err(err("photo already published"));
        }
        let k = key(&identity)?;
        let part = self.staging.join(format!("{k}.part"));
        let checkpoint = self.staging.join(format!("{k}.json"));
        let mut file = open_private(&part)?;
        let state = match read_record::<State>(&checkpoint)? {
            Some(state) => {
                if state.identity != identity || state.offset > photo.size {
                    return Err(err("invalid resume identity or offset"));
                }
                state
            }
            None if file.metadata().map_err(err)?.len() == 0 => State {
                identity,
                offset: 0,
                sha256: digest(&[]),
            },
            None => return Err(err("nonempty partial file without checkpoint")),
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
        let mut next = active.hasher.clone();
        next.update(bytes);
        let mut state = active.state.clone();
        state.offset = end;
        state.sha256 = format!("{:x}", next.clone().finalize());
        atomic_json(&self.staging.join(format!("{}.json", active.key)), &state)?;
        active.hasher = next;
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
        if active.file.metadata().map_err(err)?.len() != u64::from(photo.size) {
            return Err(err("staged file size changed"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.root).map_err(err)?;
        active.file.seek(SeekFrom::Start(0)).map_err(err)?;
        let supported = photo
            .filename
            .rsplit_once('.')
            .is_some_and(|(_, extension)| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "hif" | "heic" | "heif" | "raf" | "tif" | "tiff"
                )
            });
        let mut hash = active.state.sha256.clone();
        let tagging;
        if let Some(track) = &self.track
            && supported
            && photo.size <= self.max_tag_bytes
        {
            let mut bytes = Vec::new();
            (&mut active.file)
                .take(u64::from(photo.size))
                .read_to_end(&mut bytes)
                .map_err(err)?;
            if bytes.len() as u64 != u64::from(photo.size) {
                return Err(err("short staged photo"));
            }
            let fallback = if self.use_camera_dates {
                fujimod_photo_metadata::CaptureTime::parse_ptp(&photo.capture_date).ok()
            } else {
                None
            };
            match track.geotag_with_fallback(&bytes, self.options, fallback) {
                Ok(GeotagOutcome::Written(out)) => {
                    tagging = Tagging::Written;
                    hash = digest(&out);
                    temp.write_all(&out).map_err(err)?;
                }
                Ok(GeotagOutcome::Skipped(reason)) => {
                    tagging = Tagging::Skipped(reason);
                    temp.write_all(&bytes).map_err(err)?;
                }
                Err(e) => {
                    tagging = Tagging::Unavailable(e);
                    temp.write_all(&bytes).map_err(err)?;
                }
            }
        } else {
            tagging = if self.track.is_none() {
                Tagging::Disabled
            } else if !supported {
                Tagging::UnsupportedExtension
            } else {
                Tagging::AboveLimit
            };
            let copied = std::io::copy(
                &mut (&mut active.file).take(u64::from(photo.size)),
                &mut temp,
            )
            .map_err(err)?;
            if copied != u64::from(photo.size) {
                return Err(err("short staged photo"));
            }
        }
        temp.as_file().sync_all().map_err(err)?;
        let size = temp.as_file().metadata().map_err(err)?.len();
        let changed = hash != active.state.sha256;
        let output = format!("{}-{}", active.key, safe_name(&photo.filename));
        let target = self.root.join(&output);
        match temp.persist_noclobber(&target) {
            Ok(_) => {}
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                if !fs::symlink_metadata(&target).map_err(err)?.is_file() {
                    return Err(err("output is not a regular file"));
                }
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
        let publication = self.publication(receipt);
        if let Some(callback) = &mut self.published {
            callback(&publication, &tagging);
        }
        if !changed {
            fs::remove_file(self.staging.join(format!("{completed_key}.part"))).map_err(err)?;
            fs::remove_file(self.staging.join(format!("{completed_key}.json"))).map_err(err)?;
            sync_directory(&self.staging)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
