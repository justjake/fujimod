//! Shared Review selection for Camera Remote and PC AUTO SAVE.
//! One session owns its handles from the initial offer through selection and transfer.
mod cache;
pub(crate) mod remote;
use crate::{
    Event as AppEvent, Phase, Shell, View,
    stage::{self, Inbox},
};
use cache::ThumbnailCache;
use fujimod_fuji_wireless::{
    self as wifi, Connection, Error, Photo, Result,
    import::{Destination, Progress},
};
use futures_lite::io::{AsyncRead, AsyncWrite};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    sync::mpsc,
    time::{Duration, Instant},
};

const BATCH: u32 = 24;
const MAX_PREVIEW: usize = 4 * 1024 * 1024;
pub use GalleryAction as Action;
pub(super) type Actions = mpsc::Receiver<Action>;

#[derive(Debug, Clone, Serialize, Deserialize, facet::Facet)]
#[repr(C)]
pub enum GalleryAction {
    RestorePreview {
        handle: u32,
        key: String,
    },
    Toggle {
        handle: u32,
    },
    SelectAll {
        saved: Option<bool>,
        minimum: u8,
        maximum: u8,
    },
    DownloadOne {
        key: String,
    },
    ClearSelection,
    Rate {
        key: String,
        stars: u8,
    },
    LoadMore {
        loaded: u32,
    },
    Download,
    ImportAll {
        offer: u64,
    },
}

// These marks belong to Companion. Never write a PTP property or a
// transfer receipt in response to a curation action.
#[derive(Default, Clone, Serialize, Deserialize, Debug, PartialEq)]
pub(crate) struct Marks {
    pub rating: Option<u8>,
}
impl Marks {
    fn rate(&mut self, stars: u8, camera_rating: Option<u8>) {
        if stars <= 5 {
            self.rating = Some(if Some(stars) == self.rating.or(camera_rating) {
                0
            } else {
                stars
            });
        }
    }
    fn load(folder: &std::path::Path, key: &str) -> Self {
        fs::read(folder.join(format!("{key}.marks")))
            .ok()
            .and_then(|data| serde_json::from_slice::<Self>(&data).ok())
            .filter(|m| m.rating.unwrap_or_default() <= 5)
            .unwrap_or_default()
    }
    fn store(&self, folder: &std::path::Path, key: &str) -> std::io::Result<()> {
        let path = folder.join(format!("{key}.marks"));
        let temp = path.with_extension("marks.tmp");
        fs::write(&temp, serde_json::to_vec(self)?)?;
        fs::rename(temp, path)
    }
}

#[derive(Clone, Serialize)]
pub(super) struct Item {
    pub(crate) handle: u32,
    pub(crate) id: String,
    pub(crate) photo: Photo,
    pub(crate) saved: bool,
    pub(crate) preview: Option<String>,
    pub(crate) revision: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) protected: bool,
    pub(crate) marks: Marks,
    pub(crate) shooting: Option<Box<crate::shooting::Shooting>>,
}
#[derive(Clone, Serialize)]
pub(crate) struct Selection {
    photo: Photo,
    pub saved: bool,
}
impl From<&Item> for Selection {
    fn from(i: &Item) -> Self {
        Self {
            photo: i.photo.clone(),
            saved: i.saved,
        }
    }
}

#[derive(Default, Clone, Serialize)]
pub(super) struct Gallery {
    pub(crate) count: u32,
    target: u32,
    pub(crate) items: Vec<Item>,
    pub(crate) selected: BTreeMap<u32, Selection>,
    pub(crate) scanning: Option<u32>,
    pub(crate) loading: bool,
    #[serde(skip)]
    pub(crate) done: bool,
}

pub(super) enum Event {
    Offered(u64),
    Open(u32),
    Resume(Gallery),
    Marked(String, Marks),
    Add(Item),
    Ready,
    Scanning(u32),
    Input(Action),
}
pub(super) fn update(view: &mut View, event: Event) {
    match event {
        Event::Offered(id) => {
            view.phase = Phase::Browsing;
            view.offer = Some(id);
        }
        Event::Resume(gallery) => {
            view.phase = Phase::Browsing;
            view.fraction = 0.0;
            view.gallery = Some(gallery);
        }
        Event::Open(count) => {
            view.phase = Phase::Browsing;
            view.gallery = Some(Gallery {
                count,
                target: count.min(BATCH),
                loading: true,
                ..Default::default()
            });
        }
        event => {
            let Some(g) = view.gallery.as_mut() else {
                return;
            };
            match event {
                Event::Marked(key, marks) => {
                    if let Some(item) = g.items.iter_mut().find(|i| i.id == key) {
                        item.marks = marks;
                    }
                }
                Event::Add(item) => g.items.push(item),
                Event::Scanning(n) => g.scanning = Some(n),
                Event::Ready => g.loading = false,
                Event::Input(action) => match action {
                    Action::Toggle { handle } => {
                        if let Some(item) = g.items.iter().find(|i| i.handle == handle)
                            && g.selected.remove(&handle).is_none()
                        {
                            g.selected.insert(handle, item.into());
                        }
                    }
                    Action::ClearSelection => g.selected.clear(),
                    Action::DownloadOne { key } => {
                        if let Some(item) = g.items.iter().find(|i| i.id == key && !i.saved) {
                            g.selected.clear();
                            g.selected.insert(item.handle, item.into());
                            g.done = true;
                        }
                    }
                    Action::Download if g.import_count() != 0 => g.done = true,
                    Action::LoadMore { loaded }
                        if !g.loading && loaded == g.items.len() as u32 && loaded < g.count =>
                    {
                        g.target = (loaded + BATCH).min(g.count);
                        g.loading = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}
impl Gallery {
    pub(crate) fn import_count(&self) -> u32 {
        self.selected.values().filter(|s| !s.saved).count() as u32
    }
    fn take_imports(&mut self) -> BTreeMap<u32, Photo> {
        std::mem::take(&mut self.selected)
            .into_iter()
            .filter_map(|(h, s)| (!s.saved).then_some((h, s.photo)))
            .collect()
    }
}
impl Item {
    pub(crate) fn rating(&self) -> u8 {
        self.marks
            .rating
            .or_else(|| self.shooting.as_ref()?.rating)
            .unwrap_or_default()
    }
}
fn dispatch(shell: &Shell<'_>, event: Event) {
    shell.event(AppEvent::Browse(event))
}
// The receipt key scopes a photo to its camera. A rewritten file may keep
// that identity, so also bind cached pixels to the camera's modification
// date and the advertised dimensions and size of this representation.
fn thumbnail_key(camera: &str, info: &fujimod_ptp::ObjectInfo) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(stage::id(camera, &Photo::from(info)));
    for field in [
        info.storage,
        info.width,
        info.height,
        info.thumb_width,
        info.thumb_height,
        info.thumb_size,
    ] {
        digest.update(field.to_le_bytes());
    }
    digest.update(info.modification_date.as_bytes());
    format!("{:x}", digest.finalize())
}

async fn load_item<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    camera: &str,
    inbox: &Inbox<'_>,
    remote: Option<&mut remote::Source<'_>>,
    previews: &mut ThumbnailCache,
    remaining: u32,
) -> Result<Item> {
    let mut path = None;
    let mut cached = |info: &fujimod_ptp::ObjectInfo| {
        let file = previews.lookup(&thumbnail_key(camera, info))?;
        let data = fs::read(&file).ok()?;
        path = Some(file);
        Some(data)
    };
    let (handle, info, bytes, header) = if let Some(source) = remote {
        let handle = source.gallery.handles[remaining as usize - 1];
        let preview = wifi::remote_session::bounded(
            Duration::from_secs(15),
            std::future::pending(),
            source.row(session, handle, cached),
        )
        .await?;
        (handle, preview.info, preview.thumbnail, preview.header)
    } else {
        let handle = remaining;
        let info = wifi::object_info(session, handle).await?;
        let photo = Photo::from(&info);
        let mut bytes = cached(&info);
        if bytes.is_none()
            && inbox.review_receipt(camera, &photo).is_none()
            && info.thumb_format != 0
            && info.thumb_size <= MAX_PREVIEW as u32
        {
            match session.thumbnail(handle).await {
                Ok(data) => bytes = Some(data),
                Err(fujimod_ptp::Error::Response { .. }) => {}
                Err(e) => return Err(e.into()),
            }
        }
        (handle, info, bytes, Vec::new())
    };
    let photo = Photo::from(&info);
    let receipt = inbox.review_receipt(camera, &photo);
    let saved = receipt.is_some();
    let id = receipt.unwrap_or_else(|| stage::id(camera, &photo));
    let shooting = crate::shooting::from_header(&header)
        .or_else(|| saved.then(|| inbox.saved_shooting(&id)).flatten())
        .or_else(|| {
            bytes
                .as_deref()
                .and_then(|data| crate::shooting::read(data).1)
        });
    let preview = path
        .or_else(|| {
            let data = bytes.as_deref().filter(|data| data.len() <= MAX_PREVIEW)?;
            previews.store(&thumbnail_key(camera, &info), data)
        })
        .and_then(|p| p.into_os_string().into_string().ok());
    Ok(Item {
        handle,
        shooting,
        marks: Marks::load(inbox.folder, &id),
        width: info.width,
        height: info.height,
        protected: info.protection != 0,
        id,
        photo,
        saved,
        preview,
        revision: 0,
    })
}

async fn select<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    camera: &str,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    actions: &Actions,
    count: u32,
    mut remote: Option<&mut remote::Source<'_>>,
) -> Result<BTreeMap<u32, Photo>> {
    if count == 0 {
        return Ok(BTreeMap::new());
    }
    if count > 1_000_000 {
        return Err(Error::Protocol("Camera photo count out of range".into()));
    }
    // Drop input sent while the preceding gallery was closing.
    for _ in actions.try_iter() {}
    dispatch(shell, Event::Open(count));
    let mut last_input = Instant::now();
    let mut previews = ThumbnailCache::open(
        shell
            .core
            .thumbnail_folder
            .get()
            .cloned()
            .unwrap_or_else(|| inbox.folder.join("thumbnails")),
    );
    let mut checked = Instant::now();
    loop {
        if shell.stopped() {
            return Err(Error::Canceled);
        }
        if !shell.core.reviewing(camera)
            || remote
                .as_ref()
                .is_some_and(|r| !shell.core.current_remote(r.request))
        {
            return Ok(BTreeMap::new());
        }
        let mut g = shell
            .core
            .receiver()
            .gallery
            .ok_or_else(|| Error::Protocol("Gallery ended".into()))?;
        if g.done {
            let Some(source) = remote.as_deref_mut().filter(|_| !g.selected.is_empty()) else {
                return Ok(g.take_imports());
            };
            // Closing Camera Remote also turns off the access point. Preserve
            // the grid, its previews and the approved session until Review closes.
            let selected = g.take_imports();
            source.completed += remote::download(session, source, inbox, shell, selected).await?;
            for item in &mut g.items {
                if !item.saved && inbox.saved(camera, &item.photo) {
                    item.saved = true;
                    item.shooting = item
                        .shooting
                        .take()
                        .or_else(|| inbox.saved_shooting(&item.id));
                }
            }
            g.done = false;
            dispatch(shell, Event::Resume(g));
            last_input = Instant::now();
            checked = last_input;
            continue;
        }
        // Let actions interrupt a batch between photos. The camera still
        // handles only one operation at a time on this session.
        let wait = if g.loading {
            Duration::ZERO
        } else {
            Duration::from_millis(350)
        };
        match actions.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) if g.loading => {
                let loaded = g.items.len() as u32;
                if loaded >= g.target {
                    dispatch(shell, Event::Ready);
                } else {
                    let item = load_item(
                        session,
                        camera,
                        inbox,
                        remote.as_deref_mut(),
                        &mut previews,
                        count - loaded,
                    )
                    .await?;
                    if remote
                        .as_ref()
                        .is_some_and(|source| !shell.core.current_remote(source.request))
                    {
                        return Err(Error::Canceled);
                    }
                    dispatch(shell, Event::Add(item));
                }
                last_input = Instant::now();
            }
            Ok(Action::SelectAll {
                saved,
                minimum,
                maximum,
            }) => {
                // Metadata alone is sufficient unless the filter needs ratings.
                // In that case reuse the grid reader for the original MakerNote
                // and retain each new row for scrolling, even if canceled.
                let ratings = minimum..=maximum;
                let need_ratings = minimum > 0 || maximum < 5;
                let mut selected = BTreeMap::new();
                dispatch(shell, Event::Scanning(0));
                for index in 0..count {
                    if shell.stopped()
                        || !shell.core.reviewing(camera)
                        || remote
                            .as_ref()
                            .is_some_and(|r| !shell.core.current_remote(r.request))
                    {
                        return Err(Error::Canceled);
                    }
                    if let Ok(Action::ClearSelection) = actions.try_recv() {
                        selected.clear();
                        break;
                    }
                    if index % 8 == 7 {
                        dispatch(shell, Event::Scanning(index + 1));
                    }
                    let remaining = count - index;
                    if need_ratings && index as usize == g.items.len() {
                        let item = load_item(
                            session,
                            camera,
                            inbox,
                            remote.as_deref_mut(),
                            &mut previews,
                            remaining,
                        )
                        .await?;
                        g.items.push(item);
                    }
                    let handle = remote
                        .as_ref()
                        .map_or(remaining, |r| r.gallery.handles[remaining as usize - 1]);
                    let entry = if let Some(i) = g.items.get(index as usize) {
                        if !ratings.contains(&i.rating()) {
                            continue;
                        }
                        Selection::from(i)
                    } else {
                        let info = wifi::remote_session::bounded(
                            Duration::from_secs(15),
                            std::future::pending(),
                            async {
                                if let Some(source) = remote.as_deref_mut() {
                                    source.metadata(session, handle).await
                                } else {
                                    wifi::object_info(session, handle).await
                                }
                            },
                        )
                        .await?;
                        let photo = Photo::from(&info);
                        Selection {
                            saved: inbox.review_receipt(camera, &photo).is_some(),
                            photo,
                        }
                    };
                    if saved.is_none_or(|filter| filter == entry.saved) {
                        selected.insert(handle, entry);
                    }
                }
                g.selected = selected;
                g.scanning = None;
                dispatch(shell, Event::Resume(g));
                last_input = Instant::now();
            }
            Ok(Action::RestorePreview { handle, key }) => {
                let Some(index) = g
                    .items
                    .iter()
                    .position(|i| i.handle == handle && i.id == key)
                else {
                    continue;
                };
                let item = &mut g.items[index];
                if item
                    .preview
                    .as_ref()
                    .is_some_and(|p| !std::path::Path::new(p).exists())
                {
                    let refreshed = load_item(
                        session,
                        camera,
                        inbox,
                        remote.as_deref_mut(),
                        &mut previews,
                        count - index as u32,
                    )
                    .await?;
                    if refreshed.id != item.id || refreshed.handle != handle {
                        return Err(Error::Protocol(
                            "Camera photo changed while browsing".into(),
                        ));
                    }
                    item.preview = refreshed.preview;
                    item.revision += 1;
                    dispatch(shell, Event::Resume(g));
                }
            }
            Ok(Action::Rate { key, stars }) => {
                if let Some(item) = g.items.iter_mut().find(|i| i.id == key) {
                    item.marks
                        .rate(stars, item.shooting.as_ref().and_then(|s| s.rating));
                    item.marks.store(inbox.folder, &item.id).map_err(|e| {
                        Error::Destination(format!("Could not save photo marks: {e}"))
                    })?;
                    dispatch(shell, Event::Marked(item.id.clone(), item.marks.clone()));
                    last_input = Instant::now();
                }
            }
            Ok(action) => {
                last_input = Instant::now();
                dispatch(shell, Event::Input(action));
            }
            Err(mpsc::RecvTimeoutError::Timeout) if last_input.elapsed() < CHOICE_TIMEOUT => {
                if remote.is_some() && checked.elapsed() >= CHECK_CAMERA {
                    wifi::remote_session::bounded(
                        Duration::from_secs(10),
                        std::future::pending(),
                        wifi::events(session),
                    )
                    .await?;
                    checked = Instant::now();
                }
            }
            _ => return Err(Error::Timeout("Camera selection expired".into())),
        }
    }
}

const CHOICE_TIMEOUT: Duration = Duration::from_secs(120);
const CHECK_CAMERA: Duration = Duration::from_secs(5);

// Opening Review after the handshake must still work. No original or full
// catalog scan is requested until a choice is made for this particular offer.
async fn choose_all<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    camera: &str,
    shell: &Shell<'_>,
    actions: &Actions,
) -> Result<bool> {
    if shell.core.reviewing(camera) {
        return Ok(false);
    }
    if !shell
        .core
        .confirm_imports
        .load(std::sync::atomic::Ordering::Acquire)
    {
        return Ok(true);
    }
    let offer = shell.core.next_offer();
    dispatch(shell, Event::Offered(offer));
    let start = Instant::now();
    let mut checked = start;
    while start.elapsed() < CHOICE_TIMEOUT {
        if shell.stopped() {
            return Err(Error::Canceled);
        }
        if shell.core.reviewing(camera) {
            return Ok(false);
        }
        if checked.elapsed() >= CHECK_CAMERA {
            // Detect a canceled camera session even when the phone is idle.
            wifi::events(session).await?;
            checked = Instant::now();
        }
        match actions.recv_timeout(Duration::from_millis(100)) {
            Ok(Action::ImportAll { offer: id }) if id == offer => return Ok(true),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Canceled),
            _ => {}
        }
    }
    Err(Error::Timeout("Camera selection expired".into()))
}

async fn transfer<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    camera: &str,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    actions: &Actions,
    p: &mut Progress,
) -> Result<()> {
    if p.offered > 0 && choose_all(session, camera, shell, actions).await? {
        inbox.begin_import();
        return wifi::import::receive_unsaved(session, camera, inbox, p, |progress| {
            shell.stock_progress(progress);
            !shell.stopped()
        })
        .await;
    }
    let selected = select(session, camera, inbox, shell, actions, p.offered, None).await?;
    inbox.begin_import();
    p.total = selected.len() as u32;
    wifi::progress(session, 0, p.total).await?;
    for (handle, photo) in selected.into_iter().rev() {
        if shell.stopped() {
            return Err(Error::Canceled);
        }
        let current = wifi::object_info(session, handle).await?;
        if Photo::from(&current) != photo {
            return Err(Error::Protocol("Photo changed after selection".into()));
        }
        if inbox.saved(camera, &photo) {
            return Err(Error::Protocol("Duplicate selection".into()));
        }
        wifi::import::receive_original(session, handle, camera, &photo, inbox, p, &mut |sample| {
            shell.stock_progress(sample);
            !shell.stopped()
        })
        .await?;
        wifi::progress(session, p.saved, p.total).await?;
        shell.stock_progress(*p);
    }
    Ok(())
}

pub(super) async fn receive<S: AsyncRead + AsyncWrite + Unpin>(
    mut session: Connection<S>,
    camera: &str,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    actions: &Actions,
) -> Result<Progress> {
    let mut p = Progress {
        offered: wifi::begin_import(&mut session).await?,
        ..Default::default()
    };
    match transfer(&mut session, camera, inbox, shell, actions, &mut p).await {
        Ok(()) => {
            wifi::finish(session).await?;
            Ok(p)
        }
        Err(e @ Error::Ptp(fujimod_ptp::Error::Ended)) => Err(e),
        Err(cause) => match wifi::abort(session, p.saved, p.total).await {
            Ok(()) => Err(cause),
            Err(cleanup) => Err(Error::Cleanup {
                cause: Box::new(cause),
                cleanup: Box::new(cleanup),
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Transfers;

    fn item(handle: u32, saved: bool) -> Item {
        Item {
            handle,
            id: handle.to_string(),
            photo: Photo {
                filename: format!("{handle}.JPG"),
                capture_date: "20261212T090000".into(),
                size: 10,
            },
            saved,
            preview: None,
            revision: 0,
            shooting: None,
            marks: Marks::default(),
            width: 0,
            height: 0,
            protected: false,
        }
    }

    #[test]
    fn local_edits_survive_reopen_without_changing_camera_rating() {
        let folder = std::env::temp_dir().join(format!("review-marks-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let mut m = Marks::default();
        assert_eq!(m.rating, None);
        m.rate(4, Some(4));
        assert_eq!(m.rating, Some(0));
        m.rate(5, Some(4));
        assert_eq!(m.rating, Some(5));
        m.store(&folder, "a").unwrap();
        assert_eq!(Marks::load(&folder, "a"), m);
        assert_eq!(Marks::load(&folder, "b"), Marks::default());
        fs::remove_file(folder.join("a.marks")).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn selection_includes_saved_items_but_import_skips_them_across_batches() {
        let core = Transfers::default();
        let send = |event| {
            core.observe(AppEvent::Browse(event));
        };
        send(Event::Open(BATCH + 1));
        send(Event::Add(item(25, true)));
        send(Event::Add(item(24, false)));
        send(Event::Ready);
        for handle in [25, 24, 1] {
            send(Event::Input(Action::Toggle { handle }));
        }
        send(Event::Input(Action::LoadMore { loaded: 1 }));
        assert!(!core.receiver().gallery.unwrap().loading);
        send(Event::Input(Action::LoadMore { loaded: 2 }));
        let second = core.receiver().gallery.unwrap();
        assert!(second.loading);
        assert_eq!(second.items.len(), 2);
        assert_eq!(
            second.selected.keys().copied().collect::<Vec<_>>(),
            [24, 25]
        );
        send(Event::Add(item(1, false)));
        send(Event::Ready);
        send(Event::Input(Action::Toggle { handle: 1 }));
        send(Event::Input(Action::Download));
        let mut chosen = core.receiver().gallery.unwrap();
        assert!(chosen.done);
        assert_eq!(chosen.selected.len(), 3);
        assert_eq!(chosen.import_count(), 2);
        assert_eq!(
            chosen.take_imports().into_keys().collect::<Vec<_>>(),
            [1, 24]
        );
        core.observe(AppEvent::Finished(Progress::default()));
        assert!(core.receiver().gallery.is_none());
    }
}
