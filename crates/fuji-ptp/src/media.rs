//! Media browsing and transfer policy shared by USB and Wi-Fi PTP sessions.
use fujimod_ptp::{DataType, Error, ObjectInfo, Result, Session, Transport, Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod whole;
pub use whole::{WholeDownload, WholeDownloadOptions, WholeDownloadOutcome, download_whole};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    Jpeg,
    Heif,
    Raf,
    Movie,
    Folder,
    Other,
}
pub fn kind(info: &ObjectInfo) -> Kind {
    if info.format == 0x3001 {
        return Kind::Folder;
    }
    match info
        .filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg" | "jpeg") => Kind::Jpeg,
        Some("heif" | "heic" | "hif") => Kind::Heif,
        Some("raf") => Kind::Raf,
        Some("mov" | "mp4" | "avi") => Kind::Movie,
        _ => Kind::Other,
    }
}
#[derive(Debug, Clone)]
pub struct MediaObject {
    pub handle: u32,
    pub info: ObjectInfo,
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct GroupKey {
    pub storage: u32,
    pub parent: u32,
    pub stem: String,
}
/// Group matching basenames within one storage and folder. This is a filename
/// association, not proof that files depict the same exposure. Duplicates remain.
pub fn pair(
    objects: impl IntoIterator<Item = MediaObject>,
) -> BTreeMap<GroupKey, Vec<MediaObject>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for object in objects {
        if matches!(kind(&object.info), Kind::Folder | Kind::Other) {
            continue;
        }
        let stem = object
            .info
            .filename
            .rsplit_once('.')
            .map_or(object.info.filename.as_str(), |(s, _)| s)
            .to_ascii_uppercase();
        groups
            .entry(GroupKey {
                storage: object.info.storage,
                parent: object.info.parent,
                stem,
            })
            .or_default()
            .push(object);
    }
    groups
}
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub kinds: Vec<Kind>,
    pub protected: Option<bool>,
    pub min_size: Option<u32>,
    pub max_size: Option<u32>,
    pub filename_contains: Option<String>,
}
impl Filter {
    pub fn matches(&self, info: &ObjectInfo) -> bool {
        (self.kinds.is_empty() || self.kinds.contains(&kind(info)))
            && self.protected.is_none_or(|v| v == (info.protection != 0))
            && self.min_size.is_none_or(|v| info.size >= v)
            && self.max_size.is_none_or(|v| info.size <= v)
            && self
                .filename_contains
                .as_ref()
                .is_none_or(|s| info.filename.contains(s))
    }
}
/// `parent=0` follows standard PTP all-objects semantics; `u32::MAX` selects root.
/// A finite limit bounds metadata requests; returned handles must be unique.
pub async fn browse<T: Transport>(
    session: &mut Session<T>,
    storage: u32,
    parent: u32,
    filter: &Filter,
    max_objects: usize,
) -> Result<Vec<MediaObject>> {
    let handles = session.handles(storage, 0, parent).await?;
    if handles.len() > max_objects {
        return Err(protocol("object listing exceeds caller limit"));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut result = Vec::new();
    for handle in handles {
        single(handle)?;
        if !seen.insert(handle) {
            return Err(protocol("duplicate object handle"));
        }
        let info = session.object_info(handle).await?;
        if storage != u32::MAX && storage != 0 && info.storage != storage {
            return Err(protocol("object changed storage during browsing"));
        }
        if parent != 0 && parent != u32::MAX && info.parent != parent {
            return Err(protocol("object changed folder during browsing"));
        }
        if filter.matches(&info) {
            result.push(MediaObject { handle, info })
        }
    }
    Ok(result)
}
fn protocol(message: &str) -> Error {
    Error::Protocol(message.into())
}
fn single(handle: u32) -> Result<()> {
    if handle == 0 || handle == u32::MAX {
        Err(protocol("expected one object handle"))
    } else {
        Ok(())
    }
}
/// Descriptor-validated MTP rating (0..100); no conversion to star counts.
pub async fn set_rating<T: Transport>(
    session: &mut Session<T>,
    object: &MediaObject,
    rating: u16,
) -> Result<()> {
    single(object.handle)?;
    if rating > 100 {
        return Err(protocol("rating exceeds 100"));
    }
    let descriptor = session.object_property(object.info.format, 0xdc8a).await?;
    if descriptor.data_type != DataType::U16 {
        return Err(protocol("unexpected rating datatype"));
    }
    session
        .set_object_value(object.handle, &descriptor, &Value::U16(rating))
        .await
}
pub async fn protect<T: Transport>(
    session: &mut Session<T>,
    handle: u32,
    value: bool,
) -> Result<()> {
    single(handle)?;
    session.protect(handle, value).await
}
pub async fn delete<T: Transport>(session: &mut Session<T>, handle: u32) -> Result<()> {
    single(handle)?;
    session.delete_object(handle).await
}

/// Persistent identity includes a caller-supplied stable camera identifier.
/// Metadata identity detects ordinary handle reuse; it is not a content digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectIdentity {
    pub camera: String,
    pub handle: u32,
    pub storage: u32,
    pub parent: u32,
    pub size: u32,
    pub format: u16,
    pub filename: String,
    pub captured: String,
    pub modified: String,
    pub sequence: u32,
}
impl ObjectIdentity {
    pub fn new(camera: impl Into<String>, object: &MediaObject) -> Self {
        let i = &object.info;
        Self {
            camera: camera.into(),
            handle: object.handle,
            storage: i.storage,
            parent: i.parent,
            size: i.size,
            format: i.format,
            filename: i.filename.clone(),
            captured: i.capture_date.clone(),
            modified: i.modification_date.clone(),
            sequence: i.sequence,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub identity: ObjectIdentity,
    pub offset: u32,
    /// CRC32 of bytes durably committed through offset.
    pub crc32: u32,
}
impl Checkpoint {
    pub fn new(identity: ObjectIdentity) -> Self {
        Self {
            identity,
            offset: 0,
            crc32: 0,
        }
    }
}
/// Sink must support idempotent writes at an offset. Commit must durably persist
/// both bytes and checkpoint before returning. On failure, retry from the last
/// persisted checkpoint. `verify_prefix` validates local bytes against its CRC.
pub trait DownloadSink {
    fn verify_prefix(&mut self, checkpoint: &Checkpoint) -> Result<()>;
    fn commit(&mut self, offset: u32, bytes: &[u8], checkpoint: &Checkpoint) -> Result<()>;
}
#[derive(Debug, Clone, Copy)]
pub struct DownloadOptions {
    pub chunk_size: u32,
    pub alignment: u32,
    pub expected_crc32: Option<u32>,
}
impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            chunk_size: 1024 * 1024,
            alignment: 1,
            expected_crc32: None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadOutcome {
    Complete(Checkpoint),
    Canceled(Checkpoint),
}
/// Stream exact original object bytes using bounded GetPartialObject requests.
/// Cancellation is checked between completed transactions; partial progress is
/// durable. A failed transport transaction requires reconnecting before resume.
pub async fn download<T: Transport, S: DownloadSink>(
    session: &mut Session<T>,
    mut checkpoint: Checkpoint,
    options: DownloadOptions,
    sink: &mut S,
    mut canceled: impl FnMut() -> bool,
) -> Result<DownloadOutcome> {
    single(checkpoint.identity.handle)?;
    if checkpoint.identity.size == u32::MAX {
        return Err(protocol(
            "unresolved ObjectInfo size; use whole-object transfer with independent size metadata",
        ));
    }
    if checkpoint.identity.camera.is_empty()
        || options.alignment == 0
        || options.chunk_size == 0
        || options.chunk_size > 16 * 1024 * 1024
        || options.chunk_size < options.alignment
        || !options.chunk_size.is_multiple_of(options.alignment)
        || checkpoint.offset > checkpoint.identity.size
    {
        return Err(protocol("invalid download options or checkpoint"));
    }
    let info = session.object_info(checkpoint.identity.handle).await?;
    let current = ObjectIdentity::new(
        checkpoint.identity.camera.clone(),
        &MediaObject {
            handle: checkpoint.identity.handle,
            info,
        },
    );
    if current != checkpoint.identity {
        return Err(protocol("object identity changed"));
    }
    sink.verify_prefix(&checkpoint)?;
    while checkpoint.offset < checkpoint.identity.size {
        if canceled() {
            return Ok(DownloadOutcome::Canceled(checkpoint));
        }
        let start = checkpoint.offset / options.alignment * options.alignment;
        let skip = (checkpoint.offset - start) as usize;
        let length = options.chunk_size.min(checkpoint.identity.size - start);
        let bytes = session
            .partial(checkpoint.identity.handle, start, length)
            .await?;
        if bytes.len() <= skip {
            return Err(protocol("partial transfer made no progress"));
        }
        let accepted = &bytes[skip..];
        let mut next = checkpoint.clone();
        next.offset = next
            .offset
            .checked_add(u32::try_from(accepted.len()).map_err(|_| protocol("chunk too large"))?)
            .ok_or_else(|| protocol("offset overflow"))?;
        if next.offset > next.identity.size {
            return Err(protocol("download exceeds object size"));
        }
        next.crc32 = crc32(checkpoint.crc32, accepted);
        sink.commit(checkpoint.offset, accepted, &next)?;
        checkpoint = next;
    }
    let info = session.object_info(checkpoint.identity.handle).await?;
    if ObjectIdentity::new(
        checkpoint.identity.camera.clone(),
        &MediaObject {
            handle: checkpoint.identity.handle,
            info,
        },
    ) != checkpoint.identity
    {
        return Err(protocol("object changed during transfer"));
    }
    if options
        .expected_crc32
        .is_some_and(|crc| crc != checkpoint.crc32)
    {
        return Err(protocol("download integrity mismatch"));
    }
    Ok(DownloadOutcome::Complete(checkpoint))
}
/// Incremental IEEE CRC32. Initialize with zero for the first chunk.
pub fn crc32(previous: u32, bytes: &[u8]) -> u32 {
    // Build the reflected polynomial table at compile time so even a movie
    // transfer needs only one lookup per byte and no second pass.
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < table.len() {
            let mut value = i as u32;
            let mut bit = 0;
            while bit < 8 {
                value = (value >> 1) ^ if value & 1 != 0 { 0xedb88320 } else { 0 };
                bit += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };
    let mut crc = !previous;
    for &byte in bytes {
        crc = (crc >> 8) ^ TABLE[usize::from(crc as u8 ^ byte)];
    }
    !crc
}

/// Small caller-bounded byte range (useful for EXIF/header inspection).
pub async fn read_range<T: Transport>(
    session: &mut Session<T>,
    handle: u32,
    offset: u32,
    length: u32,
    limit: u32,
) -> Result<Vec<u8>> {
    single(handle)?;
    if length > limit || limit > 16 * 1024 * 1024 {
        return Err(protocol("preview range exceeds limit"));
    }
    let end = offset
        .checked_add(length)
        .ok_or_else(|| protocol("range overflow"))?;
    let mut out = Vec::new();
    let mut at = offset;
    while at < end {
        let bytes = session.partial(handle, at, end - at).await?;
        if bytes.is_empty() {
            return Err(protocol("short preview range"));
        }
        at += bytes.len() as u32;
        out.extend(bytes);
    }
    Ok(out)
}
/// PTP thumbnail, with advertised and actual size checked against caller limit.
pub async fn thumbnail<T: Transport>(
    session: &mut Session<T>,
    object: &MediaObject,
    limit: u32,
) -> Result<Vec<u8>> {
    single(object.handle)?;
    if object.info.thumb_size == 0 || object.info.thumb_size > limit || limit > 16 * 1024 * 1024 {
        return Err(protocol("thumbnail unavailable or too large"));
    }
    let bytes = session.thumbnail(object.handle).await?;
    if bytes.len() != object.info.thumb_size as usize {
        return Err(protocol("thumbnail size mismatch"));
    }
    Ok(bytes)
}
/// Fetch only the embedded RAF JPEG using its documented header range.
pub async fn raf_preview<T: Transport>(
    session: &mut Session<T>,
    object: &MediaObject,
    limit: u32,
) -> Result<Vec<u8>> {
    let header = read_range(session, object.handle, 0, 92, 92).await?;
    if !header.starts_with(b"FUJIFILMCCD-RAW ") {
        return Err(protocol("RAF header"));
    }
    let offset = u32::from_be_bytes(header[84..88].try_into().unwrap());
    let size = u32::from_be_bytes(header[88..92].try_into().unwrap());
    if offset < 92
        || offset
            .checked_add(size)
            .is_none_or(|v| v > object.info.size)
    {
        return Err(protocol("RAF preview bounds"));
    }
    let bytes = read_range(session, object.handle, offset, size, limit).await?;
    if !bytes.starts_with(&[255, 216]) {
        return Err(protocol("RAF preview is not JPEG"));
    }
    Ok(bytes)
}
/// A resized copy is a distinct representation, never an original-object resume.
/// Callers obtain bytes through a capability-qualified vendor operation and pass
/// them here with the transfer's advertised size, not ObjectInfo's original size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResizedCopy {
    pub original: ObjectIdentity,
    pub bytes: Vec<u8>,
    pub crc32: u32,
}
impl ResizedCopy {
    pub fn checked(
        original: ObjectIdentity,
        bytes: Vec<u8>,
        advertised_size: u32,
        limit: u32,
    ) -> Result<Self> {
        if bytes.len() != advertised_size as usize
            || advertised_size > limit
            || !bytes.starts_with(&[255, 216])
        {
            return Err(protocol("invalid resized JPEG copy"));
        }
        let crc32 = crc32(0, &bytes);
        Ok(Self {
            original,
            bytes,
            crc32,
        })
    }
}
