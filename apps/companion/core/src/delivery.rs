//! One receiver snapshot for the native shells. Project only bounded values,
//! never JPEG data, pairing material or raw error strings.
use facet::Facet;
use serde::Serialize;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Facet)]
pub struct ConnectionEntry {
    pub time_ms: u64,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize, Facet)]
pub struct PhotoTransfer {
    pub filename: Option<String>,
    pub completed: u32,
    pub depth: u32,
    pub total: u32,
    pub received: u32,
    pub size: u32,
    pub photo_progress: f64,
    pub queue_progress: f64,
    pub kilobytes_per_second: Option<u32>,
    pub remaining_seconds: Option<u32>,
    pub status: String,
}

#[derive(Clone, Debug, Default, Serialize, Facet)]
pub struct DeliveryScreen {
    pub current: Option<PhotoTransfer>,
    pub last_contact_ms: Option<u64>,
    pub expect_at_ms: Option<i64>,
    pub alert_at_ms: Option<i64>,
    pub peer: Option<String>,
    pub address: String,
    pub issue: Option<String>,
    pub history: Vec<ConnectionEntry>,
}

pub(crate) fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// One worker writes at a time. Keep each camera's samples and queue intact
// when another camera takes its turn, independently of the UI selection.
#[derive(Default)]
pub(crate) struct Monitors {
    pub active: String,
    current: Monitor,
    others: std::collections::BTreeMap<String, Monitor>,
}
impl Monitors {
    pub fn activate(&mut self, camera: &str) {
        if self.active == camera {
            return;
        }
        let next = self.others.remove(camera).unwrap_or_default();
        let previous = std::mem::replace(&mut self.current, next);
        let old = std::mem::replace(&mut self.active, camera.to_owned());
        if !old.is_empty() {
            self.others.insert(old, previous);
        }
    }
    pub fn for_camera(&self, id: &str) -> Option<&Monitor> {
        if self.active == id {
            Some(&self.current)
        } else {
            self.others.get(id)
        }
    }
    pub fn for_camera_mut(&mut self, id: &str) -> Option<&mut Monitor> {
        if self.active == id {
            Some(&mut self.current)
        } else {
            self.others.get_mut(id)
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Monitor)> {
        std::iter::once((self.active.as_str(), &self.current))
            .chain(self.others.iter().map(|(id, m)| (id.as_str(), m)))
    }
    pub fn forget(&mut self, id: &str) {
        if self.active == id {
            self.current = Monitor::default();
            self.active.clear();
        } else {
            self.others.remove(id);
        }
    }
    pub fn stop_all(&mut self) {
        for m in std::iter::once(&mut self.current).chain(self.others.values_mut()) {
            m.stop();
            m.last_stock = None;
        }
    }
}
impl std::ops::Deref for Monitors {
    type Target = Monitor;
    fn deref(&self) -> &Monitor {
        &self.current
    }
}
impl std::ops::DerefMut for Monitors {
    fn deref_mut(&mut self) -> &mut Monitor {
        &mut self.current
    }
}

#[derive(Default)]
pub(crate) struct Monitor {
    pub view: DeliveryScreen,
    contact_session: Option<u32>,
    pub last_stock: Option<PhotoTransfer>,
    pub stock_filename: Option<String>,
    pub report: bool,
    pub receiving_stock: bool,
    stock_start: Option<Instant>,
    last_sample: Option<Instant>,
    pub signals: Vec<Diagnostic>,
    sample: Option<(Instant, u32)>,
    rate: f64,
    paused: bool,
    last_receipt: Option<String>,
    pending: Option<String>,
    // A Sync queue spans connections, retries and changes of active camera.
    sync_run: Option<crate::transfer::ImportBatch>,
}

#[derive(Clone, Debug, Serialize, Facet)]
pub struct Diagnostic {
    pub event: String,
    pub time_ms: i64,
    pub fields: std::collections::BTreeMap<String, i64>,
}
impl Monitor {
    // A stalled shell must not grow the receiver without bound.
    pub fn record(&mut self, event: &str, fields: std::collections::BTreeMap<String, i64>) {
        if self.signals.len() >= 128 {
            self.signals.drain(..64);
        }
        self.signals.push(Diagnostic {
            event: event.to_owned(),
            time_ms: timestamp() as i64,
            fields,
        });
    }
    fn pc_sample(&mut self, p: &fujimod_fuji_wireless::import::Progress, now: Instant) {
        if p.bytes == 0 || self.stock_start.is_none() {
            self.stock_start = Some(now);
            self.last_sample = None;
        }
        if p.bytes != p.size
            && self
                .last_sample
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(1))
        {
            return;
        }
        self.last_sample = Some(now);
        let elapsed = now
            .saturating_duration_since(self.stock_start.unwrap_or(now))
            .as_micros() as i64;
        let speed = self
            .view
            .current
            .as_ref()
            .and_then(|x| x.kilobytes_per_second)
            .unwrap_or_default();
        self.record(
            "pc.progress",
            std::collections::BTreeMap::from([
                ("bytes".into(), p.bytes.into()),
                ("expected".into(), p.size.into()),
                ("elapsedUs".into(), elapsed),
                ("speed".into(), speed.into()),
            ]),
        );
        if p.bytes == p.size {
            self.stock_start = None;
        }
    }
    pub fn history(&mut self, title: &str, detail: impl Into<String>) {
        self.view.history.truncate(31);
        self.view.history.insert(
            0,
            ConnectionEntry {
                time_ms: timestamp(),
                title: title.into(),
                detail: detail.into(),
            },
        );
    }

    pub fn contacted(&mut self) {
        self.contact_session = None;
        self.contact_at(timestamp() as i64, None);
    }

    fn contact_at(&mut self, time_ms: i64, seconds: Option<u32>) {
        self.view.last_contact_ms = u64::try_from(time_ms).ok();
        self.view.expect_at_ms = seconds
            .filter(|s| (1..=3600).contains(s))
            .map(|s| time_ms.saturating_add(i64::from(s) * 1000));
        self.view.alert_at_ms = self.view.expect_at_ms.map(|ms| ms.saturating_add(60_000));
    }

    pub fn begin_probe(&mut self, session: u32, time_ms: i64, seconds: Option<u32>) {
        self.contact_session = Some(session);
        self.contact_at(time_ms, seconds);
    }

    pub fn probe_contact(&mut self, session: u32, time_ms: i64, seconds: Option<u32>) {
        if self.contact_session == Some(session) {
            self.contact_at(time_ms, seconds);
        }
    }

    pub fn authenticated(&mut self, ip: std::net::Ipv4Addr) {
        self.contacted();
        self.view.peer = Some(ip.to_string());
        self.view.issue = None;
        self.history("Camera authenticated", ip.to_string());
    }

    pub fn failure(&mut self, stage: &str, detail: &str) {
        self.view.issue = Some(format!("{stage} · {detail}"));
        self.history(stage, detail);
    }

    pub fn stop(&mut self) {
        self.view.current = None;
        self.sample = None;
        self.paused = false;
        self.rate = 0.;
        self.last_receipt = None;
        self.pending = None;
    }

    pub fn live_offer(&mut self, id: String, filename: &str, size: u32, depth: u32, now: Instant) {
        self.receiving_stock = false;
        // The peer may have missed our last STORED and still include it in depth.
        if self.last_receipt.take().as_ref() == Some(&id)
            && let Some(p) = &mut self.view.current
        {
            p.completed = p.completed.saturating_sub(1);
        }
        self.offer(size, depth, now);
        self.view.current.as_mut().unwrap().filename = Some(filename.to_owned());
        self.pending = Some(id);
    }

    pub fn sync_run(&mut self) -> crate::transfer::ImportBatch {
        self.sync_run
            .get_or_insert_with(crate::transfer::ImportBatch::start)
            .clone()
    }

    pub fn offer(&mut self, size: u32, depth: u32, now: Instant) {
        let completed = self
            .view
            .current
            .as_ref()
            .filter(|p| p.depth > 0)
            .map_or(0, |p| p.completed);
        self.stop();
        self.view.issue = None;
        self.sample = Some((now, 0));
        self.view.current = Some(PhotoTransfer {
            size,
            depth,
            completed,
            status: "Receiving".into(),
            ..Default::default()
        });
        self.progress(0, depth, now);
    }

    pub fn advisory(&mut self, depth: u32, paused: bool, received: u32, now: Instant) {
        if self.paused != paused {
            self.paused = paused;
            self.rate = 0.;
            self.sample = Some((now, received));
            self.history(
                if paused {
                    "Camera paused"
                } else {
                    "Camera resumed"
                },
                format!("{depth} queued"),
            );
        }
        self.progress(received, depth, now);
    }

    pub fn progress(&mut self, bytes: u32, depth: u32, now: Instant) {
        self.contacted();
        let Some(p) = self.view.current.as_mut() else {
            return;
        };
        p.depth = depth;
        p.total = p.completed.saturating_add(depth);
        p.received = bytes.min(p.size);
        p.photo_progress = f64::from(p.received) / f64::from(p.size.max(1));
        p.queue_progress = (f64::from(p.completed) + p.photo_progress)
            / (f64::from(p.completed) + f64::from(depth)).max(1.);
        if self.paused || p.received == p.size {
            p.status = if self.paused { "Paused" } else { "Saving" }.into();
            p.kilobytes_per_second = None;
            p.remaining_seconds = None;
            return;
        }
        p.status = "Receiving".into();
        if let Some((time, previous)) = self.sample {
            let elapsed = now.saturating_duration_since(time);
            if elapsed >= crate::transfer::PROGRESS_INTERVAL && bytes > previous {
                let secs = elapsed.as_secs_f64();
                let rate = f64::from(bytes - previous) / secs;
                self.rate = if self.rate == 0. {
                    rate
                } else {
                    self.rate + (rate - self.rate) * (1. - (-secs / 1.5).exp())
                };
                p.kilobytes_per_second = Some(((self.rate / 1000.).round() as u32).max(1));
                p.remaining_seconds =
                    Some(((f64::from(p.size - p.received) / self.rate).ceil() as u32).max(1));
                self.sample = Some((now, bytes));
            }
        }
    }

    pub fn stock(&mut self, p: &fujimod_fuji_wireless::import::Progress, now: Instant) {
        if p.size == 0 {
            return;
        }
        self.pc_sample(p, now);
        if p.bytes == p.size {
            self.last_stock = Some(PhotoTransfer {
                received: p.size,
                size: p.size,
                photo_progress: 1.0,
                status: "Last photo".into(),
                ..self.view.current.clone().unwrap_or_default()
            });
            self.contacted();
            self.acknowledged(false);
            return;
        }
        let depth = p.total.saturating_sub(p.saved);
        if p.bytes == 0 || self.view.current.is_none() {
            self.offer(p.size, depth, now);
            self.view.current.as_mut().unwrap().filename = self.stock_filename.take();
        }
        self.progress(p.bytes, depth, now);
    }

    pub fn interrupted(&mut self) {
        if let Some(p) = self.view.current.as_mut() {
            p.status = "Waiting for Camera".into();
            p.kilobytes_per_second = None;
            p.remaining_seconds = None;
        }
    }

    pub fn acknowledged(&mut self, duplicate: bool) {
        let Some(p) = self.view.current.as_mut() else {
            return;
        };
        self.last_receipt = self.pending.take();
        p.filename = None;
        p.completed += 1;
        p.depth = p.depth.saturating_sub(1);
        let left = p.depth;
        p.kilobytes_per_second = None;
        p.remaining_seconds = None;
        p.received = 0;
        p.photo_progress = 0.;
        p.queue_progress = f64::from(p.completed) / (f64::from(p.completed) + f64::from(left));
        p.status = "Waiting for Camera".into();
        self.history(
            if duplicate {
                "Already saved"
            } else {
                "Photo saved"
            },
            format!("{left} left"),
        );
        if left == 0 {
            if self.last_receipt.is_some() {
                self.sync_run = None;
            }
            self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_fuji_wireless::import::Progress;
    #[test]
    fn expectations_are_per_camera_and_old_sessions_cannot_restore_them() {
        let mut monitors = Monitors::default();
        monitors.activate("a");
        monitors.begin_probe(1, 10_000, Some(3600));
        assert_eq!(monitors.view.expect_at_ms, Some(3_610_000));
        assert_eq!(monitors.view.alert_at_ms, Some(3_670_000));
        monitors.activate("b");
        monitors.begin_probe(2, 20_000, Some(1));
        monitors
            .for_camera_mut("a")
            .unwrap()
            .probe_contact(1, 30_000, Some(2));
        assert_eq!(monitors.view.expect_at_ms, Some(21_000));
        monitors.activate("a");
        assert_eq!(monitors.view.last_contact_ms, Some(30_000));
        assert_eq!(monitors.view.expect_at_ms, Some(32_000));
        monitors.stop();
        assert_eq!(monitors.view.alert_at_ms, Some(92_000));
        monitors.begin_probe(3, 40_000, None);
        monitors.probe_contact(1, 50_000, Some(20));
        assert_eq!(monitors.view.last_contact_ms, Some(40_000));
        assert_eq!(monitors.view.expect_at_ms, None);
        monitors.probe_contact(3, 60_000, Some(20));
        monitors.probe_contact(3, 61_000, Some(0));
        assert_eq!(monitors.view.expect_at_ms, None);
        monitors.probe_contact(3, 62_000, Some(20));
        monitors.authenticated([127, 0, 0, 1].into());
        let last = monitors.view.last_contact_ms;
        monitors.probe_contact(3, 63_000, Some(20));
        assert_eq!(monitors.view.last_contact_ms, last);
        assert_eq!(monitors.view.expect_at_ms, None);
        assert_eq!(monitors.view.alert_at_ms, None);
        assert_eq!(
            monitors.for_camera("b").unwrap().view.expect_at_ms,
            Some(21_000)
        );
    }

    #[test]
    fn live_rate_excludes_pauses_and_retries_do_not_count_twice() {
        let mut m = Monitor::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        m.live_offer("a".into(), "a.JPG", 1_000_000, 2, start);
        m.progress(250_000, 2, at(1));
        let p = m.view.current.as_ref().unwrap();
        assert_eq!((p.photo_progress, p.queue_progress), (0.25, 0.125));
        assert_eq!(
            (p.kilobytes_per_second, p.remaining_seconds),
            (Some(250), Some(3))
        );
        m.advisory(3, true, 250_000, at(2));
        let p = m.view.current.as_ref().unwrap();
        assert_eq!(
            (p.status.as_str(), p.total, p.remaining_seconds),
            ("Paused", 3, None)
        );
        m.advisory(3, false, 250_000, at(50));
        m.progress(750_000, 3, at(51));
        assert_eq!(
            m.view.current.as_ref().unwrap().kilobytes_per_second,
            Some(500)
        );
        m.progress(1_000_000, 3, at(52));
        assert_eq!(m.view.current.as_ref().unwrap().status, "Saving");
        m.acknowledged(false);
        m.live_offer("a".into(), "a.JPG", 1_000_000, 3, at(53));
        m.acknowledged(true);
        m.live_offer("b".into(), "b.JPG", 500_000, 2, at(54));
        m.interrupted();
        m.live_offer("b".into(), "b.JPG", 500_000, 2, at(55));
        let p = m.view.current.unwrap();
        assert_eq!(
            (p.completed, p.total, p.received, p.kilobytes_per_second),
            (1, 3, 0, None)
        );
    }

    #[test]
    fn stock_counts_completed_photos_once_and_clears_the_queue() {
        let mut m = Monitor::default();
        let mut p = Progress {
            total: 2,
            size: 4000,
            ..Default::default()
        };
        let now = Instant::now();
        m.stock(&p, now);
        p.saved = 1;
        p.bytes = p.size;
        m.stock(&p, now);
        p.bytes = 0;
        m.stock(&p, now);
        let transfer = m.view.current.as_ref().unwrap();
        assert_eq!(
            (transfer.completed, transfer.total, transfer.queue_progress),
            (1, 2, 0.5)
        );
        p.saved = 2;
        p.bytes = p.size;
        m.stock(&p, now);
        assert!(m.view.current.is_none());
        assert!(m.view.last_contact_ms.is_some());
        for i in 0..64 {
            m.history("Incoming", i.to_string());
        }
        assert_eq!(m.view.history.len(), 32);
        assert_eq!(m.view.history[0].detail, "63");
    }
}
