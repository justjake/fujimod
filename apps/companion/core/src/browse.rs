//! Shared Review selection for Camera Remote and PC AUTO SAVE.
//! One session owns its handles from the initial offer through selection and transfer.
pub(crate) mod remote;
use crate::{
    Event as AppEvent, Phase, Shell, View,
    stage::{self, Inbox},
};
use fujimod_fuji_wireless::{
    self as wifi, Connection, Error, Photo, Result,
    import::{Destination, Progress},
};
use futures_lite::io::{AsyncRead, AsyncWrite};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

const PAGE: u32 = 24;
const MAX_PREVIEW: usize = 4 * 1024 * 1024;
pub use GalleryAction as Action;
pub(super) type Actions = mpsc::Receiver<Action>;

#[derive(Debug, Clone, Serialize, Deserialize, facet::Facet)]
#[repr(C)]
pub enum GalleryAction {
    Toggle { handle: u32 },
    Choose { keys: Vec<String>, download: bool },
    ClearSelection,
    Mark { key: String, edit: ReviewEdit },
    Next,
    Previous,
    Download,
    Done,
    ImportAll { offer: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize, facet::Facet)]
#[repr(C)]
pub enum ReviewEdit {
    Rate(u8),
    Flag,
    Reject,
}

// These marks belong to Companion. Never write a PTP property or a
// transfer receipt in response to a curation action.
#[derive(Default, Clone, Serialize, Deserialize, Debug, PartialEq)]
pub(crate) struct Marks {
    pub rating: Option<u8>,
    pub flagged: bool,
    pub rejected: bool,
}
impl Marks {
    fn apply(&mut self, edit: ReviewEdit, camera_rating: Option<u8>) {
        match edit {
            ReviewEdit::Rate(n) if n <= 5 => {
                self.rating = Some(if Some(n) == self.rating.or(camera_rating) {
                    0
                } else {
                    n
                })
            }
            ReviewEdit::Rate(_) => (),
            ReviewEdit::Flag => {
                self.flagged = !self.flagged;
                self.rejected = false;
            }
            ReviewEdit::Reject => {
                self.rejected = !self.rejected;
                self.flagged = false;
            }
        }
    }
    fn load(folder: &std::path::Path, key: &str) -> Self {
        fs::read(folder.join(format!("{key}.marks")))
            .ok()
            .and_then(|data| serde_json::from_slice::<Self>(&data).ok())
            .filter(|m| m.rating.unwrap_or_default() <= 5 && !(m.flagged && m.rejected))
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
    pub(crate) preview: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) protected: bool,
    pub(crate) marks: Marks,
    pub(crate) shooting: Option<Box<crate::shooting::Shooting>>,
}
#[derive(Default, Clone, Serialize)]
pub(super) struct Gallery {
    pub(crate) count: u32,
    pub(crate) page: u32,
    pub(crate) pages: u32,
    pub(crate) items: Vec<Item>,
    pub(crate) selected: BTreeMap<u32, Photo>,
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
                pages: count.div_ceil(PAGE),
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
                Event::Ready => g.loading = false,
                Event::Input(Action::Done) => {
                    g.selected.clear();
                    g.done = true;
                }
                Event::Input(action) if !g.loading => match action {
                    Action::Toggle { handle } => {
                        if let Some(item) = g.items.iter().find(|i| i.handle == handle && !i.saved)
                            && g.selected.remove(&handle).is_none()
                        {
                            g.selected.insert(handle, item.photo.clone());
                        }
                    }
                    Action::ClearSelection => g.selected.clear(),
                    Action::Choose { keys, download } => {
                        // A bulk action is scoped to the displayed page. An
                        // obsolete request must never import an earlier selection.
                        if !keys.is_empty()
                            && keys
                                .iter()
                                .all(|key| g.items.iter().any(|i| !i.saved && i.id == *key))
                        {
                            for item in &g.items {
                                if keys.contains(&item.id) {
                                    g.selected.insert(item.handle, item.photo.clone());
                                }
                            }
                            g.done = download;
                        }
                    }
                    Action::Download if !g.selected.is_empty() => g.done = true,
                    Action::Next if g.page + 1 < g.pages => g.change_page(g.page + 1),
                    Action::Previous if g.page > 0 => g.change_page(g.page - 1),
                    _ => {}
                },
                _ => {}
            }
        }
    }
}
impl Gallery {
    fn change_page(&mut self, page: u32) {
        self.page = page;
        self.items.clear();
        self.loading = true;
    }
}
fn dispatch(shell: &Shell<'_>, event: Event) {
    shell.event(AppEvent::Browse(event))
}
struct Previews(Vec<PathBuf>);
impl Drop for Previews {
    fn drop(&mut self) {
        for file in &self.0 {
            let _ = fs::remove_file(file);
        }
    }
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
    let mut previews = Previews(Vec::new());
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
                return Ok(g.selected);
            };
            // Closing Camera Remote also turns off the access point. Preserve
            // the page, its previews and the approved session until Done.
            let selected = std::mem::take(&mut g.selected);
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
        if g.loading {
            if g.items.is_empty() {
                previews = Previews(Vec::new());
            }
            let remaining = count - g.page * PAGE - g.items.len() as u32;
            if remaining == 0 || g.items.len() == PAGE as usize {
                dispatch(shell, Event::Ready);
                last_input = Instant::now();
                continue;
            }
            let (handle, info, bytes, header) = if let Some(source) = remote.as_deref_mut() {
                if g.items.is_empty() {
                    source.originals.retain(|h, _| g.selected.contains_key(h));
                }
                let handle = source.gallery.handles[remaining as usize - 1];
                let preview = wifi::remote_session::bounded(
                    Duration::from_secs(15),
                    std::future::pending(),
                    source.row(session, handle),
                )
                .await?;
                if !shell.core.current_remote(source.request) {
                    return Err(Error::Canceled);
                }
                (handle, preview.info, preview.thumbnail, preview.header)
            } else {
                let handle = remaining;
                let info = wifi::object_info(session, handle).await?;
                let photo = Photo::from(&info);
                let mut bytes = None;
                if inbox.review_receipt(camera, &photo).is_none()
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
            let mut preview = false;
            if let Some(data) =
                bytes.filter(|data| data.starts_with(&[0xff, 0xd8]) && data.len() <= MAX_PREVIEW)
            {
                let path = inbox.folder.join(format!("{id}.preview"));
                preview = fs::write(&path, data).is_ok();
                previews.0.push(path);
            }
            dispatch(
                shell,
                Event::Add(Item {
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
                }),
            );
            continue;
        }
        match actions.recv_timeout(Duration::from_millis(350)) {
            Ok(Action::Mark { key, edit }) => {
                if let Some(item) = g.items.iter_mut().find(|i| i.id == key) {
                    item.marks
                        .apply(edit, item.shooting.as_ref().and_then(|s| s.rating));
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
        return wifi::import::receive_unsaved(session, camera, inbox, p, |progress| {
            shell.stock_progress(progress);
            !shell.stopped()
        })
        .await;
    }
    let selected = select(session, camera, inbox, shell, actions, p.offered, None).await?;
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
            preview: false,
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
        m.apply(ReviewEdit::Flag, Some(4));
        assert_eq!(m.rating, None);
        m.apply(ReviewEdit::Rate(4), Some(4));
        assert_eq!(m.rating, Some(0));
        m.apply(ReviewEdit::Rate(5), Some(4));
        m.apply(ReviewEdit::Reject, Some(4));
        assert_eq!(m.rating, Some(5));
        assert!(m.rejected && !m.flagged);
        m.store(&folder, "a").unwrap();
        assert_eq!(Marks::load(&folder, "a"), m);
        assert_eq!(Marks::load(&folder, "b"), Marks::default());
        fs::remove_file(folder.join("a.marks")).unwrap();
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn selection_is_limited_to_unsaved_items_and_expires_with_the_offer() {
        let core = Transfers::default();
        let send = |event| {
            core.observe(AppEvent::Browse(event));
        };
        send(Event::Open(PAGE + 1));
        send(Event::Add(item(25, true)));
        send(Event::Add(item(24, false)));
        send(Event::Ready);
        for handle in [25, 24, 1] {
            send(Event::Input(Action::Toggle { handle }));
        }
        send(Event::Input(Action::Next));
        let second = core.receiver().gallery.unwrap();
        assert_eq!(second.page, 1);
        assert!(second.items.is_empty());
        assert_eq!(second.selected.keys().copied().collect::<Vec<_>>(), [24]);
        send(Event::Add(item(1, false)));
        send(Event::Ready);
        send(Event::Input(Action::Toggle { handle: 1 }));
        send(Event::Input(Action::Download));
        let chosen = core.receiver().gallery.unwrap();
        assert!(chosen.done);
        assert_eq!(chosen.selected.len(), 2);
        core.observe(AppEvent::Finished(Progress::default()));
        assert!(core.receiver().gallery.is_none());
    }
}
