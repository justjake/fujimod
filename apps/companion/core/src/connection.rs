//! Decisions about receiving, independent of worker and OS lifetimes.
use crate::{Phase, Transfers, View, browse::GalleryAction};
use crux_core::capability::Operation;
use facet::Facet;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Launch {
    pub camera: Option<String>,
    pub paired: Option<String>,
    pub resume: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct Fix {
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
    Register,
    Pair,
    ShowCode,
    SavePairing,
    CancelPairing,
    Forget,
    Code(i32),
    Paired(String),
    Forgotten,
    Refresh,
    Ended,
    Failure(String),
    LocationPermission(bool),
    Geotag,
    Sample(Fix),
    Browse(GalleryAction),
    Retry(String),
    Check,
    Expired(u64),
    RestorePeer(String),
    EditAddress(String),
    RestoreAddress(String),
    Route(bool),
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
    Remember(String),
    Resume(bool),
    Code,
    SaveKey,
    Forget,
    Clear,
    RequestLocation,
    Track(bool),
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
    preview: bool,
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
pub struct ConnectionScreen {
    pub stock_camera: Option<String>,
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
    registration: Option<CameraControl>,
    pub(crate) status: String,
    pub(crate) issue: Option<String>,
    pub(crate) tracking: bool,
    pub(crate) choose: bool,
    pub(crate) can_choose: bool,
    pub(crate) gallery: Vec<ImageRow>,
    pub(crate) selected: u32,
    pub(crate) previous: bool,
    pub(crate) next: bool,
    pub(crate) history: Vec<ImportRow>,
    pub(crate) more_history: bool,
    pub(crate) recovery: Vec<Recovery>,
}
#[derive(Default)]
pub struct Connection {
    run: Run,
    attempt: u64,
    background: Option<u64>,
    generation: u64,
    paired: Option<String>,
    stock: Option<String>,
    pending_registration: bool,
    registering: bool,
    receiving_stock: bool,
    activity: crate::activity::Activity,
    pub(crate) signals: Vec<crate::delivery::Diagnostic>,
    pairing: bool,
    code: bool,
    location: bool,
    tracking: bool,
    issue: Option<String>,
    status: View,
    launched: bool,
    peer: Option<String>,
    address: String,
}
impl Connection {
    fn status_label(&self) -> &'static str {
        match self.run {
            Run::Stopping => "Stopping",
            Run::Permission => "Waiting for Photos access",
            Run::Idle => "Idle",
            Run::Running => match self.status.phase {
                Phase::Listening => "Listening",
                Phase::Registering => "Registering",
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
        if self.paired.is_some() && !self.registering && !self.receiving_stock {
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
    pub fn camera(&self) -> Option<String> {
        self.paired.clone().or_else(|| self.stock.clone())
    }
    fn target(&self) -> Option<String> {
        if self.address.trim().is_empty() {
            self.peer.clone()
        } else {
            Some(self.address.trim().into())
        }
    }
    fn idle(&self) -> bool {
        self.run == Run::Idle && !self.pairing
    }
    fn can_register(&self) -> bool {
        self.idle()
            || (self.run == Run::Running
                && !self.registering
                && matches!(self.status.phase, Phase::Listening | Phase::Complete)
                && !self.status.choose)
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
        self.registering = false;
        vec![
            Device::Resume(true),
            Device::Receive(Receive {
                address: self.target(),
                camera: self.stock.clone(),
                paired: self.paired.is_some(),
            }),
        ]
    }
    pub fn update(&mut self, event: Connect, service: &Transfers) -> (Vec<Device>, Option<Access>) {
        use Connect::*;
        let mut tasks = vec![];
        self.signals.clear();
        match event {
            Route(wifi) => self.activity.route(wifi),
            Launch(l) if !self.launched => {
                self.launched = true;
                self.stock = l.camera.filter(|v| !v.trim().is_empty());
                self.paired = l.paired;
                tasks.push(Device::Restore(None));
                if l.resume && self.camera().is_some() {
                    let (more, auth) = self.update(Start, service);
                    tasks.extend(more);
                    return (tasks, auth);
                }
            }
            RestorePeer(value) if self.peer.is_none() => {
                if let Ok(ip) = value.parse::<std::net::Ipv4Addr>() {
                    self.peer = Some(ip.to_string());
                }
            }
            RestoreAddress(value) if !self.launched => {
                self.address = value.chars().take(64).collect();
            }
            EditAddress(value) if self.idle() => {
                self.address = value.chars().take(64).collect();
                tasks.push(Device::RememberAddress(self.address.clone()));
            }
            Start if self.idle() && self.camera().is_some() => {
                {
                    let mut monitor = service.monitor();
                    monitor.last_stock = None;
                    monitor.receiving_stock = false;
                }
                self.activity.reset();
                self.issue = None;
                service.monitor().view.issue = None;
                self.attempt += 1;
                self.run = Run::Permission;
                self.registering = false;
                self.receiving_stock = false;
                return (
                    tasks,
                    Some(Access {
                        attempt: self.attempt,
                    }),
                );
            }
            Register if self.can_register() && self.run == Run::Running => {
                self.pending_registration = true;
                self.run = Run::Stopping;
                tasks.push(Device::Stop);
            }
            Register if self.idle() => {
                {
                    let mut monitor = service.monitor();
                    monitor.last_stock = None;
                    monitor.receiving_stock = false;
                }
                self.issue = None;
                service.monitor().view.issue = None;
                self.run = Run::Running;
                self.registering = true;
                tasks.push(Device::Receive(Receive {
                    address: self.target(),
                    camera: None,
                    paired: false,
                }));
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
            Pair if self.idle() && self.paired.is_none() => {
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
            SavePairing if self.code => tasks.push(Device::SaveKey),
            Paired(id) if self.code => {
                self.paired = Some(id);
                self.pairing = false;
                self.code = false;
                let (mut more, auth) = self.update(Start, service);
                tasks.push(Device::Clear);
                tasks.append(&mut more);
                return (tasks, auth);
            }
            CancelPairing => {
                self.pairing = false;
                self.code = false;
                self.issue = None;
                tasks.push(Device::Clear)
            }
            Forget if self.idle() && self.paired.is_some() => tasks.push(Device::Forget),
            Forgotten => {
                *service.monitor() = Default::default();
                self.peer = None;
                self.address.clear();
                tasks.push(Device::RememberAddress(String::new()));
                tasks.push(Device::RememberPeer(String::new()));
                self.paired = None;
                tasks.push(Device::Resume(false))
            }
            Failure(s) => self.issue = Some(s),
            Refresh | Ended => {
                self.status = service.receiver();
                let mut monitor = service.monitor();
                self.receiving_stock = monitor.receiving_stock;
                self.signals = std::mem::take(&mut monitor.signals);
                let hello = std::mem::take(&mut monitor.report);
                if matches!(event, Ended) {
                    self.activity.reset();
                } else if self.paired.is_some() && self.run == Run::Running {
                    let now = crate::delivery::timestamp() as i64;
                    if hello && monitor.view.current.is_none() && !self.activity.view().announced {
                        self.activity.hello(now);
                    } else {
                        self.activity.render(&monitor.view, now);
                    }
                }
                if let Some(ip) = &monitor.view.peer
                    && self.peer.as_ref() != Some(ip)
                {
                    self.peer = Some(ip.clone());
                    tasks.push(Device::RememberPeer(ip.clone()));
                }
                if matches!(event, Ended) {
                    monitor.stop();
                }
                drop(monitor);
                if self.registering
                    && self.status.phase == Phase::Registered
                    && self.run == Run::Running
                {
                    self.stock = Some(self.status.camera.clone());
                    tasks.push(Device::Remember(self.status.camera.clone()));
                }
                if matches!(event, Ended) {
                    if std::mem::take(&mut self.pending_registration) {
                        self.run = Run::Idle;
                        let (more, access) = self.update(Register, service);
                        tasks.extend(more);
                        return (tasks, access);
                    }
                    let registered = self.registering
                        && self.status.phase == Phase::Registered
                        && self.run == Run::Running;
                    self.run = Run::Idle;
                    if registered {
                        let (mut more, auth) = self.update(Start, service);
                        tasks.append(&mut more);
                        return (tasks, auth);
                    }
                }
            }
            Expired(id) if self.background == Some(id) => {
                self.issue = Some("Background time expired".into());
                self.run = Run::Stopping;
                tasks.push(Device::Stop);
            }
            Geotag => {
                self.location = !self.location;
                if self.location {
                    tasks.push(Device::RequestLocation)
                } else {
                    self.tracking = false;
                    service.track.lock().unwrap().clear();
                    tasks.push(Device::Track(false))
                }
            }
            LocationPermission(granted) if self.location => {
                self.location = granted;
                self.tracking = granted;
                if !granted {
                    self.issue = Some("Location access denied".into());
                    service.track.lock().unwrap().clear()
                }
                tasks.push(Device::Track(granted))
            }
            Sample(f) if self.tracking => service.record(f),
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
    pub fn view(&self, service: &Transfers, history_page: Option<usize>) -> ConnectionScreen {
        let s = &self.status;
        let active = self.run != Run::Idle;
        let (primary, action) = if active {
            ("Stop", Connect::Stop)
        } else if self.camera().is_some() {
            ("Start Receiving", Connect::Start)
        } else {
            ("Register Camera", Connect::Register)
        };
        let g = s.gallery.as_ref().filter(|_| active);
        let mut history = vec![];
        let archive = service.archive.lock().unwrap();
        if let Some(page) = history_page {
            for r in archive.items.iter().rev().skip(page * 48).take(48) {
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
                history.push(ImportRow {
                    key: r.item.id.clone(),
                    filename: r.item.photo.filename.clone(),
                    camera: if r.item.camera.len() == 32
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
                })
            }
        }
        let status = self.status_label();
        let camera = self.camera();
        let model = archive
            .items
            .iter()
            .rev()
            .filter(|r| Some(&r.item.camera) == camera.as_ref())
            .find_map(|r| r.model.clone());
        let display_name = model.unwrap_or_else(|| {
            if self.paired.is_some() {
                "Fujimod".into()
            } else {
                self.stock.clone().unwrap_or_else(|| "Add a camera".into())
            }
        });
        let has_pairing = self.paired.is_some();
        let display_name = if has_pairing && (camera.is_none() || display_name == "Fujimod") {
            "X70".into()
        } else {
            display_name
        };
        let normalized: String = display_name
            .to_ascii_uppercase()
            .replace(".PNG", "")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let illustration = match normalized.as_str() {
            "X70" | "FUJIFILMX70" => Some("X70".into()),
            "X100T" | "FUJIFILMX100T" => Some("X100T".into()),
            _ => None,
        };
        let mut setup = Vec::new();
        if self.paired.is_none() {
            setup.push(CameraControl {
                title: "Pair with QR Code".into(),
                event: Connect::Pair,
                destructive: false,
                enabled: self.idle(),
            });
        }
        let registration = self.camera().is_some().then(|| CameraControl {
            title: if self.stock.is_some() {
                "Register Another Camera"
            } else {
                "Register Camera"
            }
            .into(),
            event: Connect::Register,
            destructive: false,
            enabled: self.can_register(),
        });
        if self.paired.is_some() {
            setup.push(CameraControl {
                title: "Forget Camera".into(),
                event: Connect::Forget,
                destructive: true,
                enabled: self.idle(),
            });
        }
        let monitor = service.monitor();
        let mut delivery = monitor.view.clone();
        let pc_photo = if self.receiving_stock {
            delivery
                .current
                .as_ref()
                .filter(|p| p.status != "Waiting for Camera")
                .cloned()
                .or_else(|| monitor.last_stock.clone())
        } else {
            None
        };
        drop(monitor);
        delivery.peer = delivery.peer.or_else(|| self.peer.clone());
        delivery.address = self.address.clone();
        if delivery.issue.is_some() && s.phase == Phase::Failed {
            delivery.issue = None;
        }
        ConnectionScreen {
            activity: self.activity.view(),
            pc_photo,
            signals: self.signals.clone(),
            delivery,
            stock_camera: self.stock.clone(),
            headline: match status {
                "Registering" => "Waiting for camera registration",
                "Listening" if self.paired.is_none() => "Ready for playback import",
                "Idle" if self.paired.is_none() && self.status.phase == Phase::Complete => {
                    "Last transfer"
                }
                _ => status,
            }
            .into(),
            setup,
            registration,
            display_name,
            illustration,
            status: status.into(),
            primary: primary.into(),
            action,
            enabled: self.run != Run::Stopping,
            can_setup: self.idle(),
            camera: self.camera(),
            paired: self.paired.is_some(),
            pairing: self.pairing,
            code: self.code,
            issue: self
                .issue
                .clone()
                .or_else(|| (!s.error.is_empty()).then(|| s.error.clone())),
            tracking: self.location,
            progress: if active { s.fraction } else { 0. },
            choose: s.choose,
            can_choose: self.run == Run::Running
                && self.stock.is_some()
                && matches!(s.phase, Phase::Listening | Phase::Complete),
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
                            preview: i.preview,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            selected: g.map_or(0, |g| g.selected.len() as u32),
            previous: g.is_some_and(|g| g.page > 0),
            next: g.is_some_and(|g| g.page + 1 < g.pages),
            history,
            more_history: history_page.is_some_and(|p| archive.items.len() > (p + 1) * 48),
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
    #[test]
    fn one_worker_receives_both_protocols_and_keeps_separate_identities() {
        let service = Transfers::default();
        let mut c = Connection::default();
        c.update(Connect::RestoreAddress("192.168.1.7".into()), &service);
        let (_, auth) = c.update(
            Connect::Launch(Launch {
                paired: Some("key-id".into()),
                camera: Some("X70".into()),
                resume: true,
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
        assert_eq!(c.camera().as_deref(), Some("X70"));
        assert!(c.target().is_none());
    }
    #[test]
    fn registration_while_listening_resumes_both_after_one_stop() {
        let service = Transfers::default();
        let mut c = Connection::default();
        let (_, a) = c.update(
            Connect::Launch(Launch {
                camera: None,
                paired: Some("key".into()),
                resume: true,
            }),
            &service,
        );
        assert!(
            matches!(&c.grant(a.unwrap().attempt,true)[1],Device::Receive(r) if r.paired && r.camera.is_none())
        );
        service.observe(crate::Event::Listen(false));
        c.update(Connect::Refresh, &service);
        assert!(matches!(
            &c.update(Connect::Register, &service).0[..],
            [Device::Stop]
        ));
        assert!(c.update(Connect::Register, &service).0.is_empty());
        assert!(
            matches!(&c.update(Connect::Ended,&service).0[..],[Device::Receive(r)] if !r.paired && r.camera.is_none())
        );
        service.observe(crate::Event::Registered("X70".into()));
        let (tasks, a) = c.update(Connect::Ended, &service);
        assert!(matches!(&tasks[..],[Device::Remember(name)] if name=="X70"));
        assert!(
            matches!(&c.grant(a.unwrap().attempt,true)[1], Device::Receive(r) if r.paired && r.camera.as_deref()==Some("X70"))
        );
        c.status.phase = Phase::Importing;
        assert!(!c.can_register());
    }
}
