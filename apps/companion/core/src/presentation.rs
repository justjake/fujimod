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
    heading: &'static str,
    icon: &'static str,
}

#[derive(Clone, Serialize)]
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
pub struct GalleryControls {
    done: Control,
    toggle: Action,
    paging: Option<Paging>,
    download: Control,
}

#[derive(Serialize)]
struct Paging {
    previous: Control,
    position: String,
    next: Control,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum Value {
    Text { value: String },
    CameraTime { value: String },
    Timestamp { value: f64 },
    Bytes { value: u32 },
}
#[derive(Serialize)]
struct Metadata {
    title: &'static str,
    value: Value,
}

fn paired_label(model: Option<&str>) -> String {
    model.map_or_else(
        || "FujiMod Camera".into(),
        |name| format!("FUJIFILM {name}"),
    )
}

fn illustration(name: &str) -> Option<&'static str> {
    let upper = name.to_ascii_uppercase();
    upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|word| match word {
            "X70" => Some("X70"),
            "X100T" => Some("X100T"),
            _ => None,
        })
}

fn metadata(r: &Receipt) -> Vec<Metadata> {
    use Value::*;
    let mut rows = vec![Metadata {
        title: "Camera",
        value: Text {
            value: if r.model.is_some() || r.item.camera.starts_with("pair/") {
                paired_label(r.model.as_deref())
            } else {
                r.item.camera.clone()
            },
        },
    }];
    if let Some(shot) = &r.shooting {
        let mut add = |title, value| {
            rows.push(Metadata {
                title,
                value: Text { value },
            })
        };
        if let Some(lens) = &shot.lens {
            add("Lens", lens.clone());
        }
        if let Some(film) = &shot.film {
            add("Film simulation", film.clone());
        }
        if let Some([w, h]) = shot.dimensions {
            add("Dimensions", format!("{w} × {h}"));
        }
    }
    rows.extend([
        Metadata {
            title: "Captured",
            value: CameraTime {
                value: r.item.photo.capture_date.clone(),
            },
        },
        Metadata {
            title: "Saved",
            value: Timestamp { value: r.saved },
        },
        Metadata {
            title: "Size",
            value: Bytes {
                value: r.item.photo.size,
            },
        },
        Metadata {
            title: "Geotag at import",
            value: Text {
                value: if r.tagged { "Added" } else { "None" }.into(),
            },
        },
    ]);
    rows
}

#[derive(Serialize)]
struct PhotoPage {
    id: String,
    offset: i8,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoView {
    pages: Vec<PhotoPage>,
    id: String,
    info: Control,
    metadata: Vec<Metadata>,
    exposure: Vec<crate::shooting::Reading>,
    immersive: bool,
    chrome: Control,
    close: Action,
    location_title: &'static str,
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
struct Recovery {
    id: String,
    title: String,
    message: &'static str,
    check: Option<Control>,
    retry: Control,
}

#[derive(Serialize)]
struct PairingView {
    title: &'static str,
    code: bool,
    instruction: &'static str,
    name: &'static str,
    password: &'static str,
    submit: Control,
    cancel: Control,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppView {
    pub receiver: View,
    destinations: Vec<Destination>,
    tab: Tab,
    settings: Vec<Section>,
    recovery: Vec<Recovery>,
    camera: Option<String>,
    illustration: Option<&'static str>,
    destination: String,
    status: String,
    primary: Control,
    primary_row: bool,
    setup: Option<PairingView>,
    alternative: Option<Control>,
    progress: Option<f64>,
    geotag: Control,
    issue: Option<String>,
    hint: Option<String>,
    activity: bool,
    activity_button: Control,
    dismiss: Action,
    recent: Vec<String>,
    show_imports: Control,
    last_import: &'static str,
    open: Action,
    source_label: &'static str,
    no_imports: &'static str,
    connection: String,
    recipes: Option<crate::recipes::Browser>,
    log: Vec<String>,
    sources: Vec<Control>,
    source: Action,
    waiting: String,
    offer: Option<Control>,
    gallery_controls: Option<GalleryControls>,
    pub history_version: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipts: Option<std::sync::Arc<Vec<Receipt>>>,
    detail: Option<PhotoView>,
}

impl Model {
    fn recovery(&self) -> Vec<Recovery> {
        use crate::app::ReadAccess;
        self.interrupted.iter()
            .filter(|pending| Some(&pending.item.camera) == self.camera.as_ref())
            .map(|pending| Recovery {
                id: pending.token.clone(),
                title: pending.item.photo.filename.clone(),
                message: match self.read_access {
                    ReadAccess::Full => "Couldn’t find this import in Photos. Check for a copy before importing again.",
                    ReadAccess::Limited => "This photo wasn’t found in the selection shared with FujiMod. Importing again could create a duplicate.",
                    _ => "This photo may already be in Photos. Importing it again could create a duplicate.",
                },
                check: (self.read_access == ReadAccess::Undetermined)
                    .then(|| button(Action::CheckImport, "Check Photos", "photos", !self.checking)),
                retry: button(Action::AllowReimport, "Allow Reimport", "download", !self.checking),
            })
            .collect()
    }

    pub fn view(&self) -> AppView {
        use Action::*;
        let registered = self.camera.is_some();
        let camera = if self.live {
            let model = self
                .history
                .iter()
                .filter(|r| self.camera.as_ref() == Some(&r.item.camera))
                .find_map(|r| r.model.as_deref());
            Some(paired_label(model))
        } else {
            self.camera.clone()
        };
        let recent: Vec<_> = self
            .history
            .iter()
            .filter(|r| self.camera.as_ref() == Some(&r.item.camera))
            .take(6)
            .map(|r| r.item.id.clone())
            .collect();
        let idle = self.run == Run::Idle;
        let ready = matches!(self.status.phase, Phase::Listening | Phase::Complete)
            && self.run == Run::Running;
        let status = match self.run {
            Run::Stopping => "Stopping…".into(),
            Run::Permission => "Checking Photos access…".into(),
            Run::Idle if self.hotspot && !registered => "Pair Camera".into(),
            Run::Idle if !registered => "Register camera".into(),
            Run::Idle => "Start receiving".into(),
            Run::Running => match self.status.phase {
                Phase::Registering => "Waiting for camera".into(),
                Phase::Connecting => "Connecting".into(),
                Phase::Browsing => "Choosing photos".into(),
                Phase::Importing if self.live => "Saving photo".into(),
                Phase::Importing if self.status.total == 0 => "Checking photos".into(),
                Phase::Importing => {
                    format!("Saving {} of {}", self.status.saved, self.status.total)
                }
                Phase::Registered => "Registered".into(),
                _ if self.live && self.suspends && !self.tracking => "Keep app open".into(),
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
        let pair = || button(Pair, "Pair Camera", "qr", idle && self.setup.is_none());
        let primary = if idle && self.hotspot && !registered {
            pair()
        } else if idle {
            start()
        } else {
            button(Stop, "Stop", "stop", self.run != Run::Stopping)
        };
        let issue = self.issue.clone().or_else(|| self.location_issue.clone());
        let hint = if issue.is_some() || self.live || (self.hotspot && !registered && idle) {
            None
        } else if !registered || self.status.phase == Phase::Registering {
            Some(if self.hotspot {
                "Turn on Personal Hotspot. On the camera, open PC AUTO SAVE SETTING and select this hotspot."
            } else {
                "On the camera, open PC AUTO SAVE SETTING and select the same Wi-Fi network as this device."
            }.into())
        } else if ready && recent.is_empty() {
            Some(format!(
                "On the camera, open PLAYBACK MENU → PC AUTO SAVE and select {}.",
                self.name
            ))
        } else {
            None
        };
        let offer = if self.live {
            None
        } else if ready {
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
            camera.clone().unwrap_or_default()
        } else {
            status.clone()
        };
        let gallery_controls = self.status.gallery_info().map(|(count, position)| {
            let control = |action, title: String, icon| {
                button(
                    action,
                    title,
                    icon,
                    self.run == Run::Running && self.status.action(action, None).is_some(),
                )
            };
            GalleryControls {
                done: control(Done, "Done".into(), "dismiss"),
                toggle: Toggle,
                paging: (!position.is_empty()).then(|| Paging {
                    previous: control(Previous, "Previous".into(), "previous"),
                    position,
                    next: control(Next, "Next".into(), "next"),
                }),
                download: control(
                    Download,
                    if count == 0 {
                        "Import".into()
                    } else {
                        format!("Import {count}")
                    },
                    "download",
                ),
            }
        });
        let detail = self.detail.as_ref().and_then(|d| {
            let index = self.history.iter().position(|r| r.item.id == d.id)?;
            let r = &self.history[index];
            // Only the immediate neighbors need decoded previews for interactive paging.
            let pages = (-1_i8..=1)
                .filter_map(|offset| {
                    let i = index.checked_add_signed(isize::from(offset))?;
                    Some(PhotoPage {
                        id: self.history.get(i)?.item.id.clone(),
                        offset,
                    })
                })
                .collect();
            Some(PhotoView {
                pages,
                id: d.id.clone(),
                info: Control {
                    checked: Some(d.info),
                    ..button(
                        Info,
                        "Info",
                        if d.info { "infoFilled" } else { "info" },
                        true,
                    )
                },
                exposure: r
                    .shooting
                    .as_ref()
                    .filter(|_| d.info)
                    .map(|s| s.exposure())
                    .unwrap_or_default(),
                metadata: if d.info { metadata(r) } else { vec![] },
                chrome: button(
                    ToggleChrome,
                    if d.immersive {
                        "Show controls"
                    } else {
                        "Hide controls"
                    },
                    "expand",
                    !d.editing,
                ),
                immersive: d.immersive,
                close: Close,
                location_title: "Photo location",
                previous: button(PreviousPhoto, "Previous photo", "previous", index > 0),
                next: button(
                    NextPhoto,
                    "Next photo",
                    "next",
                    index + 1 < self.history.len(),
                ),
                position: format!("{} of {}", index + 1, self.history.len()),
                editing: d.editing,
                loading: d.task.is_some(),
                issue: d.issue.clone(),
                full_size: (r.full_size_asset().is_some() && !d.available).then(|| {
                    if d.task.is_some() {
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
                        d.task.is_none(),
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
                    heading: "Camera",
                    icon: "camera",
                },
                Destination {
                    id: Tab::Photos,
                    title: "Photos",
                    heading: "Photos",
                    icon: "photos",
                },
                Destination {
                    id: Tab::Settings,
                    title: "Settings",
                    heading: "Camera Settings",
                    icon: "settings",
                },
                Destination {
                    id: Tab::Recipes,
                    title: "Recipes",
                    heading: "Recipes",
                    icon: "recipes",
                },
            ],
            recovery: self.recovery(),
            settings: if self.live {
                vec![Section {
                    title: "FujiMod",
                    value: camera
                        .clone()
                        .map(|camera| ("Transfer while shooting", camera)),
                    controls: if self.hotspot && registered {
                        vec![
                            primary.clone(),
                            button(
                                Forget,
                                "Forget Camera",
                                "remove",
                                idle && self.pairing.is_none(),
                            ),
                        ]
                    } else {
                        vec![primary.clone()]
                    },
                }]
            } else {
                vec![
                    Section {
                        title: "PC AUTO SAVE",
                        value: Some(("Destination", self.name.clone())),
                        controls: if idle {
                            vec![button(Register, "Register camera", "camera", true)]
                        } else {
                            vec![button(Register, "Register camera", "camera", false), primary.clone()]
                        },
                    },
                    Section {
                        title: "Requires FujiMod",
                        value: None,
                        controls: self.hotspot.then(pair).into_iter().chain([
                            button(
                                TransferWhileShooting,
                                "Transfer while shooting",
                                "transfer",
                                false,
                            ),
                            button(ShootingSettings, "Shooting settings", "adjust", false),
                            button(Install, "FujiMod", "external", true),
                        ]).collect(),
                    },
                ]
            },
            illustration: camera.as_deref().and_then(illustration),
            camera,
            destination: self.name.clone(),
            status,
            setup: self.setup.map(|stage| {
                let code = stage == crate::app::Setup::Code;
                PairingView {
                    title: "Pair Camera",
                    code,
                    instruction: if code {
                        "On the camera, open DRIVE → QR CODE SCANNER. Scan this code and select PAIR. Tap Done when the camera confirms."
                    } else {
                        "In Settings → Personal Hotspot, turn on Allow Others to Join and Maximize Compatibility if available."
                    },
                    name: "Hotspot name (iPhone name)",
                    password: "Wi-Fi password",
                    submit: if code {
                        button(ConfirmPairing, "Done", "save", self.pairing.is_none())
                    } else {
                        button(ShowCode, "Show QR Code", "qr", self.pairing.is_none())
                    },
                    cancel: button(CancelPairing, "Cancel", "dismiss", true),
                }
            }),
            alternative: (idle && self.hotspot && !registered)
                .then(|| button(Register, "Register for PC AUTO SAVE", "transfer", true)),
            primary_row: idle,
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
            activity_button: button(Activity, "Session activity", "activity", true),
            dismiss: Dismiss,
            recent,
            show_imports: button(ShowImports, "All imports", "next", true),
            last_import: "Last import",
            open: Open,
            source_label: "Source",
            no_imports: "No imports",
            connection: if self.live || (idle && self.hotspot && !registered) {
                "Transfer while shooting".into()
            } else {
                format!("PC AUTO SAVE · {}", self.name)
            },
            recipes: (self.tab == Tab::Recipes).then(|| self.recipes.view(registered)),
            log: if self.activity {
                self.log.iter().rev().cloned().collect()
            } else {
                Vec::new()
            },
            sources: if self.live {
                vec![button(Imported, "Imported", "photos", true)]
            } else {
                vec![
                    button(OnCamera, "On Camera", "camera", true),
                    button(Imported, "Imported", "photos", true),
                ]
            },
            source: if self.imported { Imported } else { OnCamera },
            waiting,
            offer,
            gallery_controls,
            history_version: self.history_version,
            receipts: Some(self.history.clone()),
            detail,
        }
    }
}
