use crate::Shell;
use fujimod_fuji_wireless::{Error, Photo, Result, import::Destination};
use serde_json::json;
use sha2::{Digest, Sha256};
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
        })
    }
}

impl Destination for Inbox<'_> {
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        self.folder
            .join(format!("{}.saved", id(camera, photo)))
            .is_file()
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
        if !self
            .shell
            .emit(json!({"id":key,"camera":camera,"photo":photo}))
            || !self.saved(camera, photo)
        {
            return Err(fail("Could not save to Photos"));
        }
        Ok(())
    }
}
impl Drop for Inbox<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.folder.join("incoming.part"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Companion, Core};
    use futures_lite::future::block_on;
    use std::{
        ffi::{c_char, c_void},
        sync::atomic::AtomicBool,
    };

    extern "C" fn without_receipt(_: *mut c_void, _: *const c_char) -> bool {
        true
    }
    #[test]
    fn requires_receipt_and_restarts_an_interrupted_file() {
        let folder = std::env::temp_dir().join(format!("fujimod-companion-{}", std::process::id()));
        let shell = Shell {
            context: std::ptr::null_mut(),
            callback: without_receipt,
            core: Core::<Companion>::new(),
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
            assert!(inbox.saved("camera", &photo));
            assert!(!inbox.saved("other", &photo));
            let changed = Photo { size: 4, ..photo };
            assert!(!inbox.saved("camera", &changed));
            fs::remove_file(saved).unwrap();
        });
        fs::remove_dir(folder).unwrap();
    }
}
