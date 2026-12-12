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
    pub saved: f64,
    pub tagged: bool,
    #[serde(rename = "assetID")]
    pub asset_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Register,
    Start,
    Stop,
    Geotag,
    Activity,
    Dismiss,
    OnCamera,
    Imported,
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
    EditLocation,
    CancelLocation,
    SaveLocation,
    RemoveLocation,
    FullSize,
    CancelFetch,
    PreviousPhoto,
    NextPhoto,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Input {
    Refresh,
    Launch {
        name: String,
        #[serde(default)]
        hotspot: bool,
        camera: Option<String>,
        resume: bool,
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
        granted: bool,
    },
    Asset {
        id: String,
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
#[serde(tag = "effect", rename_all = "camelCase")]
pub enum Operation {
    LoadHistory,
    AuthorizePhotos {
        run: u64,
    },
    Receive {
        run: u64,
        camera: Option<String>,
    },
    Stop,
    Preferences {
        camera: Option<String>,
        resume: bool,
    },
    Gallery {
        input: browse::Action,
    },
    AuthorizeLocation,
    Track {
        enabled: bool,
    },
    Matched {
        fix: Option<Fix>,
    },
    OpenUrl {
        url: String,
    },
    CancelFetch,
    Fetch {
        id: String,
    },
    SetLocation {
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

#[derive(Default)]
pub struct Detail {
    pub id: String,
    pub info: bool,
    pub editing: bool,
    pub loading: bool,
    pub available: bool,
    pub editable: bool,
    pub located: bool,
    pub center: Option<[f64; 2]>,
    pub issue: Option<String>,
}

#[derive(Default)]
pub struct Model {
    pub status: View,
    pub tab: Tab,
    pub imported: bool,
    pub camera: Option<String>,
    pub name: String,
    pub hotspot: bool,
    pub run: Run,
    generation: u64,
    pub issue: Option<String>,
    pub history: Arc<Vec<Receipt>>,
    pub history_version: u64,
    pub detail: Option<Detail>,
    pub activity: bool,
    can_read: bool,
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
        if self.run != Run::Idle || (!register && self.camera.is_none()) {
            return;
        }
        self.generation += 1;
        let run = self.generation;
        self.issue = None;
        if register {
            self.tab = Tab::Camera;
            self.run = Run::Running;
            self.status.receive(Event::Listen(true));
            ops.push(Operation::Receive { run, camera: None });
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

    pub fn update(&mut self, input: Input, ops: &mut Vec<Operation>) {
        use Input::*;
        match input {
            Launch {
                name,
                hotspot,
                camera,
                resume,
            } if !self.launched => {
                self.launched = true;
                self.name = name;
                self.hotspot = hotspot;
                self.camera = camera;
                ops.push(Operation::LoadHistory);
                if resume {
                    self.begin(false, ops);
                }
            }
            Navigate { tab } => {
                self.tab = tab;
                self.detail = None;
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
                self.record("Receiver stopped".into());
                if registered {
                    self.begin(false, ops);
                }
            }
            Failure { message } => self.issue = Some(message),
            History { items } => {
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
            PhotoAccess { granted } => self.can_read = granted,
            Asset {
                id,
                available,
                editable,
                located,
                error,
            } => {
                if let Some(d) = &mut self.detail
                    && d.id == id
                    && d.loading
                {
                    d.loading = false;
                    d.available = available;
                    d.editable = editable;
                    d.located = located;
                    d.issue = error;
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

    pub fn adjacent(&self, d: &Detail, action: Action) -> Option<&Receipt> {
        let index = self.history.iter().position(|r| r.item.id == d.id)?;
        match action {
            Action::NextPhoto => self.history.get(index + 1),
            Action::PreviousPhoto => self.history.get(index.checked_sub(1)?),
            _ => None,
        }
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
            Register => self.begin(true, ops),
            Start => self.begin(false, ops),
            Stop if matches!(self.run, Run::Running | Run::Permission) => {
                ops.push(self.preferences(false));
                if self.run == Run::Permission {
                    self.run = Run::Idle;
                } else {
                    self.run = Run::Stopping;
                    ops.push(Operation::Stop);
                }
            }
            Geotag => {
                self.location_issue = None;
                if self.wanted {
                    self.stop_tracking(ops);
                } else {
                    self.wanted = true;
                    ops.push(Operation::AuthorizeLocation);
                }
            }
            Activity => self.activity = true,
            Dismiss => self.activity = false,
            Imported | OnCamera => self.imported = action == Imported,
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
                let Some(r) = item else {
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
                if self.can_read {
                    detail.fetch(r, ops);
                }
                self.detail = Some(detail);
            }
            Close => self.detail = None,
            CancelFetch => {
                if let Some(d) = &mut self.detail
                    && d.loading
                    && !d.available
                {
                    d.loading = false;
                    ops.push(Operation::CancelFetch);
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
                    d.info = !d.info;
                    return;
                }
                let Some(asset) = &r.asset_id else {
                    return;
                };
                match action {
                    FullSize => d.fetch(r, ops),
                    EditLocation if d.editable && !d.loading => {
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
                        d.loading = true;
                        ops.push(Operation::SetLocation {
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
            Choose | Done | Next | Previous | Toggle | Download if self.run == Run::Running => {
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
    fn fetch(&mut self, receipt: &Receipt, ops: &mut Vec<Operation>) {
        if !self.loading
            && !self.available
            && let Some(id) = receipt.full_size_asset()
        {
            self.issue = None;
            self.loading = true;
            ops.push(Operation::Fetch { id: id.clone() });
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
        send(app, json!({"event":"invoke","action":action}))
    }
    fn view(frame: Frame) -> Value {
        serde_json::to_value(frame.view).unwrap()
    }
    fn launch(app: &Application) -> Frame {
        send(
            app,
            json!({"event":"launch","name":"FUJI-TEST","camera":"X70","resume":true}),
        )
    }

    #[test]
    fn stopping_during_authorization_invalidates_late_results() {
        let app = Application::default();
        assert!(matches!(
            launch(&app).effects[..],
            [
                Operation::LoadHistory,
                Operation::AuthorizePhotos { run: 1 }
            ]
        ));
        assert!(launch(&app).effects.is_empty());
        invoke(&app, "stop");
        let grant = |run| send(&app, json!({"event":"permission","granted":true,"run":run}));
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
            Some(Operation::Stop)
        ));
        assert!(invoke(&app, "stop").effects.is_empty());
        assert_eq!(
            view(send(&app, json!({"event":"ended","run":1})))["primary"]["enabled"],
            false
        );
        assert_eq!(
            view(send(&app, json!({"event":"ended","run":2})))["primary"]["action"],
            "start"
        );
    }

    #[test]
    fn registration_and_menu_state_survive_worker_replacement() {
        let app = Application::default();
        let frame = invoke(&app, "register");
        assert!(matches!(
            frame.effects[..],
            [Operation::Receive {
                run: 1,
                camera: None
            }]
        ));
        assert_eq!(view(frame)["settings"][0]["controls"][0]["enabled"], false);
        app.dispatch(Event::Registered("X100T".into()));
        let end = send(&app, json!({"event":"ended","run":1}));
        assert!(matches!(
            end.effects[..],
            [
                Operation::Preferences { .. },
                Operation::AuthorizePhotos { run: 2 }
            ]
        ));
        send(&app, json!({"event":"navigate","tab":"photos"}));
        let frame = send(&app, json!({"event":"permission","run":2,"granted":true}));
        assert!(
            matches!(frame.effects.last(),Some(Operation::Receive {camera:Some(c),..}) if c=="X100T")
        );
        let v = view(frame);
        assert_eq!(v["tab"], "photos");
        assert_eq!(v["slots"][6], "C7");
        assert_eq!(v["illustration"], "X100T");
        assert_eq!(v["destinations"].as_array().unwrap().len(), 4);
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
        assert_eq!(finish(0)["imported"], false);
        assert_eq!(finish(1)["imported"], true);
        invoke(&app, "onCamera");
        assert_eq!(finish(0)["imported"], false);
        let item = json!({"item":{"id":"one","camera":"X70","photo":{"filename":"x.jpg","capture_date":"20261212T105959","size":33}},"saved":10.0,"tagged":false});
        send(&app, json!({"event":"saved","item":item}));
        let v = view(send(&app, json!({"event":"history","items":[item]})));
        assert_eq!(v["receipts"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn photo_navigation_uses_current_identity_and_ignores_late_asset_results() {
        let app = Application::default();
        let receipt = |id: &str, saved| json!({"item":{"id":id,"camera":"X70","photo":{"filename":"x.jpg","capture_date":"","size":1}},"assetID":id,"saved":saved,"tagged":false});
        send(
            &app,
            json!({"event":"history","items":[receipt("first",2),receipt("second",1)]}),
        );
        let first = send(&app, json!({"event":"invoke","action":"open","id":"first"}));
        assert!(first.effects.is_empty());
        assert_eq!(view(first)["detail"]["previous"]["enabled"], false);
        send(&app, json!({"event":"photoAccess","granted":true}));
        let page = invoke(&app, "nextPhoto");
        assert!(matches!(page.effects.as_slice(),[Operation::Fetch{id}] if id == "second"));
        let current = view(send(
            &app,
            json!({"event":"asset","id":"first","available":true,"editable":true,"located":true}),
        ));
        assert_eq!(current["detail"]["loading"], true);
        assert_eq!(current["detail"]["next"]["enabled"], false);
        assert_eq!(current["detail"]["fullSize"]["action"], "cancelFetch");
        assert!(matches!(
            invoke(&app, "cancelFetch").effects[..],
            [Operation::CancelFetch]
        ));
        let late = view(send(
            &app,
            json!({"event":"asset","id":"second","available":true,"editable":true,"located":false}),
        ));
        assert_eq!(late["detail"]["fullSize"]["action"], "fullSize");
        assert!(late["detail"]["edit"].is_null());
        assert_eq!(view(invoke(&app, "nextPhoto"))["detail"]["id"], "second");
        assert_eq!(view(invoke(&app, "previousPhoto"))["detail"]["id"], "first");
    }

    #[test]
    fn geotags_match_only_usable_samples_in_the_active_outing() {
        let app = Application::default();
        invoke(&app, "geotag");
        send(&app, json!({"event":"locationPermission","granted":true}));
        for (time, accuracy) in [(0, 25), (120, 250), (128, -1), (134, 5500)] {
            send(
                &app,
                json!({"event":"location","fix":{"time":time,"accuracy":accuracy,"latitude":30,"longitude":15}}),
            );
        }
        let closest = |time| match &send(&app, json!({"event":"match","time":time})).effects[0] {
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
