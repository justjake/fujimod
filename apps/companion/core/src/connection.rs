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
    SelectStock(bool),
    RestorePeer(String),
    EditAddress(String),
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
}
#[derive(Serialize, Facet)]
pub struct ConnectionScreen {
    delivery: crate::delivery::DeliveryScreen,
    can_select_stock: bool,
    stock_selected: bool,
    camera: Option<String>,
    paired: bool,
    pairing: bool,
    code: bool,
    progress: f64,
    primary: String,
    action: Connect,
    enabled: bool,
    can_setup: bool,
    display_name: String,
    illustration: Option<String>,
    setup: Vec<CameraControl>,
    status: String,
    issue: Option<String>,
    tracking: bool,
    choose: bool,
    can_choose: bool,
    gallery: Vec<ImageRow>,
    selected: u32,
    previous: bool,
    next: bool,
    history: Vec<ImportRow>,
    more_history: bool,
    recovery: Vec<Recovery>,
}
#[derive(Default)]
pub struct Connection {
    run: Run,
    attempt: u64,
    background: Option<u64>,
    generation: u64,
    paired: Option<String>,
    stock: Option<String>,
    suspended: Option<String>,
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
    pub fn camera(&self) -> Option<String> {
        self.paired.clone().or_else(|| self.stock.clone())
    }
    fn target(&self) -> Option<String> {
        if self.paired.is_some() {
            None
        } else if self.address.trim().is_empty() {
            self.peer.clone()
        } else {
            Some(self.address.trim().into())
        }
    }
    fn idle(&self) -> bool {
        self.run == Run::Idle && !self.pairing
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
                camera: self.camera(),
                paired: self.paired.is_some(),
            }),
        ]
    }
    pub fn update(&mut self, event: Connect, service: &Transfers) -> (Vec<Device>, Option<Access>) {
        use Connect::*;
        let mut tasks = vec![];
        match event {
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
            EditAddress(value) if self.idle() && self.paired.is_none() => {
                self.address = value.chars().take(64).collect();
            }
            SelectStock(stock) if self.idle() => {
                if stock && self.paired.is_some() {
                    self.suspended = self.paired.take();
                } else if !stock && self.suspended.is_some() {
                    self.paired = self.suspended.take();
                }
                self.issue = None;
                self.status = View::default();
                service.monitor().view.issue = None;
            }
            Start if self.idle() && self.camera().is_some() => {
                self.issue = None;
                service.monitor().view.issue = None;
                self.attempt += 1;
                self.run = Run::Permission;
                return (
                    tasks,
                    Some(Access {
                        attempt: self.attempt,
                    }),
                );
            }
            Register if self.idle() && self.paired.is_none() => {
                self.issue = None;
                service.monitor().view.issue = None;
                self.run = Run::Running;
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
            Pair if self.idle() && self.paired.is_none() && self.suspended.is_none() => {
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
                tasks.push(Device::RememberPeer(String::new()));
                self.paired = None;
                tasks.push(Device::Resume(false))
            }
            Failure(s) => self.issue = Some(s),
            Refresh | Ended => {
                self.status = service.receiver();
                let mut monitor = service.monitor();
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
                if self.status.phase == Phase::Registered && self.run == Run::Running {
                    self.stock = Some(self.status.camera.clone());
                    tasks.push(Device::Remember(self.status.camera.clone()));
                }
                if matches!(event, Ended) {
                    let registered =
                        self.status.phase == Phase::Registered && self.run == Run::Running;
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
        let status = match self.run {
            Run::Stopping => "Stopping",
            Run::Permission => "Waiting for Photos access",
            Run::Idle => "Idle",
            Run::Running => match s.phase {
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
        };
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
        let illustration = match display_name.trim().to_ascii_uppercase().as_str() {
            "X70" | "FUJIFILM X70" => Some("X70".into()),
            "X100T" | "FUJIFILM X100T" => Some("X100T".into()),
            _ => None,
        };
        let mut setup = Vec::new();
        if self.paired.is_some() {
            setup.push(CameraControl {
                title: "Forget Camera".into(),
                event: Connect::Forget,
                destructive: true,
            });
        } else {
            if self.suspended.is_none() {
                setup.push(CameraControl {
                    title: "Pair with QR Code".into(),
                    event: Connect::Pair,
                    destructive: false,
                });
            }
            if self.stock.is_some() {
                setup.push(CameraControl {
                    title: "Register Another Camera".into(),
                    event: Connect::Register,
                    destructive: false,
                });
            }
        }
        let mut delivery = service.monitor().view.clone();
        delivery.peer = delivery.peer.or_else(|| self.peer.clone());
        delivery.address = self.address.clone();
        if delivery.issue.is_some() && s.phase == Phase::Failed {
            delivery.issue = None;
        }
        ConnectionScreen {
            delivery,
            can_select_stock: self.idle() && (self.suspended.is_some() || self.paired.is_some()),
            stock_selected: self.suspended.is_some(),
            setup,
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
                && self.paired.is_none()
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
    fn stock_target_is_editable_only_at_rest_and_never_replaces_pairing() {
        let service = Transfers::default();
        let mut c = Connection::default();
        c.update(
            Connect::Launch(Launch {
                paired: Some("key-id".into()),
                camera: Some("X70".into()),
                resume: false,
            }),
            &service,
        );
        service.monitor().authenticated([192, 168, 1, 4].into());
        let (tasks, _) = c.update(Connect::Refresh, &service);
        assert!(matches!(&tasks[..],[Device::RememberPeer(ip)] if ip=="192.168.1.4"));
        assert!(c.target().is_none());
        c.update(Connect::SelectStock(true), &service);
        assert_eq!(c.target().as_deref(), Some("192.168.1.4"));
        assert_eq!(c.view(&service, None).illustration.as_deref(), Some("X70"));
        c.update(Connect::EditAddress("192.168.1.7".into()), &service);
        let (_, access) = c.update(Connect::Start, &service);
        c.update(Connect::SelectStock(false), &service);
        c.update(Connect::EditAddress("invalid".into()), &service);
        let tasks = c.grant(access.unwrap().attempt, true);
        assert!(
            matches!(&tasks[1],Device::Receive(r) if !r.paired && r.address.as_deref()==Some("192.168.1.7"))
        );
        c.update(Connect::Ended, &service);
        c.update(Connect::SelectStock(false), &service);
        assert_eq!(c.camera().as_deref(), Some("key-id"));
        assert!(c.target().is_none());
        c.update(Connect::Forgotten, &service);
        assert!(c.target().is_none());
        assert!(c.view(&service, None).delivery.peer.is_none());
    }
}
