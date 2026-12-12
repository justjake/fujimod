use crate::{
    Application, Event, Shell,
    app::{Delivery, Input, Receipt},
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
    active: Option<File>,
    offset: u32,
    prefix: Vec<u8>,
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

    pub(super) fn new(folder: &'a Path, shell: &'a Shell<'a>) -> Result<Self> {
        fs::create_dir_all(folder).map_err(fail)?;
        Ok(Self {
            folder,
            shell,
            active: None,
            offset: 0,
            prefix: Vec::new(),
        })
    }
}

impl Destination for Inbox<'_> {
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        let path = self.folder.join(format!("{}.saved", id(camera, photo)));
        committed(&path).is_some()
    }
    async fn resume(&mut self, camera: &str, photo: &Photo) -> Result<u32> {
        let key = id(camera, photo);
        self.check_pending(&key)?;
        if photo.size == 0
            || photo.filename.contains(['/', '\\', '\0'])
            || photo.filename.len() > 180
        {
            return Err(fail("Invalid camera file"));
        }
        // A disconnected camera can reuse handles. Restart only the unfinished file.
        self.active = Some(File::create(self.folder.join("incoming.part")).map_err(fail)?);
        self.offset = 0;
        self.prefix.clear();
        Ok(0)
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
        // An APP1 segment may span many network records. Bound the header
        // copy and parse it only once, after the entire file has arrived.
        let remaining = (128 * 1024usize).saturating_sub(self.prefix.len());
        self.prefix
            .extend_from_slice(&bytes[..bytes.len().min(remaining)]);
        self.offset += bytes.len() as u32;
        Ok(())
    }
    async fn complete(&mut self, camera: &str, photo: &Photo) -> Result<()> {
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
            - 978_307_200.0;
        let (model, shooting) = crate::shooting::read(&self.prefix);
        let receipt = Receipt {
            model,
            shooting,
            item,
            saved,
            tagged: false,
            asset_id: None,
        };
        let mut publication = Publication::new(self.folder, receipt).map_err(fail)?;
        if !self
            .shell
            .emit(publication.receipt.item.clone(), &mut publication)
            || !publication.prepared
        {
            // The platform explicitly reported a failed transaction. If the
            // process instead died during the callback, its journal survives.
            if publication.prepared {
                fs::remove_file(&publication.pending).map_err(fail)?;
            }
            return Err(fail("Could not save to Photos"));
        }
        if let Err(error) = fs::rename(&publication.pending, saved_path) {
            restore_locked(self.shell.core, self.folder, None, |_| false);
            return Err(fail(error));
        }
        self.shell.core.dispatch(Event::Input(Input::Saved {
            item: publication.receipt.clone(),
        }));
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
    app: &Application,
    folder: &Path,
    retry: Option<&str>,
    exists: impl Fn(&str) -> bool,
) {
    let _guard = app.journal.lock().expect("publication journal");
    restore_locked(app, folder, retry, exists)
}

fn restore_locked(
    app: &Application,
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
            interrupted.push(crate::app::Interrupted {
                token,
                item: receipt.item,
            });
        }
    }
    app.dispatch(Event::Input(Input::History {
        items: history(folder),
        interrupted: Some(interrupted),
    }));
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
    use crate::Application;
    use futures_lite::future::block_on;
    use std::{
        ffi::{c_char, c_void},
        sync::atomic::AtomicBool,
    };

    extern "C" fn without_receipt(_: *mut c_void, _: *const c_char, _: *mut Publication) -> bool {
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
        jpeg[50] = b'Z';
        assert!(crate::shooting::read(&jpeg).0.is_none());
    }

    #[test]
    fn receipt_reopens_only_for_the_committed_camera_and_photo() {
        extern "C" fn publish(_: *mut c_void, _: *const c_char, output: *mut Publication) -> bool {
            unsafe { crate::fm_prepare_photo(output, c"asset".as_ptr(), true) }
        }
        let folder = std::env::temp_dir().join(format!("companion-receipt-{}", std::process::id()));
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: publish,
            core: &Application::default(),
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
            inbox.resume("camera", &photo).await.unwrap();
            for (i, bytes) in header.chunks(7).enumerate() {
                inbox.write((i * 7) as u32, bytes).await.unwrap();
            }
            assert!(history(&folder).is_empty());
            inbox.complete("camera", &photo).await.unwrap();
        });
        let path = folder.join(format!("{}.saved", id("camera", &photo)));
        let contents = fs::read(&path).unwrap();
        let inbox = Inbox::new(&folder, &shell).unwrap();
        assert!(inbox.saved("camera", &photo));
        let bad = folder.join(format!("{}.saved", id("other", &photo)));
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
    fn recovery_requires_an_exact_asset_or_an_explicit_current_retry() {
        use crate::app::Operation;
        use serde_json::json;
        let folder =
            std::env::temp_dir().join(format!("companion-recovery-{}", std::process::id()));
        let app = Application::default();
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
        let send = |input| app.dispatch(Event::Input(serde_json::from_value(input).unwrap()));
        let actions =
            || serde_json::to_value(send(json!({"refresh":{}})).view).unwrap()["recovery"].clone();
        interrupt("first");
        restore(&app, &folder, None, |_| false);
        assert_eq!(actions(), json!([]));
        send(json!({"launch":{"camera":"camera","name":"test","resume":false}}));
        assert!(!inbox.saved("camera", &photo));
        assert!(matches!(
            block_on(inbox.resume("camera", &photo)),
            Err(Error::Canceled)
        ));
        assert!(block_on(inbox.resume("another", &photo)).is_ok());
        let pending = &actions()[0];
        assert_eq!(pending["title"], photo.filename);
        let invoke = |action, token| send(json!({"invoke":{"action":action,"id":token}}));
        let token = pending["id"].as_str().unwrap();
        assert!(invoke("allowReimport", "old").effects.is_empty());
        let check = invoke("checkImport", token);
        let [Operation::AuthorizeRead { request }] = &check.effects[..] else {
            panic!()
        };
        assert!(invoke("allowReimport", token).effects.is_empty());
        send(json!({"photoAccess":{"access":"denied","request":request}}));
        assert!(actions()[0]["check"].is_null());
        let retry = invoke("allowReimport", token);
        assert!(
            matches!(&retry.effects[..], [Operation::LoadHistory{retry:Some(choice)}] if choice==token)
        );
        restore(&app, &folder, Some(token), |_| false);
        assert!(block_on(inbox.resume("camera", &photo)).is_ok());
        assert_eq!(actions(), json!([]));

        interrupt("second");
        restore(&app, &folder, Some(token), |asset| asset == "first");
        assert!(!inbox.saved("camera", &photo));
        let current = actions()[0]["id"].as_str().unwrap().to_owned();
        assert_ne!(token, current);
        // A positive lookup takes precedence even if the user asked to retry.
        restore(&app, &folder, Some(&current), |asset| asset == "second");
        restore(&app, &folder, None, |_| panic!("already saved"));
        assert!(inbox.saved("camera", &photo));
        assert_eq!(actions(), json!([]));
        let receipts = history(&folder);
        assert_eq!(receipts.len(), 1);
        assert!(receipts[0].tagged);
        assert_eq!(receipts[0].asset_id.as_deref(), Some("second"));
        drop(inbox);
        fs::remove_file(folder.join(format!("{key}.saved"))).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn failed_transaction_releases_the_offer() {
        extern "C" fn reject(_: *mut c_void, _: *const c_char, out: *mut Publication) -> bool {
            unsafe {
                crate::fm_prepare_photo(out, c"aborted".as_ptr(), false);
            }
            false
        }
        let folder = std::env::temp_dir().join(format!("companion-reject-{}", std::process::id()));
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: reject,
            core: &Application::default(),
            canceled: &AtomicBool::new(false),
        };
        let photo = Photo {
            filename: "DSCF1234.JPG".into(),
            capture_date: "20261212T001122".into(),
            size: 3,
        };
        block_on(async {
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            inbox.resume("camera", &photo).await.unwrap();
            inbox.write(0, b"abc").await.unwrap();
            assert!(inbox.complete("camera", &photo).await.is_err());
            assert!(!inbox.saved("camera", &photo));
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
            core: &Application::default(),
            canceled: &AtomicBool::new(false),
        };
        let photo = Photo {
            filename: "DSCF1234.JPG".into(),
            capture_date: "20261212T001122".into(),
            size: 3,
        };
        block_on(async {
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            assert_eq!(inbox.resume("camera", &photo).await.unwrap(), 0);
            inbox.write(0, b"a").await.unwrap();
            assert!(inbox.write(2, b"b").await.is_err());
            assert!(inbox.complete("camera", &photo).await.is_err());
            drop(inbox);
            assert!(!folder.join("incoming.part").exists());
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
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
