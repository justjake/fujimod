//! Semantic screens and actions. Shells choose native layouts and icon assets.
use crate::{
    Phase, View,
    app::{Action, Model, Receipt, Run, Tab},
};
use serde::Serialize;

#[derive(Serialize)]
pub struct Destination {
    id: Tab,
    title: &'static str,
    icon: &'static str,
}

#[derive(Serialize)]
pub struct Control {
    action: Action,
    title: String,
    icon: &'static str,
    enabled: bool,
    checked: Option<bool>,
}
fn button(action: Action, title: impl Into<String>, icon: &'static str, enabled: bool) -> Control {
    Control {
        action,
        title: title.into(),
        icon,
        enabled,
        checked: None,
    }
}
#[derive(Serialize)]
pub struct Section {
    value: Option<(&'static str, String)>,
    title: &'static str,
    controls: Vec<Control>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoView {
    id: String,
    info: bool,
    previous: Control,
    next: Control,
    position: String,
    editing: bool,
    loading: bool,
    issue: Option<String>,
    full_size: Option<Control>,
    edit: Option<Control>,
    remove: Option<Control>,
    save: Control,
    cancel: Control,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppView {
    pub receiver: View,
    destinations: Vec<Destination>,
    tab: Tab,
    settings: Vec<Section>,
    camera: Option<String>,
    illustration: &'static str,
    destination: String,
    status: String,
    primary: Control,
    progress: Option<f64>,
    geotag: Control,
    issue: Option<String>,
    hint: Option<String>,
    activity: bool,
    log: Vec<String>,
    sources: Vec<Control>,
    imported: bool,
    waiting: String,
    offer: Option<Control>,
    gallery_controls: Vec<Control>,
    page: String,
    pub history_version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipts: Option<std::sync::Arc<Vec<Receipt>>>,
    detail: Option<PhotoView>,
    slots: Vec<String>,
}

impl Model {
    pub fn view(&self) -> AppView {
        use Action::*;
        let registered = self.camera.is_some();
        let idle = self.run == Run::Idle;
        let ready = matches!(self.status.phase, Phase::Listening | Phase::Complete)
            && self.run == Run::Running;
        let status = match self.run {
            Run::Stopping => "Stopping…".into(),
            Run::Permission => "Checking Photos access…".into(),
            Run::Idle if !registered => "Register camera".into(),
            Run::Idle => "Start receiving".into(),
            Run::Running => match self.status.phase {
                Phase::Registering => "Waiting for camera".into(),
                Phase::Connecting => "Connecting".into(),
                Phase::Browsing => "Choosing photos".into(),
                Phase::Importing if self.status.total == 0 => "Checking photos".into(),
                Phase::Importing => {
                    format!("Saving {} of {}", self.status.saved, self.status.total)
                }
                Phase::Registered => "Registered".into(),
                _ => "Ready to receive".into(),
            },
        };
        let start = || {
            button(
                if registered { Start } else { Register },
                if registered {
                    "Start receiving"
                } else {
                    "Register camera"
                },
                if registered { "play" } else { "add" },
                true,
            )
        };
        let primary = if idle {
            start()
        } else {
            button(Stop, "Stop", "stop", self.run != Run::Stopping)
        };
        let issue = self.issue.clone().or_else(|| self.location_issue.clone());
        let hint = if issue.is_some() {
            None
        } else if !registered || self.status.phase == Phase::Registering {
            Some(if self.hotspot {
                "Turn on Personal Hotspot. On the camera, open PC AUTO SAVE SETTING and select this hotspot."
            } else {
                "On the camera, open PC AUTO SAVE SETTING and select the same Wi-Fi network as this device."
            }.into())
        } else if ready && self.history.is_empty() {
            Some(format!(
                "On the camera, open PLAYBACK MENU → PC AUTO SAVE and select {}.",
                self.name
            ))
        } else {
            None
        };
        let offer = if ready {
            Some(button(
                Choose,
                if self.status.choose {
                    "Cancel"
                } else {
                    "Choose photos"
                },
                "select",
                true,
            ))
        } else if idle {
            Some(start())
        } else {
            None
        };
        let waiting = if !registered {
            "No camera registered".into()
        } else if self.status.choose {
            "Waiting for camera".into()
        } else if ready {
            self.camera.clone().unwrap_or_default()
        } else {
            status.clone()
        };
        let mut gallery_controls = vec![];
        let mut page = String::new();
        if let Some((count, label)) = self.status.gallery_info() {
            page = label;
            let mut add = |action, title, icon| {
                gallery_controls.push(button(
                    action,
                    title,
                    icon,
                    self.run == Run::Running && self.status.action(action, None).is_some(),
                ))
            };
            add(Done, String::from("Done"), "dismiss");
            if !page.is_empty() {
                add(Previous, "Previous".into(), "previous");
                add(Next, "Next".into(), "next");
            }
            add(
                Download,
                if count == 0 {
                    "Import".into()
                } else {
                    format!("Import {count}")
                },
                "download",
            );
        }
        let detail = self.detail.as_ref().and_then(|d| {
            let r = self.history.iter().find(|r| r.item.id == d.id)?;
            Some(PhotoView {
                id: d.id.clone(),
                info: d.info,
                previous: button(
                    PreviousPhoto,
                    "Previous photo",
                    "previous",
                    self.adjacent(d, PreviousPhoto).is_some(),
                ),
                next: button(
                    NextPhoto,
                    "Next photo",
                    "next",
                    self.adjacent(d, NextPhoto).is_some(),
                ),
                position: format!(
                    "{} of {}",
                    self.history.iter().position(|r| r.item.id == d.id)? + 1,
                    self.history.len()
                ),
                editing: d.editing,
                loading: d.loading,
                issue: d.issue.clone(),
                full_size: (r.full_size_asset().is_some() && !d.available).then(|| {
                    if d.loading {
                        button(CancelFetch, "Cancel loading", "dismiss", true)
                    } else {
                        button(FullSize, "View full size", "expand", true)
                    }
                }),
                edit: d.editable.then(|| {
                    button(
                        EditLocation,
                        if d.located {
                            "Adjust location"
                        } else {
                            "Add location"
                        },
                        "location",
                        !d.loading,
                    )
                }),
                remove: d
                    .located
                    .then(|| button(RemoveLocation, "Remove location", "remove", d.editing)),
                save: button(SaveLocation, "Save", "save", d.center.is_some()),
                cancel: button(CancelLocation, "Cancel", "dismiss", true),
            })
        });
        AppView {
            receiver: self.status.project(self.run == Run::Running),
            tab: self.tab,
            destinations: vec![
                Destination {
                    id: Tab::Camera,
                    title: "Camera",
                    icon: "camera",
                },
                Destination {
                    id: Tab::Photos,
                    title: "Photos",
                    icon: "photos",
                },
                Destination {
                    id: Tab::Settings,
                    title: "Settings",
                    icon: "settings",
                },
                Destination {
                    id: Tab::Recipes,
                    title: "Recipes",
                    icon: "recipes",
                },
            ],
            settings: vec![
                Section {
                    title: "PC AUTO SAVE",
                    value: Some(("Destination", self.name.clone())),
                    controls: vec![button(Register, "Register camera", "camera", idle)],
                },
                Section {
                    title: "Requires FujiMod",
                    value: None,
                    controls: vec![
                        button(
                            TransferWhileShooting,
                            "Transfer while shooting",
                            "transfer",
                            false,
                        ),
                        button(ShootingSettings, "Shooting settings", "adjust", false),
                        button(Install, "FujiMod", "external", true),
                    ],
                },
            ],
            camera: self.camera.clone(),
            illustration: if self
                .camera
                .as_ref()
                .is_some_and(|s| s.to_uppercase().contains("X100T"))
            {
                "X100T"
            } else {
                "X70"
            },
            destination: self.name.clone(),
            status,
            primary,
            progress: (self.status.phase == Phase::Importing).then_some(self.status.fraction),
            geotag: Control {
                checked: Some(self.wanted),
                ..button(
                    Geotag,
                    "Geotag photos",
                    if self.tracking {
                        "tracking"
                    } else {
                        "location"
                    },
                    true,
                )
            },
            issue,
            hint,
            activity: self.activity,
            log: if self.activity {
                self.log.iter().rev().cloned().collect()
            } else {
                Vec::new()
            },
            sources: vec![
                button(OnCamera, "On Camera", "camera", true),
                button(Imported, "Imported", "photos", true),
            ],
            imported: self.imported,
            waiting,
            offer,
            gallery_controls,
            page,
            history_version: self.history_version,
            receipts: Some(self.history.clone()),
            detail,
            slots: if registered {
                (1..=7).map(|n| format!("C{n}")).collect()
            } else {
                vec![]
            },
        }
    }
}
