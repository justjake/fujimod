//! App-facing browsing and delivery from one open camera session.
//! The application owns connection setup and supplies the same stable camera
//! name and durable destination it uses for PC AUTO SAVE.
mod storage;

use super::{ptp, wireless};
use futures_lite::io::{AsyncRead, AsyncWrite};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use wireless::{
    Error, Result,
    gallery::{BatchItem, Catalog, CatalogEntry, NegotiatedGallery},
};
pub use wireless::{
    gallery::{BatchLimits, BatchProgress, CatalogLimits},
    import::Destination,
};

fn invalid(message: &str) -> Error {
    Error::Protocol(message.into())
}

/// Entries are immutable and scoped to the library that listed them.
/// Handles, file names and browse sizes alone are not download identities.
#[derive(Clone)]
pub struct Entry {
    origin: Arc<()>,
    item: Item,
}
#[derive(Clone)]
enum Item {
    Storage(u32, Arc<ptp::ObjectInfo>),
    Wifi(CatalogEntry),
}

impl Entry {
    pub fn handle(&self) -> u32 {
        match &self.item {
            Item::Storage(handle, _) => *handle,
            Item::Wifi(entry) => entry.metadata.handle,
        }
    }
    /// Untrusted display text. Do not use it directly as an output path.
    pub fn filename(&self) -> &str {
        match &self.item {
            Item::Storage(_, info) => &info.filename,
            Item::Wifi(entry) => &entry.metadata.filename,
        }
    }
    /// Raw camera date. No time zone is assumed.
    pub fn capture_date(&self) -> Option<&str> {
        match &self.item {
            Item::Storage(_, info) => Some(info.capture_date.as_str()),
            Item::Wifi(entry) => entry.metadata.capture_date.as_deref(),
        }
        .filter(|s| !s.is_empty())
    }
    /// The Wi-Fi browser can report the size of a different representation.
    pub fn size_hint(&self) -> Option<u64> {
        let size = match &self.item {
            Item::Storage(_, info) => u64::from(info.size),
            Item::Wifi(entry) => entry.metadata.size,
        };
        (size > 0 && size != u64::from(u32::MAX)).then_some(size)
    }
}

enum Source<'a, T> {
    Storage {
        session: &'a mut ptp::Session<T>,
        storage: u32,
        parent: u32,
        handles: Vec<u32>,
        cache: BTreeMap<u32, Arc<ptp::ObjectInfo>>,
    },
    Wifi(Catalog<'a, T>),
}

/// Borrows a storage session or a negotiated gallery. Reopen after reconnect
/// or a change to camera storage, filters or connection mode.
pub struct Library<'a, T> {
    camera: String,
    limits: CatalogLimits,
    origin: Arc<()>,
    source: Source<'a, T>,
}

impl<'a, S: AsyncRead + AsyncWrite + Unpin> Library<'a, ptp::StreamTransport<S>> {
    /// Borrow a gallery after CameraSession::open_gallery. Use the camera
    /// returned by the same introduction for the saved-photo identity.
    pub fn connected(
        owner: &'a mut wireless::client::CameraSession<S>,
        camera: &wireless::Camera,
        limits: CatalogLimits,
    ) -> Result<Self> {
        let (session, gallery) = owner
            .gallery()
            .ok_or_else(|| invalid("camera gallery is not open"))?;
        Self::wifi(session, &camera.name, gallery, limits)
    }
}

impl<'a, T: ptp::StreamingTransport> Library<'a, T> {
    fn check(camera: &str, limits: CatalogLimits) -> Result<()> {
        if camera.trim().is_empty()
            || limits.max_objects == 0
            || limits.max_page == 0
            || limits.max_thumbnail_bytes == 0
        {
            return Err(invalid(
                "missing camera name or invalid photo library limits",
            ));
        }
        Ok(())
    }

    /// Standard PTP storage. Use parent 0 for all objects or u32::MAX for root.
    /// Only the handle list is transferred here. Metadata is fetched by page.
    pub async fn storage(
        session: &'a mut ptp::Session<T>,
        camera: &str,
        storage: u32,
        parent: u32,
        limits: CatalogLimits,
    ) -> Result<Self> {
        Self::check(camera, limits)?;
        let cap = limits
            .max_objects
            .checked_add(1)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| invalid("object count limit overflow"))?;
        let reply = session
            .download_bounded(ptp::GET_OBJECT_HANDLES, &[storage, 0, parent], cap)
            .await?;
        let mut reader = ptp::Reader::new(&reply.data);
        let handles = reader.u32_array()?;
        let mut seen = BTreeSet::new();
        if reader.remaining() != 0
            || handles.len() > limits.max_objects
            || handles
                .iter()
                .any(|h| matches!(*h, 0 | u32::MAX) || !seen.insert(*h))
        {
            return Err(invalid("invalid storage handles"));
        }
        Ok(Self {
            camera: camera.to_owned(),
            limits,
            origin: Arc::new(()),
            source: Source::Storage {
                session,
                storage,
                parent,
                handles,
                cache: BTreeMap::new(),
            },
        })
    }

    /// Use the gallery returned by automatic Wi-Fi negotiation, including
    /// direct connections and Bluetooth-assisted handoff.
    pub fn wifi(
        session: &'a mut ptp::Session<T>,
        camera: &str,
        gallery: &'a mut NegotiatedGallery,
        limits: CatalogLimits,
    ) -> Result<Self> {
        Self::check(camera, limits)?;
        Ok(Self {
            camera: camera.to_owned(),
            limits,
            origin: Arc::new(()),
            source: Source::Wifi(Catalog::new(session, &mut gallery.gallery, limits)?),
        })
    }

    pub fn len(&self) -> usize {
        match &self.source {
            Source::Storage { handles, .. } => handles.len(),
            Source::Wifi(catalog) => catalog.gallery().handles.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Refresh a coarse indicator (0 to 1) where a scale is established.
    /// Unknown and unsupported return None. No guessing from USB raw fields.
    pub async fn battery_level(&mut self) -> Result<Option<f64>> {
        match &mut self.source {
            Source::Storage { .. } => Ok(None),
            Source::Wifi(catalog) => catalog.battery_level().await,
        }
    }

    /// Read in camera order, retaining completed metadata across repeated pages.
    pub async fn page(
        &mut self,
        offset: usize,
        count: usize,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<Vec<Entry>> {
        if offset > self.len() || count == 0 || count > self.limits.max_page {
            return Err(invalid("invalid photo library page"));
        }
        let origin = &self.origin;
        match &mut self.source {
            Source::Wifi(catalog) => Ok(catalog
                .load_page(offset, count, canceled)
                .await?
                .entries
                .into_iter()
                .map(|entry| Entry {
                    origin: origin.clone(),
                    item: Item::Wifi(entry),
                })
                .collect()),
            Source::Storage {
                session,
                storage,
                parent,
                handles,
                cache,
            } => {
                let slice = &handles[offset..offset.saturating_add(count).min(handles.len())];
                let mut entries = Vec::with_capacity(slice.len());
                for &handle in slice {
                    if canceled() {
                        return Err(Error::Canceled);
                    }
                    let info = match cache.entry(handle) {
                        std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::btree_map::Entry::Vacant(e) => {
                            let info = session.object_info(handle).await?;
                            if (!matches!(*storage, 0 | u32::MAX) && info.storage != *storage)
                                || (!matches!(*parent, 0 | u32::MAX) && info.parent != *parent)
                            {
                                return Err(invalid("object outside requested storage or folder"));
                            }
                            e.insert(Arc::new(info))
                        }
                    };
                    entries.push(Entry {
                        origin: origin.clone(),
                        item: Item::Storage(handle, info.clone()),
                    });
                }
                Ok(entries)
            }
        }
    }

    fn check_entry(&self, entry: &Entry) -> Result<()> {
        if !Arc::ptr_eq(&self.origin, &entry.origin) {
            return Err(invalid("photo belongs to another library"));
        }
        Ok(())
    }

    /// Request one thumbnail after checking the current handle identity.
    pub async fn thumbnail(
        &mut self,
        entry: &Entry,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>> {
        self.check_entry(entry)?;
        match (&mut self.source, &entry.item) {
            (Source::Wifi(catalog), Item::Wifi(item)) => catalog.thumbnail(item, canceled).await,
            (Source::Storage { session, .. }, Item::Storage(handle, info)) => {
                if canceled() {
                    return Err(Error::Canceled);
                }
                let size = info.thumb_size as usize;
                if size == 0
                    || size > self.limits.max_thumbnail_bytes
                    || session.object_info(*handle).await? != **info
                {
                    return Err(invalid("thumbnail unavailable, too large or changed"));
                }
                if canceled() {
                    return Err(Error::Canceled);
                }
                let reply = session
                    .download_bounded(ptp::GET_THUMB, &[*handle], size)
                    .await?;
                if reply.data.len() != size {
                    return Err(invalid("thumbnail size mismatch"));
                }
                Ok(reply.data)
            }
            _ => Err(invalid("wrong photo source")),
        }
    }

    /// Save originals sequentially through the same receipt and resume interface
    /// as PC AUTO SAVE. Return false from notify to stop between operations.
    pub async fn download(
        &mut self,
        entries: &[Entry],
        destination: &mut impl Destination,
        limits: BatchLimits,
        notify: impl FnMut(BatchProgress) -> bool,
    ) -> Result<BatchProgress> {
        limits.validate_count(entries.len())?;
        if entries.is_empty() {
            return Err(invalid("empty photo selection"));
        }
        for entry in entries {
            self.check_entry(entry)?;
        }
        match &mut self.source {
            Source::Wifi(catalog) => {
                let selected = entries
                    .iter()
                    .map(|entry| match &entry.item {
                        Item::Wifi(item) => Ok(item),
                        _ => Err(invalid("wrong photo source")),
                    })
                    .collect::<Result<Vec<_>>>()?;
                catalog
                    .download(&selected, &self.camera, destination, limits, notify)
                    .await
            }
            Source::Storage { session, .. } => {
                let items = entries
                    .iter()
                    .map(|entry| match &entry.item {
                        Item::Storage(handle, info) => Ok(BatchItem {
                            handle: *handle,
                            expected: (**info).clone(),
                        }),
                        _ => Err(invalid("wrong photo source")),
                    })
                    .collect::<Result<Vec<_>>>()?;
                limits.validate_originals(&items)?;
                storage::download(session, &self.camera, &items, destination, limits, notify).await
            }
        }
    }
}
