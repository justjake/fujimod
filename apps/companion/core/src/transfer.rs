//! Receiver progress and publication journal, independent of app navigation.
use crate::{browse, stage::Publication};
use fujimod_fuji_wireless::{Photo, import::Progress};
use serde::{Deserialize, Serialize};
use std::{
    ffi::c_void,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Delivery {
    pub id: String,
    pub camera: String,
    pub photo: Photo,
}

/// Created once per import action, even when the same gallery stays open.
#[derive(Clone, Debug)]
pub(crate) struct ImportBatch {
    pub id: String,
    pub started: f64,
}

impl ImportBatch {
    pub fn start() -> Self {
        use std::sync::atomic::AtomicU64;
        use std::time::{SystemTime, UNIX_EPOCH};

        // Distinguish actions even when the system clock returns the same tick.
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        Self {
            id: format!("{:032x}-{sequence:016x}", now.as_nanos()),
            started: now.as_secs_f64(),
        }
    }
}

/// Seconds between the Unix epoch and the Apple reference date (2001-01-01).
pub(crate) const APPLE_EPOCH: f64 = 978_307_200.0;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub item: Delivery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// Unix seconds, independent of the Apple reference date used by saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_started: Option<f64>,
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shooting: Option<Box<crate::shooting::Shooting>>,
    pub saved: f64,
    pub tagged: bool,
    #[serde(rename = "assetID")]
    pub asset_id: Option<String>,
}

#[derive(Default, Clone)]
pub(crate) struct View {
    pub(crate) phase: Phase,
    pub(crate) camera: String,
    pub(crate) saved: u32,
    pub(crate) total: u32,
    pub(crate) fraction: f64,
    pub(crate) error: String,
    pub(crate) empty_gallery: bool,
    pub(crate) gallery: Option<browse::Gallery>,
    pub(crate) offer: Option<u64>,
}

#[derive(Default, Clone, Copy, PartialEq, Debug, Serialize, facet::Facet)]
#[repr(C)]
pub enum Phase {
    #[default]
    Idle,
    Listening,
    Registered,
    Connecting,
    Browsing,
    Importing,
    Complete,
    Failed,
}

pub(crate) enum Event {
    Listen,
    Registered(String),
    Connecting(String),
    Browse(browse::Event),
    Transfer(Progress),
    Finished(Progress),
    Failed(String),
}

impl View {
    fn receive(&mut self, event: Event) {
        let model = self;
        model.offer = None;
        match event {
            Event::Listen => {
                *model = View {
                    phase: Phase::Listening,
                    ..View::default()
                };
            }
            Event::Registered(camera) => {
                model.camera = camera;
                model.phase = Phase::Registered;
            }
            Event::Connecting(camera) => {
                *model = View::default();
                model.camera = camera;
                model.phase = Phase::Connecting;
            }
            Event::Browse(event) => browse::update(model, event),
            Event::Transfer(p) => {
                model.gallery = None;
                model.phase = Phase::Importing;
                model.total = p.total;
                model.saved = p.saved;
                let part = if p.size == 0 || p.bytes == p.size {
                    0.0
                } else {
                    f64::from(p.bytes) / f64::from(p.size)
                };
                model.fraction = model
                    .fraction
                    .max((f64::from(p.saved) + part) / f64::from(p.total.max(1)))
                    .min(1.0);
            }
            Event::Finished(p) => {
                model.gallery = None;
                model.phase = Phase::Complete;
                model.empty_gallery = p.offered == 0;
                model.saved = p.saved;
                model.total = p.total;
                model.fraction = 1.0;
            }
            Event::Failed(error) => {
                model.gallery = None;
                model.phase = Phase::Failed;
                model.error = error;
            }
        }
    }
}

pub struct Interrupted {
    pub token: String,
    pub item: Delivery,
}
#[derive(Default)]
pub struct Archive {
    pub items: Vec<Receipt>,
    pub interrupted: Vec<Interrupted>,
}
/// An approved request belongs to the camera and network, across tab changes.
/// A late result from an earlier visit must not repopulate the current grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteRequest {
    pub camera: String,
    pub local: std::net::Ipv4Addr,
    pub visit: u64,
}

#[derive(Default)]
struct RemoteReview {
    target: Option<RemoteRequest>,
    pending: bool,
}

#[derive(Default)]
pub struct Transfers {
    pub(crate) cleanup: crate::cleanup::Cleanup,
    remote: Mutex<RemoteReview>,
    pub(crate) registrations: crate::registration::Registrations,
    pub(crate) monitor: Mutex<crate::delivery::Monitors>,
    pub(crate) sync_location: std::sync::Arc<Mutex<Option<crate::geolocation::SyncLocation>>>,
    pub track: Mutex<std::collections::VecDeque<crate::connection::Fix>>,
    pub journal: Mutex<()>,
    pub archive: Mutex<Archive>,
    status: Mutex<View>,
    pub(crate) listener_issue: Mutex<Option<String>>,
    pub(crate) thumbnail_folder: std::sync::OnceLock<std::path::PathBuf>,
    review: Mutex<Option<String>>,
    pub(crate) review_sources: Mutex<Vec<String>>,
    pub(crate) confirm_imports: AtomicBool,
    offer_sequence: std::sync::atomic::AtomicU64,
}
impl Transfers {
    pub(crate) fn remote_review(&self, target: Option<(String, std::net::Ipv4Addr)>) {
        let mut state = self.remote.lock().unwrap();
        if state.target.as_ref().map(|t| (&t.camera, t.local))
            == target.as_ref().map(|(c, ip)| (c, *ip))
        {
            return;
        }
        state.pending = target.is_some();
        state.target = target.map(|(camera, local)| RemoteRequest {
            camera,
            local,
            visit: self.next_offer(),
        });
    }
    pub(crate) fn remote_pending(&self) -> bool {
        self.remote.lock().unwrap().pending
    }
    pub(crate) fn take_remote(&self) -> Option<RemoteRequest> {
        let mut state = self.remote.lock().unwrap();
        if std::mem::take(&mut state.pending) {
            state.target.clone()
        } else {
            None
        }
    }
    pub(crate) fn current_remote(&self, request: &RemoteRequest) -> bool {
        self.remote.lock().unwrap().target.as_ref() == Some(request)
    }
    pub(crate) fn next_offer(&self) -> u64 {
        self.offer_sequence.fetch_add(1, Ordering::Relaxed)
    }
    pub(crate) fn owns_gallery(&self, camera: &str) -> bool {
        let status = self.status.lock().unwrap();
        status.camera == camera
            && (status.gallery.is_some()
                || (camera.starts_with("remote:")
                    && matches!(status.phase, Phase::Connecting | Phase::Importing)))
    }
    pub(crate) fn review(&self, camera: Option<String>) {
        *self.review.lock().unwrap() = camera;
    }
    pub(crate) fn reviewing(&self, camera: &str) -> bool {
        self.review.lock().unwrap().as_deref() == Some(camera)
    }
    pub(crate) fn monitor(&self) -> std::sync::MutexGuard<'_, crate::delivery::Monitors> {
        self.monitor.lock().unwrap()
    }
    pub(crate) fn receiver(&self) -> View {
        self.status.lock().unwrap().clone()
    }
    pub(crate) fn observe(&self, event: Event) {
        if let Event::Failed(message) = &event {
            let mut monitor = self.monitor();
            monitor.interrupted();
            if monitor.view.issue.is_none() {
                monitor.failure("Transfer failed", message);
            }
        }
        if let Event::Registered(name) = &event {
            self.registrations.remember(name.clone());
        }
        self.status.lock().unwrap().receive(event)
    }
}
#[derive(Serialize, facet::Facet)]
pub struct CaptureFile {
    id: String,
    filename: String,
    capture_date: String,
}
pub type Callback = extern "C" fn(*mut c_void, *const u8, usize, *mut Publication) -> bool;
// Bound foreground redraws independently of ActivityKit and diagnostics.
pub(crate) const PROGRESS_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

pub struct Shell<'a> {
    pub context: *mut c_void,
    pub callback: Callback,
    pub core: &'a Transfers,
    pub canceled: &'a AtomicBool,
}
impl Shell<'_> {
    pub fn emit(&self, item: Delivery, out: *mut Publication) -> bool {
        let file = CaptureFile {
            id: item.id,
            filename: item.photo.filename,
            capture_date: item.photo.capture_date,
        };
        let Ok(bytes) = bincode::serialize(&file) else {
            return false;
        };
        (self.callback)(self.context, bytes.as_ptr(), bytes.len(), out)
    }
    pub fn stock_progress(&self, progress: Progress) {
        self.core
            .monitor()
            .stock(&progress, std::time::Instant::now());
        self.event(Event::Transfer(progress));
    }
    pub fn event(&self, event: Event) {
        self.core.observe(event);
        self.refresh();
    }
    pub fn refresh(&self) {
        (self.callback)(self.context, std::ptr::null(), 0, std::ptr::null_mut());
    }
    pub fn stopped(&self) -> bool {
        self.canceled.load(Ordering::Acquire)
    }
}
impl Transfers {
    pub fn record(&self, f: crate::connection::Fix) {
        let mut track = self.track.lock().unwrap();
        if f.usable() && track.back().is_none_or(|last| f.time - last.time >= 5.) {
            if track.len() == 18000 {
                track.pop_front();
            }
            track.push_back(f);
        }
    }
    pub fn closest(&self, time: f64) -> Option<crate::connection::Fix> {
        let delta = |f: &crate::connection::Fix| (f.time - time).abs();
        self.track
            .lock()
            .unwrap()
            .iter()
            .min_by(|a, b| delta(a).total_cmp(&delta(b)))
            .filter(|f| delta(f) <= 300.)
            .cloned()
    }
}
