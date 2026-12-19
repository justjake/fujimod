//! Decisions about receiving, independent of worker and OS lifetimes.
use crate::bodies::BodyOption;
use crate::profiles::{CameraBook, CameraDirectory, CameraSlot, PairingKind};
use crate::transfer::Receipt;
use crate::{Phase, Transfers, View, browse::GalleryAction};
use crux_core::capability::Operation;
use facet::Facet;
use fujimod_fuji_wireless::discovery::listener::Listener;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Launch {
    pub camera: Option<String>,
    pub paired: Option<String>,
    pub resume: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Fix {
    /// Seconds since 2001-01-01 00:00:00 UTC.
    pub time: f64,
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum Connect {
    Launch(Launch),
    Start,
    Stop,
    DecideRegistration {
        id: u64,
        allow: bool,
    },
    Pair,
    ShowCode,
    SavePairing,
    CancelPairing,
    Forget(String),
    Code(i32),
    Paired(String),
    Forgotten,
    Refresh,
    Ended,
    Failure(String),
    LocationPermission(bool),
    Geotag(crate::geolocation::GeoMode),
    GeoPower(crate::geolocation::GeoPower),
    Sample(Fix),
    Browse(GalleryAction),
    Retry(String),
    Check,
    Expired(u64),
    RestoreCameras(Vec<String>),
    InspectCamera(String),
    AddCamera(String),
    RestoreDirectory(CameraBook),
    MovePairing {
        kind: PairingKind,
        from: String,
        to: String,
        create: bool,
    },
    RemoteContact {
        id: String,
        name: String,
        contact: f64,
    },
    ForgetRemote(String),
    SearchBodies(Option<String>),
    ChooseBody(Option<String>),
    RenameCamera {
        id: String,
        name: String,
    },
    DestinationDefaults {
        fallback: String,
        hotspot: String,
    },
    EditDestination(Option<String>),
    RestorePeer(String),
    EditAddress(String),
    RestoreAddress(String),
    Route(bool),
    ConfirmImports(bool),
    RemoteWifi(Option<u32>),
}
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Receive {
    pub address: Option<String>,
    pub camera: Option<String>,
    pub paired: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum Device {
    Receive(Receive),
    Stop,
    Restore(Option<String>),
    Check,
    Remember(Vec<String>),
    Resume(bool),
    Code,
    SaveKey,
    Forget,
    Clear,
    RequestLocation,
    Track(Option<crate::geolocation::Sampling>),
    BeginTransfer(u64),
    EndTransfer(u64),
    Gallery(GalleryAction),
    RememberPeer(String),
    RememberAddress(String),
}
impl Operation for Device {
    type Output = ();
}
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Access {
    pub attempt: u64,
}
impl Operation for Access {
    type Output = Grant;
}
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Grant {
    pub allowed: bool,
}
#[derive(Default, PartialEq, Eq)]
enum Run {
    #[default]
    Idle,
    Permission,
    Running,
    Stopping,
}
#[derive(Serialize, Facet)]
pub struct ImageRow {
    key: String,
    filename: String,
    handle: u32,
    selected: bool,
    saved: bool,
    preview: Option<String>,
    revision: u32,
    capture_date: String,
    size: u32,
    width: u32,
    height: u32,
    protected: bool,
    rating: u8,
    camera_rating: Option<u8>,
    exposure: Vec<String>,
}
#[derive(Serialize, Facet)]
pub struct ImportRow {
    key: String,
    filename: String,
    camera: String,
    capture_date: String,
    tagged: bool,
    asset: Option<String>,
    metadata: Vec<String>,
}

impl From<&Receipt> for ImportRow {
    fn from(r: &Receipt) -> Self {
        let mut metadata = vec![];
        if let Some(s) = r.shooting.as_ref() {
            metadata.extend(s.lens.clone());
            metadata.extend(s.film.clone());
            if let Some([w, h]) = s.dimensions {
                metadata.push(format!("{w} × {h}"))
            }
            metadata.extend(
                s.exposure()
                    .into_iter()
                    .map(|v| format!("{}  {}", v.title, v.value)),
            );
        }
        Self {
            key: r.item.id.clone(),
            filename: r.item.photo.filename.clone(),
            camera: if r.item.camera.starts_with("remote:") {
                r.model.clone().unwrap_or_else(|| "Camera Remote".into())
            } else if r.item.camera.len() == 32
                && r.item.camera.bytes().all(|b| b.is_ascii_hexdigit())
            {
                r.model.clone().unwrap_or_else(|| "Fujimod".into())
            } else {
                r.item.camera.clone()
            },
            capture_date: r.item.photo.capture_date.clone(),
            tagged: r.tagged,
            asset: r.asset_id.clone(),
            metadata,
        }
    }
}

#[derive(Serialize, Facet)]
pub struct ImportRun {
    id: String,
    /// Unix seconds.
    started: f64,
    camera: String,
    pub(crate) total: u32,
    rows: Vec<ImportRow>,
}

fn import_history(
    items: &[Receipt],
    page: usize,
    camera_name: impl Fn(&str) -> Option<String>,
) -> (Vec<ImportRun>, bool) {
    const PAGE_SIZE: usize = 48;
    // The journal is oldest first. Queues from different cameras can interleave.
    let mut groups = std::collections::HashMap::<_, Vec<&Receipt>>::new();
    for receipt in items.iter().rev() {
        groups
            .entry(receipt.run_id.as_str())
            .or_default()
            .push(receipt);
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_unstable_by(|a, b| {
        b.1[0]
            .run_started
            .total_cmp(&a.1[0].run_started)
            .then_with(|| b.0.cmp(a.0))
    });

    // Page by whole runs. Only materialize metadata for the visible page.
    let mut history = Vec::new();
    let mut current = 0;
    let mut used = 0;
    for (id, items) in groups {
        if used > 0 && used + items.len() > PAGE_SIZE {
            if current == page {
                return (history, true);
            }
            current += 1;
            used = 0;
        }
        used += items.len();
        if current == page {
            let started = items[0].run_started;
            let camera = camera_name(&items[0].item.camera);
            let rows: Vec<_> = items.into_iter().map(ImportRow::from).collect();
            history.push(ImportRun {
                id: id.to_owned(),
                started,
                camera: camera.unwrap_or_else(|| rows[0].camera.clone()),
                total: rows.len() as u32,
                rows,
            });
        }
    }
    (history, false)
}

#[derive(Serialize, Facet)]
pub struct Recovery {
    token: String,
    filename: String,
}
#[derive(Serialize, Facet)]
pub struct CameraControl {
    title: String,
    event: Connect,
    destructive: bool,
    enabled: bool,
}
#[derive(Serialize, Facet)]
pub struct ReceiverCamera {
    sync: bool,
    current: Option<crate::delivery::PhotoTransfer>,
    issue: Option<String>,
    last_contact_ms: Option<u64>,
    id: String,
    name: String,
    activity: crate::activity::ActivityScreen,
}
#[derive(Serialize, Facet)]
pub struct CameraProfile {
    illustration: Option<String>,
    id: String,
    name: String,
    sync: Option<ReceiverCamera>,
    playback: Option<ReceiverCamera>,
    playback_active: bool,
}
#[derive(Serialize, Facet)]
pub struct ConnectionScreen {
    book: Option<CameraBook>,
    destination: String,
    automatic_destination: String,
    custom_destination: Option<String>,
    bodies: Vec<BodyOption>,
    can_select_camera: bool,
    pub cameras: Vec<CameraProfile>,
    pub showing_paired: bool,
    pub stock_camera: Option<String>,
    can_reconfigure: bool,
    activity: crate::activity::ActivityScreen,
    pc_photo: Option<crate::delivery::PhotoTransfer>,
    signals: Vec<crate::delivery::Diagnostic>,
    headline: String,
    pub(crate) delivery: crate::delivery::DeliveryScreen,
    pub(crate) camera: Option<String>,
    pub(crate) paired: bool,
    pub(crate) pairing: bool,
    pub(crate) code: bool,
    pub(crate) progress: f64,
    pub(crate) primary: String,
    pub(crate) action: Connect,
    pub(crate) enabled: bool,
    pub(crate) can_setup: bool,
    pub(crate) display_name: String,
    pub(crate) illustration: Option<String>,
    pub(crate) setup: Vec<CameraControl>,
    registration: Option<crate::registration::Registration>,
    pub(crate) status: String,
    pub(crate) issue: Option<String>,
    pub(crate) geo: crate::geolocation::GeoScreen,
    pub(crate) reviewing: bool,
    pending_offer: Option<u64>,
    pub review_title: String,
    pub review_detail: Option<String>,
    pub(crate) gallery: Vec<ImageRow>,
    gallery_loading: bool,
    scanning: Option<u32>,
    gallery_count: u32,
    import_count: u32,
    pub(crate) selected: u32,
    pub(crate) history: Vec<ImportRun>,
    pub(crate) more_history: bool,
    pub(crate) recovery: Vec<Recovery>,
}
#[derive(Default)]
pub struct Connection {
    run: Run,
    pub(crate) remote_wifi: Option<std::net::Ipv4Addr>,
    attempt: u64,
    background: Option<u64>,
    generation: u64,
    directory: CameraDirectory,
    automatic_destination: String,
    custom_destination: Option<String>,
    slots: Vec<CameraSlot>,
    restored: bool,
    search: Option<String>,
    stock: Vec<String>,
    nicknames: std::collections::BTreeMap<String, String>,
    receiving_stock: bool,
    activities: std::collections::BTreeMap<String, crate::activity::Activity>,
    pub(crate) signals: Vec<crate::delivery::Diagnostic>,
    pairing: bool,
    restart_receiver: bool,
    forget_after_stop: Option<String>,
    code: bool,
    pub(crate) geo: crate::geolocation::Geolocation,
    issue: Option<String>,
    status: View,
    launched: bool,
}
// Only the importer name is shortened. The original SSID goes into the QR code.
fn importer_name(input: &str) -> Option<String> {
    let mut name = String::new();
    let mut space = false;
    for c in input.trim().chars() {
        if !c.is_ascii_graphic() {
            if c != '’' {
                space = !name.is_empty();
            }
            continue;
        }
        if name.len() + usize::from(space) >= Listener::MAX_NAME_LEN {
            break;
        }
        if space {
            name.push('-');
            space = false;
        }
        name.push(c);
    }
    Listener::valid_name(&name).then_some(name)
}

impl Connection {
    fn destination(&self) -> &str {
        self.custom_destination
            .as_deref()
            .unwrap_or(&self.automatic_destination)
    }

    fn status_label(&self) -> &'static str {
        match self.run {
            Run::Stopping => "Stopping",
            Run::Permission => "Waiting for Photos access",
            Run::Idle => "Idle",
            Run::Running => match self.status.phase {
                Phase::Listening => "Listening",
                Phase::Registered => "Registered",
                Phase::Connecting => "Connecting",
                Phase::Browsing => "Choosing photos",
                Phase::Importing => "Importing",
                Phase::Complete => "Import complete",
                Phase::Failed => "Transfer failed",
                _ => "Starting",
            },
        }
    }
    pub(crate) fn pc_state(&self) -> (&'static str, Option<String>) {
        (
            self.status_label(),
            self.issue
                .clone()
                .or_else(|| (!self.status.error.is_empty()).then(|| self.status.error.clone())),
        )
    }
    pub(crate) fn pc_change(&self, previous: &(&str, Option<String>)) -> Option<&'static str> {
        if self.directory.current().sync.is_some()
            && self.status.phase != Phase::Registered
            && !self.receiving_stock
        {
            return None;
        }
        let (status, issue) = self.pc_state();
        crate::application::telemetry::pc_transition(
            status,
            issue.as_deref(),
            previous.0,
            previous.1.as_deref(),
        )
    }
    fn playback(&self) -> Option<String> {
        self.directory.current().playback.clone()
    }
    pub fn camera(&self) -> Option<String> {
        self.launched.then(|| self.directory.selected.clone())
    }
    fn target(&self) -> Option<String> {
        let camera = self.directory.current();
        if camera.address.is_empty() {
            camera.peer.clone()
        } else {
            Some(camera.address.clone())
        }
    }
    fn can_select(&self) -> bool {
        !self.pairing
            && self.launched
            && (self.run == Run::Idle
                || self.run == Run::Running
                    && !matches!(
                        self.status.phase,
                        Phase::Connecting | Phase::Importing | Phase::Browsing
                    ))
    }
    fn select(&mut self, id: String, service: &Transfers, tasks: &mut Vec<Device>) {
        if self.directory.selected == id {
            return;
        }
        if self.geo.pushes() {
            tasks.push(
                self.geo
                    .select(crate::geolocation::GeoMode::Off, service, None),
            );
        }
        let old_target = self.target();
        let had_key = self.directory.current().sync.is_some();
        self.directory.selected = id;
        service
            .registrations
            .select(&self.directory.selected, self.playback());
        self.issue = None;
        // The phone proves knowledge of the key before reading any camera
        // metadata. Changing keys therefore requires replacing the listener.
        if self.run == Run::Running
            && (had_key || self.directory.current().sync.is_some() || old_target != self.target())
        {
            self.restart_receiver = true;
            self.run = Run::Stopping;
            tasks.push(Device::Stop);
        }
    }
    fn idle(&self) -> bool {
        self.run == Run::Idle && !self.pairing
    }
    fn can_reconfigure(&self) -> bool {
        self.idle()
            || (self.run == Run::Running
                && matches!(
                    self.status.phase,
                    Phase::Listening | Phase::Registered | Phase::Complete
                ))
    }
    fn book(&self) -> CameraBook {
        CameraBook {
            directory: self.directory.clone(),
            slots: self.slots.clone(),
        }
    }
    fn remote_id(&self) -> String {
        let id = &self.directory.selected;
        let key = self
            .slots
            .iter()
            .find(|s| &s.profile == id)
            .map_or(id, |s| &s.remote);
        format!("remote:{key}")
    }
    pub(crate) fn review_sources(&self) -> Vec<String> {
        let entry = self.directory.current();
        let mut sources = vec![self.remote_id()];
        sources.extend(entry.playback.clone());
        sources.extend(entry.sync.clone());
        sources
    }
    pub fn review_camera(&self) -> Option<String> {
        if self.run != Run::Running {
            return None;
        }
        self.remote_wifi
            .map(|_| self.remote_id())
            .or_else(|| self.playback())
    }
    pub fn grant(&mut self, id: u64, allowed: bool) -> Vec<Device> {
        if self.run != Run::Permission || self.attempt != id {
            return vec![];
        }
        if !allowed {
            self.run = Run::Idle;
            self.issue = Some("Allow access to add photos in Settings.".into());
            return vec![];
        }
        self.run = Run::Running;
        vec![
            Device::Resume(true),
            Device::Receive(Receive {
                address: self.target(),
                camera: self.playback(),
                paired: self.directory.current().sync.is_some(),
            }),
        ]
    }
    pub fn update(&mut self, event: Connect, service: &Transfers) -> (Vec<Device>, Option<Access>) {
        use Connect::*;
        let mut tasks = vec![];
        self.signals.clear();
        match event {
            RemoteWifi(address) => {
                self.remote_wifi = address
                    .map(std::net::Ipv4Addr::from)
                    .filter(|local| crate::camera_remote::candidate(*local));
            }
            ConfirmImports(confirm) => service
                .confirm_imports
                .store(confirm, std::sync::atomic::Ordering::Release),
            Route(wifi) => {
                for activity in self.activities.values_mut() {
                    activity.route(wifi);
                }
            }
            RenameCamera { id, name } => {
                let name = name.trim();
                if name.is_empty() {
                    self.nicknames.remove(&id);
                } else {
                    self.nicknames.insert(id, name.to_owned());
                }
            }
            RestoreDirectory(book) if !self.launched && book.valid() => {
                self.directory = book.directory;
                self.slots = book.slots;
                self.restored = true;
            }
            RemoteContact { id, name, contact } if self.directory.selected == id => {
                if let Some(slot) = self.slots.iter_mut().find(|s| s.profile == id) {
                    self.directory.current_mut().learn(&name);
                    slot.remote_name = Some(name);
                    slot.contact = contact;
                }
            }
            ForgetRemote(id) if self.directory.selected == id && self.can_reconfigure() => {
                if let Some(slot) = self.slots.iter_mut().find(|s| s.profile == id) {
                    slot.remote_name = None;
                    slot.contact = 0.;
                }
                self.remote_wifi = None;
            }
            MovePairing {
                kind,
                from,
                to,
                create,
            } if self.can_select()
                && self.can_reconfigure()
                && !service.remote_pending()
                && (self.idle()
                    || (self.status.offer.is_none() && self.status.gallery.is_none())) =>
            {
                if self
                    .directory
                    .move_pairing(&mut self.slots, kind, &from, &to, create)
                {
                    self.select(to, service, &mut tasks);
                    if matches!(kind, PairingKind::Sync) {
                        // The old profile may have learned its name from another protocol.
                        self.directory
                            .current_mut()
                            .learn_from_imports(&service.archive.lock().unwrap());
                    }
                    self.remote_wifi = None;
                }
            }
            SearchBodies(query) => self.search = query,
            ChooseBody(body) => {
                self.directory.current_mut().choose(body);
                self.search = None;
            }
            AddCamera(id)
                if self.can_select()
                    && !id.is_empty()
                    && !self.directory.entries.iter().any(|e| e.id == id) =>
            {
                self.slots.push(CameraSlot::new(&id));
                self.directory.add(id.clone());
                self.select(id, service, &mut tasks);
            }
            InspectCamera(id)
                if self.can_select() && self.directory.entries.iter().any(|e| e.id == id) =>
            {
                self.select(id, service, &mut tasks);
            }
            RestoreCameras(names) if !self.launched => {
                for name in names {
                    if !name.trim().is_empty() && !self.stock.contains(&name) {
                        self.stock.push(name);
                    }
                }
            }
            Launch(l) if !self.launched => {
                self.launched = true;
                if let Some(name) = l.camera.filter(|v| !v.trim().is_empty())
                    && !self.stock.contains(&name)
                {
                    self.stock.push(name);
                }
                if self.restored {
                    self.stock = self
                        .directory
                        .entries
                        .iter()
                        .filter_map(|e| e.playback.clone())
                        .collect();
                } else {
                    self.directory.initialize(l.paired, &self.stock);
                    self.slots = self
                        .directory
                        .entries
                        .iter()
                        .map(|e| CameraSlot::new(&e.id))
                        .collect();
                }
                service.registrations.restore(self.stock.clone());
                service
                    .registrations
                    .select(&self.directory.selected, self.playback());
                tasks.push(Device::Restore(None));
                if l.resume.unwrap_or(true) {
                    let (more, auth) = self.update(Start, service);
                    tasks.extend(more);
                    return (tasks, auth);
                }
            }
            DestinationDefaults { fallback, hotspot } if !self.launched || self.pairing => {
                self.automatic_destination = importer_name(&hotspot).unwrap_or(fallback);
            }
            EditDestination(value) if !self.launched || self.can_reconfigure() => {
                let name = value.as_deref().and_then(importer_name);
                if value.is_some() && name.is_none() {
                    self.issue = Some("Enter a destination name using ASCII characters.".into());
                    return (tasks, None);
                }
                self.issue = None;
                let changed =
                    self.destination() != name.as_deref().unwrap_or(&self.automatic_destination);
                self.custom_destination = name;
                if changed && self.run == Run::Running {
                    self.restart_receiver = true;
                    self.run = Run::Stopping;
                    tasks.push(Device::Stop);
                }
            }
            RestorePeer(value) if self.directory.current().peer.is_none() => {
                if let Ok(ip) = value.parse::<std::net::Ipv4Addr>() {
                    self.directory.current_mut().peer = Some(ip.to_string());
                }
            }
            RestoreAddress(value) if !self.launched => {
                self.directory.current_mut().address = value.chars().take(64).collect();
            }
            EditAddress(value) if self.can_reconfigure() => {
                let address = value.trim();
                if !address.is_empty()
                    && let Err(error) = crate::receiver::local_address(address)
                {
                    self.issue = Some(error.to_string());
                    return (tasks, None);
                }
                self.issue = None;
                if address != self.directory.current().address {
                    self.directory.current_mut().address = address.into();
                    tasks.push(Device::RememberAddress(
                        self.directory.current().address.clone(),
                    ));
                    if self.run == Run::Running {
                        self.restart_receiver = true;
                        self.run = Run::Stopping;
                        tasks.push(Device::Stop);
                    }
                }
            }
            Start if self.idle() => {
                {
                    let mut monitor = service.monitor();
                    monitor.stop_all();
                    if let Some(id) = self.directory.current().source() {
                        monitor.activate(id);
                    }
                    monitor.receiving_stock = false;
                }
                for activity in self.activities.values_mut() {
                    activity.reset();
                }
                self.issue = None;
                service.monitor().view.issue = None;
                self.attempt += 1;
                self.run = Run::Permission;
                self.receiving_stock = false;
                return (
                    tasks,
                    Some(Access {
                        attempt: self.attempt,
                    }),
                );
            }
            DecideRegistration { id, allow } if self.run == Run::Running => {
                service.registrations.decide(id, allow);
            }
            Stop if self.run == Run::Permission || self.run == Run::Running => {
                tasks.push(Device::Resume(false));
                if self.run == Run::Running {
                    self.run = Run::Stopping;
                    tasks.push(Device::Stop)
                } else {
                    self.run = Run::Idle
                }
            }
            Pair if self.can_reconfigure() => {
                // Temporarily release the receiver without persisting a user pause.
                if self.run == Run::Running {
                    self.restart_receiver = true;
                    self.run = Run::Stopping;
                    tasks.push(Device::Stop);
                }
                self.pairing = true;
                self.issue = None
            }
            ShowCode if self.pairing => tasks.push(Device::Code),
            Code(n) if self.pairing => {
                self.code = n == 0;
                self.issue = match n {
                    0 => None,
                    -2 => Some("Check the hotspot password.".into()),
                    _ => Some("Check the hotspot name and password.".into()),
                }
            }
            SavePairing if self.code && self.directory.current().sync.is_some() => {
                return self.update(CancelPairing, service);
            }
            SavePairing if self.code => tasks.push(Device::SaveKey),
            Paired(id) if self.code => {
                if self.geo.pushes() {
                    tasks.push(
                        self.geo
                            .select(crate::geolocation::GeoMode::Off, service, None),
                    );
                }
                self.directory.current_mut().sync = Some(id);
                self.pairing = false;
                self.code = false;
                tasks.push(Device::Clear);
                if self.run == Run::Stopping {
                    self.restart_receiver = true;
                    return (tasks, None);
                }
                self.restart_receiver = false;
                let (mut more, auth) = self.update(Start, service);
                tasks.append(&mut more);
                return (tasks, auth);
            }
            CancelPairing if self.pairing => {
                self.pairing = false;
                self.code = false;
                self.issue = None;
                tasks.push(Device::Clear);
                if self.idle() && std::mem::take(&mut self.restart_receiver) {
                    let (more, auth) = self.update(Start, service);
                    tasks.extend(more);
                    return (tasks, auth);
                }
            }
            Forget(id)
                if self.can_reconfigure()
                    && (self.directory.current().sync.as_ref() == Some(&id)
                        || self.directory.current().playback.as_ref() == Some(&id)) =>
            {
                if self.run == Run::Running {
                    self.forget_after_stop = Some(id);
                    self.restart_receiver = true;
                    self.run = Run::Stopping;
                    tasks.push(Device::Stop);
                } else {
                    if self.geo.pushes() {
                        tasks.push(self.geo.select(
                            crate::geolocation::GeoMode::Off,
                            service,
                            None,
                        ));
                    }
                    if self.directory.current().sync.as_ref() == Some(&id) {
                        tasks.push(Device::Forget);
                    } else {
                        self.stock.retain(|name| name != &id);
                        service.registrations.restore(self.stock.clone());
                        self.directory.current_mut().playback = None;
                        service.registrations.select(&self.directory.selected, None);
                        service.monitor().forget(&id);
                        self.activities.remove(&id);
                        tasks.push(Device::Remember(self.stock.clone()));
                        if std::mem::take(&mut self.restart_receiver) {
                            let (more, auth) = self.update(Start, service);
                            tasks.extend(more);
                            return (tasks, auth);
                        }
                    }
                }
            }
            Forgotten => {
                if let Some(id) = self.directory.current_mut().sync.take() {
                    service.monitor().forget(&id);
                    self.activities.remove(&id);
                }
                self.directory.current_mut().peer = None;
                tasks.push(Device::RememberPeer(String::new()));
                if std::mem::take(&mut self.restart_receiver) {
                    let (more, auth) = self.update(Start, service);
                    tasks.extend(more);
                    return (tasks, auth);
                }
                tasks.push(Device::Resume(false))
            }
            Failure(s) => self.issue = Some(s),
            Refresh | Ended => {
                self.status = service.receiver();
                // A QR code travels from the phone to the camera. The first
                // JPEG is the first place the receiver learns its EXIF model.
                if self.status.phase == Phase::Complete || matches!(event, Ended) {
                    let archive = service.archive.lock().unwrap();
                    for entry in &mut self.directory.entries {
                        entry.learn_from_imports(&archive);
                    }
                }
                let mut monitor = service.monitor();
                self.receiving_stock = monitor.receiving_stock;
                self.signals = std::mem::take(&mut monitor.signals);
                let hello = std::mem::take(&mut monitor.report);
                if matches!(event, Ended) {
                    for activity in self.activities.values_mut() {
                        activity.reset();
                    }
                } else if !monitor.active.is_empty() && self.run == Run::Running {
                    let now = crate::delivery::timestamp() as i64;
                    for (id, source) in monitor.iter().filter(|(id, _)| !id.is_empty()) {
                        let activity = self.activities.entry(id.to_owned()).or_default();
                        let announce = id == monitor.active
                            && hello
                            && source.view.current.is_none()
                            && !activity.view().announced;
                        activity.render(&source.view, now);
                        if announce {
                            activity.hello(
                                source
                                    .view
                                    .last_contact_ms
                                    .and_then(|ms| i64::try_from(ms).ok())
                                    .unwrap_or(now),
                            );
                        }
                    }
                }
                if let Some(ip) = &monitor.view.peer
                    && self.directory.current().sync.as_ref() == Some(&monitor.active)
                    && self.directory.current().peer.as_ref() != Some(ip)
                {
                    self.directory.current_mut().peer = Some(ip.clone());
                    tasks.push(Device::RememberPeer(ip.clone()));
                }
                if matches!(event, Ended) {
                    monitor.stop_all();
                }
                drop(monitor);
                let registrations = service.registrations.take_completed();
                if !registrations.is_empty() {
                    for (owner, name) in registrations {
                        for entry in &mut self.directory.entries {
                            if entry.id == owner {
                                entry.playback = Some(name.clone());
                                entry.learn(&name);
                            } else if entry.playback.as_ref() == Some(&name) {
                                entry.playback = None;
                            }
                        }
                    }
                    self.stock = self
                        .directory
                        .entries
                        .iter()
                        .filter_map(|e| e.playback.clone())
                        .collect();
                    service.registrations.restore(self.stock.clone());
                    service
                        .registrations
                        .select(&self.directory.selected, self.playback());
                    tasks.push(Device::Remember(self.stock.clone()));
                }
                if matches!(event, Ended) {
                    self.run = Run::Idle;
                    if let Some(id) = self.forget_after_stop.take() {
                        let (more, auth) = self.update(Forget(id), service);
                        tasks.extend(more);
                        return (tasks, auth);
                    }
                    if !self.pairing && std::mem::take(&mut self.restart_receiver) {
                        let (more, auth) = self.update(Start, service);
                        tasks.extend(more);
                        return (tasks, auth);
                    }
                }
            }
            Expired(id) if self.background == Some(id) => {
                self.issue = Some("Background time expired".into());
                self.run = Run::Stopping;
                tasks.push(Device::Stop);
            }
            Geotag(mode) => tasks.push(self.geo.select(
                mode,
                service,
                self.directory.current().sync.as_deref(),
            )),
            GeoPower(power) => tasks.push(self.geo.power(power)),
            LocationPermission(granted) => tasks.extend(self.geo.permission(granted, service)),
            Sample(f) => {
                self.geo.sample(f, service);
                self.geo.tick();
            }
            Browse(a) if self.run == Run::Running => tasks.push(Device::Gallery(a)),
            Check => tasks.push(Device::Check),
            Retry(token)
                if service
                    .archive
                    .lock()
                    .unwrap()
                    .interrupted
                    .iter()
                    .any(|r| r.token == token) =>
            {
                tasks.push(Device::Restore(Some(token)))
            }
            _ => {}
        }
        let busy = self.run == Run::Running
            && matches!(self.status.phase, Phase::Connecting | Phase::Importing);
        match (busy, self.background) {
            (true, None) => {
                self.generation += 1;
                self.background = Some(self.generation);
                tasks.push(Device::BeginTransfer(self.generation))
            }
            (false, Some(id)) => {
                self.background = None;
                tasks.push(Device::EndTransfer(id))
            }
            _ => {}
        }
        (tasks, None)
    }
    pub(crate) fn import_camera(&self, source: &str) -> Option<String> {
        self.directory
            .entries
            .iter()
            .find(|entry| {
                entry.sync.as_deref() == Some(source) || entry.playback.as_deref() == Some(source)
            })
            .map(|entry| {
                self.nicknames
                    .get(&entry.id)
                    .cloned()
                    .unwrap_or_else(|| entry.name())
            })
    }

    pub fn view(&self, service: &Transfers, history_page: Option<usize>) -> ConnectionScreen {
        let s = &self.status;
        let active = self.run != Run::Idle;
        let (primary, action) = if active {
            ("Pause", Connect::Stop)
        } else {
            ("Resume", Connect::Start)
        };
        let playback = self.playback();
        let pending_offer = s
            .offer
            .filter(|_| self.run == Run::Running && playback.as_ref() == Some(&s.camera));
        let review = self.review_camera();
        let remote = self.remote_wifi.is_some() && review.as_ref() == Some(&s.camera);
        let g = s
            .gallery
            .as_ref()
            .filter(|_| active && review.as_ref() == Some(&s.camera));
        let archive = service.archive.lock().unwrap();
        let (history, more_history) = history_page
            .map(|page| import_history(&archive.items, page, |source| self.import_camera(source)))
            .unwrap_or_default();
        let slot = self.directory.current();
        let showing_paired = slot.sync.is_some();
        let monitors = service.monitor();
        let endpoint = |id: &String, name: String, sync: bool| {
            let source = monitors.for_camera(id).map(|m| &m.view);
            ReceiverCamera {
                sync,
                current: source.and_then(|v| v.current.clone()),
                issue: source.and_then(|v| v.issue.clone()),
                last_contact_ms: source.and_then(|v| v.last_contact_ms),
                id: id.clone(),
                name,
                activity: self.activities.get(id).cloned().unwrap_or_default().view(),
            }
        };
        let cameras: Vec<_> = self
            .directory
            .entries
            .iter()
            .map(|entry| {
                let name = entry.name();
                CameraProfile {
                    id: entry.id.clone(),
                    name: self
                        .nicknames
                        .get(&entry.id)
                        .cloned()
                        .unwrap_or_else(|| name.clone()),
                    illustration: entry.body.clone(),
                    sync: entry.sync.as_ref().map(|id| endpoint(id, name, true)),
                    playback: entry
                        .playback
                        .as_ref()
                        .map(|id| endpoint(id, id.clone(), false)),
                    playback_active: entry.sync.is_none()
                        || entry.playback.as_ref() == Some(&monitors.active),
                }
            })
            .collect();
        let selected = cameras.iter().find(|c| c.id == slot.id).unwrap();
        let display_name = selected.name.clone();
        let illustration = slot.body.clone();
        let mut setup = Vec::new();
        setup.push(CameraControl {
            title: "Show Pairing QR Code".into(),
            event: Connect::Pair,
            destructive: false,
            enabled: self.can_reconfigure(),
        });
        if let Some(id) = slot.source() {
            setup.push(CameraControl {
                title: "Forget Camera".into(),
                event: Connect::Forget(id.clone()),
                destructive: true,
                enabled: self.idle(),
            });
        }
        let current = if remote || playback.as_ref() == Some(&monitors.active) {
            monitors.active.as_str()
        } else {
            slot.source().map(String::as_str).unwrap_or_default()
        };
        let monitor = monitors.for_camera(current);
        let visible = monitors.active.is_empty() || monitors.active == current;
        let mut delivery = monitor.map(|m| m.view.clone()).unwrap_or_default();
        let pc_photo = monitor.filter(|m| m.receiving_stock).and_then(|m| {
            m.view
                .current
                .as_ref()
                .filter(|p| p.status != "Waiting for Camera")
                .cloned()
                .or_else(|| m.last_stock.clone())
        });
        let activity = self
            .activities
            .get(current)
            .cloned()
            .unwrap_or_default()
            .view();
        drop(monitors);
        let status = if !visible && self.run == Run::Running {
            "Listening"
        } else {
            self.status_label()
        };
        if showing_paired {
            delivery.peer = delivery
                .peer
                .or_else(|| self.directory.current().peer.clone());
        }
        delivery.address = self.directory.current().address.clone();
        if delivery.issue.is_some() && s.phase == Phase::Failed {
            delivery.issue = None;
        }
        let (review_title, review_detail) = match (&self.run, review) {
            (Run::Idle, _) => (
                "Receiving paused".into(),
                self.issue
                    .clone()
                    .or_else(|| (!s.error.is_empty()).then(|| s.error.clone())),
            ),
            (Run::Stopping | Run::Permission, _) => (status.into(), None),
            (_, Some(_)) if self.remote_wifi.is_some() => {
                if !remote || service.remote_pending() {
                    ("Connecting to camera".into(), None)
                } else {
                    match s.phase {
                        Phase::Connecting => (
                            "Camera Remote".into(),
                            Some("Confirm the connection on the camera.".into()),
                        ),
                        Phase::Failed => ("Camera Remote".into(), Some(s.error.clone())),
                        Phase::Complete if s.saved > 0 => ("Import complete".into(), None),
                        Phase::Complete if s.empty_gallery => ("No photos on camera".into(), None),
                        Phase::Complete => ("Browsing finished".into(), None),
                        Phase::Importing => ("Importing photos".into(), None),
                        _ => ("Loading photos".into(), None),
                    }
                }
            }
            (_, Some(_)) if pending_offer.is_some() || g.is_some() => {
                ("Loading photos".into(), None)
            }
            (_, Some(_)) if visible && matches!(s.phase, Phase::Importing | Phase::Connecting) => {
                (status.into(), None)
            }
            (_, Some(name)) => (
                name,
                Some("Join the camera’s Wi-Fi network or start PC AUTO SAVE from playback.".into()),
            ),
            (_, None) if !self.stock.is_empty() => (
                "Select a camera".into(),
                Some("Join the camera’s Wi-Fi network or choose a PC AUTO SAVE camera.".into()),
            ),
            (_, None) => (
                "Connect to a camera".into(),
                Some(
                    "Start Wireless Communication on the camera and join its Wi-Fi network.".into(),
                ),
            ),
        };
        ConnectionScreen {
            book: self.launched.then(|| self.book()),
            destination: self.destination().to_owned(),
            automatic_destination: self.automatic_destination.clone(),
            custom_destination: self.custom_destination.clone(),
            bodies: self
                .search
                .as_deref()
                .map(crate::bodies::catalog)
                .unwrap_or_default(),
            can_select_camera: self.can_select(),
            activity,
            cameras,
            showing_paired,
            pc_photo,
            signals: self.signals.clone(),
            delivery,
            stock_camera: playback,
            can_reconfigure: self.can_reconfigure(),
            headline: if pending_offer.is_some() {
                "Connected"
            } else {
                match status {
                    "Idle" if self.issue.is_none() && s.error.is_empty() => "Paused",
                    "Stopping" => "Pausing",
                    "Listening" if !showing_paired && !self.stock.is_empty() => {
                        "Ready for playback import"
                    }
                    _ => status,
                }
            }
            .into(),
            setup,
            registration: if self.run == Run::Running {
                service.registrations.prompt()
            } else {
                None
            },
            display_name,
            illustration,
            status: status.into(),
            primary: primary.into(),
            action,
            enabled: self.run != Run::Stopping,
            can_setup: self.idle(),
            camera: self.camera(),
            paired: self.directory.current().sync.is_some(),
            pairing: self.pairing,
            code: self.code,
            issue: self
                .issue
                .clone()
                .or_else(|| (!s.error.is_empty()).then(|| s.error.clone()))
                .or_else(|| {
                    (self.run == Run::Running)
                        .then(|| service.listener_issue.lock().unwrap().clone())
                        .flatten()
                }),
            geo: self.geo.view(),
            progress: if active && visible { s.fraction } else { 0. },
            reviewing: pending_offer.is_some()
                || g.is_some()
                || service.remote_pending()
                || (remote && s.phase == Phase::Connecting),
            pending_offer,
            review_title,
            review_detail,
            scanning: g.and_then(|g| g.scanning),
            gallery_count: g.map_or(0, |g| g.count),
            import_count: g.map_or(0, |g| g.import_count()),
            gallery_loading: g.is_some_and(|g| g.loading),
            gallery: g
                .map(|g| {
                    g.items
                        .iter()
                        .map(|i| ImageRow {
                            key: i.id.clone(),
                            filename: i.photo.filename.clone(),
                            handle: i.handle,
                            selected: g.selected.contains_key(&i.handle),
                            saved: i.saved,
                            preview: i.preview.clone(),
                            revision: i.revision,
                            capture_date: i
                                .shooting
                                .as_ref()
                                .and_then(|s| s.captured.clone())
                                .unwrap_or_else(|| i.photo.capture_date.clone()),
                            size: i.photo.size,
                            width: i
                                .shooting
                                .as_ref()
                                .and_then(|s| s.dimensions)
                                .map_or(i.width, |d| d[0]),
                            height: i
                                .shooting
                                .as_ref()
                                .and_then(|s| s.dimensions)
                                .map_or(i.height, |d| d[1]),
                            protected: i.protected,
                            rating: i.rating(),
                            camera_rating: i.shooting.as_ref().and_then(|s| s.rating),
                            exposure: i
                                .shooting
                                .as_ref()
                                .map(|s| {
                                    s.lens
                                        .iter()
                                        .cloned()
                                        .chain(s.exposure().into_iter().map(|r| {
                                            if r.title == "ISO" {
                                                format!("ISO {}", r.value)
                                            } else {
                                                r.value
                                            }
                                        }))
                                        .collect()
                                })
                                .unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            selected: g.map_or(0, |g| g.selected.len() as u32),
            history,
            more_history,
            recovery: archive
                .interrupted
                .iter()
                .map(|r| Recovery {
                    token: r.token.clone(),
                    filename: r.item.photo.filename.clone(),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn imported(key: u32, run: (&str, f64)) -> Receipt {
        Receipt {
            item: crate::transfer::Delivery {
                id: format!("thumbnail-{key}"),
                camera: "remote:primary".into(),
                photo: fujimod_fuji_wireless::Photo {
                    filename: format!("{key}.JPG"),
                    capture_date: String::new(),
                    size: 1,
                },
            },
            run_id: run.0.to_owned(),
            run_started: run.1,
            saved: f64::from(key),
            model: Some("X70".into()),
            shooting: None,
            tagged: false,
            asset_id: Some(format!("asset-{key}")),
        }
    }

    #[test]
    fn idle_contact_projects_to_selected_camera_and_survives_receiver_end() {
        let service = Transfers::default();
        let mut c = Connection::default();
        let (_, auth) = c.update(
            Connect::Launch(Launch {
                paired: Some("sync".into()),
                camera: Some("X70".into()),
                resume: Some(true),
            }),
            &service,
        );
        c.grant(auth.unwrap().attempt, true);
        {
            let mut monitor = service.monitor();
            monitor.activate("sync");
            monitor.begin_probe(1, 1000, Some(10));
            monitor.report = true;
        }
        c.update(Connect::Refresh, &service);
        let v = c.view(&service, None);
        assert!(v.activity.notify && v.activity.publish);
        assert_eq!(v.activity.last_contact_ms, Some(1000));
        {
            let mut monitor = service.monitor();
            monitor.activate("other");
            monitor.begin_probe(2, 2000, Some(20));
        }
        c.update(Connect::Refresh, &service);
        let v = c.view(&service, None);
        assert_eq!(v.activity.expect_at_ms, Some(11_000));
        assert_eq!(v.activity.alert_at_ms, Some(71_000));
        assert_eq!(
            v.cameras[0].sync.as_ref().unwrap().activity.expect_at_ms,
            Some(11_000)
        );
        assert_eq!(c.activities["other"].view().expect_at_ms, Some(22_000));
        c.update(Connect::Ended, &service);
        let v = c.view(&service, None);
        assert_eq!(v.activity.last_contact_ms, Some(1000));
        assert_eq!(v.activity.expect_at_ms, Some(11_000));
        assert_eq!(v.activity.alert_at_ms, Some(71_000));
    }

    #[test]
    fn history_groups_interleaved_receipts_by_action_and_orders_by_start() {
        let a = ("first", 1_800_000_000.25);
        let b = ("second", 1_800_000_000.5);
        let items = [imported(2, a), imported(3, b), imported(4, a)];
        let (runs, more) = import_history(&items, 0, |_| None);
        assert!(!more);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].id, "second");
        assert_eq!(runs[0].started, 1_800_000_000.5);
        assert_eq!(runs[0].camera, "X70");
        assert_eq!(runs[0].total, 1);
        assert_eq!(runs[1].id, "first");
        assert_eq!(runs[1].total, 2);
        assert_eq!(runs[1].rows[0].key, "thumbnail-4");
        assert_eq!(runs[1].rows[0].asset.as_deref(), Some("asset-4"));
        assert_eq!(runs[1].rows[1].key, "thumbnail-2");
    }

    #[test]
    fn history_pages_never_split_a_run_even_if_it_exceeds_the_page_budget() {
        let mut items = Vec::new();
        items.extend((1..=60).map(|i| imported(i, ("large", 1.))));
        items.extend((61..=90).map(|i| imported(i, ("middle", 2.))));
        items.extend((91..=120).map(|i| imported(i, ("latest", 3.))));
        for (page, id, count, expected_more) in [
            (0, "latest", 30, true),
            (1, "middle", 30, true),
            (2, "large", 60, false),
        ] {
            let (runs, more) = import_history(&items, page, |_| None);
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].id, id);
            assert_eq!(runs[0].rows.len(), count);
            assert_eq!(more, expected_more);
        }
        let (runs, more) = import_history(&items, usize::MAX, |_| None);
        assert!(runs.is_empty() && !more);
    }

    #[test]
    fn destination_fits_discovery_and_ptp() {
        for (input, expected) in [
            ("Office.2_5", "Office.2_5"),
            ("  Sam’s   iPhone 📷 ", "Sams-iPhone"),
            (
                "abcdefghijklmnopqrstuvwxyz1234",
                "abcdefghijklmnopqrstuvwxyz",
            ),
            ("1234567890123456789012345 X", "1234567890123456789012345"),
        ] {
            assert_eq!(importer_name(input).as_deref(), Some(expected));
            assert!(Listener::valid_name(expected));
        }
        for invalid in ["", "   ", "*", "📷"] {
            assert_eq!(importer_name(invalid), None);
        }
    }

    #[test]
    fn destination_follows_hotspot_unless_overridden_and_restarts_only_when_idle() {
        let service = Transfers::default();
        let mut c = Connection::default();
        let defaults = |hotspot: &str| Connect::DestinationDefaults {
            fallback: "iPhone-ABC123".into(),
            hotspot: hotspot.into(),
        };
        c.update(defaults(""), &service);
        assert_eq!(c.destination(), "iPhone-ABC123");
        c.update(defaults("Studio WiFi"), &service);
        assert_eq!(c.destination(), "Studio-WiFi");
        let edit = Connect::EditDestination(Some("Photo Desk".into()));
        c.update(edit.clone(), &service);
        c.update(
            Connect::Launch(Launch {
                paired: None,
                camera: Some("X70".into()),
                resume: Some(false),
            }),
            &service,
        );
        c.update(Connect::Pair, &service);
        c.update(defaults("New WiFi"), &service);
        c.update(Connect::CancelPairing, &service);
        assert_eq!(c.destination(), "Photo-Desk");
        let (_, grant) = c.update(Connect::Start, &service);
        c.grant(grant.unwrap().attempt, true);
        c.status.phase = Phase::Importing;
        let reset = Connect::EditDestination(None);
        assert!(matches!(
            c.update(reset.clone(), &service).0.as_slice(),
            [Device::BeginTransfer(_)]
        ));
        assert_eq!(c.destination(), "Photo-Desk");
        c.status.phase = Phase::Listening;
        assert!(matches!(
            c.update(edit, &service).0.as_slice(),
            [Device::EndTransfer(_)]
        ));
        assert!(matches!(
            c.update(reset, &service).0.as_slice(),
            [Device::Stop]
        ));
        assert_eq!(c.view(&service, None).destination, "New-WiFi");
        assert!(c.update(Connect::Ended, &service).1.is_some());
    }

    fn move_to(kind: PairingKind, from: &str, to: &str, create: bool) -> Connect {
        Connect::MovePairing {
            kind,
            from: from.into(),
            to: to.into(),
            create,
        }
    }

    #[test]
    fn move_keeps_remote_receipt_ids_and_sync_account_across_relaunch() {
        let service = Transfers::default();
        let launch = Connect::Launch(Launch {
            paired: Some("key".into()),
            camera: Some(PLAYBACK.into()),
            resume: Some(false),
        });
        let mut c = Connection::default();
        c.update(launch.clone(), &service);
        c.update(
            Connect::RemoteContact {
                id: "key".into(),
                name: "X70".into(),
                contact: 42.,
            },
            &service,
        );
        c.update(Connect::RestorePeer("172.20.10.4".into()), &service);
        c.update(Connect::EditAddress("192.168.0.2".into()), &service);
        c.update(move_to(PairingKind::Sync, "key", "second", true), &service);
        assert_eq!(c.target().as_deref(), Some("172.20.10.4"));
        assert_eq!(c.review_sources(), ["remote:second", "key"]);
        assert_eq!(c.directory.current().name(), "Camera");
        assert_eq!(c.slots[1].sync, "key");
        assert_eq!(c.slots[0].sync, "second");
        c.update(Connect::InspectCamera("key".into()), &service);
        assert_eq!(c.target().as_deref(), Some("192.168.0.2"));
        assert_eq!(c.review_sources(), ["remote:key", PLAYBACK]);
        c.update(
            move_to(PairingKind::Remote, "key", "second", false),
            &service,
        );
        assert!(c.book().valid());
        let mut next = Connection::default();
        next.update(Connect::RestoreDirectory(c.book()), &service);
        next.update(launch, &service);
        assert_eq!(next.review_sources(), ["remote:key", "key"]);
        assert_eq!(next.slots[1].contact, 42.);
        assert_eq!(next.slots[1].remote_name.as_deref(), Some("X70"));
        assert!(next.slots[0].remote_name.is_none());
        next.update(Connect::InspectCamera("key".into()), &service);
        assert_eq!(next.review_sources(), ["remote:second", PLAYBACK]);
        next.update(
            move_to(PairingKind::Playback, "key", "second", false),
            &service,
        );
        assert_eq!(next.target().as_deref(), Some("192.168.0.2"));
        assert_eq!(next.review_sources(), ["remote:key", PLAYBACK, "key"]);
        assert!(service.registrations.accepts(PLAYBACK, true));
        next.update(Connect::ForgetRemote("second".into()), &service);
        assert!(next.slots[1].remote_name.is_none());
        assert_eq!(next.directory.current().sync.as_deref(), Some("key"));
        assert_eq!(next.playback().as_deref(), Some(PLAYBACK));
    }

    #[test]
    fn move_refuses_busy_or_occupied_destinations_and_restarts_idle_listener() {
        let service = Transfers::default();
        let mut c = Connection::default();
        c.update(
            Connect::RestoreCameras(vec!["A".into(), "B".into()]),
            &service,
        );
        let (_, grant) = c.update(
            Connect::Launch(Launch {
                paired: None,
                camera: None,
                resume: Some(true),
            }),
            &service,
        );
        c.grant(grant.unwrap().attempt, true);
        c.status.phase = Phase::Importing;
        let new = move_to(PairingKind::Playback, "A", "third", true);
        c.update(new.clone(), &service);
        assert_eq!(c.directory.entries.len(), 2);
        c.status.phase = Phase::Listening;
        c.update(move_to(PairingKind::Playback, "A", "B", false), &service);
        assert_eq!(c.playback().as_deref(), Some("A"));
        assert_eq!(c.directory.entries[1].playback.as_deref(), Some("B"));
        c.directory.current_mut().sync = Some("account".into());
        assert!(matches!(
            c.update(new, &service).0.as_slice(),
            [Device::Stop]
        ));
        assert_eq!(c.camera().as_deref(), Some("third"));
        assert_eq!(c.playback().as_deref(), Some("A"));
        assert!(c.directory.current().sync.is_none());
        assert!(c.update(Connect::Ended, &service).1.is_some());
    }

    #[test]
    fn selected_profile_owns_each_pairing_even_with_identical_bodies() {
        let service = Transfers::default();
        let mut c = Connection::default();
        let launch = || {
            Connect::Launch(Launch {
                paired: None,
                camera: None,
                resume: Some(false),
            })
        };
        c.update(launch(), &service);
        let empty = c.view(&service, None);
        assert_eq!(empty.cameras.len(), 1);
        assert_eq!(empty.display_name, "Camera");
        assert!(empty.illustration.is_none());
        for id in ["primary", "second"] {
            if id != "primary" {
                c.update(Connect::AddCamera(id.into()), &service);
            }
            c.update(Connect::ChooseBody(Some("X70".into())), &service);
            c.update(Connect::Pair, &service);
            c.update(Connect::Code(0), &service);
            let (_, grant) = c.update(Connect::Paired(format!("key-{id}")), &service);
            c.grant(grant.unwrap().attempt, true);
            service.observe(crate::Event::Registered(format!("studio-{id}")));
            c.update(Connect::Refresh, &service);
            c.update(Connect::Ended, &service);
        }
        let mut next = Connection::default();
        next.update(Connect::RestoreDirectory(c.book()), &service);
        next.update(launch(), &service);
        assert_eq!(next.camera().as_deref(), Some("second"));
        let view = next.view(&service, None);
        assert_eq!(view.cameras.len(), 2);
        for cam in &view.cameras {
            assert_eq!(cam.name, "X70");
            assert_eq!(cam.sync.as_ref().unwrap().id, format!("key-{}", cam.id));
            assert_eq!(
                cam.playback.as_ref().unwrap().id,
                format!("studio-{}", cam.id)
            );
        }
        next.update(Connect::InspectCamera("primary".into()), &service);
        assert_eq!(next.playback().as_deref(), Some("studio-primary"));
    }

    #[test]
    fn one_worker_receives_both_protocols_and_keeps_separate_identities() {
        let service = Transfers::default();
        let mut c = Connection::default();
        c.update(Connect::RestoreAddress("192.168.1.7".into()), &service);
        let (_, auth) = c.update(
            Connect::Launch(Launch {
                paired: Some("key-id".into()),
                camera: Some("X70".into()),
                resume: Some(true),
            }),
            &service,
        );
        let tasks = c.grant(auth.unwrap().attempt, true);
        assert!(
            matches!(&tasks[..], [Device::Resume(true),Device::Receive(r)] if r.paired &&
            r.camera.as_deref()==Some("X70") && r.address.as_deref()==Some("192.168.1.7"))
        );
        assert_eq!(c.camera().as_deref(), Some("key-id"));
        c.update(Connect::EditAddress("ignored".into()), &service);
        assert_eq!(c.target().as_deref(), Some("192.168.1.7"));
        service.monitor().authenticated([192, 168, 1, 4].into());
        let (tasks, _) = c.update(Connect::Refresh, &service);
        assert!(matches!(&tasks[..],[Device::RememberPeer(ip)] if ip=="192.168.1.4"));
        c.update(Connect::Ended, &service);
        c.update(Connect::EditAddress(String::new()), &service);
        assert_eq!(c.target().as_deref(), Some("192.168.1.4"));
        c.update(Connect::Forgotten, &service);
        assert_eq!(c.camera().as_deref(), Some("key-id"));
        assert!(c.target().is_none());
    }
    const PLAYBACK: &str = "FUJIFILM-X70-1C93";

    #[test]
    fn nickname_never_changes_illustration_or_transport_names() {
        let service = Transfers::default();
        let mut c = Connection::default();
        c.update(
            Connect::Launch(Launch {
                paired: Some("sync".into()),
                camera: Some(PLAYBACK.into()),
                resume: Some(false),
            }),
            &service,
        );
        let rename = |name: &str| Connect::RenameCamera {
            id: "sync".into(),
            name: name.into(),
        };
        c.update(rename("  Dinner camera  "), &service);
        let v = c.view(&service, None);
        assert_eq!(v.display_name, "Dinner camera");
        assert_eq!(v.illustration.as_deref(), Some("X70"));
        assert_eq!(v.cameras[0].playback.as_ref().unwrap().name, PLAYBACK);
        assert_eq!(v.cameras[0].sync.as_ref().unwrap().id, "sync");
        c.update(rename(" "), &service);
        assert_eq!(c.view(&service, None).display_name, "X70");
    }

    #[test]
    fn one_camera_keeps_both_transports_and_opens_its_playback_gallery() {
        let service = Transfers::default();
        let mut c = Connection::default();
        let (_, grant) = c.update(
            Connect::Launch(Launch {
                paired: Some("sync".into()),
                camera: Some(PLAYBACK.into()),
                resume: Some(true),
            }),
            &service,
        );
        c.grant(grant.unwrap().attempt, true);
        assert_eq!(c.review_camera().as_deref(), Some(PLAYBACK));
        service.monitor().activate(PLAYBACK);
        service.monitor().receiving_stock = true;
        service.observe(crate::Event::Connecting(PLAYBACK.into()));
        service.observe(crate::Event::Browse(crate::browse::Event::Open(1)));
        c.update(Connect::Refresh, &service);
        let view = c.view(&service, None);
        assert!(view.reviewing);
        assert_eq!(view.cameras.len(), 1);
        let profile = &view.cameras[0];
        assert_eq!(profile.name, "X70");
        assert_eq!(profile.sync.as_ref().unwrap().id, "sync");
        assert_eq!(profile.playback.as_ref().unwrap().id, PLAYBACK);
        assert!(profile.playback_active);
        assert_eq!(view.status, "Choosing photos");
        c.update(Connect::Ended, &service);
        c.update(Connect::Forgotten, &service);
        assert_eq!(c.camera().as_deref(), Some("sync"));
        assert_eq!(service.registrations.known(), [PLAYBACK]);
    }

    #[test]
    fn ambiguous_names_stay_separate_and_do_not_change_trust() {
        let service = Transfers::default();
        let mut c = Connection::default();
        let names = vec![
            PLAYBACK.to_string(),
            "FUJIFILM-X70-ABCD".into(),
            "Studio".into(),
        ];
        c.update(Connect::RestoreCameras(names.clone()), &service);
        c.update(
            Connect::Launch(Launch {
                paired: Some("sync".into()),
                camera: None,
                resume: Some(false),
            }),
            &service,
        );
        assert_eq!(c.view(&service, None).cameras.len(), 4);
        assert_eq!(c.playback(), None);
        assert_eq!(service.registrations.known(), names);
        c.update(Connect::InspectCamera(PLAYBACK.into()), &service);
        assert_eq!(c.playback().as_deref(), Some(PLAYBACK));
        assert!(!c.view(&service, None).showing_paired);
        c.update(Connect::InspectCamera("Studio".into()), &service);
        c.update(Connect::Forget("Studio".into()), &service);
        assert_eq!(c.view(&service, None).cameras.len(), 4);
        assert!(c.playback().is_none());
        assert_eq!(c.directory.entries[0].sync.as_deref(), Some("sync"));
    }

    #[test]
    fn reopening_the_qr_preserves_both_connections() {
        let service = Transfers::default();
        let mut c = Connection::default();
        c.update(
            Connect::Launch(Launch {
                paired: Some("sync".into()),
                camera: Some("X70".into()),
                resume: Some(false),
            }),
            &service,
        );
        c.update(Connect::Pair, &service);
        c.update(Connect::Code(0), &service);
        let (tasks, auth) = c.update(Connect::SavePairing, &service);
        assert!(matches!(tasks.as_slice(), [Device::Clear]));
        assert!(auth.is_none());
        let view = c.view(&service, None);
        assert!(!view.pairing);
        assert_eq!(view.stock_camera.as_deref(), Some("X70"));
        assert!(view.cameras[0].sync.is_some());
        assert!(view.cameras[0].playback.is_some());
        assert_eq!(view.camera.as_deref(), Some("sync"));
    }

    #[test]
    fn forget_targets_only_the_confirmed_section_while_listening() {
        let service = Transfers::default();
        let mut c = Connection::default();
        let (_, auth) = c.update(
            Connect::Launch(Launch {
                paired: Some("sync".into()),
                camera: Some("A".into()),
                resume: None,
            }),
            &service,
        );
        c.grant(auth.unwrap().attempt, true);
        service.observe(crate::Event::Listen);
        c.update(Connect::Refresh, &service);
        assert!(matches!(
            c.update(Connect::Forget("A".into()), &service).0.as_slice(),
            [Device::Stop]
        ));
        let (tasks, auth) = c.update(Connect::Ended, &service);
        assert!(auth.is_some());
        assert!(matches!(tasks.as_slice(), [Device::Remember(names)] if names.is_empty()));
        assert_eq!(c.camera().as_deref(), Some("sync"));
    }

    #[test]
    fn first_launch_and_paired_launch_register_without_restarting() {
        for paired in [None, Some("key".to_string())] {
            let service = Transfers::default();
            let mut c = Connection::default();
            let (_, a) = c.update(
                Connect::Launch(Launch {
                    camera: None,
                    paired: paired.clone(),
                    resume: Some(true),
                }),
                &service,
            );
            assert!(
                matches!(&c.grant(a.unwrap().attempt,true)[1],Device::Receive(r) if r.paired == paired.is_some() && r.camera.is_none())
            );
            service.observe(crate::Event::Listen);
            c.update(Connect::Refresh, &service);
            service.observe(crate::Event::Registered("X70".into()));
            // A fast camera can start importing before the UI refresh.
            service.observe(crate::Event::Connecting("X70".into()));
            let (tasks, a) = c.update(Connect::Refresh, &service);
            assert!(
                matches!(&tasks[..],[Device::Remember(names), Device::BeginTransfer(_)] if names==&["X70"])
            );
            assert!(a.is_none());
            assert!(c.update(Connect::Refresh, &service).0.is_empty());
            assert_eq!(c.stock, ["X70"]);
            assert_eq!(c.directory.current().sync, paired);
            assert!(c.run == Run::Running);
        }
    }

    #[test]
    fn selecting_and_forgetting_one_camera_never_redirects_a_transfer() {
        let service = Transfers::default();
        let mut c = Connection::default();
        c.update(
            Connect::RestoreCameras(vec!["A".into(), "B".into(), "A".into()]),
            &service,
        );
        let (_, auth) = c.update(
            Connect::Launch(Launch {
                paired: None,
                camera: None,
                resume: Some(true),
            }),
            &service,
        );
        c.grant(auth.unwrap().attempt, true);
        assert_eq!(service.registrations.known(), ["A", "B"]);
        for (name, depth) in [("A", 2), ("B", 5)] {
            let mut m = service.monitor();
            m.activate(name);
            m.offer(1000, depth, std::time::Instant::now());
            drop(m);
            c.update(Connect::Refresh, &service);
        }
        let first = c.view(&service, None);
        assert_eq!(first.delivery.current.unwrap().depth, 2);
        assert_eq!(
            first
                .cameras
                .iter()
                .map(|cam| cam.playback.as_ref().unwrap().activity.depth)
                .collect::<Vec<_>>(),
            [2, 5]
        );
        assert!(
            c.update(Connect::InspectCamera("B".into()), &service)
                .0
                .is_empty()
        );
        assert_eq!(c.view(&service, None).delivery.current.unwrap().depth, 5);
        assert!(c.update(Connect::Forget("B".into()), &service).0.is_empty());
        c.update(Connect::Ended, &service);
        let tasks = c.update(Connect::Forget("B".into()), &service).0;
        assert!(matches!(&tasks[..], [Device::Remember(names)] if names == &["A"]));
        assert_eq!(service.registrations.known(), ["A"]);
        assert_eq!(c.camera().as_deref(), Some("B"));
        assert_eq!(c.playback(), None);
    }

    #[test]
    fn default_listening_survives_a_pairing_detour_without_overriding_pause() {
        for end_first in [true, false] {
            let service = Transfers::default();
            let mut c = Connection::default();
            let (_, access) = c.update(
                Connect::Launch(Launch {
                    camera: None,
                    paired: None,
                    resume: None,
                }),
                &service,
            );
            c.grant(access.unwrap().attempt, true);
            service.observe(crate::Event::Listen);
            c.update(Connect::Refresh, &service);
            assert_eq!(c.view(&service, None).primary, "Pause");
            assert!(matches!(
                &c.update(Connect::Pair, &service).0[..],
                [Device::Stop]
            ));
            let (first, second) = if end_first {
                (Connect::Ended, Connect::CancelPairing)
            } else {
                (Connect::CancelPairing, Connect::Ended)
            };
            assert!(c.update(first, &service).1.is_none());
            assert!(c.update(second, &service).1.is_some());
            c.update(Connect::Stop, &service);
            assert_eq!(c.view(&service, None).primary, "Resume");
            c.update(Connect::Pair, &service);
            assert!(c.update(Connect::CancelPairing, &service).1.is_none());
        }
    }
}
