//! Connection history shared by the native shells. Times are Unix milliseconds.
use facet::Facet;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Clone, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum TimelineInput {
    Restore {
        rows: Vec<Signal>,
        saved: Option<String>,
        now_ms: i64,
    },
    Record(Signal),
    Clear,
}
const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const LIMIT: usize = 512;

#[derive(Debug, Clone, Facet, Serialize, Deserialize)]
pub struct Signal {
    pub id: String,
    pub time_ms: i64,
    pub session: i64,
    pub event: String,
    pub fields: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Timeline {
    history: VecDeque<Signal>,
    monitor: PairingMonitor,
}

#[derive(Debug, Clone, Facet, Serialize, Default)]
pub struct TimelineScreen {
    /// Full history, newest first. All indices refer to this unfiltered list.
    pub rows: Vec<TimelineRow>,
    pub alert: Option<String>,
    pub recent_index: Option<u32>,
    pub recent_report_index: Option<u32>,
    pub last_contact_index: Option<u32>,
    pub report_index: Option<u32>,
    pub last_tcp_ms: Option<i64>,
    pub last_pc_ms: Option<i64>,
    pub last_authenticated_ms: Option<i64>,
    pub last_receipt_ms: Option<i64>,
}

#[derive(Debug, Clone, Facet, Serialize)]
pub struct TimelineRow {
    pub signal: Signal,
    pub title: String,
    pub detail: String,
    pub prior_failure: String,
    pub connection: i64,
    pub stage: i64,
    pub cause: i64,
    pub is_report: bool,
    pub pc_event: bool,
    pub pc_contact: bool,
    pub connection_check: bool,
    pub benchmark_done: bool,
    pub failure: bool,
    pub success: bool,
    /// Membership in All, Camera and Errors, respectively.
    pub visible: bool,
    pub camera: bool,
    pub errors: bool,
    /// Persist immediately instead of debouncing.
    pub immediate: bool,
}

impl Timeline {
    pub(crate) fn update(&mut self, input: TimelineInput) -> bool {
        match input {
            TimelineInput::Record(row) => {
                if !row.event.starts_with("receiver.")
                    && row.event != "camera.Report"
                    && phone_title(&row.event) == row.event
                {
                    return false;
                }
                self.append(row);
            }
            TimelineInput::Restore {
                rows,
                saved,
                now_ms,
            } => self.restore(rows, saved, now_ms),
            TimelineInput::Clear => self.clear(),
        }
        true
    }

    pub fn restore(&mut self, newest_first: Vec<Signal>, saved: Option<String>, now_ms: i64) {
        self.history = newest_first
            .into_iter()
            .filter(|s| now_ms.saturating_sub(s.time_ms) < WEEK_MS)
            .take(LIMIT)
            .collect();
        self.monitor = PairingMonitor::default();
        // An explicitly saved empty string means the alert was cleared.
        match saved.as_deref() {
            Some("phoneRejected") => self.monitor.alert = Some("phoneRejected"),
            Some("cameraRejected") => self.monitor.alert = Some("cameraRejected"),
            Some(_) => {}
            None => {
                for signal in self.history.iter().rev() {
                    self.monitor.observe(signal);
                }
            }
        }
    }

    pub fn append(&mut self, row: Signal) {
        if row.event == "pc.progress"
            && row.get("bytes") > 0
            && row.get("bytes") != row.get("expected")
        {
            return;
        }
        self.monitor.observe(&row);
        self.history.push_front(row);
        self.history.truncate(LIMIT);
    }

    pub fn clear(&mut self) {
        self.history.clear();
    }

    pub fn view(&self) -> TimelineScreen {
        let rows: Vec<_> = self
            .history
            .iter()
            .enumerate()
            .map(|(i, s)| s.row(i == 0))
            .collect();
        let index = |test: fn(&TimelineRow) -> bool| rows.iter().position(test).map(|i| i as u32);
        let stamp = |test: fn(&TimelineRow) -> bool| {
            rows.iter().find(|r| test(r)).map(|r| r.signal.time_ms)
        };
        let recent_index = index(|r| r.connection > 0 || r.failure || r.pc_contact);
        let recent_report_index = recent_index.and_then(|i| {
            let key = rows[i as usize].signal.key();
            rows.iter()
                .position(|r| r.is_report && r.signal.key() == key)
                .map(|i| i as u32)
        });
        TimelineScreen {
            alert: self.monitor.alert.map(String::from),
            recent_index,
            recent_report_index,
            last_contact_index: index(|r| r.stage == 1 || r.pc_contact),
            report_index: index(|r| r.is_report),
            last_tcp_ms: stamp(|r| r.stage == 1),
            last_pc_ms: stamp(|r| r.pc_contact),
            last_authenticated_ms: stamp(|r| r.stage == 9),
            last_receipt_ms: stamp(|r| r.stage == 25),
            rows,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct PairingMonitor {
    reported: Option<(i64, i64)>,
    alert: Option<&'static str>,
}

impl PairingMonitor {
    fn observe(&mut self, s: &Signal) {
        match s.event.as_str() {
            "Connect.forgotten" | "Connect.paired" => *self = Self::default(),
            "receiver.Accepted" => self.reported = None,
            // An unverified report needs a failed offer on the same attempt.
            "camera.Report" if s.get("lastFailure") == 8 => self.reported = Some(s.key()),
            "receiver.ReadOffer" if s.failure() => {
                if self.reported.take() == Some(s.key()) {
                    self.alert = Some("phoneRejected");
                }
            }
            "receiver.VerifyOffer" if s.get("detail") == 9 => {
                self.alert = Some("cameraRejected");
                self.reported = None;
            }
            "receiver.VerifyOffer" | "receiver.Authenticated" if s.get("detail") == 0 => {
                *self = Self::default()
            }
            _ => {}
        }
    }
}

impl Signal {
    fn get(&self, field: &str) -> i64 {
        self.fields.get(field).copied().unwrap_or_default()
    }

    fn key(&self) -> (i64, i64) {
        (self.session, self.get("connection"))
    }

    fn failure(&self) -> bool {
        self.get("detail") > 1
            || matches!(
                self.event.as_str(),
                "pc.failed"
                    | "photosFailure"
                    | "receiveError"
                    | "pairingError"
                    | "Connect.failure"
                    | "Connect.expired"
            )
    }

    fn row(&self, newest: bool) -> TimelineRow {
        let event = self.event.as_str();
        let stage = self.get("stage");
        let cause = self.get("detail");
        let is_report = event == "camera.Report";
        let pc_contact = matches!(
            event,
            "pc.registered" | "pc.connecting" | "pc.browsing" | "pc.progress" | "pc.complete"
        );
        let failure = self.failure();
        let benchmark_done = stage == 31 && cause == 0;
        let visible = newest || cause != 1;
        let prior_failure = name(CAMERA_FAILURES, self.get("lastFailure"));
        TimelineRow {
            signal: self.clone(),
            title: self.title(stage, cause),
            detail: self.detail(stage, cause, &prior_failure),
            prior_failure,
            connection: self.get("connection"),
            stage,
            cause,
            is_report,
            pc_event: event.starts_with("pc."),
            pc_contact,
            connection_check: stage == 31 && self.get("value") == 1,
            benchmark_done,
            failure,
            success: !failure
                && (matches!(stage, 9 | 25)
                    || benchmark_done
                    || matches!(event, "pc.complete" | "pc.registered" | "photosSaved")),
            visible,
            camera: visible
                && (pc_contact
                    || is_report
                    || matches!(event, "cameraPause" | "cameraResume" | "queueChange")),
            errors: visible
                && (failure || (is_report && self.fields.get("lastFailure") != Some(&0))),
            immediate: failure || stage == 25 || benchmark_done || event == "background",
        }
    }

    fn title(&self, stage: i64, cause: i64) -> String {
        let event = self.event.as_str();
        let value = self.get("value");
        match event {
            "pc.listen" if self.get("registering") == 1 => "Waiting for registration",
            "pc.listen" => "Waiting for playback import",
            "pc.progress" if self.fields.get("bytes") == Some(&0) => "Receiving photo",
            "pc.progress" => "Photo received",
            _ if stage == 31 => match (value, cause) {
                (1, 0) => "Connection check passed",
                (1, _) if self.failure() => "Connection check failed",
                (1, _) => "Checking connection",
                (_, 0) => "RAM benchmark · DONE sent",
                (_, 1) => "RAM benchmark",
                _ if value > 0 && self.get("bytes") == value => "RAM benchmark · DONE send failed",
                _ => "RAM benchmark failed",
            },
            "camera.Report" => "Camera report · Unverified",
            _ if cause == 9 => "Camera authentication failed",
            _ if stage == 6 && cause == 3 => "Connection closed before transfer request",
            _ if stage == 3 && cause == 3 => "Connection closed before camera challenge",
            _ if stage != 0 => return name(STEPS, stage),
            _ => phone_title(event),
        }
        .to_owned()
    }

    fn detail(&self, stage: i64, cause: i64, prior: &str) -> String {
        let event = self.event.as_str();
        let bytes = self.get("bytes");
        let value = self.get("value");
        if event.starts_with("pc.") {
            return if event == "pc.progress" && bytes > 0 {
                format!(
                    "PC AUTO SAVE · {:.2} MB · {} KB/s",
                    bytes as f64 / 1e6,
                    self.get("speed")
                )
            } else {
                "PC AUTO SAVE".into()
            };
        }
        if stage == 31 {
            return self.benchmark_detail(value, bytes, cause);
        }
        if event == "camera.Report" {
            return format!(
                "{} queued · {} retries · {} Wi-Fi joins\nPrevious failure · {prior}",
                self.get("depth"),
                self.get("retries"),
                self.get("joins")
            );
        }
        if cause == 9 {
            return "The transfer request’s signature didn’t match the saved pairing.".into();
        }
        if cause > 0 {
            let reason = name(REASONS, cause);
            return if value > 0 {
                format!("{reason} · {value} bytes")
            } else {
                reason
            };
        }
        match event {
            "pairingRestore" => {
                if self.fields.get("paired") == Some(&0) {
                    return "No pairing found".into();
                }
                let label = if self.get("restored") == 1 {
                    "Pairing recovered"
                } else {
                    "Pairing found"
                };
                let state = if self.get("enabled") == 1 {
                    "on"
                } else {
                    "off"
                };
                return format!("{label} · Auto-receive {state}");
            }
            "network" => {
                return if self.fields.get("online") == Some(&0) {
                    "Offline"
                } else if self.get("cell") == 1 {
                    "Cellular"
                } else if self.get("wifi") == 1 {
                    "Wi-Fi"
                } else {
                    "Online"
                }
                .into();
            }
            "progressSample" => {
                return format!(
                    "{bytes} bytes · {} KB/s · {} queued",
                    self.get("speed"),
                    self.get("depth")
                );
            }
            _ => {}
        }
        if stage > 0 && !matches!(stage, 1 | 9 | 14 | 15 | 19 | 21 | 22 | 25) {
            return "Completed".into();
        }
        if let Some(code) = self.fields.get("code") {
            return format!("Error {code}");
        }
        if value > 0 && matches!(stage, 9 | 14 | 15) {
            return format!("{value} bytes");
        }
        if let Some(&permission) = self.fields.get("permission") {
            return name(
                &["Undetermined", "Restricted", "Denied", "Allowed", "Limited"],
                permission,
            );
        }
        if let Some(&granted) = self.fields.get("granted") {
            return if granted == 1 {
                "Granted"
            } else {
                "Unavailable"
            }
            .into();
        }
        match event {
            "thermal" => name(
                &["Nominal", "Fair", "Serious", "Critical"],
                self.get("thermal"),
            ),
            "queueChange" => format!("{} queued", self.get("depth")),
            _ => String::new(),
        }
    }

    fn benchmark_detail(&self, requested: i64, bytes: i64, cause: i64) -> String {
        if requested == 1 {
            return if self.failure() {
                name(REASONS, cause)
            } else {
                "Fujimod".into()
            };
        }
        if cause == 1 {
            return format!("Started · {requested} bytes");
        }
        let mut parts = Vec::new();
        if self.failure() {
            parts.push(if matches!(cause, 6 | 7) {
                "Invalid benchmark size".into()
            } else {
                name(REASONS, cause)
            });
        }
        parts.push(if bytes == requested {
            format!("{bytes} bytes")
        } else {
            format!("{bytes} of {requested} bytes")
        });
        let us = self.get("elapsedUs");
        if us > 0 {
            parts.push(format!("{us} µs"));
            if let Some(speed) = self.fields.get("speed") {
                parts.push(format!("{speed} KB/s"));
            }
        }
        parts.join(" · ")
    }
}

fn name(labels: &[&str], code: i64) -> String {
    usize::try_from(code)
        .ok()
        .and_then(|i| labels.get(i))
        .map_or_else(|| format!("Unknown ({code})"), |s| s.to_string())
}

const STEPS: &[&str] = &[
    "Connection",
    "TCP connection accepted",
    "Set socket timeouts",
    "Read camera challenge",
    "Generate phone challenge",
    "Send phone proof",
    "Read transfer request",
    "Verify camera signature",
    "Check photo metadata",
    "Camera authenticated",
    "Open inbox",
    "Prepare local file",
    "Request photo",
    "Receive image data",
    "First image bytes",
    "Last image bytes",
    "Write image data",
    "Finish local file",
    "Save to Photos",
    "Published to Photos",
    "Record import",
    "Import recorded",
    "Already imported",
    "Acknowledge duplicate",
    "Send receipt",
    "Receipt sent",
    "Bind listener",
    "Wait for connection",
    "Accept connection",
    "Set transfer timeouts",
    "Read camera report",
];

const REASONS: &[&str] = &[
    "",
    "Started",
    "Timed out",
    "Peer closed the connection",
    "I/O error",
    "Random data unavailable",
    "Invalid frame length",
    "Frame too large",
    "Invalid Protobuf",
    "Authentication tag mismatch",
    "Unexpected message",
    "Invalid photo metadata",
    "Too many camera reports",
    "Invalid queue depth",
    "Invalid chunk",
    "Invalid JPEG",
    "Stopped",
    "Record limit reached",
    "Storage error",
    "Photos save failed",
    "Missing transfer state",
    "Encoding failed",
    "Invalid pairing",
];

const CAMERA_FAILURES: &[&str] = &[
    "None",
    "Start Wi-Fi",
    "Join hotspot",
    "Connect to phone",
    "Generate camera challenge",
    "Send camera challenge",
    "Read phone challenge",
    "Read phone proof",
    "Phone proof rejected",
    "Send photo offer",
    "Read phone decision",
    "Read SD card",
    "Send JPEG",
    "Read save receipt",
    "Send status",
    "Pause timed out",
    "Allocate buffer",
    "Read pairing",
    "Find photo on SD card",
    "Read photo metadata",
];

fn phone_title(event: &str) -> &str {
    match event {
        "pc.listen" => "Waiting for camera",
        "pc.progress" => "Photo transfer",
        "pc.registered" => "Camera registered",
        "pc.connecting" => "Connecting to camera",
        "pc.browsing" => "Choosing photos",
        "pc.complete" => "Import complete",
        "pc.failed" => "Connection or import failed",
        "pairingRestore" => "Saved pairing",
        "launch" => "App launched",
        "active" => "App active",
        "background" => "App in background",
        "inactive" => "App inactive",
        "foreground" => "App in foreground",
        "network" => "Phone network",
        "backgroundTask" => "Background time",
        "Connect.expired" => "Background time expired",
        "workerStart" => "Receiver starting",
        "workerEnd" => "Receiver stopped",
        "photosBegin" => "Saving to Photos",
        "photosSaved" => "Saved to Photos",
        "photosFailure" => "Photos save failed",
        "photosAdd" => "Photos access",
        "receiveError" => "Receiver failed",
        "pairingError" => "Pairing failed",
        "Connect.failure" => "Connection failed",
        "Connect.paired" => "Pairing saved",
        "Connect.forgotten" => "Pairing removed",
        "Connect.stop" => "Stop requested",
        "Connect.resume" => "Resume requested",
        "Connect.pair" => "Pairing started",
        "Connect.showCode" => "QR code requested",
        "thermal" => "Thermal state",
        "memoryWarning" => "Memory warning",
        "dataLocked" => "Device locked",
        "dataUnlocked" => "Device unlocked",
        "terminating" => "App terminating",
        "progressSample" => "Transfer progress",
        "queueChange" => "Camera queue",
        "cameraPause" => "Camera paused transfer",
        "cameraResume" => "Camera resumed transfer",
        _ => event,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(time_ms: i64, event: &str, fields: &[(&str, i64)]) -> Signal {
        Signal {
            id: time_ms.to_string(),
            time_ms,
            session: 1,
            event: event.into(),
            fields: fields.iter().map(|&(k, v)| (k.into(), v)).collect(),
        }
    }

    fn report() -> Signal {
        signal(1, "camera.Report", &[("connection", 3), ("lastFailure", 8)])
    }

    fn closed() -> Signal {
        signal(
            2,
            "receiver.ReadOffer",
            &[("connection", 3), ("stage", 6), ("detail", 3)],
        )
    }

    #[test]
    fn report_requires_matching_failed_attempt() {
        let mut t = Timeline::default();
        t.append(report());
        assert_eq!(t.view().alert, None);
        t.append(Signal {
            session: 2,
            ..closed()
        });
        t.append(closed());
        assert_eq!(t.view().alert, None);
        t.append(report());
        t.append(signal(
            2,
            "receiver.ReadOffer",
            &[("connection", 4), ("detail", 3)],
        ));
        assert_eq!(t.view().alert, None);
        for reset in [
            "receiver.Accepted",
            "receiver.VerifyOffer",
            "receiver.Authenticated",
            "Connect.paired",
            "Connect.forgotten",
        ] {
            t.append(report());
            t.append(signal(2, reset, &[]));
            t.append(closed());
            assert_eq!(t.view().alert, None);
        }
        t.append(report());
        t.append(closed());
        assert_eq!(t.view().alert.as_deref(), Some("phoneRejected"));
        t.clear();
        assert!(t.view().rows.is_empty());
        assert_eq!(t.view().alert.as_deref(), Some("phoneRejected"));
        t.append(signal(3, "receiver.VerifyOffer", &[("detail", 9)]));
        assert_eq!(t.view().alert.as_deref(), Some("cameraRejected"));
        t.append(signal(4, "receiver.Authenticated", &[]));
        assert_eq!(t.view().alert, None);
    }

    #[test]
    fn restore_replays_only_when_unsaved_and_excludes_week_old_rows() {
        let mut t = Timeline::default();
        let history = vec![closed(), report()];
        t.restore(history.clone(), None, WEEK_MS);
        assert_eq!(t.view().alert.as_deref(), Some("phoneRejected"));
        t.restore(history.clone(), Some(String::new()), WEEK_MS);
        assert_eq!(t.view().alert, None);
        t.restore(history.clone(), Some("cameraRejected".into()), WEEK_MS);
        assert_eq!(t.view().alert.as_deref(), Some("cameraRejected"));
        t.restore(history, None, WEEK_MS + 1);
        assert_eq!(t.view().rows.len(), 1);
        assert_eq!(t.view().alert, None);
    }

    #[test]
    fn summary_matches_reports_by_session_and_connection() {
        let mut t = Timeline::default();
        t.append(signal(0, "receiver.Accepted", &[("stage", 1)]));
        t.append(report());
        t.append(signal(2, "receiver.Authenticated", &[("stage", 9)]));
        t.append(signal(3, "receiver.Replied", &[("stage", 25)]));
        t.append(signal(4, "pc.registered", &[]));
        t.append(Signal {
            session: 2,
            ..report()
        });
        t.append(closed());
        t.append(signal(6, "network", &[]));
        let view = t.view();
        assert_eq!(view.recent_index, Some(1));
        assert_eq!(view.report_index, Some(2));
        assert_eq!(view.recent_report_index, Some(6));
        assert_eq!(view.last_contact_index, Some(3));
        assert_eq!(view.last_tcp_ms, Some(0));
        assert_eq!(view.last_pc_ms, Some(4));
        assert_eq!(view.last_authenticated_ms, Some(2));
        assert_eq!(view.last_receipt_ms, Some(3));
        let rows = view.rows;
        assert!(rows[1].errors && rows[1].immediate && !rows[1].camera);
        assert!(rows[2].camera && rows[2].errors && !rows[2].failure);
        assert_eq!(rows[2].prior_failure, "Phone proof rejected");
        assert!(rows[3].success && rows[3].camera);
    }

    #[test]
    fn progress_keeps_endpoints_and_filters_old_starts() {
        let mut t = Timeline::default();
        t.append(signal(
            0,
            "receiver.Benchmark",
            &[("stage", 31), ("value", 1), ("detail", 1)],
        ));
        assert!(t.view().rows[0].visible);
        for bytes in [0, 500, 1500000] {
            t.append(signal(
                bytes + 1,
                "pc.progress",
                &[("bytes", bytes), ("expected", 1500000), ("speed", 300)],
            ));
        }
        let rows = t.view().rows;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].detail, "PC AUTO SAVE · 1.50 MB · 300 KB/s");
        assert_eq!(rows[1].title, "Receiving photo");
        assert_eq!(rows[2].title, "Checking connection");
        assert!(!rows[2].visible);
    }

    #[test]
    fn benchmark_distinguishes_failed_acknowledgment_and_connection_check() {
        let row = signal(
            0,
            "receiver.Benchmark",
            &[
                ("stage", 31),
                ("value", 100),
                ("bytes", 100),
                ("detail", 2),
                ("elapsedUs", 50),
                ("speed", 2000),
            ],
        )
        .row(true);
        assert_eq!(row.title, "RAM benchmark · DONE send failed");
        assert_eq!(row.detail, "Timed out · 100 bytes · 50 µs · 2000 KB/s");
        let check = signal(1, "receiver.Benchmark", &[("stage", 31), ("value", 1)]).row(true);
        assert_eq!(check.title, "Connection check passed");
        assert!(check.connection_check && check.benchmark_done && check.immediate);
    }

    #[test]
    fn retains_newest_512() {
        let mut t = Timeline::default();
        for i in 0..=512 {
            t.append(signal(i, "launch", &[]));
        }
        let rows = t.view().rows;
        assert_eq!(rows.len(), 512);
        assert_eq!(rows[0].signal.time_ms, 512);
        assert_eq!(rows[511].signal.time_ms, 1);
    }
}
