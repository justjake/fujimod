//! Explicit resized selections with separate durable receipts. See RESIZED_BATCH.md.
use super::*;
use crate::{Photo, remote_session::bounded};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ResizedIdentity {
    pub camera: String,
    pub original: Photo,
    pub storage: u32,
    pub parent: u32,
    pub format: u16,
    pub modification_date: String,
    pub rate: u16,
}
impl ResizedIdentity {
    pub fn new(camera: &str, original: &ObjectInfo, rate: u16) -> Self {
        Self {
            camera: camera.into(),
            original: Photo::from(original),
            storage: original.storage,
            parent: original.parent,
            format: original.format,
            modification_date: original.modification_date.clone(),
            rate,
        }
    }
}
/// Receipts must validate the published output. Unfinished sinks must discard on
/// drop; finish must publish without overwriting and durably record this identity.
pub trait ResizedDestination {
    type Sink: ResizedSink<Output = ()>;
    fn saved(&mut self, identity: &ResizedIdentity) -> Result<Option<u32>>;
    fn open(&mut self, identity: &ResizedIdentity) -> Result<Self::Sink>;
}
#[derive(Debug, Clone, Copy)]
pub struct ResizedBatchLimits {
    pub max_items: usize,
    pub max_total_bytes: u64,
    pub item_timeout: Duration,
    pub cleanup_timeout: Duration,
    pub output: ResizedOptions,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ResizedBatchProgress {
    pub total: u32,
    pub completed: u32,
    pub skipped: u32,
    /// Actual output bytes, including validated receipts.
    pub bytes: u64,
    pub current_bytes: u32,
}
struct Deferred<S>(S);
impl<S: ResizedSink> ResizedSink for Deferred<S> {
    type Output = (S, u32);
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.0.write(bytes)
    }
    fn finish(self, bytes: u32) -> Result<Self::Output> {
        Ok((self.0, bytes))
    }
}
async fn original<T: Transport>(
    s: &mut Session<T>,
    item: &BatchItem,
    camera: &str,
    rate: u16,
) -> Result<ResizedIdentity> {
    let info = prepare_download(s, Profile::XApp, item.handle, TransferSize::Original).await?;
    let actual = ResizedIdentity::new(camera, &info, rate);
    let result = if actual == ResizedIdentity::new(camera, &item.expected, rate) {
        Ok(actual)
    } else {
        Err(Error::Protocol("original changed after selection".into()))
    };
    with_cleanup(result, finish_download(s, Profile::XApp).await)
}
/// Explicit XApp selection only. Cancellation is observed between transactions;
/// each item's I/O has a deadline. Synchronous destination calls must return promptly.
pub async fn download_resized_batch<T: Transport>(
    s: &mut Session<T>,
    selection: BatchSelection<'_>,
    destination: &mut impl ResizedDestination,
    limits: ResizedBatchLimits,
    mut notify: impl FnMut(ResizedBatchProgress) -> bool,
) -> Result<ResizedBatchProgress> {
    let BatchSelection {
        gallery,
        items,
        camera,
    } = selection;
    if gallery.profile != Profile::XApp
        || camera.trim().is_empty()
        || limits.max_items == 0
        || items.is_empty()
        || items.len() > limits.max_items
        || items.len() > u32::MAX as usize
        || limits.max_total_bytes < 4
        || limits.item_timeout.is_zero()
        || limits.cleanup_timeout.is_zero()
        || limits.output.max_bytes < 4
        || limits.output.part_bytes == 0
        || limits.output.part_bytes > 0x10_0000
    {
        return Err(Error::Protocol(
            "invalid resized batch limits or profile".into(),
        ));
    }
    let now = std::time::Instant::now();
    if now.checked_add(limits.item_timeout).is_none()
        || now.checked_add(limits.cleanup_timeout).is_none()
    {
        return Err(Error::Protocol("batch deadline overflow".into()));
    }
    let mut handles = BTreeSet::new();
    let mut identities = BTreeSet::new();
    for item in items {
        if !gallery.handles.contains(&item.handle)
            || matches!(item.handle, 0 | u32::MAX)
            || !handles.insert(item.handle)
            || !identities.insert(ResizedIdentity::new(
                camera,
                &item.expected,
                limits.output.rate,
            ))
            || matches!(item.expected.size, 0 | u32::MAX)
            || item.expected.filename.is_empty()
            || item.expected.format == 0x3001
        {
            return Err(Error::Protocol("invalid resized batch selection".into()));
        }
    }
    let mut status = ResizedBatchProgress {
        total: items.len() as u32,
        ..Default::default()
    };
    for item in items {
        status.current_bytes = 0;
        if !notify(status) {
            return Err(Error::Canceled);
        }
        let remaining = limits.max_total_bytes - status.bytes;
        if remaining < 4 {
            return Err(Error::Protocol("resized batch byte limit exhausted".into()));
        }
        let result = bounded(
            limits.item_timeout,
            futures_lite::future::pending(),
            async {
                if events(s)
                    .await?
                    .iter()
                    .rev()
                    .find(|(code, _)| *code == CAMERA_STATE)
                    .is_some_and(|(_, state)| !matches!(state, 6 | 20))
                {
                    return Err(Error::Protocol("camera left gallery access state".into()));
                }
                let identity = original(s, item, camera, limits.output.rate).await?;
                if let Some(bytes) = destination.saved(&identity)? {
                    if bytes < 4 || bytes > limits.output.max_bytes || u64::from(bytes) > remaining
                    {
                        return Err(Error::Protocol(
                            "saved resized output exceeds limits".into(),
                        ));
                    }
                    return Ok((bytes, true));
                }
                let options = ResizedOptions {
                    max_bytes: limits
                        .output
                        .max_bytes
                        .min(remaining.min(u64::from(u32::MAX)) as u32),
                    ..limits.output
                };
                let (sink, bytes) = download_resized_to(
                    s,
                    item.handle,
                    options,
                    |_| destination.open(&identity).map(Deferred),
                    |p| {
                        status.current_bytes = p.bytes;
                        notify(status)
                    },
                )
                .await?;
                original(s, item, camera, limits.output.rate).await?;
                if !notify(status) {
                    return Err(Error::Canceled);
                }
                sink.finish(bytes)?;
                Ok((bytes, false))
            },
        )
        .await;
        let result = if matches!(result, Err(Error::Timeout(_))) {
            let cleanup = bounded(
                limits.cleanup_timeout,
                futures_lite::future::pending(),
                finish_download(s, Profile::XApp),
            )
            .await;
            with_cleanup(result, cleanup)
        } else {
            result
        };
        let (bytes, skipped) = result?;
        status.bytes += u64::from(bytes);
        status.current_bytes = bytes;
        status.completed += 1;
        status.skipped += u32::from(skipped);
        if !notify(status) && status.completed < status.total {
            return Err(Error::Canceled);
        }
    }
    Ok(status)
}

#[cfg(any(unix, windows))]
mod disk {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::{
        fs::{self, File},
        io::Write,
        path::{Path, PathBuf},
    };
    fn error(e: impl std::fmt::Display) -> Error {
        Error::Destination(e.to_string())
    }
    fn sync(path: &Path) -> Result<()> {
        #[cfg(unix)]
        File::open(path).and_then(|f| f.sync_all()).map_err(error)?;
        #[cfg(not(unix))]
        let _ = path;
        Ok(())
    }
    #[derive(Serialize, Deserialize)]
    struct Receipt {
        identity: ResizedIdentity,
        bytes: u32,
        digest: String,
    }
    /// Dedicated local directory. Filesystem calls are synchronous. Names are
    /// derived from identity, never from untrusted camera filenames.
    pub struct ResizedDisk {
        root: PathBuf,
    }
    impl ResizedDisk {
        pub fn new(root: impl AsRef<Path>) -> Result<Self> {
            let root = root.as_ref().join("resized-v1");
            fs::create_dir_all(&root).map_err(error)?;
            Ok(Self { root })
        }
        fn key(identity: &ResizedIdentity) -> Result<String> {
            Ok(format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(identity).map_err(error)?)
            ))
        }
        pub fn output_path(&self, identity: &ResizedIdentity) -> Result<PathBuf> {
            Ok(self.root.join(format!("{}.jpg", Self::key(identity)?)))
        }
    }
    pub struct DiskSink {
        temp: tempfile::NamedTempFile,
        root: PathBuf,
        key: String,
        identity: ResizedIdentity,
        hash: Sha256,
        bytes: u32,
    }
    impl ResizedDestination for ResizedDisk {
        type Sink = DiskSink;
        fn saved(&mut self, identity: &ResizedIdentity) -> Result<Option<u32>> {
            let path = self.root.join(format!("{}.json", Self::key(identity)?));
            if let Ok(meta) = fs::symlink_metadata(&path)
                && (!meta.file_type().is_file() || meta.len() > 64 * 1024)
            {
                return Err(error("invalid resized receipt file"));
            }
            let file = match File::open(path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(error(e)),
            };
            use std::io::Read;
            let receipt: Receipt = serde_json::from_reader(file.take(64 * 1024)).map_err(error)?;
            let meta = fs::symlink_metadata(self.output_path(identity)?).map_err(error)?;
            if receipt.identity != *identity
                || receipt.bytes < 4
                || receipt.digest.len() != 64
                || !receipt.digest.bytes().all(|b| b.is_ascii_hexdigit())
                || !meta.file_type().is_file()
                || meta.len() != u64::from(receipt.bytes)
            {
                return Err(error("resized receipt/output mismatch"));
            }
            Ok(Some(receipt.bytes))
        }
        fn open(&mut self, identity: &ResizedIdentity) -> Result<DiskSink> {
            Ok(DiskSink {
                temp: tempfile::NamedTempFile::new_in(&self.root).map_err(error)?,
                root: self.root.clone(),
                key: Self::key(identity)?,
                identity: identity.clone(),
                hash: Sha256::new(),
                bytes: 0,
            })
        }
    }
    impl ResizedSink for DiskSink {
        type Output = ();
        fn write(&mut self, bytes: &[u8]) -> Result<()> {
            self.bytes = self
                .bytes
                .checked_add(u32::try_from(bytes.len()).map_err(error)?)
                .ok_or_else(|| error("resized length overflow"))?;
            self.temp.write_all(bytes).map_err(error)?;
            self.hash.update(bytes);
            Ok(())
        }
        fn finish(self, bytes: u32) -> Result<()> {
            if bytes < 4 || bytes != self.bytes {
                return Err(error("resized length mismatch"));
            }
            let digest = format!("{:x}", self.hash.finalize());
            self.temp.as_file().sync_all().map_err(error)?;
            let output = self.root.join(format!("{}.jpg", self.key));
            match self.temp.persist_noclobber(&output) {
                Ok(_) => (),
                Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                    // Recovery after publication but before receipt: compare once.
                    use std::io::Read;
                    if !fs::symlink_metadata(&output)
                        .map_err(error)?
                        .file_type()
                        .is_file()
                    {
                        return Err(error("invalid resized output file"));
                    }
                    let mut f = File::open(&output).map_err(error)?;
                    if f.metadata().map_err(error)?.len() != u64::from(bytes) {
                        return Err(error("resized output conflict"));
                    }
                    let mut hash = Sha256::new();
                    let mut buffer = [0; 65536];
                    loop {
                        let n = f.read(&mut buffer).map_err(error)?;
                        if n == 0 {
                            break;
                        }
                        hash.update(&buffer[..n]);
                    }
                    if format!("{:x}", hash.finalize()) != digest {
                        return Err(error("resized output conflict"));
                    }
                }
                Err(e) => return Err(error(e)),
            }
            sync(&self.root)?;
            let receipt = Receipt {
                identity: self.identity,
                bytes,
                digest,
            };
            let mut temp = tempfile::NamedTempFile::new_in(&self.root).map_err(error)?;
            serde_json::to_writer(&mut temp, &receipt).map_err(error)?;
            temp.as_file().sync_all().map_err(error)?;
            temp.persist_noclobber(self.root.join(format!("{}.json", self.key)))
                .map_err(error)?;
            sync(&self.root)
        }
    }
}
#[cfg(any(unix, windows))]
pub use disk::{DiskSink, ResizedDisk};
