use crate::{
    Event, Publication, Shell,
    app::{Delivery, Input, Receipt},
};
use fujimod_fuji_wireless::{Error, Photo, Result, import::Destination};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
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

impl<'a> Inbox<'a> {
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
    async fn resume(&mut self, _: &str, photo: &Photo) -> Result<u32> {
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
        let pending = self.folder.join(format!("{key}.pending"));
        // Check that a receipt can be staged before publishing to the system library.
        let mut file = File::create(&pending).map_err(fail)?;
        let mut result = Publication::default();
        let success = self.shell.emit(&item, &mut result);
        let Some((asset_id, tagged)) = result.committed.filter(|_| success) else {
            drop(file);
            let _ = fs::remove_file(pending);
            return Err(fail("Could not save to Photos"));
        };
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
            tagged,
            asset_id,
        };
        serde_json::to_writer(&mut file, &receipt).map_err(fail)?;
        file.sync_all().map_err(fail)?;
        drop(file);
        fs::rename(pending, self.folder.join(format!("{key}.saved"))).map_err(fail)?;
        self.shell
            .core
            .dispatch(Event::Input(Input::Saved { item: receipt }));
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
    let receipt: Receipt = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let item = &receipt.item;
    if path.file_stem()?.to_str()? != item.id || item.id != id(&item.camera, &item.photo) {
        return None;
    }
    Some(receipt)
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
            unsafe { crate::fm_photo_saved(output, c"asset".as_ptr(), true) };
            true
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
