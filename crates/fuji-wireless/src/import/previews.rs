//! Optional embedded previews from bytes already being saved.
use super::{Destination, Photo, Result};
use fujimod_photo_metadata::embedded_thumbnail;

/// Forward original bytes unchanged and publish at most one borrowed EXIF
/// thumbnail per new download. A resumed prefix is never fetched again.
pub struct Previews<'a, D, F> {
    inner: &'a mut D,
    callback: F,
    active: Option<Prefix>,
}

struct Prefix {
    camera: String,
    photo: Photo,
    bytes: Vec<u8>,
    next: usize,
}

impl<'a, D: Destination, F: FnMut(&str, &Photo, &[u8])> Previews<'a, D, F> {
    pub fn new(inner: &'a mut D, callback: F) -> Self {
        Self {
            inner,
            callback,
            active: None,
        }
    }

    fn inspect(&mut self, offset: u32, chunk: &[u8]) {
        let Some(p) = self.active.as_mut() else {
            return;
        };
        if offset as usize != p.bytes.len() {
            self.active = None;
            return;
        }
        let limit = p.photo.size.min(crate::PART) as usize;
        let part = &chunk[..chunk.len().min(limit - p.bytes.len())];
        let prefix = if offset == 0 {
            part
        } else {
            p.bytes.extend_from_slice(part);
            &p.bytes
        };
        if prefix.len() < p.next {
            return;
        }
        // The usual full first part can be inspected directly. Only accumulate
        // short parts, doubling the probe interval to bound total parsing work.
        if let Ok(Some(jpeg)) = embedded_thumbnail(prefix, p.photo.size) {
            (self.callback)(&p.camera, &p.photo, jpeg);
        } else if prefix.len() < limit {
            p.next = (prefix.len() * 2).min(limit);
            if offset == 0 {
                p.bytes.extend_from_slice(part);
            }
            return;
        }
        self.active = None;
    }
}

impl<D: Destination, F: FnMut(&str, &Photo, &[u8])> Destination for Previews<'_, D, F> {
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        self.inner.saved(camera, photo)
    }
    async fn resume(&mut self, camera: &str, photo: &Photo) -> Result<u32> {
        self.active = None;
        let offset = self.inner.resume(camera, photo).await?;
        if offset == 0 && photo.size > 0 {
            self.active = Some(Prefix {
                camera: camera.into(),
                photo: photo.clone(),
                bytes: Vec::new(),
                next: 1,
            });
        }
        Ok(offset)
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        self.inner.write(offset, bytes).await?;
        self.inspect(offset, bytes);
        Ok(())
    }
    async fn complete(&mut self, camera: &str, photo: &Photo) -> Result<()> {
        self.active = None;
        self.inner.complete(camera, photo).await
    }
}
