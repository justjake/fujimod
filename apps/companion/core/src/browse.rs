//! Optional selection inside one camera-initiated PC AUTO SAVE offer.
//! Handles live only until finish or abort. Automatic reception is unchanged.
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
pub(super) type Actions = mpsc::Receiver<Action>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Action {
    Choose { enabled: bool },
    Toggle { handle: u32 },
    Next,
    Previous,
    Download,
    Done,
}

#[derive(Clone, Serialize)]
pub(super) struct Item {
    handle: u32,
    id: String,
    photo: Photo,
    saved: bool,
    preview: bool,
    #[serde(flatten)]
    state: CellState,
}
#[derive(Default, Clone, Serialize)]
struct CellState {
    selected: bool,
    enabled: bool,
    accessibility: &'static str,
}
#[derive(Default, Clone, Serialize)]
pub(super) struct Gallery {
    count: u32,
    page: u32,
    pages: u32,
    items: Vec<Item>,
    selected: BTreeMap<u32, Photo>,
    loading: bool,
    #[serde(skip)]
    done: bool,
}

pub(super) enum Event {
    Open(u32),
    Add(Item),
    Ready,
    Input(Action),
}
pub(super) fn update(view: &mut View, event: Event) {
    match event {
        Event::Open(count) => {
            view.phase = Phase::Browsing;
            view.choose = false;
            view.gallery = Some(Gallery {
                count,
                pages: count.div_ceil(PAGE),
                loading: true,
                ..Default::default()
            });
        }
        Event::Input(Action::Choose { enabled })
            if matches!(view.phase, Phase::Listening | Phase::Complete) =>
        {
            view.choose = enabled;
        }
        event => {
            let Some(g) = view.gallery.as_mut() else {
                return;
            };
            match event {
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
pub(super) fn waiting(shell: &Shell<'_>, actions: &Actions) {
    for action in actions.try_iter() {
        if matches!(action, Action::Choose { .. }) {
            dispatch(shell, Event::Input(action))
        }
    }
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
    inbox: &Inbox<'_>,
    shell: &Shell<'_>,
    actions: &Actions,
    count: u32,
) -> Result<BTreeMap<u32, Photo>> {
    if count == 0 {
        return Ok(BTreeMap::new());
    }
    if count > 1_000_000 {
        return Err(Error::Protocol("Camera photo count out of range".into()));
    }
    dispatch(shell, Event::Open(count));
    let mut last_input = Instant::now();
    let mut previews = Previews(Vec::new());
    loop {
        if shell.stopped() {
            return Err(Error::Canceled);
        }
        let g = shell
            .core
            .receiver()
            .gallery
            .ok_or_else(|| Error::Protocol("Gallery ended".into()))?;
        if g.done {
            return Ok(g.selected);
        }
        if g.loading {
            if g.items.is_empty() {
                previews = Previews(Vec::new());
            }
            let handle = count - g.page * PAGE - g.items.len() as u32;
            if handle == 0 || g.items.len() == PAGE as usize {
                dispatch(shell, Event::Ready);
                last_input = Instant::now();
                continue;
            }
            let info = wifi::object_info(session, handle).await?;
            let photo = Photo::from(&info);
            let id = stage::id(camera, &photo);
            let saved = inbox.saved(camera, &photo);
            let mut preview = false;
            if !saved && info.thumb_format != 0 && info.thumb_size <= 4 * 1024 * 1024 {
                match session.thumbnail(handle).await {
                    Ok(data)
                        if data.starts_with(&[0xff, 0xd8]) && data.len() <= 4 * 1024 * 1024 =>
                    {
                        let path = inbox.folder.join(format!("{id}.preview"));
                        preview = fs::write(&path, data).is_ok();
                        previews.0.push(path);
                    }
                    Ok(_) | Err(fujimod_ptp::Error::Response { .. }) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            dispatch(
                shell,
                Event::Add(Item {
                    handle,
                    id,
                    photo,
                    saved,
                    preview,
                    state: CellState::default(),
                }),
            );
            continue;
        }
        match actions.recv_timeout(Duration::from_millis(350)) {
            Ok(action) => {
                last_input = Instant::now();
                dispatch(shell, Event::Input(action));
            }
            Err(mpsc::RecvTimeoutError::Timeout)
                if last_input.elapsed() < Duration::from_secs(120) => {}
            _ => return Err(Error::Timeout("Camera selection expired".into())),
        }
    }
}

async fn transfer<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    camera: &str,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    actions: &Actions,
    p: &mut Progress,
) -> Result<()> {
    let selected = select(session, camera, inbox, shell, actions, p.offered).await?;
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
        p.size = photo.size;
        p.bytes = inbox.resume(camera, &photo).await?;
        while p.bytes < p.size {
            if shell.stopped() {
                return Err(Error::Canceled);
            }
            shell.event(AppEvent::Transfer(*p));
            let part = wifi::download_part(session, handle, p.bytes).await?;
            if part.is_empty() || part.len() > (p.size - p.bytes) as usize {
                return Err(Error::Protocol("Unexpected original length".into()));
            }
            inbox.write(p.bytes, &part).await?;
            p.bytes += part.len() as u32;
        }
        inbox.complete(camera, &photo).await?;
        p.saved += 1;
        wifi::progress(session, p.saved, p.total).await?;
        shell.event(AppEvent::Transfer(*p));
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

impl View {
    pub(crate) fn project(&self, interactive: bool) -> Self {
        let mut view = self.clone();
        if let Some(g) = &mut view.gallery {
            for item in &mut g.items {
                let selected = g.selected.contains_key(&item.handle);
                item.state = CellState {
                    selected,
                    enabled: interactive && !item.saved && !g.loading && !g.done,
                    accessibility: if item.saved {
                        "Imported"
                    } else if selected {
                        "Selected"
                    } else {
                        "Not selected"
                    },
                };
            }
        }
        view
    }
    pub(crate) fn action(&self, action: crate::app::Action, handle: Option<u32>) -> Option<Action> {
        use crate::app::Action as A;
        if action == A::Choose && matches!(self.phase, Phase::Listening | Phase::Complete) {
            return Some(Action::Choose {
                enabled: !self.choose,
            });
        }
        let g = self.gallery.as_ref()?;
        if g.done || g.loading {
            return None;
        }
        match action {
            A::Toggle if g.items.iter().any(|i| !i.saved && Some(i.handle) == handle) => {
                Some(Action::Toggle { handle: handle? })
            }
            A::Next if g.page + 1 < g.pages => Some(Action::Next),
            A::Previous if g.page > 0 => Some(Action::Previous),
            A::Download if !g.selected.is_empty() => Some(Action::Download),
            A::Done => Some(Action::Done),
            _ => None,
        }
    }
    pub(crate) fn gallery_info(&self) -> Option<(usize, String)> {
        self.gallery.as_ref().map(|g| {
            (
                g.selected.len(),
                if g.pages > 1 {
                    format!("{} / {}", g.page + 1, g.pages)
                } else {
                    String::new()
                },
            )
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::Companion;
    use crux_core::Core;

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
            state: CellState::default(),
        }
    }

    #[test]
    fn selection_is_limited_to_unsaved_items_and_expires_with_the_offer() {
        let core = Core::<Companion>::new();
        let send = |event| {
            let _ = core.process_event(AppEvent::Browse(event));
        };
        send(Event::Open(PAGE + 1));
        send(Event::Add(item(25, true)));
        send(Event::Add(item(24, false)));
        send(Event::Ready);
        for handle in [25, 24, 1] {
            send(Event::Input(Action::Toggle { handle }));
        }
        send(Event::Input(Action::Next));
        let second = core.view().receiver.gallery.unwrap();
        assert_eq!(second.page, 1);
        assert!(second.items.is_empty());
        assert_eq!(second.selected.keys().copied().collect::<Vec<_>>(), [24]);
        send(Event::Add(item(1, false)));
        send(Event::Ready);
        send(Event::Input(Action::Toggle { handle: 1 }));
        send(Event::Input(Action::Download));
        let chosen = core.view().receiver.gallery.unwrap();
        assert!(chosen.done);
        assert_eq!(chosen.selected.len(), 2);
        let _ = core.process_event(AppEvent::Finished(Progress::default()));
        assert!(core.view().receiver.gallery.is_none());
        assert!(!core.view().receiver.choose);
    }
}
