//! A picker scoped to one camera-initiated PC AUTO SAVE offer.
use crate::{Connection, Error, Photo, Result, import::Destination, object_info};
use fujimod_ptp::{self as ptp, ObjectInfo};
use futures_lite::{
    future,
    io::{AsyncRead, AsyncWrite},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_offered: u32,
    pub page_size: u32,
    pub max_selected: u32,
    pub max_total_bytes: u64,
    /// Zero disables GetThumb. Thumbnails are delivered individually.
    pub max_thumbnail_bytes: usize,
    /// Time allowed for each reply while the camera is waiting.
    pub idle_timeout: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_offered: 1_000_000,
            page_size: 24,
            max_selected: 1024,
            max_total_bytes: 32 * 1024 * 1024 * 1024,
            max_thumbnail_bytes: 4 * 1024 * 1024,
            idle_timeout: Duration::from_secs(120),
        }
    }
}
impl Limits {
    pub(crate) fn validate(self) -> Result<()> {
        if matches!(self.max_offered, 0 | u32::MAX)
            || self.page_size == 0
            || self.max_selected == 0
            || self.max_total_bytes == 0
            || self.idle_timeout.is_zero()
            || Instant::now().checked_add(self.idle_timeout).is_none()
        {
            return Err(invalid("invalid selection limits"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub handle: u32,
    pub photo: Photo,
    pub saved: bool,
    pub selected: bool,
}

/// Camera order, newest first. The selected counts include other pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub camera: String,
    pub offered: u32,
    /// Zero-based page number.
    pub index: u32,
    pub pages: u32,
    pub items: Vec<Item>,
    pub selected: u32,
    pub selected_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Toggle(u32),
    Next,
    Previous,
    /// Download the selected originals, newest first.
    Download,
    /// Discard the selection and finish the offer successfully.
    Done,
}

#[allow(async_fn_in_trait)]
pub trait Picker {
    /// Called once per loaded item before presenting a page. Copy preview
    /// bytes here only if the application needs to retain them.
    fn item(
        &mut self,
        _camera: &str,
        _page: u32,
        _item: &Item,
        _thumbnail: Option<&[u8]>,
    ) -> Result<()> {
        Ok(())
    }
    /// Reply to this snapshot only. Return Error::Canceled to abort the offer.
    /// The future may be dropped on timeout. Never block the receiver thread.
    async fn choose(&mut self, page: &Page) -> Result<Action>;
}

fn invalid(message: &str) -> Error {
    Error::Protocol(message.into())
}

pub(crate) trait Plan {
    async fn select<S: AsyncRead + AsyncWrite + Unpin>(
        self,
        session: &mut Connection<S>,
        camera: &str,
        destination: &impl Destination,
        offered: u32,
        proceed: impl FnMut() -> bool,
    ) -> Result<Vec<(u32, Photo)>>;
}

pub(crate) struct Automatic;
impl Plan for Automatic {
    async fn select<S: AsyncRead + AsyncWrite + Unpin>(
        self,
        session: &mut Connection<S>,
        camera: &str,
        destination: &impl Destination,
        offered: u32,
        proceed: impl FnMut() -> bool,
    ) -> Result<Vec<(u32, Photo)>> {
        crate::autosave::scan(
            session,
            offered,
            |photo| destination.saved(camera, photo),
            proceed,
            |_, photo| photo,
        )
        .await
    }
}

pub(crate) struct Interactive<'a, P, F> {
    pub(crate) limits: Limits,
    pub(crate) picker: &'a mut P,
    pub(crate) stop: F,
}

#[derive(Default)]
struct Selection {
    handles: BTreeMap<u32, Photo>,
    identities: BTreeSet<Photo>,
    bytes: u64,
}
impl Selection {
    fn toggle(&mut self, item: &mut Item, limits: Limits) -> Result<()> {
        if item.saved {
            return Err(invalid("photo already saved"));
        }
        if item.selected {
            self.handles.remove(&item.handle);
            self.identities.remove(&item.photo);
            self.bytes -= u64::from(item.photo.size);
        } else {
            let bytes = self
                .bytes
                .checked_add(u64::from(item.photo.size))
                .filter(|&n| n <= limits.max_total_bytes)
                .ok_or_else(|| invalid("selection exceeds byte limit"))?;
            if self.handles.len() >= limits.max_selected as usize {
                return Err(invalid("selection exceeds item limit"));
            }
            if !self.identities.insert(item.photo.clone()) {
                return Err(invalid("two selections share a receipt"));
            }
            self.handles.insert(item.handle, item.photo.clone());
            self.bytes = bytes;
        }
        item.selected = !item.selected;
        Ok(())
    }
}

async fn thumbnail<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    handle: u32,
    info: &ObjectInfo,
    cap: usize,
) -> Result<Option<Vec<u8>>> {
    if info.thumb_format != 0x3801 || info.thumb_size < 4 || info.thumb_size as usize > cap {
        return Ok(None);
    }
    // GetObjectInfo just primed this position. A camera may still decline its
    // thumbnail. A broken stream cannot be reused for the next transaction.
    match session
        .download_bounded(ptp::GET_THUMB, &[handle], cap)
        .await
    {
        Ok(reply)
            if reply.data.starts_with(&[0xff, 0xd8]) && reply.data.ends_with(&[0xff, 0xd9]) =>
        {
            Ok(Some(reply.data))
        }
        Ok(_) | Err(ptp::Error::Response { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl<P: Picker, F: Future<Output = Error>> Plan for Interactive<'_, P, F> {
    async fn select<S: AsyncRead + AsyncWrite + Unpin>(
        self,
        session: &mut Connection<S>,
        camera: &str,
        destination: &impl Destination,
        offered: u32,
        mut proceed: impl FnMut() -> bool,
    ) -> Result<Vec<(u32, Photo)>> {
        let Self {
            limits,
            picker,
            stop,
        } = self;
        if offered > limits.max_offered || camera.trim().is_empty() {
            return Err(invalid("invalid camera or offer size"));
        }
        let mut stop = std::pin::pin!(stop);
        let mut selected = Selection::default();
        let mut page = Page {
            camera: camera.into(),
            offered,
            index: 0,
            pages: offered.div_ceil(limits.page_size),
            items: Vec::new(),
            selected: 0,
            selected_bytes: 0,
        };
        if offered == 0 {
            return Ok(Vec::new());
        }
        loop {
            page.items.clear();
            let high = offered - page.index * limits.page_size;
            for handle in (high.saturating_sub(limits.page_size) + 1..=high).rev() {
                if !proceed() {
                    return Err(Error::Canceled);
                }
                let info = object_info(session, handle).await?;
                let photo = Photo::from(&info);
                if photo.filename.is_empty()
                    || matches!(photo.size, 0 | u32::MAX)
                    || info.format == 0x3001
                {
                    return Err(invalid("invalid offered photo"));
                }
                let saved = destination.saved(camera, &photo);
                let prior = selected.handles.get(&handle);
                if prior.is_some_and(|p| p != &photo || saved) {
                    return Err(invalid("photo changed during selection"));
                }
                let item = Item {
                    handle,
                    photo,
                    saved,
                    selected: prior.is_some(),
                };
                if !proceed() {
                    return Err(Error::Canceled);
                }
                let preview = if saved {
                    None
                } else {
                    thumbnail(session, handle, &info, limits.max_thumbnail_bytes).await?
                };
                picker.item(camera, page.index, &item, preview.as_deref())?;
                page.items.push(item);
            }
            loop {
                if !proceed() {
                    return Err(Error::Canceled);
                }
                page.selected = selected.handles.len() as u32;
                page.selected_bytes = selected.bytes;
                let reply = future::or(async { Err(stop.as_mut().await) }, async {
                    future::or(
                        async {
                            futures_timer::Delay::new(limits.idle_timeout).await;
                            Err(Error::Timeout("photo selection expired".into()))
                        },
                        picker.choose(&page),
                    )
                    .await
                })
                .await?;
                match reply {
                    Action::Done => return Ok(Vec::new()),
                    Action::Download if !selected.handles.is_empty() => {
                        return Ok(selected.handles.into_iter().rev().collect());
                    }
                    Action::Toggle(handle) => {
                        let item = page
                            .items
                            .iter_mut()
                            .find(|i| i.handle == handle)
                            .ok_or_else(|| invalid("photo outside active page"))?;
                        selected.toggle(item, limits)?;
                    }
                    Action::Next if page.index + 1 < page.pages => {
                        page.index += 1;
                        break;
                    }
                    Action::Previous if page.index > 0 => {
                        page.index -= 1;
                        break;
                    }
                    _ => return Err(invalid("unavailable picker action")),
                }
            }
        }
    }
}
