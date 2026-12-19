pub(crate) mod telemetry;
use crate::inspection::{AssetResult, AssetTask, Inspect, Inspector};
use crate::preview::{Album, CameraPreview, PhotoInput};
use crate::timeline::{Timeline, TimelineInput, TimelineScreen};
use crate::{
    Transfers,
    connection::{Access, Connect, Connection, ConnectionScreen, Device, Grant},
    recipes::{Browser, FileTask, Library, LibraryEvent},
};
use crux_core::{
    App, Command,
    capability::Operation,
    macros::effect,
    render::{self, RenderOperation},
};
use facet::Facet;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum Tab {
    #[default]
    Camera,
    Record,
    Review,
    Settings,
}

#[derive(Serialize, Facet)]
pub struct Destination {
    tab: Tab,
    title: String,
    symbol: String,
}

#[derive(Serialize, Deserialize, Facet, Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Outcome {
    Confirmed,
    Rejected,
    TimedOut,
    Disconnected,
}

#[derive(Serialize, Deserialize, Facet, Debug, Clone, PartialEq)]
pub struct WriteSetting {
    pub camera: String,
    pub setting: Option<u64>,
    pub revision: u64,
}
#[derive(Serialize, Deserialize, Facet, Debug, Clone)]
pub struct ReadCurrent {
    pub camera: String,
}
#[derive(Serialize, Deserialize, Facet, Debug, Clone)]
pub struct Current {
    pub setting: Option<u64>,
}
impl Operation for ReadCurrent {
    type Output = Current;
}
impl Operation for WriteSetting {
    type Output = Outcome;
}

#[derive(Serialize, Deserialize, Facet, Debug, Clone)]
#[repr(C)]
pub enum Event {
    Timeline(TimelineInput),
    Inspect(Inspect),
    Photo {
        camera: String,
        input: PhotoInput,
    },
    Pulse,
    Navigate(Tab),
    SelectCamera(String),
    OpenLibrary,
    Back,
    Library(LibraryEvent),
    Connection(Connect),
    History,
    HistoryPage(u32),
    Cleanup(String, bool),
    DismissCleanup,
    Apply(WriteSetting),
    ResetStudio,
    RefreshCamera(String),
    #[serde(skip)]
    AssetResult {
        sequence: u64,
        value: AssetResult,
    },
    #[serde(skip)]
    Completed {
        target: WriteSetting,
        result: Outcome,
    },
    #[serde(skip)]
    Refreshed {
        camera: String,
        value: Current,
    },
    #[serde(skip)]
    Permission {
        attempt: u64,
        grant: Grant,
    },
}
#[effect(facet_typegen)]
pub enum Effect {
    Render(RenderOperation),
    Write(WriteSetting),
    Read(ReadCurrent),
    Authorize(Access),
    Device(Device),
    File(FileTask),
    Asset(AssetTask),
}

#[derive(Default)]
pub struct Companion {
    transfers: Arc<Transfers>,
    studio: bool,
}
impl Companion {
    pub fn new(transfers: Arc<Transfers>, studio: bool) -> Self {
        Self {
            transfers,
            studio: studio && cfg!(any(test, feature = "studio")),
        }
    }
    #[cfg(not(any(test, feature = "studio")))]
    pub fn initial(&self) -> Model {
        Model::default()
    }
    #[cfg(any(test, feature = "studio"))]
    pub fn initial(&self) -> Model {
        if !self.studio {
            return Model::default();
        }
        Model {
            tab: Tab::Settings,
            library: true,
            settings: Library::studio(),
            cameras: [
                ("X70", vec![5, 2, 6, 3, 9, 8, 4]),
                ("X100T", vec![1, 2, 3, 4, 7, 8, 9]),
                ("X100VI", vec![5, 6, 4, 1, 11, 9, 7]),
                ("X-T5", vec![2, 9, 7, 11, 4, 1, 8]),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (name, slots))| Body {
                album: Album::sample(index),
                collection: slots.iter().copied().chain([10, 12]).collect(),
                slots,
                name: name.into(),
                ..Default::default()
            })
            .collect(),
            ..Default::default()
        }
    }
}
#[derive(Default)]
struct Body {
    album: Album,
    name: String,
    slots: Vec<u64>,
    collection: Vec<u64>,
    current: Option<u64>,
    pending: bool,
    revision: u64,
    uncertain: bool,
    issue: Option<String>,
}
#[derive(Default)]
pub struct Model {
    timeline: Option<Timeline>,
    diagnostic_event: Option<String>,
    pc_event: Option<String>,
    tab: Tab,
    inspector: Inspector,
    cameras: Vec<Body>,
    selected: usize,
    library: bool,
    settings: Library,
    connection: Connection,
    history: Option<usize>,
}
#[derive(Serialize, Facet)]
pub struct SettingAction {
    current: bool,
    title: String,
    enabled: bool,
    event: Event,
    symbol: String,
}
#[derive(Serialize, Facet)]
#[repr(C)]
pub enum SettingsRoute {
    Library,
    Detail,
}
#[derive(Serialize, Facet)]
pub struct Favorite {
    pub id: Option<u64>,
    photo: Option<u32>,
    slot: String,
    value: String,
}

#[derive(Serialize, Facet)]
pub struct Screen {
    timeline: Option<TimelineScreen>,
    diagnostic_event: Option<String>,
    pc_event: Option<String>,
    metrics: std::collections::BTreeMap<String, i64>,
    preview: Option<CameraPreview>,
    ticking: bool,
    destinations: Vec<Destination>,
    tab: Tab,
    inspector: Inspector,
    cameras: Vec<String>,
    selected: Option<String>,
    current: Option<u64>,
    issue: Option<String>,
    settings_path: Vec<SettingsRoute>,
    favorites: Vec<Favorite>,
    settings: Browser,
    connection: ConnectionScreen,
    history: Option<u32>,
    cleanup: Option<crate::cleanup::CleanupPrompt>,
    cleanup_result: Option<String>,
    apply: Option<SettingAction>,
    needs_refresh: bool,
    can_reset: bool,
}
impl Model {
    fn action(&self) -> Option<SettingAction> {
        let id = self.settings.applicable()?;
        let body = self.cameras.get(self.selected)?;
        if !body.album.connected {
            return None;
        }
        let clear = body.current == Some(id);
        if body.uncertain {
            return Some(SettingAction {
                current: false,
                title: if body.pending {
                    "Refreshing…"
                } else {
                    "Refresh Camera"
                }
                .into(),
                enabled: !body.pending,
                symbol: "arrow.clockwise".into(),
                event: Event::RefreshCamera(body.name.clone()),
            });
        }
        Some(SettingAction {
            current: clear,
            title: match (clear, body.pending) {
                (true, true) => "Clearing…".into(),
                (true, false) => format!("Current on {}", body.name),
                (false, true) => "Applying…".into(),
                (false, false) => "Set as Current".into(),
            },
            enabled: !body.pending,
            symbol: if clear {
                "checkmark.circle.fill"
            } else {
                "camera"
            }
            .into(),
            event: Event::Apply(WriteSetting {
                camera: body.name.clone(),
                setting: (!clear).then_some(id),
                revision: body.revision,
            }),
        })
    }
}
impl Companion {
    // Only a visible Review can initiate browsing. The selected camera
    // keeps an open gallery when the user visits another tab or history.
    fn sync_review(&self, m: &Model) {
        let visible = m.tab == Tab::Review && m.history.is_none();
        let camera = m
            .connection
            .review_camera()
            .filter(|id| !self.studio && (visible || self.transfers.owns_gallery(id)));
        if camera.is_some() {
            *self.transfers.review_sources.lock().unwrap() = m.connection.review_sources();
        }
        let remote = camera.clone().zip(m.connection.remote_wifi);
        self.transfers.review(camera);
        self.transfers.remote_review(remote);
    }
}

impl App for Companion {
    type Event = Event;
    type Model = Model;
    type ViewModel = Screen;
    type Effect = Effect;
    fn update(&self, event: Event, m: &mut Model) -> Command<Effect, Event> {
        // Receiver diagnostics are delivered once, even if navigation renders
        // another screen before the next network callback.
        m.connection.signals.clear();
        m.diagnostic_event = match &event {
            Event::Pulse
            | Event::Connection(Connect::Sample(_) | Connect::Refresh | Connect::Code(_)) => None,
            _ => event.diagnostic_name().map(str::to_owned),
        };
        m.pc_event = None;
        match event {
            Event::Timeline(input) => {
                return if m
                    .timeline
                    .get_or_insert_with(Default::default)
                    .update(input)
                {
                    render::render()
                } else {
                    Command::done()
                };
            }
            Event::Inspect(input) if m.history.is_some() && !self.studio => {
                return m.inspector.update(input, &self.transfers);
            }
            Event::Inspect(_) => {}
            Event::AssetResult { sequence, value } => m.inspector.done(sequence, value),
            Event::ResetStudio => {
                if self.studio && !m.cameras.iter().any(|body| body.pending) {
                    *m = self.initial();
                }
            }
            Event::Navigate(tab) => {
                m.tab = tab;
                if tab == Tab::Camera
                    && let Some(body) = m.cameras.first_mut()
                {
                    body.album.start_incoming();
                }
            }
            Event::Photo { camera, input } => {
                if let Some(body) = m.cameras.get_mut(m.selected)
                    && body.name == camera
                    && matches!(m.tab, Tab::Review | Tab::Camera)
                {
                    body.album.update(input);
                }
            }
            Event::Pulse => {
                for body in &mut m.cameras {
                    body.album.advance();
                }
                m.connection.geo.tick();
            }

            Event::SelectCamera(id) => {
                if let Some(index) = m.cameras.iter().position(|c| c.name == id) {
                    m.selected = index;
                }
            }
            Event::OpenLibrary => m.library = true,
            Event::Cleanup(id, erase) => self.transfers.cleanup.respond(&id, erase),
            Event::DismissCleanup => self.transfers.cleanup.report(None),
            Event::History => m.history = Some(0),
            Event::HistoryPage(page) if m.history.is_some() => m.history = Some(page as usize),
            Event::HistoryPage(_) => {}
            Event::Back if m.tab == Tab::Review => m.history = None,
            Event::Back if m.settings.has_detail() => {
                let event = if m.settings.editing() {
                    LibraryEvent::Cancel
                } else {
                    LibraryEvent::Close
                };
                m.settings.update(event, &mut vec![]);
            }
            Event::Back => m.library = false,
            Event::Library(e) => {
                let mut tasks = vec![];
                m.settings.update(e, &mut tasks);
                if !self.studio {
                    return tasks.into_iter().fold(render::render(), |cmd, t| {
                        cmd.and(Command::notify_shell(t).build())
                    });
                }
                for task in tasks {
                    if let FileTask::SaveRecipes { request, .. } = task {
                        m.settings.update(
                            LibraryEvent::Saved {
                                request,
                                error: None,
                            },
                            &mut vec![],
                        );
                    }
                }
            }
            Event::Connection(e) if !self.studio => {
                let mut cmd = render::render();
                if matches!(e, Connect::Launch(_)) {
                    let mut files = vec![];
                    m.settings.load(&mut files);
                    for f in files {
                        cmd = cmd.and(Command::notify_shell(f).build());
                    }
                }
                let previous = m.connection.pc_state();
                let (tasks, authorize) = m.connection.update(e, &self.transfers);
                self.sync_review(m);
                m.pc_event = m.connection.pc_change(&previous).map(str::to_owned);
                for task in tasks {
                    cmd = cmd.and(Command::notify_shell(task).build());
                }
                if let Some(a) = authorize {
                    cmd = cmd.and(
                        Command::request_from_shell(a.clone()).then_send(move |grant| {
                            Event::Permission {
                                attempt: a.attempt,
                                grant,
                            }
                        }),
                    );
                }
                return cmd;
            }
            Event::Connection(_) => {}
            Event::Permission { attempt, grant } => {
                let tasks = m.connection.grant(attempt, grant.allowed);
                self.sync_review(m);
                return tasks.into_iter().fold(render::render(), |cmd, t| {
                    cmd.and(Command::notify_shell(t).build())
                });
            }
            Event::Apply(target) => {
                if self.studio
                    && m.tab == Tab::Settings
                    && m.action().is_some_and(|a| {
                        a.enabled && matches!(a.event,Event::Apply(expected) if expected==target)
                    })
                {
                    let camera = &mut m.cameras[m.selected];
                    camera.pending = true;
                    camera.issue = None;
                    return render::render().and(
                        Command::request_from_shell(target.clone())
                            .then_send(move |result| Event::Completed { target, result }),
                    );
                }
            }
            Event::Completed { target, result } => {
                if let Some(camera) = m
                    .cameras
                    .iter_mut()
                    .find(|c| c.name == target.camera && c.pending && c.revision == target.revision)
                {
                    camera.pending = false;
                    camera.revision += 1;
                    match result {
                        Outcome::Confirmed => camera.current = target.setting,
                        Outcome::Rejected => {
                            camera.issue = Some("Camera rejected the setting".into())
                        }
                        Outcome::TimedOut | Outcome::Disconnected => {
                            camera.uncertain = true;
                            camera.issue = Some(
                                if result == Outcome::TimedOut {
                                    "Camera timed out"
                                } else {
                                    "Camera disconnected"
                                }
                                .into(),
                            );
                        }
                    }
                }
            }
            Event::RefreshCamera(id) => {
                if let Some(c) = m
                    .cameras
                    .get_mut(m.selected)
                    .filter(|c| c.name == id && c.uncertain && !c.pending)
                {
                    c.pending = true;
                    let camera = c.name.clone();
                    return render::render().and(
                        Command::request_from_shell(ReadCurrent {
                            camera: camera.clone(),
                        })
                        .then_send(move |value| Event::Refreshed { camera, value }),
                    );
                }
            }
            Event::Refreshed { camera, value } => {
                if let Some(c) = m
                    .cameras
                    .iter_mut()
                    .find(|c| c.name == camera && c.uncertain && c.pending)
                {
                    c.current = value.setting;
                    c.pending = false;
                    c.uncertain = false;
                    c.issue = None;
                    c.revision += 1;
                }
            }
        }
        self.sync_review(m);
        render::render()
    }
    fn view(&self, m: &Model) -> Screen {
        let body = m.cameras.get(m.selected);
        let slots = body.map_or(&[][..], |b| b.slots.as_slice());
        let mut screen = Screen {
            timeline: m.timeline.as_ref().map(Timeline::view),
            diagnostic_event: m.diagnostic_event.clone(),
            pc_event: m.pc_event.clone(),
            metrics: Default::default(),
            preview: body.map(|c| c.album.view(&c.name)),
            ticking: m.connection.geo.busy() || m.cameras.iter().any(|c| c.album.running()),
            destinations: [
                (Tab::Camera, "Camera", "camera"),
                (Tab::Record, "Record", "record.circle"),
                (Tab::Review, "Review", "photo.on.rectangle"),
                (Tab::Settings, "Settings", "slider.horizontal.3"),
            ]
            .into_iter()
            .map(|(tab, t, s)| Destination {
                tab,
                title: t.into(),
                symbol: s.into(),
            })
            .collect(),
            tab: m.tab,
            inspector: m.inspector.clone(),
            cameras: m.cameras.iter().map(|c| c.name.clone()).collect(),
            selected: body.map(|c| c.name.clone()),
            current: body.and_then(|c| c.current),
            issue: body.and_then(|c| c.issue.clone()),
            settings_path: m
                .library
                .then_some(SettingsRoute::Library)
                .into_iter()
                .chain(m.settings.has_detail().then_some(SettingsRoute::Detail))
                .collect(),
            favorites: if body.is_some() || m.connection.camera().is_some() {
                (1..=7)
                    .map(|i| {
                        let id = slots.get(i - 1).copied();
                        let (name, photo) = id
                            .and_then(|id| m.settings.summary(id))
                            .unwrap_or(("Unavailable", None));
                        Favorite {
                            id,
                            photo,
                            slot: format!("C{i}"),
                            value: name.into(),
                        }
                    })
                    .collect()
            } else {
                vec![]
            },
            settings: m.settings.browser(
                body.map_or(&[][..], |b| b.collection.as_slice()),
                body.and_then(|b| b.current),
            ),
            connection: m
                .connection
                .view(&self.transfers, m.history.filter(|_| m.tab == Tab::Review)),
            cleanup: self.transfers.cleanup.prompt().map(|mut prompt| {
                prompt.camera = m
                    .connection
                    .import_camera(&prompt.camera)
                    .unwrap_or_else(|| "Camera".into());
                prompt
            }),
            cleanup_result: self.transfers.cleanup.result(),
            history: m.history.map(|p| p as u32),
            apply: m.action(),
            can_reset: self.studio && !m.cameras.iter().any(|body| body.pending),
            needs_refresh: body.is_some_and(|c| c.uncertain),
        };
        screen.metrics = screen.diagnostics();
        screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        connection::Launch,
        transfer::{Delivery, Receipt},
    };
    use crux_core::Core;
    use fujimod_fuji_wireless::Photo;

    fn studio() -> Core<Companion> {
        let app = Companion::new(Arc::default(), true);
        let model = app.initial();
        Core::new_with(app, model)
    }
    #[test]
    fn direct_favorite_can_apply_without_opening_the_library() {
        let core = studio();
        core.process_event(Event::Back);
        core.process_event(Event::Back);
        core.process_event(Event::SelectCamera("X-T5".into()));
        core.process_event(Event::Library(LibraryEvent::Open { id: 1 }));
        assert!(core.view().apply.is_none());
        core.process_event(Event::Back);
        core.process_event(Event::SelectCamera("X70".into()));
        let id = core.view().favorites[0].id.unwrap();
        core.process_event(Event::Library(LibraryEvent::Open { id }));
        assert!(matches!(
            core.view().settings_path[..],
            [SettingsRoute::Detail]
        ));
        let requests = core.process_event(core.view().apply.unwrap().event);
        assert!(requests.iter().any(|req| matches!(req, Effect::Write(_))));
    }

    #[test]
    fn transfer_stays_with_its_camera_while_another_import_runs() {
        let core = studio();
        core.process_event(Event::Navigate(Tab::Camera));
        assert!(core.view().ticking);
        core.process_event(Event::SelectCamera("X100T".into()));
        core.process_event(Event::Navigate(Tab::Review));
        core.process_event(Event::Photo {
            camera: "X70".into(),
            input: PhotoInput::Pause,
        });
        core.process_event(Event::Photo {
            camera: "X100T".into(),
            input: PhotoInput::Download,
        });
        for _ in 0..12 {
            core.process_event(Event::Pulse);
        }
        assert!(core.view().ticking);
        core.process_event(Event::SelectCamera("X70".into()));
        assert_eq!(core.view().preview.unwrap().status, "1 photo saved");
        core.process_event(Event::SelectCamera("X100T".into()));
        assert!(core.view().preview.unwrap().status.ends_with("2 of 6"));
        for _ in 0..60 {
            core.process_event(Event::Pulse);
        }
        assert!(!core.view().ticking);
        assert_eq!(core.view().preview.unwrap().status, "6 photos saved");
    }
    #[test]
    fn writes_are_bound_to_a_camera_and_cannot_replay() {
        let core = studio();
        let initial = core.view();
        assert_eq!(initial.favorites.len(), 7);
        let action = initial.apply.unwrap();
        assert!(!action.current);
        let apply = action.event;
        let mut request = core
            .process_event(apply.clone())
            .into_iter()
            .find_map(|effect| {
                if let Effect::Write(w) = effect {
                    Some(w)
                } else {
                    None
                }
            })
            .unwrap();
        assert!(!core.view().apply.unwrap().enabled);
        assert!(
            !core
                .process_event(apply.clone())
                .iter()
                .any(|e| matches!(e, Effect::Write(_)))
        );
        let _ = core.process_event(Event::SelectCamera("X100T".into()));
        let _ = core.resolve(&mut request, Outcome::Confirmed).unwrap();
        assert_eq!(core.view().current, None);
        let _ = core.process_event(Event::SelectCamera("X70".into()));
        assert_eq!(core.view().current, Some(1));
        let current = core.view().apply.unwrap();
        assert!(current.current);
        assert_eq!(current.title, "Current on X70");
        assert!(
            !core
                .process_event(apply)
                .iter()
                .any(|e| matches!(e, Effect::Write(_)))
        );
        let _ = core.process_event(Event::ResetStudio);
        assert_eq!(core.view().current, None);
    }
    #[test]
    fn verified_remote_gallery_survives_navigation_until_wifi_changes() {
        let app = Companion::default();
        let mut m = Model::default();
        let update = |m: &mut Model, event| {
            let _ = app.update(event, m);
        };
        update(
            &mut m,
            Event::Connection(Connect::Launch(Launch {
                camera: None,
                paired: None,
                resume: None,
            })),
        );
        update(
            &mut m,
            Event::Permission {
                attempt: 1,
                grant: Grant { allowed: true },
            },
        );
        let address = u32::from(std::net::Ipv4Addr::new(192, 168, 115, 2));
        update(
            &mut m,
            Event::Connection(Connect::RemoteWifi(Some(address))),
        );
        assert!(!app.transfers.remote_pending());
        update(&mut m, Event::Navigate(Tab::Review));
        let first = app.transfers.take_remote().unwrap();
        assert_eq!(first.camera, "remote:primary");
        update(&mut m, Event::Connection(Connect::Refresh));
        assert!(app.transfers.take_remote().is_none());
        update(&mut m, Event::History);
        assert!(!app.transfers.current_remote(&first));
        update(&mut m, Event::Back);
        let second = app.transfers.take_remote().unwrap();
        assert!(!app.transfers.current_remote(&first));
        assert!(app.transfers.current_remote(&second));
        app.transfers
            .observe(crate::Event::Connecting(second.camera.clone()));
        app.transfers
            .observe(crate::Event::Browse(crate::browse::Event::Open(3)));
        for tab in [Tab::Record, Tab::Camera, Tab::Settings, Tab::Review] {
            update(&mut m, Event::Navigate(tab));
            assert!(app.transfers.current_remote(&second));
            assert!(app.transfers.reviewing(&second.camera));
            assert!(app.transfers.take_remote().is_none());
        }
        update(&mut m, Event::History);
        assert!(app.transfers.current_remote(&second));
        update(&mut m, Event::Connection(Connect::RemoteWifi(None)));
        assert!(!app.transfers.current_remote(&second));
        assert!(!app.transfers.reviewing(&second.camera));
    }

    #[test]
    fn review_only_routes_the_visible_camera_and_never_intercepts_history() {
        let app = Companion::default();
        let mut m = Model::default();
        let update = |m: &mut Model, event| {
            let _ = app.update(event, m);
        };
        update(
            &mut m,
            Event::Connection(Connect::RestoreCameras(vec!["A".into(), "B".into()])),
        );
        update(
            &mut m,
            Event::Connection(Connect::Launch(Launch {
                camera: None,
                paired: None,
                resume: None,
            })),
        );
        update(
            &mut m,
            Event::Permission {
                attempt: 1,
                grant: Grant { allowed: true },
            },
        );
        assert!(!app.transfers.reviewing("A"));
        update(&mut m, Event::Navigate(Tab::Review));
        assert!(app.transfers.reviewing("A"));
        update(
            &mut m,
            Event::Connection(Connect::InspectCamera("B".into())),
        );
        assert!(!app.transfers.reviewing("A"));
        assert!(app.transfers.reviewing("B"));
        update(&mut m, Event::History);
        assert!(!app.transfers.reviewing("B"));
        update(&mut m, Event::Back);
        assert!(app.transfers.reviewing("B"));
        update(&mut m, Event::Navigate(Tab::Camera));
        assert!(!app.transfers.reviewing("B"));
    }

    #[test]
    fn canceled_permission_cannot_start_a_new_run() {
        let core = Core::<Companion>::new();
        let _ = core.process_event(Event::Connection(Connect::Launch(Launch {
            camera: Some("X70".into()),
            paired: None,
            resume: Some(false),
        })));
        let start = || {
            core.process_event(Event::Connection(Connect::Start))
                .into_iter()
                .find_map(|effect| {
                    if let Effect::Authorize(a) = effect {
                        Some(a)
                    } else {
                        None
                    }
                })
                .unwrap()
        };
        let mut first = start();
        let _ = core.process_event(Event::Connection(Connect::Stop));
        let mut second = start();
        let started = |effects: Vec<Effect>| {
            effects.into_iter().filter(|effect|matches!(effect,Effect::Device(task) if matches!(task.operation,Device::Receive(_)))).count()
        };
        assert_eq!(
            started(core.resolve(&mut first, Grant { allowed: true }).unwrap()),
            0
        );
        assert_eq!(
            started(core.resolve(&mut second, Grant { allowed: true }).unwrap()),
            1
        );
    }

    #[test]
    fn progress_views_do_not_scale_with_import_history() {
        let service = Arc::new(Transfers::default());
        let core = Core::new_with(Companion::new(service.clone(), false), Model::default());
        let size = || bincode::serialized_size(&core.view()).unwrap();
        let _ = core.process_event(Event::Navigate(Tab::Camera));
        let empty = size();
        for i in 0..1200 {
            service.archive.lock().unwrap().items.push(Receipt {
                run_id: (i / 12).to_string(),
                run_started: (i / 12) as f64,
                item: Delivery {
                    id: i.to_string(),
                    camera: "X70".into(),
                    photo: Photo {
                        filename: format!("DSCF{i:04}.JPG"),
                        capture_date: "20261212T100000".into(),
                        size: 100,
                    },
                },
                saved: i as f64,
                tagged: false,
                asset_id: None,
                model: None,
                shooting: None,
            });
        }
        assert_eq!(empty, size());
        let _ = core.process_event(Event::Navigate(Tab::Review));
        let _ = core.process_event(Event::History);
        let first = size();
        assert!(first > empty && first < 16384);
        let _ = core.process_event(Event::HistoryPage(1));
        assert!(size() < 16384);
        let _ = core.process_event(Event::Navigate(Tab::Camera));
        assert!(size() <= empty + 4);
    }
}
