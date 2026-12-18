use crate::{
    Shell,
    transfer::{Delivery, ImportBatch, Interrupted, Receipt, Transfers},
};
use fujimod_fuji_wireless::{Error, Photo, Result, import::Destination};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

pub(super) struct Inbox<'a> {
    pub(super) folder: &'a Path,
    shell: &'a Shell<'a>,
    run: Option<ImportBatch>,
    last_asset_id: Option<String>,
    active: Option<File>,
    last_display: Option<std::time::Instant>,
    offset: u32,
    header: Header,
}

enum Header {
    Pending { limit: usize, prefix: Vec<u8> },
    Parsed(Option<String>, Option<Box<crate::shooting::Shooting>>),
}

impl Header {
    fn new(size: u32) -> Self {
        Self::Pending {
            limit: (size as usize).min(128 * 1024),
            prefix: Vec::new(),
        }
    }

    fn accept(&mut self, bytes: &[u8]) {
        let Self::Pending { limit, prefix } = self else {
            return;
        };
        // Borrow a complete header window directly from the network frame.
        // Only split APP1 segments require an accumulation buffer.
        let window = if prefix.is_empty() && bytes.len() >= *limit {
            &bytes[..*limit]
        } else {
            prefix.extend_from_slice(&bytes[..bytes.len().min(*limit - prefix.len())]);
            if prefix.len() < *limit {
                return;
            }
            prefix.as_slice()
        };
        let (model, shooting) = crate::shooting::read(window);
        *self = Self::Parsed(model, shooting);
    }
}

fn fail(e: impl std::fmt::Display) -> Error {
    Error::Destination(e.to_string())
}

pub(super) fn id(camera: &str, photo: &Photo) -> String {
    let mut digest = Sha256::new();
    for field in [camera, &photo.filename, &photo.capture_date] {
        digest.update((field.len() as u64).to_le_bytes());
        digest.update(field.as_bytes());
    }
    digest.update(photo.size.to_le_bytes());
    format!("{:x}", digest.finalize())
}

/// A prepared receipt is not evidence of publication. Only a successful
/// callback or a positive system-library lookup can promote it to .saved.
pub struct Publication {
    file: File,
    staging: PathBuf,
    pending: PathBuf,
    receipt: Receipt,
    prepared: bool,
}
impl Publication {
    fn new(folder: &Path, receipt: Receipt) -> std::io::Result<Self> {
        let key = &receipt.item.id;
        let staging = folder.join(format!("{key}.staging"));
        let pending = folder.join(format!("{key}.publishing"));
        let file = File::create(&staging)?;
        Ok(Self {
            file,
            staging,
            pending,
            receipt,
            prepared: false,
        })
    }
    pub(super) fn prepare(&mut self, asset: &str, tagged: bool) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        if self.receipt.asset_id.is_some() || asset.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "Invalid asset reservation",
            ));
        }
        self.receipt.asset_id = Some(asset.to_owned());
        self.receipt.tagged = tagged;
        serde_json::to_writer(&mut self.file, &self.receipt)?;
        self.file.sync_all()?;
        fs::rename(&self.staging, &self.pending)?;
        self.prepared = true;
        Ok(())
    }
}
impl Drop for Publication {
    fn drop(&mut self) {
        if !self.prepared {
            let _ = fs::remove_file(&self.staging);
        }
    }
}

impl<'a> Inbox<'a> {
    pub(super) fn begin_import(&mut self) {
        self.run = Some(ImportBatch::start());
        self.last_asset_id = None;
    }

    pub(crate) fn begin_sync(&mut self) {
        self.run = Some(self.shell.core.monitor().sync_run());
        self.last_asset_id = None;
    }

    pub(crate) fn run_id(&self) -> &str {
        &self.run.as_ref().expect("import started").id
    }

    pub(crate) fn last_asset_id(&self) -> Option<&str> {
        self.last_asset_id.as_deref()
    }

    fn check_pending(&self, key: &str) -> Result<()> {
        let path = self.folder.join(format!("{key}.publishing"));
        if !path.try_exists().map_err(fail)? {
            return Ok(());
        }
        if read_receipt(&path)
            .and_then(|r| r.asset_id)
            .is_some_and(|id| !id.is_empty())
        {
            // The Camera tab offers recovery. Never request or acknowledge this body.
            return Err(Error::Canceled);
        }
        Err(fail("Couldn’t read the interrupted import."))
    }

    pub(super) fn saved_shooting(&self, key: &str) -> Option<Box<crate::shooting::Shooting>> {
        committed(&self.folder.join(format!("{key}.saved")))?.shooting
    }

    // Review can show imports through other endpoints linked to this camera.
    // Keep automatic sender acknowledgments scoped to their own endpoint.
    pub(super) fn review_receipt(&self, camera: &str, photo: &Photo) -> Option<String> {
        if self.saved(camera, photo) {
            return Some(id(camera, photo));
        }
        if photo.capture_date.is_empty() {
            return None;
        }
        let sources = self.shell.core.review_sources.lock().unwrap().clone();
        if !sources.iter().any(|s| s == camera) {
            return None;
        }
        sources
            .iter()
            .find(|s| *s != camera && self.saved(s, photo))
            .map(|s| id(s, photo))
    }

    pub(super) fn new(folder: &'a Path, shell: &'a Shell<'a>) -> Result<Self> {
        fs::create_dir_all(folder).map_err(fail)?;
        Ok(Self {
            folder,
            shell,
            run: None,
            last_asset_id: None,
            active: None,
            last_display: None,
            offset: 0,
            header: Header::new(0),
        })
    }
}

impl Destination for Inbox<'_> {
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        let path = self.folder.join(format!("{}.saved", id(camera, photo)));
        committed(&path).is_some()
    }
    async fn resume(&mut self, camera: &str, photo: &Photo) -> Result<u32> {
        self.last_asset_id = None;
        let key = id(camera, photo);
        self.check_pending(&key)?;
        if photo.size == 0
            || photo.filename.contains(['/', '\\', '\0'])
            || photo.filename.len() > 180
        {
            return Err(fail("Invalid camera file"));
        }
        // A disconnected camera can reuse handles. Restart only the unfinished file.
        {
            let mut monitor = self.shell.core.monitor();
            if monitor.receiving_stock {
                monitor.stock_filename = Some(photo.filename.clone());
            }
        }
        self.active = Some(File::create(self.folder.join("incoming.part")).map_err(fail)?);
        self.offset = 0;
        self.last_display = Some(std::time::Instant::now());
        self.header = Header::new(photo.size);
        Ok(0)
    }
    fn receiving(&mut self, progress: fujimod_fuji_wireless::import::Progress) {
        let now = std::time::Instant::now();
        if self
            .last_display
            .is_none_or(|t| now.duration_since(t) >= crate::transfer::PROGRESS_INTERVAL)
        {
            self.last_display = Some(now);
            self.shell.stock_progress(progress);
        }
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        if offset != self.offset {
            return Err(fail("Unexpected file offset"));
        }
        self.active
            .as_mut()
            .ok_or_else(|| fail("No file open"))?
            .write_all(bytes)
            .map_err(fail)?;
        self.header.accept(bytes);
        self.offset += bytes.len() as u32;
        Ok(())
    }
    async fn complete(&mut self, camera: &str, photo: &Photo) -> Result<()> {
        self.finish(camera, photo, |_| {})
    }
}

pub(super) enum Finish {
    Photos,
    MissingPreparation,
    Published,
}
impl Inbox<'_> {
    pub(super) fn finish(
        &mut self,
        camera: &str,
        photo: &Photo,
        mut observe: impl FnMut(Finish),
    ) -> Result<()> {
        if self.offset != photo.size {
            return Err(fail("Incomplete photo"));
        }
        let file = self.active.take().ok_or_else(|| fail("No file open"))?;
        file.sync_all().map_err(fail)?;
        drop(file);
        let key = id(camera, photo);
        if self.shell.stopped() {
            return Err(Error::Canceled);
        }
        let item = Delivery {
            id: key.clone(),
            camera: camera.to_owned(),
            photo: photo.clone(),
        };
        let _guard = self.shell.core.journal.lock().expect("publication journal");
        let saved_path = self.folder.join(format!("{key}.saved"));
        // History restoration may have recovered this photo during a transfer.
        if committed(&saved_path).is_some() {
            return Ok(());
        }
        self.check_pending(&key)?;
        // The initial Apple release encodes Date relative to 2001-01-01 UTC.
        let saved = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(fail)?
            .as_secs_f64()
            - crate::transfer::APPLE_EPOCH;
        let Header::Parsed(model, shooting) = std::mem::replace(&mut self.header, Header::new(0))
        else {
            return Err(fail("Incomplete photo header"));
        };
        let run = self
            .run
            .as_ref()
            .ok_or_else(|| fail("Missing import run"))?;
        let receipt = Receipt {
            run_id: run.id.clone(),
            run_started: run.started,
            model,
            shooting,
            item,
            saved,
            tagged: false,
            asset_id: None,
        };
        let mut publication = Publication::new(self.folder, receipt).map_err(fail)?;
        observe(Finish::Photos);
        let saved = self
            .shell
            .emit(publication.receipt.item.clone(), &mut publication);
        if !saved || !publication.prepared {
            if saved {
                observe(Finish::MissingPreparation);
            }
            // The platform explicitly reported a failed transaction. If the
            // process instead died during the callback, its journal survives.
            if publication.prepared {
                fs::remove_file(&publication.pending).map_err(fail)?;
            }
            return Err(fail("Could not save to Photos"));
        }
        observe(Finish::Published);
        if let Err(error) = fs::rename(&publication.pending, saved_path) {
            restore_locked(self.shell.core, self.folder, None, |_| false);
            return Err(fail(error));
        }
        self.last_asset_id = publication.receipt.asset_id.clone();
        self.shell
            .core
            .archive
            .lock()
            .unwrap()
            .items
            .push(publication.receipt.clone());
        Ok(())
    }
}
impl Drop for Inbox<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.folder.join("incoming.part"));
    }
}

// The sender may stop retrying permanently on a positive acknowledgment.
// Apply the same integrity check here as when restoring the visible library.
fn committed(path: &Path) -> Option<Receipt> {
    if path.extension()? != "saved" {
        return None;
    }
    read_receipt(path)
}

fn read_receipt(path: &Path) -> Option<Receipt> {
    let receipt: Receipt = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let item = &receipt.item;
    if path.file_stem()?.to_str()? != item.id || item.id != id(&item.camera, &item.photo) {
        return None;
    }
    Some(receipt)
}

pub(super) fn restore(
    app: &Transfers,
    folder: &Path,
    retry: Option<&str>,
    exists: impl Fn(&str) -> bool,
) {
    let _guard = app.journal.lock().expect("publication journal");
    restore_locked(app, folder, retry, exists)
}

fn restore_locked(
    app: &Transfers,
    folder: &Path,
    retry: Option<&str>,
    exists: impl Fn(&str) -> bool,
) {
    let mut interrupted = Vec::new();
    if let Ok(files) = fs::read_dir(folder) {
        for entry in files.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "publishing") {
                continue;
            }
            let Some(receipt) = read_receipt(&path) else {
                continue;
            };
            let Some(asset) = receipt.asset_id.as_deref().filter(|s| !s.is_empty()) else {
                continue;
            };
            let saved = path.with_extension("saved");
            if committed(&saved).is_some() {
                let _ = fs::remove_file(&path);
                continue;
            }
            // Bind the choice to this attempt, never just a name or photo key.
            let token = format!(
                "{:x}",
                Sha256::digest(format!("{}{asset}", receipt.item.id))
            );
            if exists(asset) {
                if fs::rename(&path, saved).is_ok() {
                    continue;
                }
            } else if retry == Some(token.as_str()) && fs::remove_file(&path).is_ok() {
                continue;
            }
            interrupted.push(Interrupted {
                token,
                item: receipt.item,
            });
        }
    }
    let mut archive = app.archive.lock().unwrap();
    archive.items = history(folder);
    archive.items.sort_by(|a, b| {
        a.saved
            .total_cmp(&b.saved)
            .then_with(|| a.item.id.cmp(&b.item.id))
    });
    archive.interrupted = interrupted;
}

pub(super) fn history(folder: &Path) -> Vec<Receipt> {
    let Ok(files) = fs::read_dir(folder) else {
        return vec![];
    };
    files
        .flatten()
        .filter_map(|file| committed(&file.path()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::future::block_on;
    use std::{ffi::c_void, sync::atomic::AtomicBool};

    extern "C" fn without_receipt(
        _: *mut c_void,
        _: *const u8,
        _: usize,
        _: *mut Publication,
    ) -> bool {
        true
    }
    #[test]
    fn only_use_a_complete_fujifilm_model() {
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1, 0, 0];
        jpeg.extend_from_slice(b"Exif\0\0II*\0");
        jpeg.extend_from_slice(&8u32.to_le_bytes());
        jpeg.extend_from_slice(&2u16.to_le_bytes());
        for (tag, count, offset) in [(0x010fu16, 9u32, 38u32), (0x0110, 6, 47)] {
            jpeg.extend_from_slice(&tag.to_le_bytes());
            jpeg.extend_from_slice(&2u16.to_le_bytes());
            jpeg.extend_from_slice(&count.to_le_bytes());
            jpeg.extend_from_slice(&offset.to_le_bytes());
        }
        jpeg.extend_from_slice(b"\0\0\0\0FUJIFILM\0X100T\0");
        let length = (jpeg.len() - 4) as u16;
        jpeg[4..6].copy_from_slice(&length.to_be_bytes());
        assert_eq!(crate::shooting::read(&jpeg).0.as_deref(), Some("X100T"));
        assert!(crate::shooting::read(&jpeg[..24]).0.is_none());
        let mut header = Header::new(200_000);
        let mut frame = jpeg.clone();
        frame.resize(128 * 1024, 0);
        header.accept(&frame);
        header.accept(&[0; 256]);
        assert!(matches!(header, Header::Parsed(Some(model), _) if model == "X100T"));
        jpeg[50] = b'Z';
        assert!(crate::shooting::read(&jpeg).0.is_none());
    }

    #[test]
    fn receipt_reopens_only_for_the_committed_camera_and_photo() {
        extern "C" fn publish(
            _: *mut c_void,
            _: *const u8,
            _: usize,
            output: *mut Publication,
        ) -> bool {
            unsafe { crate::fm_prepare_photo(output, c"asset".as_ptr(), true) }
        }
        let folder = std::env::temp_dir().join(format!("companion-receipt-{}", std::process::id()));
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: publish,
            core: &Transfers::default(),
            canceled: &AtomicBool::new(false),
        };
        // A complete EXIF APP1 with a single ISO tag in the Exif subdirectory.
        // Delivery boundaries can fall in a directory entry or its value.
        let header = b"\xff\xd8\xff\xe1\x00\x34Exif\0\0II\x2a\0\x08\0\0\0\
            \x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0\
            \x01\0\x27\x88\x03\0\x01\0\0\0\x90\x01\0\0\0\0\0\0";
        let photo = Photo {
            filename: "a.jpg".into(),
            capture_date: "20261212T120000".into(),
            size: header.len() as u32,
        };
        block_on(async {
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            inbox.begin_import();
            inbox.resume("camera", &photo).await.unwrap();
            for (i, bytes) in header.chunks(7).enumerate() {
                inbox.write((i * 7) as u32, bytes).await.unwrap();
            }
            assert!(history(&folder).is_empty());
            inbox.complete("camera", &photo).await.unwrap();
            assert_eq!(inbox.last_asset_id(), Some("asset"));
            let first = inbox.run_id().to_owned();
            let saved = history(&folder).pop().unwrap();
            assert_eq!(saved.run_id, first);
            let started = saved.run_started;
            assert!((started - inbox.run.as_ref().unwrap().started).abs() < 0.00001);
            assert!((started - saved.saved - crate::transfer::APPLE_EPOCH).abs() < 60.);
            // One gallery can publish several originals, then start a new import.
            for filename in ["b.jpg", "c.jpg"] {
                if filename == "c.jpg" {
                    inbox.begin_import();
                    assert_ne!(inbox.run_id(), first);
                    assert_eq!(inbox.last_asset_id(), None);
                }
                let next = Photo {
                    filename: filename.into(),
                    ..photo.clone()
                };
                inbox.resume("camera", &next).await.unwrap();
                assert_eq!(inbox.last_asset_id(), None);
                inbox.write(0, header).await.unwrap();
                inbox.complete("camera", &next).await.unwrap();
                let path = folder.join(format!("{}.saved", id("camera", &next)));
                let receipt = committed(&path).unwrap();
                assert_eq!(receipt.run_id, inbox.run_id());
                if filename == "b.jpg" {
                    assert_eq!(receipt.run_id, saved.run_id);
                    assert_eq!(receipt.run_started, saved.run_started);
                }
                fs::remove_file(path).unwrap();
            }
        });
        let path = folder.join(format!("{}.saved", id("camera", &photo)));
        let contents = fs::read(&path).unwrap();
        let inbox = Inbox::new(&folder, &shell).unwrap();
        assert!(inbox.saved("camera", &photo));
        let remote = "remote:primary";
        assert!(inbox.review_receipt(remote, &photo).is_none());
        *shell.core.review_sources.lock().unwrap() = vec![remote.into(), "camera".into()];
        assert_eq!(
            inbox.review_receipt(remote, &photo),
            Some(id("camera", &photo))
        );
        assert!(inbox.review_receipt("remote:another", &photo).is_none());
        let mut other = photo.clone();
        other.capture_date = "20261213T120000".into();
        assert!(inbox.review_receipt(remote, &other).is_none());
        assert!(!inbox.saved(remote, &photo));
        let bad = folder.join(format!("{}.saved", id("other", &photo)));
        for field in ["run_id", "run_started"] {
            let mut incomplete: serde_json::Value = serde_json::from_slice(&contents).unwrap();
            incomplete.as_object_mut().unwrap().remove(field).unwrap();
            fs::write(&path, serde_json::to_vec(&incomplete).unwrap()).unwrap();
            assert!(history(&folder).is_empty());
            assert!(!inbox.saved("camera", &photo));
        }
        fs::write(&path, &contents).unwrap();
        fs::write(&bad, contents).unwrap();
        assert!(!inbox.saved("other", &photo));
        drop(inbox);
        let items = history(&folder);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item.photo, photo);
        let rows = items[0].shooting.as_ref().unwrap().exposure();
        assert_eq!(
            serde_json::to_value(rows).unwrap(),
            serde_json::json!([{"title":"ISO","value":"400"}])
        );
        assert!(items[0].tagged);
        assert_eq!(items[0].asset_id.as_deref(), Some("asset"));
        fs::remove_file(path).unwrap();
        fs::remove_file(bad).unwrap();
        fs::remove_dir(folder).unwrap();
    }
    #[test]
    fn sync_run_survives_retries_and_other_cameras_until_the_queue_drains() {
        let folder = std::env::temp_dir().join(format!("sync-runs-{}", std::process::id()));
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: without_receipt,
            core: &Transfers::default(),
            canceled: &AtomicBool::new(false),
        };
        let offer = |camera: &str, key: &str, depth| {
            {
                let mut monitor = shell.core.monitor();
                monitor.activate(camera);
                monitor.live_offer(key.into(), "photo.JPG", 1, depth, std::time::Instant::now());
            }
            // Sync opens a new inbox on every connection.
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            inbox.begin_sync();
            inbox.run_id().to_owned()
        };
        let first = offer("a", "1", 1);
        shell
            .core
            .monitor()
            .advisory(2, false, 1, std::time::Instant::now());
        shell.core.monitor().acknowledged(false);
        assert_ne!(offer("b", "3", 1), first);
        shell.core.monitor().acknowledged(false);
        assert_eq!(offer("a", "1", 2), first);
        shell.core.monitor().acknowledged(true);
        assert_eq!(offer("a", "2", 1), first);
        shell.core.monitor().interrupted();
        assert_eq!(offer("a", "2", 1), first);
        shell.core.monitor().acknowledged(true);
        assert_ne!(offer("a", "4", 1), first);
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn recovery_requires_an_exact_asset_or_an_explicit_current_retry() {
        let folder =
            std::env::temp_dir().join(format!("companion-recovery-{}", std::process::id()));
        let app = Transfers::default();
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: without_receipt,
            core: &app,
            canceled: &AtomicBool::new(false),
        };
        let mut inbox = Inbox::new(&folder, &shell).unwrap();
        let photo = Photo {
            filename: "DSCF0001.JPG".into(),
            capture_date: "20261212T120000".into(),
            size: 3,
        };
        let key = id("camera", &photo);
        let interrupt = |asset| {
            let receipt = Receipt {
                run_id: "recovered".into(),
                run_started: 123.,
                item: Delivery {
                    id: key.clone(),
                    camera: "camera".into(),
                    photo: photo.clone(),
                },
                model: None,
                shooting: None,
                saved: 1.,
                tagged: false,
                asset_id: None,
            };
            let mut attempt = Publication::new(&folder, receipt).unwrap();
            attempt.prepare(asset, true).unwrap();
            assert!(attempt.prepare("replacement", false).is_err());
        };
        let tokens = || {
            app.archive
                .lock()
                .unwrap()
                .interrupted
                .iter()
                .map(|p| p.token.clone())
                .collect::<Vec<_>>()
        };
        interrupt("first");
        restore(&app, &folder, None, |_| false);
        assert!(!inbox.saved("camera", &photo));
        assert!(matches!(
            block_on(inbox.resume("camera", &photo)),
            Err(Error::Canceled)
        ));
        assert!(block_on(inbox.resume("another", &photo)).is_ok());
        let token = &tokens()[0];
        restore(&app, &folder, Some("old"), |_| false);
        assert_eq!(&tokens()[0], token);
        restore(&app, &folder, Some(token), |_| false);
        assert!(block_on(inbox.resume("camera", &photo)).is_ok());
        assert!(tokens().is_empty());

        interrupt("second");
        restore(&app, &folder, Some(token), |asset| asset == "first");
        assert!(!inbox.saved("camera", &photo));
        let current = tokens()[0].clone();
        assert_ne!(token, &current);
        // A positive lookup takes precedence even if the user asked to retry.
        restore(&app, &folder, Some(&current), |asset| asset == "second");
        restore(&app, &folder, None, |_| panic!("already saved"));
        assert!(inbox.saved("camera", &photo));
        assert!(tokens().is_empty());
        let receipts = history(&folder);
        assert_eq!(receipts.len(), 1);
        assert!(receipts[0].tagged);
        assert_eq!(receipts[0].asset_id.as_deref(), Some("second"));
        assert_eq!(receipts[0].run_id, "recovered");
        drop(inbox);
        fs::remove_file(folder.join(format!("{key}.saved"))).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn failed_transaction_releases_the_offer() {
        extern "C" fn reject(
            _: *mut c_void,
            _: *const u8,
            _: usize,
            out: *mut Publication,
        ) -> bool {
            unsafe {
                crate::fm_prepare_photo(out, c"aborted".as_ptr(), false);
            }
            false
        }
        let folder = std::env::temp_dir().join(format!("companion-reject-{}", std::process::id()));
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: reject,
            core: &Transfers::default(),
            canceled: &AtomicBool::new(false),
        };
        let photo = Photo {
            filename: "DSCF1234.JPG".into(),
            capture_date: "20261212T001122".into(),
            size: 3,
        };
        block_on(async {
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            inbox.begin_import();
            inbox.resume("camera", &photo).await.unwrap();
            inbox.write(0, b"abc").await.unwrap();
            assert!(inbox.complete("camera", &photo).await.is_err());
            assert!(!inbox.saved("camera", &photo));
            assert_eq!(inbox.last_asset_id(), None);
            assert_eq!(inbox.resume("camera", &photo).await.unwrap(), 0);
        });
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn requires_receipt_and_restarts_an_interrupted_file() {
        let folder = std::env::temp_dir().join(format!("fujimod-companion-{}", std::process::id()));
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: without_receipt,
            core: &Transfers::default(),
            canceled: &AtomicBool::new(false),
        };
        let photo = Photo {
            filename: "DSCF1234.JPG".into(),
            capture_date: "20261212T001122".into(),
            size: 3,
        };
        block_on(async {
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            inbox.begin_import();
            assert_eq!(inbox.resume("camera", &photo).await.unwrap(), 0);
            inbox.write(0, b"a").await.unwrap();
            assert!(inbox.write(2, b"b").await.is_err());
            assert!(inbox.complete("camera", &photo).await.is_err());
            drop(inbox);
            assert!(!folder.join("incoming.part").exists());
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            inbox.begin_import();
            assert_eq!(inbox.resume("camera", &photo).await.unwrap(), 0);
            inbox.write(0, b"abc").await.unwrap();
            assert!(inbox.complete("camera", &photo).await.is_err());
            assert!(!inbox.saved("camera", &photo));
            let saved = folder.join(format!("{}.saved", id("camera", &photo)));
            fs::write(&saved, b"receipt").unwrap();
            assert!(!inbox.saved("camera", &photo));
            assert!(!inbox.saved("other", &photo));
            let changed = Photo { size: 4, ..photo };
            assert!(!inbox.saved("camera", &changed));
            fs::remove_file(saved).unwrap();
        });
        fs::remove_dir(folder).unwrap();
    }
}
