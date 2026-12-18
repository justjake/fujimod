//! Shared diagnostic vocabulary. Never include event payloads or raw issue text.
use super::{Connect, Event, Inspect, LibraryEvent, PhotoInput, Screen, SettingsRoute, Tab};
use crate::browse::GalleryAction;
use std::collections::BTreeMap;

// The numeric phase IDs are part of the diagnostic format.
fn phase(status: &str) -> Option<(i64, &'static str, Option<&'static str>)> {
    Some(match status {
        "Stopping" => (0, "stopping", None),
        "Waiting for Photos access" => (1, "photosPermission", None),
        "Idle" => (2, "idle", None),
        "Listening" => (3, "listening", None),
        "Registered" => (5, "registered", Some("pc.registered")),
        "Connecting" => (6, "connecting", Some("pc.connecting")),
        "Choosing photos" => (7, "choosingPhotos", Some("pc.browsing")),
        "Importing" => (8, "importing", None),
        "Import complete" => (9, "complete", Some("pc.complete")),
        "Transfer failed" => (10, "failed", Some("pc.failed")),
        "Starting" => (11, "starting", None),
        _ => return None,
    })
}

pub(crate) fn pc_transition(
    status: &str,
    issue: Option<&str>,
    before: &str,
    old_issue: Option<&str>,
) -> Option<&'static str> {
    if issue.is_some() && issue != old_issue {
        return Some("pc.failed");
    }
    if status == before {
        return None;
    }
    phase(status)?.2
}

#[cfg(test)]
impl super::ConnectionScreen {
    pub(crate) fn pc_change(&self, previous: &Self) -> Option<&'static str> {
        if self.paired {
            return None;
        }
        pc_transition(
            &self.status,
            self.issue.as_deref(),
            &previous.status,
            previous.issue.as_deref(),
        )
    }
}

impl Screen {
    pub(crate) fn diagnostics(&self) -> BTreeMap<String, i64> {
        let c = &self.connection;
        let progress = if c.progress.is_finite() {
            (c.progress.clamp(0.0, 1.0) * 100.0) as i64
        } else {
            0
        };
        let mut values = BTreeMap::from([
            ("progress".into(), progress),
            ("pairing".into(), i64::from(c.pairing)),
            ("paired".into(), i64::from(c.paired)),
            ("pcAutoSave".into(), i64::from(!c.paired)),
            ("code".into(), i64::from(c.code)),
            ("enabled".into(), i64::from(c.enabled)),
            ("tracking".into(), i64::from(c.geo.tracking)),
            (
                "issue".into(),
                i64::from(c.issue.is_some() || self.issue.is_some()),
            ),
            ("historyVisible".into(), i64::from(self.history.is_some())),
            (
                "photoDetail".into(),
                i64::from(self.inspector.key.is_some()),
            ),
            (
                "history".into(),
                c.history.iter().map(|run| i64::from(run.total)).sum(),
            ),
            ("recovery".into(), c.recovery.len() as i64),
            ("gallery".into(), c.gallery.len() as i64),
            ("selected".into(), i64::from(c.selected)),
            ("choosing".into(), i64::from(c.reviewing)),
            ("ticking".into(), i64::from(self.ticking)),
            ("settingsDepth".into(), self.settings_path.len() as i64),
        ]);
        values.insert(self.tab.diagnostic_name().into(), 1);
        if let Some(route) = self.settings_path.last() {
            values.insert(route.diagnostic_name().into(), 1);
        }
        if let Some(action) = c.action.diagnostic_name() {
            values.insert(action.into(), 1);
        }
        let id = match phase(&c.status) {
            Some((id, name, _)) => {
                values.insert(name.into(), 1);
                id
            }
            None => -1,
        };
        values.insert("phase".into(), id);
        if let Some(message) = c.issue.as_deref() {
            let name = match message {
                "Allow access to add photos in Settings." => "photosDenied",
                "Check the hotspot password." => "passwordInvalid",
                "Check the hotspot name and password." => "hotspotInvalid",
                "Background time expired" => "backgroundExpired",
                "Location access denied" => "locationDenied",
                "Camera is busy." => "cameraBusy",
                _ => "otherError",
            };
            values.insert(name.into(), 1);
        }
        values
    }
}

impl Event {
    pub(crate) fn diagnostic_name(&self) -> Option<&'static str> {
        Some(match self {
            Self::Inspect(input) => input.diagnostic_name(),
            Self::Photo { input, .. } => input.diagnostic_name(),
            Self::Pulse => "Event.pulse",
            Self::Navigate(_) => "Event.navigate",
            Self::SelectCamera(_) => "Event.selectCamera",
            Self::OpenLibrary => "Event.openLibrary",
            Self::Back => "Event.back",
            Self::Library(input) => input.diagnostic_name(),
            Self::Connection(input) => return input.diagnostic_name(),
            Self::History => "Event.history",
            Self::Cleanup(_, true) => "Event.deleteImported",
            Self::Cleanup(_, false) => "Event.keepOriginals",
            Self::DismissCleanup => "Event.dismissCleanup",
            Self::HistoryPage(_) => "Event.historyPage",
            Self::Apply(_) => "Event.apply",
            Self::ResetStudio => "Event.resetStudio",
            Self::RefreshCamera(_) => "Event.refreshCamera",
            Self::AssetResult { .. } => "Event.assetResult",
            Self::Completed { .. } => "Event.completed",
            Self::Refreshed { .. } => "Event.refreshed",
            Self::Permission { .. } => "Event.permission",
            Self::Timeline(_) => return None,
        })
    }
}

impl Connect {
    fn diagnostic_name(&self) -> Option<&'static str> {
        Some(match self {
            Self::Launch(_) => "Connect.launch",
            Self::RestoreCameras(_)
            | Self::RenameCamera { .. }
            | Self::RestoreDirectory(_)
            | Self::RemoteContact { .. }
            | Self::SearchBodies(_)
            | Self::ChooseBody(_)
            | Self::AddCamera(_) => {
                return None;
            }
            Self::MovePairing { .. } => "Connect.movePairing",
            Self::ForgetRemote(_) => "Connect.forgetRemote",
            Self::InspectCamera(_) => "Connect.inspectCamera",
            Self::Start => "Connect.start",
            Self::Stop => "Connect.stop",
            Self::DecideRegistration { allow: true, .. } => "Connect.allowCamera",
            Self::DecideRegistration { allow: false, .. } => "Connect.declineCamera",
            Self::Pair => "Connect.pair",
            Self::ShowCode => "Connect.showCode",
            Self::SavePairing => "Connect.savePairing",
            Self::CancelPairing => "Connect.cancelPairing",
            Self::Forget(_) => "Connect.forget",
            Self::Code(_) => "Connect.code",
            Self::Paired(_) => "Connect.paired",
            Self::Forgotten => "Connect.forgotten",
            Self::Refresh => "Connect.refresh",
            Self::Ended => "Connect.ended",
            Self::Failure(_) => "Connect.failure",
            Self::LocationPermission(_) => "Connect.locationPermission",
            Self::GeoPower(_) => "Connect.geoPower",
            Self::Geotag(_) => "Connect.geotag",
            Self::Sample(_) => "Connect.sample",
            Self::Browse(input) => input.diagnostic_name(),
            Self::Retry(_) => "Connect.retry",
            Self::Check => "Connect.check",
            Self::Expired(_) => "Connect.expired",
            Self::RestorePeer(_) => "Connect.restorePeer",
            Self::DestinationDefaults { .. } | Self::EditDestination(_) => return None,
            Self::EditAddress(_) => "Connect.editAddress",
            Self::RestoreAddress(_)
            | Self::Route(_)
            | Self::ConfirmImports(_)
            | Self::RemoteWifi(_) => return None,
        })
    }
}

impl GalleryAction {
    fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::RestorePreview { .. } => "GalleryAction.restorePreview",
            Self::Toggle { .. } => "GalleryAction.toggle",
            Self::Rate { .. } => "GalleryAction.rate",
            Self::ClearSelection => "GalleryAction.clearSelection",
            Self::SelectAll { .. } => "GalleryAction.selectAll",
            Self::DownloadOne { .. } => "GalleryAction.downloadOne",
            Self::LoadMore { .. } => "GalleryAction.loadMore",
            Self::Download | Self::ImportAll { .. } => "GalleryAction.download",
        }
    }
}

impl PhotoInput {
    fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::Filter(_) => "PhotoInput.filter",
            Self::Select => "PhotoInput.select",
            Self::SelectVisible => "PhotoInput.selectVisible",
            Self::Tap(_) => "PhotoInput.tap",
            Self::Close => "PhotoInput.close",
            Self::Rate(_) => "PhotoInput.rate",
            Self::Protect => "PhotoInput.protect",
            Self::Download => "PhotoInput.download",
            Self::Trash => "PhotoInput.trash",
            Self::Pause => "PhotoInput.pause",
        }
    }
}

impl Inspect {
    fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::Open(_) => "Inspect.open",
            Self::Load => "Inspect.load",
            Self::Cancel => "Inspect.cancel",
            Self::Set(_) => "Inspect.set",
            Self::Remove => "Inspect.remove",
            Self::Close => "Inspect.close",
        }
    }
}

impl LibraryEvent {
    fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::Loaded { .. } => "LibraryEvent.loaded",
            Self::Imported { .. } => "LibraryEvent.imported",
            Self::Failure { .. } => "LibraryEvent.failure",
            Self::Search { .. } => "LibraryEvent.search",
            Self::Filter { .. } => "LibraryEvent.filter",
            Self::Open { .. } => "LibraryEvent.open",
            Self::New => "LibraryEvent.new",
            Self::Edit => "LibraryEvent.edit",
            Self::Remix => "LibraryEvent.remix",
            Self::Cancel => "LibraryEvent.cancel",
            Self::Change { .. } => "LibraryEvent.change",
            Self::Save => "LibraryEvent.save",
            Self::Saved { .. } => "LibraryEvent.saved",
            Self::Close => "LibraryEvent.close",
        }
    }
}

impl Tab {
    fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::Camera => "Tab.camera",
            Self::Record => "Tab.record",
            Self::Review => "Tab.review",
            Self::Settings => "Tab.settings",
        }
    }
}

impl SettingsRoute {
    fn diagnostic_name(&self) -> &'static str {
        match self {
            Self::Library => "SettingsRoute.library",
            Self::Detail => "SettingsRoute.detail",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{Companion, Model};
    use crux_core::App;

    fn screen() -> Screen {
        Companion::default().view(&Model::default())
    }

    #[test]
    fn screen_reports_only_the_top_route_and_numeric_state() {
        let mut view = screen();
        view.tab = Tab::Settings;
        view.settings_path = vec![SettingsRoute::Library, SettingsRoute::Detail];
        view.inspector.key = Some("private filename".into());
        view.history = Some(0);
        view.connection.selected = 3;
        view.connection.reviewing = true;
        view.connection.issue = Some("private message".into());
        let values = view.diagnostics();
        assert_eq!(values["settingsDepth"], 2);
        assert_eq!(values["selected"], 3);
        for key in [
            "Tab.settings",
            "SettingsRoute.detail",
            "Connect.start",
            "idle",
            "historyVisible",
            "photoDetail",
            "choosing",
            "issue",
            "otherError",
            "pcAutoSave",
        ] {
            assert_eq!(values[key], 1, "{key}");
        }
        for key in [
            "SettingsRoute.library",
            "worker",
            "private filename",
            "private message",
        ] {
            assert!(!values.contains_key(key), "{key}");
        }
        view.connection.issue = None;
        view.issue = Some("Camera is busy.".into());
        let values = view.diagnostics();
        assert_eq!(values["issue"], 1);
        assert!(!values.contains_key("cameraBusy"));
        view.connection.issue = view.issue.take();
        assert_eq!(view.diagnostics()["cameraBusy"], 1);
    }

    #[test]
    fn progress_truncates_after_clamping_and_ignores_nonfinite_values() {
        let mut view = screen();
        for (progress, percent) in [
            (-0.5, 0),
            (0.999, 99),
            (2.0, 100),
            (f64::INFINITY, 0),
            (f64::NAN, 0),
        ] {
            view.connection.progress = progress;
            assert_eq!(view.diagnostics()["progress"], percent);
        }
    }

    #[test]
    fn phase_ids_flags_and_pc_transitions_match_the_session() {
        let mut previous = screen().connection;
        previous.status.clear();
        let mut view = screen();
        for (id, (status, flag, change)) in [
            ("Stopping", "stopping", None),
            ("Waiting for Photos access", "photosPermission", None),
            ("Idle", "idle", None),
            ("Listening", "listening", None),
            ("Registered", "registered", Some("pc.registered")),
            ("Connecting", "connecting", Some("pc.connecting")),
            ("Choosing photos", "choosingPhotos", Some("pc.browsing")),
            ("Importing", "importing", None),
            ("Import complete", "complete", Some("pc.complete")),
            ("Transfer failed", "failed", Some("pc.failed")),
            ("Starting", "starting", None),
        ]
        .into_iter()
        .enumerate()
        {
            view.connection.status = status.into();
            let values = view.diagnostics();
            // Phase 4 was the separate registration worker.
            assert_eq!(values["phase"], id as i64 + i64::from(id >= 4));
            assert_eq!(values[flag], 1);
            assert_eq!(view.connection.pc_change(&previous), change);
            assert_eq!(view.connection.pc_change(&view.connection), None);
        }
        view.connection.status = "Unknown".into();
        let values = view.diagnostics();
        assert_eq!(values["phase"], -1);
        assert!(!values.contains_key("starting"));
        assert_eq!(view.connection.pc_change(&previous), None);
    }

    #[test]
    fn new_pc_issue_takes_priority_over_status_change() {
        let mut previous = screen().connection;
        let mut next = screen().connection;
        next.status = "Connecting".into();
        next.issue = Some("failure".into());
        assert_eq!(next.pc_change(&previous), Some("pc.failed"));
        previous.issue = next.issue.clone();
        assert_eq!(next.pc_change(&previous), Some("pc.connecting"));
        next.issue = Some("different failure".into());
        assert_eq!(next.pc_change(&previous), Some("pc.failed"));
        next.paired = true;
        assert_eq!(next.pc_change(&previous), None);
    }

    #[test]
    fn nested_events_use_the_leaf_name_without_payloads() {
        for (event, name) in [
            (Event::SelectCamera("body".into()), "Event.selectCamera"),
            (Event::Inspect(Inspect::Open("file".into())), "Inspect.open"),
            (
                Event::Photo {
                    camera: "body".into(),
                    input: PhotoInput::SelectVisible,
                },
                "PhotoInput.selectVisible",
            ),
            (
                Event::Library(LibraryEvent::Search {
                    text: "query".into(),
                }),
                "LibraryEvent.search",
            ),
            (
                Event::Connection(Connect::EditAddress("address".into())),
                "Connect.editAddress",
            ),
            (
                Event::Connection(Connect::Browse(GalleryAction::Toggle { handle: 42 })),
                "GalleryAction.toggle",
            ),
        ] {
            assert_eq!(event.diagnostic_name(), Some(name));
        }
    }
}
