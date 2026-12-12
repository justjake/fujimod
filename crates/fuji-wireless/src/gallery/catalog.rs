//! Lazy metadata cache for one gallery session and one handle-list revision.
use super::*;
use fujimod_ptp::StreamingTransport;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Debug, Clone, Copy)]
pub struct CatalogLimits {
    pub max_objects: usize,
    pub max_page: usize,
    pub max_thumbnail_bytes: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogOrder {
    Camera,
    Newest,
}
#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub metadata: BrowseMetadata,
    epoch: Arc<()>,
}
#[derive(Debug, Clone)]
pub struct CatalogPage {
    pub entries: Vec<CatalogEntry>,
    pub total: usize,
    pub loaded: usize,
    /// Newest order is global only when all handle metadata has been loaded.
    pub complete: bool,
}
/// Borrows a gallery snapshot and its session. No thumbnail prefetch,
/// repeated handle scans or implicit full metadata scan occurs.
pub struct Catalog<'a, T> {
    reader: MetadataReader<'a, T>,
    gallery: &'a mut Gallery,
    limits: CatalogLimits,
    cache: BTreeMap<u32, BrowseMetadata>,
    epoch: Arc<()>,
    valid: bool,
    sizes_comparable: bool,
}
impl<'a, T: StreamingTransport> Catalog<'a, T> {
    pub fn new(
        session: &'a mut Session<T>,
        gallery: &'a mut Gallery,
        limits: CatalogLimits,
    ) -> Result<Self> {
        if limits.max_page == 0
            || limits.max_objects == 0
            || limits.max_thumbnail_bytes == 0
            || gallery.handles.len() > limits.max_objects
        {
            return Err(error("invalid gallery catalog limits"));
        }
        let mut unique = BTreeSet::new();
        if gallery
            .handles
            .iter()
            .any(|&h| h == 0 || h == u32::MAX || !unique.insert(h))
        {
            return Err(error("invalid catalog handle list"));
        }
        Ok(Self {
            reader: MetadataReader::new(session, gallery.profile),
            gallery,
            limits,
            cache: BTreeMap::new(),
            epoch: Arc::new(()),
            valid: true,
            sizes_comparable: true,
        })
    }
    pub fn gallery(&self) -> &Gallery {
        self.gallery
    }
    pub fn uses_object_properties(&self) -> bool {
        self.reader.uses_object_properties()
    }
    /// Finish browsing and return the same session/gallery for a selected batch.
    pub fn into_parts(self) -> (&'a mut Session<T>, &'a mut Gallery) {
        (self.reader.into_session(), self.gallery)
    }
    /// Return a loaded entry without I/O. Missing means not yet loaded or absent.
    pub fn entry_by_handle(&self, handle: u32) -> Result<Option<CatalogEntry>> {
        self.check()?;
        Ok(self
            .cache
            .get(&handle)
            .cloned()
            .map(|metadata| CatalogEntry {
                metadata,
                epoch: self.epoch.clone(),
            }))
    }
    /// Camera-list index, independent of current cached sorting.
    pub fn entry_at(&self, index: usize) -> Result<Option<CatalogEntry>> {
        self.check()?;
        match self.gallery.handles.get(index) {
            Some(h) => self.entry_by_handle(*h),
            None => Ok(None),
        }
    }
    fn check(&self) -> Result<()> {
        if self.valid {
            Ok(())
        } else {
            Err(error("catalog requires refresh"))
        }
    }
    fn range(&self, offset: usize, count: usize, total: usize) -> Result<std::ops::Range<usize>> {
        self.check()?;
        if count == 0 || count > self.limits.max_page || offset > total {
            return Err(error("invalid catalog page"));
        }
        Ok(offset..offset.saturating_add(count).min(total))
    }
    fn invalidate(&mut self) {
        self.valid = false;
        self.gallery.handles.clear();
        self.cache.clear();
        self.sizes_comparable = true;
        self.epoch = Arc::new(());
    }
    fn page(&self, metadata: Vec<BrowseMetadata>) -> CatalogPage {
        CatalogPage {
            entries: metadata
                .into_iter()
                .map(|metadata| CatalogEntry {
                    metadata,
                    epoch: self.epoch.clone(),
                })
                .collect(),
            total: self.gallery.handles.len(),
            loaded: self.cache.len(),
            complete: self.cache.len() == self.gallery.handles.len(),
        }
    }
    /// Load at most count missing entries at camera-list indices. Cached entries
    /// require no I/O. Cancellation between reads retains completed cache entries.
    pub async fn load_page(
        &mut self,
        offset: usize,
        count: usize,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<CatalogPage> {
        let range = self.range(offset, count, self.gallery.handles.len())?;
        let handles = self.gallery.handles[range].to_vec();
        for handle in &handles {
            if canceled() {
                return Err(Error::Canceled);
            }
            if !self.cache.contains_key(handle) {
                match self.reader.read(*handle).await {
                    Ok(metadata) => {
                        self.cache.insert(*handle, metadata);
                    }
                    Err(e) => {
                        self.invalidate();
                        return Err(e);
                    }
                }
            }
        }
        Ok(self.page(handles.iter().map(|h| self.cache[h].clone()).collect()))
    }
    /// Sort only already-loaded entries. Newest means capture wall-clock order,
    /// not handle order; absent/invalid dates are last. No camera I/O occurs.
    pub fn cached_page(
        &self,
        offset: usize,
        count: usize,
        order: CatalogOrder,
    ) -> Result<CatalogPage> {
        let range = self.range(offset, count, self.cache.len())?;
        let mut values: Vec<_> = self
            .gallery
            .handles
            .iter()
            .filter_map(|h| self.cache.get(h))
            .collect();
        if order == CatalogOrder::Newest {
            // Stable ties retain camera-list order, without interpreting it as time.
            values.sort_by_cached_key(|m| std::cmp::Reverse(date_key(m.capture_date.as_deref())));
        }
        Ok(self.page(values[range].iter().map(|m| (*m).clone()).collect()))
    }
    fn entry(&self, entry: &CatalogEntry) -> Result<u32> {
        self.check()?;
        if !Arc::ptr_eq(&self.epoch, &entry.epoch)
            || self.cache.get(&entry.metadata.handle) != Some(&entry.metadata)
        {
            return Err(error("stale or modified catalog selection"));
        }
        Ok(entry.metadata.handle)
    }
    fn matches(entry: &CatalogEntry, info: &ObjectInfo) -> bool {
        entry.metadata.filename == info.filename
            && entry
                .metadata
                .capture_date
                .as_deref()
                .is_none_or(|d| d == info.capture_date)
    }
    /// Explicit thumbnail request, freshly primed and capped before buffering.
    /// A changed browse identity invalidates the entire handle snapshot.
    pub async fn thumbnail(
        &mut self,
        entry: &CatalogEntry,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<Vec<u8>> {
        let handle = self.entry(entry)?;
        if canceled() {
            return Err(Error::Canceled);
        }
        let result = async {
            let info = self.reader.session().object_info(handle).await?;
            let comparable_size = self.sizes_comparable
                && entry.metadata.source == MetadataSource::ObjectInfo
                && entry.metadata.size > 0
                && entry.metadata.size < u64::from(u32::MAX)
                && info.size > 0
                && info.size != u32::MAX;
            if !Self::matches(entry, &info)
                || (comparable_size && entry.metadata.size != u64::from(info.size))
            {
                return Err(error("gallery handle identity changed"));
            }
            if canceled() {
                return Err(Error::Canceled);
            }
            let code = if self.gallery.profile == Profile::XApp {
                GET_PREVIEW_THUMB
            } else {
                GET_THUMB
            };
            Ok(self
                .reader
                .session()
                .download_bounded(code, &[handle], self.limits.max_thumbnail_bytes)
                .await?
                .data)
        }
        .await;
        if result
            .as_ref()
            .is_err_and(|e| !matches!(e, Error::Canceled))
        {
            self.invalidate();
        }
        result
    }
    /// Explicit refresh in supported gallery modes. Older cameras require no I/O.
    pub async fn battery_level(&mut self) -> Result<Option<f64>> {
        self.check()?;
        if self.gallery.profile != Profile::XApp {
            return Ok(None);
        }
        Ok(self
            .gallery
            .xapp_battery(self.reader.session())
            .await?
            .fraction())
    }

    /// Save an explicit selection without losing the session's lazy metadata cache.
    /// Preflight with original ObjectInfo only; no JPEG/RAF data is fetched until
    /// the complete batch meets the byte limits. Each transfer rechecks identity.
    pub async fn download(
        &mut self,
        entries: &[&CatalogEntry],
        camera: &str,
        destination: &mut impl Destination,
        limits: BatchLimits,
        mut notify: impl FnMut(BatchProgress) -> bool,
    ) -> Result<BatchProgress> {
        self.check()?;
        limits.validate_count(entries.len())?;
        if entries.is_empty() || camera.trim().is_empty() {
            return Err(error("missing camera or empty selection"));
        }
        let mut unique = BTreeSet::new();
        for entry in entries {
            if !unique.insert(self.entry(entry)?) {
                return Err(error("duplicate gallery selection"));
            }
        }
        let mut items = Vec::with_capacity(entries.len());
        let profile = self.gallery.profile;
        let inspecting = BatchProgress {
            total: entries.len() as u32,
            ..Default::default()
        };
        for entry in entries {
            if !notify(inspecting) {
                return Err(Error::Canceled);
            }
            self.sizes_comparable = false;
            let handle = entry.metadata.handle;
            let session = self.reader.session();
            let mut result = crate::remote_session::bounded(
                limits.item_timeout,
                std::future::pending(),
                async {
                    let info =
                        prepare_download(session, profile, handle, TransferSize::Original).await?;
                    finish_download(session, profile).await?;
                    Ok(info)
                },
            )
            .await;
            if matches!(result, Err(Error::Timeout(_))) {
                let cleanup = crate::remote_session::bounded(
                    limits.cleanup_timeout,
                    std::future::pending(),
                    finish_download(session, profile),
                )
                .await;
                result = with_cleanup(result, cleanup);
            }
            match result {
                Ok(expected) if Self::matches(entry, &expected) => {
                    items.push(BatchItem { handle, expected })
                }
                Ok(_) => {
                    self.invalidate();
                    return Err(error("gallery handle identity changed"));
                }
                Err(e) => {
                    self.invalidate();
                    return Err(e);
                }
            }
        }
        let selection = BatchSelection {
            gallery: self.gallery,
            camera,
            items: &items,
        };
        let result = download_batch(
            self.reader.session(),
            selection,
            destination,
            limits,
            notify,
        )
        .await;
        if result
            .as_ref()
            .is_err_and(|e| !matches!(e, Error::Canceled))
        {
            self.invalidate();
        }
        result
    }

    /// Fresh original-mode inspection produces the BatchItem identity. Browsing
    /// size is not compared because it can describe a different representation.
    pub async fn select(
        &mut self,
        entry: &CatalogEntry,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<BatchItem> {
        let handle = self.entry(entry)?;
        if canceled() {
            return Err(Error::Canceled);
        }
        self.sizes_comparable = false;
        let result = inspect_original(self.reader.session(), self.gallery.profile, handle).await;
        let inspection = match result {
            Ok(i) => i,
            Err(e) => {
                self.invalidate();
                return Err(e);
            }
        };
        if !Self::matches(entry, inspection.info()) {
            self.invalidate();
            return Err(error("gallery handle identity changed"));
        }
        if canceled() {
            return Err(Error::Canceled);
        }
        Ok(BatchItem::from(&inspection))
    }
    /// Change the active filter, invalidating cached entries and selection
    /// tokens before I/O. Local validation errors leave the old page usable.
    pub async fn apply_filter(
        &mut self,
        filter: TypedFilter,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<()> {
        if canceled() {
            return Err(Error::Canceled);
        }
        let (filter, value) = filter.parts();
        let bytes = prepare_filter(self.gallery, filter, &value, self.limits.max_objects)?;
        self.invalidate();
        set_filter(
            self.reader.session(),
            self.gallery,
            filter,
            &bytes,
            self.limits.max_objects,
        )
        .await?;
        self.valid = true;
        Ok(())
    }
    /// Invalidate selections before relisting; failure leaves no usable cache.
    /// Fast-metadata fallback belongs to the session and is retained.
    pub async fn refresh(&mut self, mut canceled: impl FnMut() -> bool) -> Result<()> {
        if canceled() {
            return Err(Error::Canceled);
        }
        self.invalidate();
        let filtered = self
            .gallery
            .import
            .as_ref()
            .is_some_and(|m| m.require_filtered_handles);
        self.gallery.handles = list_handles_with_fallback(
            self.reader.session(),
            self.gallery.profile,
            self.limits.max_objects,
            !filtered,
        )
        .await?;
        self.valid = true;
        Ok(())
    }
    pub async fn switch_sd_card(
        &mut self,
        slot: SdCardSlot,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<()> {
        if canceled() {
            return Err(Error::Canceled);
        }
        if self.gallery.profile != Profile::XApp || slot == SdCardSlot::Single {
            return Err(error("SD card switch requires XApp and an explicit slot"));
        }
        if slot == self.gallery.sd_card_slot {
            return self.refresh(canceled).await;
        }
        self.invalidate();
        super::switch_sd_card(
            self.reader.session(),
            self.gallery,
            slot,
            self.limits.max_objects,
        )
        .await?;
        self.valid = true;
        Ok(())
    }
}
fn error(message: &str) -> Error {
    Error::Protocol(message.into())
}
fn date_key(value: Option<&str>) -> Option<i64> {
    let v = value?;
    // Supported PTP basic capture clock. Other forms remain visible but unknown
    // for ordering, rather than guessing offsets or accepting impossible dates.
    if v.len() != 15 || !v.is_ascii() || &v[8..9] != "T" {
        return None;
    }
    let date = format!(
        "{}:{}:{} {}:{}:{}",
        &v[..4],
        &v[4..6],
        &v[6..8],
        &v[9..11],
        &v[11..13],
        &v[13..15]
    );
    fujimod_photo_metadata::CaptureTime::parse(&date, None, None)
        .ok()
        .map(|t| t.local_unix_seconds)
}
