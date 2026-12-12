//! Application decisions. Each OS completion is an event, including cancellation.
use crate::{Event, Phase, View, browse};
use fujimod_fuji_wireless::Photo;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::Arc};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tab {
    #[default]
    Camera,
    Photos,
    Settings,
    Recipes,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Fix {
    pub time: f64,
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Delivery {
    pub id: String,
    pub camera: String,
    pub photo: Photo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub item: Delivery,
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shooting: Option<Box<crate::shooting::Shooting>>,
    pub saved: f64,
    pub tagged: bool,
    #[serde(rename = "assetID")]
    pub asset_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    CheckImport,
    AllowReimport,
    Pair,
    ShowCode,
    ConfirmPairing,
    CancelPairing,
    Forget,
    Register,
    Start,
    Stop,
    Geotag,
    Activity,
    Dismiss,
    OnCamera,
    Imported,
    ShowImports,
    Choose,
    Done,
    Download,
    Previous,
    Next,
    Toggle,
    Install,
    TransferWhileShooting,
    ShootingSettings,
    Open,
    Close,
    Info,
    ToggleChrome,
    EditLocation,
    CancelLocation,
    SaveLocation,
    RemoveLocation,
    FullSize,
    CancelFetch,
    PreviousPhoto,
    NextPhoto,
}

#[derive(Deserialize, Debug, Default, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum ReadAccess {
    #[default]
    Undetermined,
    Denied,
    Limited,
    Full,
}
impl ReadAccess {
    fn readable(self) -> bool {
        matches!(self, Self::Full | Self::Limited)
    }
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub enum AssetFailure {
    Missing,
    Denied,
    Unavailable,
}

#[derive(Deserialize, Debug)]
pub struct Interrupted {
    pub token: String,
    pub item: Delivery,
}

// Externally tagged variants match Swift's synthesized Codable representation.
// An empty request uses an empty object as its payload.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Input {
    Recipes {
        event: crate::recipes::Event,
    },
    Refresh {},
    TransferExpired {
        request: u64,
    },
    Launch {
        name: String,
        #[serde(default)]
        hotspot: bool,
        #[serde(default)]
        suspends: bool,
        profile: Option<String>,
        camera: Option<String>,
        resume: bool,
    },
    PairingResult {
        request: u64,
        status: i32,
        profile: Option<String>,
    },
    Navigate {
        tab: Tab,
    },
    Invoke {
        action: Action,
        id: Option<String>,
        handle: Option<u32>,
    },
    Permission {
        run: u64,
        granted: bool,
    },
    Ended {
        run: u64,
    },
    Failure {
        message: String,
    },
    History {
        items: Vec<Receipt>,
        interrupted: Option<Vec<Interrupted>>,
    },
    Saved {
        item: Receipt,
    },
    LocationPermission {
        granted: bool,
    },
    Location {
        fix: Fix,
    },
    LocationError {
        message: String,
    },
    Match {
        time: f64,
    },
    PhotoAccess {
        access: ReadAccess,
        request: Option<u64>,
    },
    Asset {
        request: u64,
        failure: Option<AssetFailure>,
        available: bool,
        editable: bool,
        located: bool,
        error: Option<String>,
    },
    Center {
        latitude: f64,
        longitude: f64,
    },
    Activity {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    LoadRecipes {},
    SaveRecipes {
        request: u64,
        content: String,
    },
    LoadHistory {
        retry: Option<String>,
    },
    ClearCode {},
    SavePairing {
        request: u64,
    },
    RenderCode {
        request: u64,
    },
    ForgetPairing {
        request: u64,
    },
    BeginTransfer {
        request: u64,
    },
    EndTransfer {
        request: u64,
    },
    AuthorizePhotos {
        run: u64,
    },
    Receive {
        run: u64,
        live: bool,
        camera: Option<String>,
    },
    Stop {},
    Preferences {
        camera: Option<String>,
        resume: bool,
    },
    Gallery {
        input: browse::Action,
    },
    AuthorizeLocation {},
    Track {
        enabled: bool,
    },
    Matched {
        fix: Option<Fix>,
    },
    OpenUrl {
        url: String,
    },
    CancelFetch {},
    AuthorizeRead {
        request: u64,
    },
    Fetch {
        request: u64,
        id: String,
    },
    SetLocation {
        request: u64,
        id: String,
        point: Option<[f64; 2]>,
    },
}
#[derive(Debug)]
pub struct Operations(pub Vec<Operation>);
impl crux_core::capability::Operation for Operations {
    type Output = ();
}

#[derive(Default, PartialEq, Eq, Debug, Clone, Copy)]
pub enum Run {
    #[default]
    Idle,
    Permission,
    Running,
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoTask {
    Authorizing(u64),
    Fetching(u64),
    Writing(u64),
}

#[derive(Default)]
pub struct Detail {
    pub id: String,
    pub info: bool,
    pub editing: bool,
    pub immersive: bool,
    pub task: Option<PhotoTask>,
    pub available: bool,
    pub editable: bool,
    pub located: bool,
    pub center: Option<[f64; 2]>,
    pub issue: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    Network,
    Code,
}

#[derive(Default)]
pub struct Model {
    pub recipes: crate::recipes::Library,
    pub status: View,
    pub tab: Tab,
    pub imported: bool,
    pub camera: Option<String>,
    pub name: String,
    pub hotspot: bool,
    pub suspends: bool,
    pub live: bool,
    pub setup: Option<Setup>,
    stock_camera: Option<String>,
    pub pairing: Option<u64>,
    pub run: Run,
    generation: u64,
    pub issue: Option<String>,
    pub history: Arc<Vec<Receipt>>,
    pub history_version: u64,
    pub detail: Option<Detail>,
    pub activity: bool,
    pub read_access: ReadAccess,
    pub interrupted: Vec<Interrupted>,
    pub checking: bool,
    check_permission: Option<u64>,
    sequence: u64,
    transfer: Option<u64>,
    pub log: VecDeque<String>,
    pub wanted: bool,
    pub tracking: bool,
    pub location_issue: Option<String>,
    samples: VecDeque<Fix>,
    launched: bool,
}

impl Model {
    fn record(&mut self, message: String) {
        if self.log.len() == 1000 {
            self.log.pop_front();
        }
        self.log.push_back(message);
    }
    pub fn receiver(&mut self, event: Event) {
        if self.run == Run::Stopping {
            return;
        }
        match &event {
            Event::Failed(error) => self.issue = Some(error.clone()),
            Event::Connecting(_) => self.issue = None,
            Event::Finished(p) if p.saved > 0 => self.imported = true,
            _ => {}
        }
        let previous = self.status.phase;
        self.status.receive(event);
        if previous != self.status.phase {
            self.record(format!("{:?}", self.status.phase));
        }
    }

    fn preferences(&self, resume: bool) -> Operation {
        Operation::Preferences {
            camera: self.camera.clone(),
            resume,
        }
    }
    fn begin(&mut self, register: bool, ops: &mut Vec<Operation>) {
        if self.setup.is_some()
            || self.pairing.is_some()
            || self.run != Run::Idle
            || (register && self.live)
            || (!register && self.camera.is_none())
        {
            return;
        }
        self.generation += 1;
        let run = self.generation;
        self.issue = None;
        if register {
            self.tab = Tab::Camera;
            self.run = Run::Running;
            self.status.receive(Event::Listen(true));
            ops.push(Operation::Receive {
                run,
                camera: None,
                live: false,
            });
        } else {
            self.run = Run::Permission;
            ops.push(Operation::AuthorizePhotos { run });
        }
    }

    fn stop_tracking(&mut self, ops: &mut Vec<Operation>) {
        self.wanted = false;
        self.tracking = false;
        self.samples.clear();
        ops.push(Operation::Track { enabled: false });
        self.record("Geotagging stopped".into());
    }

    // A worker invalidates the view. Emit OS effects only on the corresponding
    // shell refresh, never on the worker thread or while waiting for an offer.
    fn transfer_runtime(&mut self, ops: &mut Vec<Operation>) {
        let active = matches!(self.run, Run::Running | Run::Stopping)
            && matches!(self.status.phase, Phase::Connecting | Phase::Importing);
        if active && self.transfer.is_none() {
            self.sequence += 1;
            let request = self.sequence;
            self.transfer = Some(request);
            ops.push(Operation::BeginTransfer { request });
        } else if !active && let Some(request) = self.transfer.take() {
            ops.push(Operation::EndTransfer { request });
        }
    }

    pub fn update(&mut self, input: Input, ops: &mut Vec<Operation>) {
        use Input::*;
        match input {
            Recipes { event } => self.recipes.update(event, ops),
            Refresh {} => self.transfer_runtime(ops),
            TransferExpired { request } if self.transfer == Some(request) => {
                // The OS already released the assertion. Retain this ID until the
                // transfer ends so the next progress tick cannot request another.
                self.record("Background transfer time expired".into());
            }
            Launch {
                name,
                hotspot,
                suspends,
                profile,
                camera,
                resume,
            } if !self.launched => {
                self.launched = true;
                self.name = name;
                self.hotspot = hotspot;
                self.suspends = suspends;
                self.live = profile.is_some();
                self.imported = self.live;
                let camera = camera.filter(|name| !name.trim().is_empty());
                self.stock_camera = camera.clone();
                self.camera = profile.map(|id| format!("pair/{id}")).or(camera);
                ops.push(Operation::LoadHistory { retry: None });
                if resume {
                    self.begin(false, ops);
                }
            }
            PairingResult {
                request,
                status,
                profile,
            } if self.pairing == Some(request) => {
                self.pairing = None;
                if status != 0 {
                    self.issue = Some(
                        match status {
                            -1 => "Use a hotspot name of 1–32 bytes.",
                            -2 => "Use 8–63 printable ASCII characters for the password.",
                            _ => "Couldn’t update pairing. Try again.",
                        }
                        .into(),
                    );
                } else {
                    self.issue = None;
                    match self.setup {
                        Some(Setup::Network) => self.setup = Some(Setup::Code),
                        Some(Setup::Code) => {
                            let Some(profile) = profile else {
                                self.issue = Some("Missing camera pairing.".into());
                                return;
                            };
                            self.setup = None;
                            ops.push(Operation::ClearCode {});
                            self.stock_camera = self.camera.replace(format!("pair/{profile}"));
                            self.live = true;
                            self.imported = true;
                            self.begin(false, ops);
                        }
                        None if self.live => {
                            self.live = false;
                            self.camera = self.stock_camera.take();
                            ops.push(self.preferences(false));
                        }
                        _ => {}
                    }
                }
            }
            Navigate { tab } => {
                if self.setup.is_some() && self.tab != tab {
                    self.cancel_pairing(ops);
                }
                self.tab = tab;
                if tab == Tab::Recipes {
                    self.recipes.load(ops);
                }
                self.close_photo(ops);
                self.activity = false;
            }
            Invoke { action, id, handle } => self.invoke(action, id, handle, ops),
            Permission { run, granted }
                if self.run == Run::Permission && run == self.generation =>
            {
                ops.push(self.preferences(granted));
                if granted {
                    self.run = Run::Running;
                    self.status.receive(Event::Listen(false));
                    ops.push(Operation::Receive {
                        run,
                        live: self.live,
                        camera: self.camera.clone(),
                    });
                } else {
                    self.run = Run::Idle;
                    self.issue = Some("Allow FujiMod to add photos in Settings.".into());
                }
            }
            Ended { run }
                if run == self.generation && matches!(self.run, Run::Running | Run::Stopping) =>
            {
                let registered = self.run == Run::Running && self.status.phase == Phase::Registered;
                if registered {
                    self.camera = Some(self.status.camera.clone());
                    ops.push(self.preferences(false));
                }
                self.run = Run::Idle;
                self.status = View::default();
                self.transfer_runtime(ops);
                self.record("Receiver stopped".into());
                if registered {
                    self.begin(false, ops);
                }
            }
            Failure { message } => self.issue = Some(message),
            History { items, interrupted } => {
                if let Some(pending) = interrupted {
                    self.interrupted = pending;
                    self.checking = false;
                }
                let mut ids: std::collections::HashSet<_> =
                    self.history.iter().map(|r| r.item.id.clone()).collect();
                self.history_version += 1;
                let history = Arc::make_mut(&mut self.history);
                history.extend(items.into_iter().filter(|r| ids.insert(r.item.id.clone())));
                history.sort_by(|a, b| b.saved.total_cmp(&a.saved));
            }
            Saved { item } => {
                self.history_version += 1;
                self.record(
                    if item.tagged {
                        "Saved with location"
                    } else {
                        "Saved"
                    }
                    .into(),
                );
                let history = Arc::make_mut(&mut self.history);
                history.retain(|r| r.item.id != item.item.id);
                history.insert(0, item);
            }
            LocationPermission { granted } if self.wanted => {
                if !granted {
                    self.stop_tracking(ops);
                    self.location_issue = Some("Location access is off in Settings.".into());
                } else if !self.tracking {
                    self.tracking = true;
                    self.record("Geotagging started".into());
                    ops.push(Operation::Track { enabled: true });
                }
            }
            Location { fix }
                if self.tracking
                    && (0.0..=5000.0).contains(&fix.accuracy)
                    && valid(fix.latitude, fix.longitude)
                    && self.samples.back().is_none_or(|s| fix.time - s.time >= 5.0) =>
            {
                if self.samples.len() == 18000 {
                    self.samples.pop_front();
                }
                self.location_issue = None;
                self.samples.push_back(fix);
            }
            LocationError { message } if self.tracking => self.location_issue = Some(message),
            Match { time } => {
                let delta = |s: &Fix| (s.time - time).abs();
                let fix = self
                    .samples
                    .iter()
                    .min_by(|a, b| delta(a).total_cmp(&delta(b)))
                    .filter(|s| delta(s) <= 300.0)
                    .copied();
                ops.push(Operation::Matched { fix });
            }
            PhotoAccess { access, request } => {
                if request.is_some() && self.check_permission == request {
                    self.check_permission = None;
                    self.read_access = access;
                    if access.readable() {
                        ops.push(Operation::LoadHistory { retry: None });
                    } else {
                        self.checking = false;
                    }
                    return;
                }
                if request.is_none()
                    && access.readable()
                    && !self.checking
                    && !self.interrupted.is_empty()
                {
                    self.checking = true;
                    ops.push(Operation::LoadHistory { retry: None });
                }
                if let Some(request) = request {
                    let Some(d) = &mut self.detail else { return };
                    if d.task != Some(PhotoTask::Authorizing(request)) {
                        return;
                    }
                    self.read_access = access;
                    d.task = None;
                    if !access.readable() {
                        d.issue = Some("Allow access to this photo in Settings.".into());
                    } else if let Some(r) = self.history.iter().find(|r| r.item.id == d.id) {
                        d.fetch(r, access, &mut self.sequence, ops);
                    }
                } else if access != self.read_access {
                    self.read_access = access;
                    if let Some(d) = &mut self.detail {
                        // A foreground notification can precede the completion of the prompt.
                        if matches!(d.task, Some(PhotoTask::Authorizing(_))) {
                            return;
                        }
                        d.release(ops);
                        if access.readable()
                            && let Some(r) = self.history.iter().find(|r| r.item.id == d.id)
                        {
                            d.fetch(r, access, &mut self.sequence, ops);
                        }
                    }
                }
            }
            Asset {
                request,
                available,
                editable,
                located,
                error,
                failure,
            } => {
                if let Some(d) = &mut self.detail
                    && matches!(d.task, Some(PhotoTask::Fetching(n) | PhotoTask::Writing(n)) if n == request)
                {
                    d.task = None;
                    d.available = available;
                    d.editable = editable && available;
                    d.located = located;
                    d.issue = match failure {
                        Some(AssetFailure::Denied) => {
                            Some("Allow access to this photo in Settings.".into())
                        }
                        Some(AssetFailure::Missing) if self.read_access == ReadAccess::Limited => {
                            Some("This photo isn’t shared with FujiMod.".into())
                        }
                        Some(AssetFailure::Missing) => {
                            Some("This photo is no longer in Photos.".into())
                        }
                        Some(AssetFailure::Unavailable) => Some("Couldn’t load the photo.".into()),
                        None => error,
                    };
                }
            }
            Center {
                latitude,
                longitude,
            } if valid(latitude, longitude) => {
                if let Some(d) = &mut self.detail
                    && d.editing
                {
                    d.center = Some([latitude, longitude]);
                }
            }
            Activity { message } => self.record(message),
            _ => {}
        }
    }

    fn close_photo(&mut self, ops: &mut Vec<Operation>) {
        if let Some(mut d) = self.detail.take() {
            d.release(ops);
        }
    }

    pub fn adjacent(&self, d: &Detail, action: Action) -> Option<&Receipt> {
        let index = self.history.iter().position(|r| r.item.id == d.id)?;
        match action {
            Action::NextPhoto => self.history.get(index + 1),
            Action::PreviousPhoto => self.history.get(index.checked_sub(1)?),
            _ => None,
        }
    }

    fn cancel_pairing(&mut self, ops: &mut Vec<Operation>) {
        self.setup = None;
        self.pairing = None;
        self.issue = None;
        ops.push(Operation::ClearCode {});
    }

    fn invoke(
        &mut self,
        action: Action,
        id: Option<String>,
        handle: Option<u32>,
        ops: &mut Vec<Operation>,
    ) {
        use Action::*;
        match action {
            CheckImport | AllowReimport
                if !self.checking
                    && (action == AllowReimport
                        || self.read_access == ReadAccess::Undetermined)
                    && self.interrupted.iter().any(|pending| {
                        Some(&pending.token) == id.as_ref()
                            && Some(&pending.item.camera) == self.camera.as_ref()
                    }) =>
            {
                self.checking = true;
                if action == CheckImport {
                    self.sequence += 1;
                    self.check_permission = Some(self.sequence);
                    ops.push(Operation::AuthorizeRead {
                        request: self.sequence,
                    });
                } else {
                    ops.push(Operation::LoadHistory { retry: id });
                }
            }
            Pair if self.hotspot && !self.live && self.run == Run::Idle && self.setup.is_none() => {
                self.issue = None;
                self.tab = Tab::Camera;
                self.setup = Some(Setup::Network);
            }
            CancelPairing if self.setup.is_some() => self.cancel_pairing(ops),
            ShowCode | ConfirmPairing | Forget
                if self.hotspot
                    && self.pairing.is_none()
                    && self.run == Run::Idle
                    && matches!(
                        (action, self.setup, self.live),
                        (ShowCode, Some(Setup::Network), false)
                            | (ConfirmPairing, Some(Setup::Code), false)
                            | (Forget, None, true)
                    ) =>
            {
                self.sequence += 1;
                let request = self.sequence;
                self.issue = None;
                self.pairing = Some(request);
                ops.push(match action {
                    Forget => Operation::ForgetPairing { request },
                    ShowCode => Operation::RenderCode { request },
                    _ => Operation::SavePairing { request },
                });
            }
            Register => self.begin(true, ops),
            Start => self.begin(false, ops),
            Stop if matches!(self.run, Run::Running | Run::Permission) => {
                ops.push(self.preferences(false));
                if self.run == Run::Permission {
                    self.run = Run::Idle;
                } else {
                    self.run = Run::Stopping;
                    ops.push(Operation::Stop {});
                }
            }
            Geotag => {
                self.location_issue = None;
                if self.wanted {
                    self.stop_tracking(ops);
                } else {
                    self.wanted = true;
                    ops.push(Operation::AuthorizeLocation {});
                }
            }
            Activity => self.activity = true,
            Dismiss => self.activity = false,
            Imported | OnCamera if !self.live => self.imported = action == Imported,
            ShowImports if self.tab == Tab::Camera && self.detail.is_none() && !self.activity => {
                self.tab = Tab::Photos;
                self.imported = true;
            }
            Install => ops.push(Operation::OpenUrl {
                url: "https://fujimod.com/".into(),
            }),
            Open | PreviousPhoto | NextPhoto => {
                if self.detail.as_ref().is_some_and(|d| d.editing) {
                    return;
                }
                let item = match action {
                    Open => self
                        .history
                        .iter()
                        .find(|r| Some(&r.item.id) == id.as_ref()),
                    _ => self.detail.as_ref().and_then(|d| self.adjacent(d, action)),
                };
                let Some(r) = item.cloned() else {
                    return;
                };
                if self.detail.as_ref().is_some_and(|d| d.id == r.item.id) {
                    return;
                }
                let mut detail = Detail {
                    id: r.item.id.clone(),
                    info: self.detail.as_ref().is_some_and(|d| d.info),
                    ..Default::default()
                };
                if let Some(previous) = &mut self.detail {
                    detail.immersive = previous.immersive;
                    previous.release(ops);
                }
                if self.read_access.readable() {
                    detail.fetch(&r, self.read_access, &mut self.sequence, ops);
                }
                self.detail = Some(detail);
            }
            Close => self.close_photo(ops),
            ToggleChrome => {
                if let Some(d) = &mut self.detail
                    && !d.editing
                {
                    d.immersive = !d.immersive;
                    if d.immersive {
                        d.info = false;
                    }
                }
            }
            CancelFetch => {
                if let Some(d) = &mut self.detail
                    && matches!(
                        d.task,
                        Some(PhotoTask::Authorizing(_) | PhotoTask::Fetching(_))
                    )
                {
                    d.release(ops);
                }
            }
            Info | FullSize | EditLocation | CancelLocation | SaveLocation | RemoveLocation => {
                let Some(d) = &mut self.detail else {
                    return;
                };
                let Some(r) = self.history.iter().find(|r| r.item.id == d.id) else {
                    return;
                };
                if action == Info {
                    d.immersive = false;
                    d.info = !d.info;
                    return;
                }
                let Some(asset) = &r.asset_id else {
                    return;
                };
                match action {
                    FullSize => d.fetch(r, self.read_access, &mut self.sequence, ops),
                    EditLocation if d.editable && d.task.is_none() => {
                        d.editing = true;
                        d.center = None;
                    }
                    CancelLocation => d.editing = false,
                    SaveLocation | RemoveLocation
                        if d.editing
                            && d.editable
                            && (if action == SaveLocation {
                                d.center.is_some()
                            } else {
                                d.located
                            }) =>
                    {
                        d.editing = false;
                        self.sequence += 1;
                        d.task = Some(PhotoTask::Writing(self.sequence));
                        ops.push(Operation::SetLocation {
                            request: self.sequence,
                            id: asset.clone(),
                            point: if action == SaveLocation {
                                d.center
                            } else {
                                None
                            },
                        });
                    }
                    _ => {}
                }
            }
            Choose | Done | Next | Previous | Toggle | Download
                if !self.live && self.run == Run::Running =>
            {
                if let Some(input) = self.status.action(action, handle) {
                    ops.push(Operation::Gallery { input });
                }
            }
            _ => {}
        }
    }
}

impl Receipt {
    pub fn full_size_asset(&self) -> Option<&String> {
        if self
            .item
            .photo
            .filename
            .to_ascii_lowercase()
            .ends_with(".mov")
        {
            return None;
        }
        self.asset_id.as_ref()
    }
}

impl Detail {
    fn release(&mut self, ops: &mut Vec<Operation>) {
        if self.task.take().is_some() || self.available {
            ops.push(Operation::CancelFetch {});
        }
        self.available = false;
        self.editable = false;
        self.located = false;
        self.editing = false;
        self.center = None;
    }

    fn fetch(
        &mut self,
        receipt: &Receipt,
        access: ReadAccess,
        sequence: &mut u64,
        ops: &mut Vec<Operation>,
    ) {
        if self.task.is_some() || self.available {
            return;
        }
        let Some(id) = receipt.full_size_asset() else {
            return;
        };
        self.issue = None;
        *sequence += 1;
        let request = *sequence;
        if access.readable() {
            self.task = Some(PhotoTask::Fetching(request));
            ops.push(Operation::Fetch {
                request,
                id: id.clone(),
            });
        } else if access == ReadAccess::Undetermined {
            self.task = Some(PhotoTask::Authorizing(request));
            ops.push(Operation::AuthorizeRead { request });
        } else {
            self.issue = Some("Allow access to this photo in Settings.".into());
        }
    }
}

fn valid(lat: f64, lon: f64) -> bool {
    (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Application, Frame};
    use fujimod_fuji_wireless::import::Progress;
    use serde_json::{Value, json};

    fn send(app: &Application, input: Value) -> Frame {
        app.dispatch(Event::Input(serde_json::from_value(input).unwrap()))
    }
    fn invoke(app: &Application, action: &str) -> Frame {
        send(app, json!({"invoke":{"action":action}}))
    }
    fn view(frame: Frame) -> Value {
        serde_json::to_value(frame.view).unwrap()
    }
    fn launch(app: &Application) -> Frame {
        send(
            app,
            json!({"launch":{"name":"FUJI-TEST","camera":"X70","resume":true}}),
        )
    }

    #[test]
    fn shared_receiver_contract() {
        let steps: Vec<Value> =
            serde_json::from_str(include_str!("../../contracts/receiver.json")).unwrap();
        assert!(!steps.is_empty());
        let app = Application::default();
        let mut previous = Value::Null;
        for (index, step) in steps.into_iter().enumerate() {
            let event = if let Some(tap) = step["tap"].as_array() {
                let row = |i: usize| tap[i].as_u64().unwrap() as usize;
                let control = &previous["settings"][row(0)]["controls"][row(1)];
                assert_eq!(control["enabled"], true);
                json!({"invoke":{"action":control["action"]}})
            } else {
                step["input"].clone()
            };
            let frame = send(&app, event);
            assert_eq!(
                serde_json::to_value(&frame.effects).unwrap(),
                step["effects"],
                "step {index}"
            );
            let v = view(frame);
            let ids = |rows: &Value, key: &str| {
                rows.as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r[key].clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                ids(&v["destinations"], "id"),
                ["camera", "photos", "settings", "recipes"]
            );
            assert_eq!(v["primary"]["action"], step["primary"]);
            assert_eq!(
                v["primary"]["enabled"],
                step["enabled"].as_bool().unwrap_or(true)
            );
            assert_eq!(v["issue"], step["issue"]);
            if let Some(tab) = step.get("tab") {
                assert_eq!(&v["tab"], tab);
            }
            if let Some(rows) = step.get("menu") {
                let actual = v["settings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| ids(&s["controls"], "action"))
                    .collect::<Vec<_>>();
                assert_eq!(&json!(actual), rows);
            }
            if let Some(receipt) = step.get("receipt") {
                assert_eq!(&v["receipts"][0]["item"]["id"], receipt);
            }
            previous = v;
        }
    }

    #[test]
    fn stopping_during_authorization_invalidates_late_results() {
        let app = Application::default();
        assert!(matches!(
            launch(&app).effects[..],
            [
                Operation::LoadHistory { retry: None },
                Operation::AuthorizePhotos { run: 1 }
            ]
        ));
        assert!(launch(&app).effects.is_empty());
        invoke(&app, "stop");
        let grant = |run| send(&app, json!({"permission":{"granted":true,"run":run}}));
        assert!(grant(1).effects.is_empty());
        assert!(matches!(
            invoke(&app, "start").effects[..],
            [Operation::AuthorizePhotos { run: 2 }]
        ));
        assert!(grant(1).effects.is_empty());
        assert!(matches!(
            grant(2).effects[..],
            [
                Operation::Preferences { resume: true, .. },
                Operation::Receive { run: 2, .. }
            ]
        ));
        assert!(grant(2).effects.is_empty());
        assert!(invoke(&app, "start").effects.is_empty());
        assert!(invoke(&app, "register").effects.is_empty());
        assert!(matches!(
            invoke(&app, "stop").effects.last(),
            Some(Operation::Stop {})
        ));
        assert!(invoke(&app, "stop").effects.is_empty());
        assert_eq!(
            view(send(&app, json!({"ended":{"run":1}})))["primary"]["enabled"],
            false
        );
        assert_eq!(
            view(send(&app, json!({"ended":{"run":2}})))["primary"]["action"],
            "start"
        );
    }

    #[test]
    fn runtime_is_scoped_to_active_transfers_and_expiration_does_not_restart_it() {
        let app = Application::default();
        launch(&app);
        send(&app, json!({"permission":{"run":1,"granted":true}}));
        let refresh = || send(&app, json!({"refresh":{}})).effects;
        assert!(refresh().is_empty());
        app.dispatch(Event::Connecting("X70".into()));
        assert!(matches!(
            refresh()[..],
            [Operation::BeginTransfer { request: 1 }]
        ));
        app.dispatch(Event::Transfer(Progress::default()));
        assert!(refresh().is_empty());
        send(&app, json!({"transferExpired":{"request":1}}));
        assert!(refresh().is_empty());
        app.dispatch(Event::Finished(Progress::default()));
        assert!(matches!(
            refresh()[..],
            [Operation::EndTransfer { request: 1 }]
        ));
        assert!(refresh().is_empty());
        app.dispatch(Event::Connecting("X70".into()));
        assert!(matches!(
            refresh()[..],
            [Operation::BeginTransfer { request: 2 }]
        ));
        send(&app, json!({"transferExpired":{"request":1}}));
        app.dispatch(Event::Failed("disconnected".into()));
        assert!(matches!(
            refresh()[..],
            [Operation::EndTransfer { request: 2 }]
        ));
        app.dispatch(Event::Transfer(Progress::default()));
        assert!(matches!(
            refresh()[..],
            [Operation::BeginTransfer { request: 3 }]
        ));
        invoke(&app, "stop");
        assert!(refresh().is_empty());
        let end = send(&app, json!({"ended":{"run":1}}));
        assert!(matches!(
            end.effects[..],
            [Operation::EndTransfer { request: 3 }]
        ));
    }

    #[test]
    fn registration_and_menu_state_survive_worker_replacement() {
        let app = Application::default();
        let frame = invoke(&app, "register");
        assert!(matches!(
            frame.effects[..],
            [Operation::Receive {
                run: 1,
                live: false,
                camera: None
            }]
        ));
        assert_eq!(view(frame)["settings"][0]["controls"][0]["enabled"], false);
        app.dispatch(Event::Registered("X100T".into()));
        let end = send(&app, json!({"ended":{"run":1}}));
        assert!(matches!(
            end.effects[..],
            [
                Operation::Preferences { .. },
                Operation::AuthorizePhotos { run: 2 }
            ]
        ));
        send(&app, json!({"navigate":{"tab":"photos"}}));
        let frame = send(&app, json!({"permission":{"run":2,"granted":true}}));
        assert!(
            matches!(frame.effects.last(),Some(Operation::Receive {camera:Some(c),..}) if c=="X100T")
        );
        let v = view(frame);
        assert_eq!(v["tab"], "photos");
        let recipes = view(send(&app, json!({"navigate":{"tab":"recipes"}})));
        assert_eq!(recipes["recipes"]["slots"][6], "C7");
        assert_eq!(recipes["recipes"]["showWelcome"], false);
        assert_eq!(v["illustration"], "X100T");
        assert_eq!(v["destinations"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn live_pairing_never_falls_back_to_name_based_registration_or_gallery() {
        let app = Application::default();
        let launch = send(
            &app,
            json!({"launch":{"name":"FUJI-TEST","camera":"OLD","profile":"demo","resume":true}}),
        );
        assert_eq!(view(launch)["camera"], "FujiMod Camera");
        let frame = send(&app, json!({"permission":{"run":1,"granted":true}}));
        assert!(
            matches!(frame.effects.last(), Some(Operation::Receive{live:true, camera:Some(c),..}) if c=="pair/demo")
        );
        let v = view(frame);
        assert_eq!(v["source"], "imported");
        assert_eq!(v["primaryRow"], false);
        assert!(v["hint"].is_null());
        assert!(v["offer"].is_null());
        assert_eq!(v["sources"].as_array().unwrap().len(), 1);
        assert!(invoke(&app, "choose").effects.is_empty());
        assert_eq!(view(invoke(&app, "onCamera"))["source"], "imported");
        invoke(&app, "stop");
        send(&app, json!({"ended":{"run":1}}));
        assert!(invoke(&app, "register").effects.is_empty());
        assert!(matches!(
            invoke(&app, "start").effects[..],
            [Operation::AuthorizePhotos { .. }]
        ));
    }

    #[test]
    fn paired_receiver_distinguishes_foreground_listening_from_active_geotagging() {
        let app = Application::default();
        send(
            &app,
            json!({"launch":{"name":"FUJI-TEST","suspends":true,"profile":"demo","resume":true}}),
        );
        let frame = send(&app, json!({"permission":{"run":1,"granted":true}}));
        assert_eq!(view(frame)["status"], "Keep app open");
        assert_eq!(view(invoke(&app, "geotag"))["status"], "Keep app open");
        let frame = send(&app, json!({"locationPermission":{"granted":true}}));
        assert_eq!(view(frame)["status"], "Ready to receive");
        assert_eq!(view(invoke(&app, "geotag"))["status"], "Keep app open");
        invoke(&app, "stop");
        let frame = send(&app, json!({"ended":{"run":1}}));
        let stopped = view(frame);
        assert_eq!(stopped["status"], "Start receiving");
        assert_eq!(stopped["primaryRow"], true);
    }

    #[test]
    fn inspector_tracks_the_selected_photo_and_keeps_missing_exif_empty() {
        let app = Application::default();
        let mut shot = json!({"item":{"id":"one","camera":"pair/hidden","photo":{"filename":"A.JPG","capture_date":"","size":1}},"saved":10,"tagged":false,"model":"X70","shooting":{"iso":320,"seconds":0.002,"film":"Classic Chrome","dimensions":[4896,3264]}});
        let mut next = shot.clone();
        next["item"]["id"] = json!("two");
        next["saved"] = json!(9);
        next.as_object_mut().unwrap().remove("shooting");
        send(&app, json!({"history":{"items":[shot.take(),next]}}));
        let open = view(send(&app, json!({"invoke":{"action":"open","id":"one"}})));
        assert_eq!(open["detail"]["exposure"], json!([]));
        let info = view(invoke(&app, "info"));
        let detail = &info["detail"];
        assert_eq!(
            detail["exposure"],
            json!([{"title":"Shutter","value":"1/500 s"},{"title":"ISO","value":"320"}])
        );
        assert_eq!(
            detail["metadata"][1]["value"]["text"]["value"],
            "Classic Chrome"
        );
        assert!(!detail.to_string().contains("pair/"));
        let next = view(invoke(&app, "nextPhoto"));
        assert_eq!(next["detail"]["id"], "two");
        assert_eq!(next["detail"]["exposure"], json!([]));
        assert!(!next["detail"].to_string().contains("Classic Chrome"));
    }

    #[test]
    fn offline_recipes_require_no_camera_and_retain_a_draft_across_tabs() {
        let app = Application::default();
        send(
            &app,
            json!({"launch":{"name":"PHONE","hotspot":true,"camera":" ","resume":false}}),
        );
        let first = send(&app, json!({"navigate":{"tab":"recipes"}}));
        assert!(matches!(first.effects[..], [Operation::LoadRecipes {}]));
        let initial = view(first);
        assert_eq!(initial["recipes"]["slots"], json!([]));
        assert_eq!(initial["recipes"]["showWelcome"], true);
        assert!(initial["camera"].is_null());
        send(&app, json!({"recipes":{"event":{"loaded":{}}}}));
        send(&app, json!({"recipes":{"event":{"new":{}}}}));
        send(
            &app,
            json!({"recipes":{"event":{"change":{"key":"name","value":"Night"}}}}),
        );
        send(&app, json!({"navigate":{"tab":"photos"}}));
        let returned = send(&app, json!({"navigate":{"tab":"recipes"}}));
        assert!(returned.effects.is_empty());
        assert_eq!(
            view(returned)["recipes"]["detail"]["fields"][0]["value"],
            "Night"
        );
    }

    #[test]
    fn pairing_only_shows_a_body_after_receiving_its_model() {
        let app = Application::default();
        let first = view(send(
            &app,
            json!({"launch":{"name":"PHONE","hotspot":true,"resume":false}}),
        ));
        assert!(first["camera"].is_null());
        assert!(first["illustration"].is_null());
        assert_eq!(first["primary"]["title"], "Pair Camera");
        let setup = view(invoke(&app, "pair"));
        assert!(!setup.to_string().contains("X70"));
        let app = Application::default();
        let first = view(send(
            &app,
            json!({"launch":{"name":"PHONE","profile":"own","resume":false}}),
        ));
        assert!(first["illustration"].is_null());
        let receipt = |camera: &str, model: &str, saved| {
            json!({"item":{"id":camera,"camera":camera,
            "photo":{"filename":"A.JPG","capture_date":"","size":10}},"model":model,"saved":saved,"tagged":false})
        };
        let after = view(send(
            &app,
            json!({"history":{"items":[
            receipt("pair/other","X70",3),receipt("pair/own","X100T",2)]}}),
        ));
        assert_eq!(after["camera"], "FUJIFILM X100T");
        assert_eq!(after["illustration"], "X100T");
    }

    #[test]
    fn qr_pairing_does_not_reuse_canceled_codes_or_replace_stock_registration() {
        let app = Application::default();
        send(
            &app,
            json!({"launch":{"name":"FUJI-TEST","hotspot":true,"resume":false,"camera":"OLD"}}),
        );
        let complete = |request: u64, status: i32| {
            send(
                &app,
                json!({"pairingResult":{"request":request,"status":status,"profile":"example"}}),
            )
        };
        assert!(invoke(&app, "confirmPairing").effects.is_empty());
        invoke(&app, "pair");
        assert!(invoke(&app, "register").effects.is_empty());
        assert!(invoke(&app, "start").effects.is_empty());
        assert!(matches!(
            invoke(&app, "showCode").effects[..],
            [Operation::RenderCode { request: 1 }]
        ));
        assert!(invoke(&app, "showCode").effects.is_empty());
        assert!(matches!(
            invoke(&app, "cancelPairing").effects[..],
            [Operation::ClearCode {}]
        ));
        invoke(&app, "pair");
        invoke(&app, "showCode");
        assert!(complete(1, 0).effects.is_empty());
        assert_eq!(view(complete(2, -2))["setup"]["code"], false);
        assert!(invoke(&app, "confirmPairing").effects.is_empty());
        invoke(&app, "showCode");
        assert_eq!(view(complete(3, 0))["setup"]["code"], true);
        assert!(matches!(
            invoke(&app, "confirmPairing").effects[..],
            [Operation::SavePairing { request: 4 }]
        ));
        assert!(matches!(
            complete(4, 0).effects[..],
            [Operation::ClearCode {}, Operation::AuthorizePhotos { .. }]
        ));
        assert!(invoke(&app, "forget").effects.is_empty());
        invoke(&app, "stop");
        assert!(matches!(
            invoke(&app, "forget").effects[..],
            [Operation::ForgetPairing { request: 5 }]
        ));
        assert!(invoke(&app, "start").effects.is_empty());
        assert_eq!(view(complete(5, 0))["camera"], "OLD");
    }

    #[test]
    fn camera_preview_tracks_this_camera_and_opens_all_imports() {
        let app = Application::default();
        launch(&app);
        let receipt = |id: &str, camera: &str, saved| json!({"item":{"id":id,"camera":camera,"photo":{"filename":"x.jpg","capture_date":"","size":1}},"saved":saved,"tagged":false});
        let history = view(send(
            &app,
            json!({"history":{"items":[
                receipt("other","X100T",3),receipt("previous","X70",2)
            ]}}),
        ));
        assert_eq!(history["recent"], json!(["previous"]));
        assert_eq!(history["receipts"][0]["item"]["id"], "other");
        let saved = view(send(&app, json!({"saved":{"item":receipt("new","X70",4)}})));
        assert_eq!(saved["recent"][0], "new");
        let all = view(invoke(
            &app,
            saved["showImports"]["action"].as_str().unwrap(),
        ));
        assert_eq!(all["tab"], "photos");
        assert_eq!(all["source"], "imported");
        assert_eq!(all["receipts"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn only_saved_items_switch_the_source_and_late_history_cannot_duplicate() {
        let app = Application::default();
        let finish = |saved| {
            view(app.dispatch(Event::Finished(Progress {
                saved,
                ..Default::default()
            })))
        };
        assert_eq!(finish(0)["source"], "onCamera");
        assert_eq!(finish(1)["source"], "imported");
        invoke(&app, "onCamera");
        assert_eq!(finish(0)["source"], "onCamera");
        let item = json!({"item":{"id":"one","camera":"X70","photo":{"filename":"x.jpg","capture_date":"20261212T105959","size":33}},"saved":10.0,"tagged":false});
        send(&app, json!({"saved":{"item":item}}));
        let v = view(send(&app, json!({"history":{"items":[item]}})));
        assert_eq!(v["receipts"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn photo_navigation_uses_current_identity_and_ignores_late_asset_results() {
        let app = Application::default();
        let receipt = |id: &str, saved| json!({"item":{"id":id,"camera":"X70","photo":{"filename":"x.jpg","capture_date":"","size":1}},"assetID":id,"saved":saved,"tagged":false});
        send(
            &app,
            json!({"history":{"items":[receipt("first",2),receipt("second",1)]}}),
        );
        let first = send(&app, json!({"invoke":{"action":"open","id":"first"}}));
        assert!(first.effects.is_empty());
        assert_eq!(view(first)["detail"]["previous"]["enabled"], false);
        send(&app, json!({"photoAccess":{"access":"full"}}));
        let page = invoke(&app, "nextPhoto");
        assert!(
            matches!(page.effects.as_slice(),[Operation::CancelFetch {}, Operation::Fetch{id, request: 2}] if id == "second")
        );
        let current = view(send(
            &app,
            json!({"asset":{"request":1,"available":true,"editable":true,"located":true}}),
        ));
        assert_eq!(current["detail"]["loading"], true);
        assert_eq!(current["detail"]["next"]["enabled"], false);
        assert_eq!(current["detail"]["fullSize"]["action"], "cancelFetch");
        assert!(matches!(
            invoke(&app, "cancelFetch").effects[..],
            [Operation::CancelFetch {}]
        ));
        let retry = invoke(&app, "fullSize");
        assert!(matches!(
            retry.effects[..],
            [Operation::Fetch { request: 3, .. }]
        ));
        let late = view(send(
            &app,
            json!({"asset":{"request":2,"available":true,"editable":true,"located":false}}),
        ));
        assert_eq!(late["detail"]["fullSize"]["action"], "cancelFetch");
        assert!(late["detail"]["edit"].is_null());
        assert_eq!(view(invoke(&app, "nextPhoto"))["detail"]["id"], "second");
        assert_eq!(view(invoke(&app, "previousPhoto"))["detail"]["id"], "first");
    }

    #[test]
    fn reading_and_writing_an_asset_require_current_permission_and_operation() {
        let app = Application::default();
        let item = json!({"item":{"id":"a","camera":"X70","photo":{"filename":"x.jpg","capture_date":"","size":1}},"assetID":"asset","saved":1,"tagged":false});
        send(&app, json!({"saved":{"item":item}}));
        send(&app, json!({"invoke":{"action":"open","id":"a"}}));
        assert!(matches!(
            invoke(&app, "fullSize").effects[..],
            [Operation::AuthorizeRead { request: 1 }]
        ));
        invoke(&app, "cancelFetch");
        assert!(
            send(&app, json!({"photoAccess":{"request":1,"access":"full"}}))
                .effects
                .is_empty()
        );
        invoke(&app, "fullSize");
        let denied = view(send(
            &app,
            json!({"photoAccess":{"request":2,"access":"denied"}}),
        ));
        assert!(
            denied["detail"]["issue"]
                .as_str()
                .unwrap()
                .contains("Settings")
        );
        let access = |access| send(&app, json!({"photoAccess":{"access":access}}));
        assert!(matches!(
            access("limited").effects[..],
            [Operation::Fetch { request: 3, .. }]
        ));
        let missing = view(send(
            &app,
            json!({"asset":{"request":3,"available":false,"editable":false,"located":false,"failure":"missing"}}),
        ));
        assert!(
            missing["detail"]["issue"]
                .as_str()
                .unwrap()
                .contains("shared")
        );
        access("full");
        let loaded = view(send(
            &app,
            json!({"asset":{"request":4,"available":true,"editable":true,"located":false}}),
        ));
        assert_eq!(loaded["detail"]["edit"]["title"], "Add location");
        invoke(&app, "editLocation");
        assert!(invoke(&app, "saveLocation").effects.is_empty());
        send(&app, json!({"center":{"latitude":12,"longitude":23}}));
        assert!(matches!(
            invoke(&app, "saveLocation").effects[..],
            [Operation::SetLocation {
                request: 5,
                point: Some([12., 23.]),
                ..
            }]
        ));
        let saved = view(send(
            &app,
            json!({"asset":{"request":5,"available":true,"editable":true,"located":true}}),
        ));
        assert_eq!(saved["detail"]["edit"]["title"], "Adjust location");
        let revoke = access("denied");
        assert!(matches!(revoke.effects[..], [Operation::CancelFetch {}]));
        assert!(view(revoke)["detail"]["edit"].is_null());
        let info = view(invoke(&app, "info"));
        assert_eq!(
            info["detail"]["metadata"][4]["value"]["text"]["value"],
            "None"
        );
        let immersive = view(invoke(&app, "toggleChrome"));
        assert_eq!(immersive["detail"]["immersive"], true);
        assert_eq!(immersive["detail"]["metadata"], json!([]));
    }

    #[test]
    fn geotags_match_only_usable_samples_in_the_active_outing() {
        let app = Application::default();
        invoke(&app, "geotag");
        send(&app, json!({"locationPermission":{"granted":true}}));
        for (time, accuracy) in [(0, 25), (120, 250), (128, -1), (134, 5500)] {
            send(
                &app,
                json!({"location":{"fix":{"time":time,"accuracy":accuracy,"latitude":30,"longitude":15}}}),
            );
        }
        let closest = |time| match &send(&app, json!({"match":{"time":time}})).effects[0] {
            Operation::Matched { fix } => fix.map(|f| f.time),
            _ => unreachable!(),
        };
        assert_eq!(closest(130), Some(120.0));
        assert_eq!(closest(30), Some(0.0));
        assert_eq!(closest(420), Some(120.0));
        assert_eq!(closest(421), None);
        assert_eq!(closest(-301), None);
        invoke(&app, "geotag");
        assert_eq!(closest(120), None);
    }
}
