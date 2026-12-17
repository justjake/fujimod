//! Imported originals live in Photos. Only identifiers and observations cross the bridge.
use crate::{
    Transfers,
    application::{Effect, Event},
};
use crux_core::{Command, capability::Operation, render::render};
use facet::Facet;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Facet, Clone, Debug)]
pub struct Coordinates {
    pub latitude: f64,
    pub longitude: f64,
}
#[derive(Serialize, Deserialize, Facet, Clone, Debug)]
#[repr(C)]
pub enum Inspect {
    Open(String),
    Load,
    Cancel,
    Set(Coordinates),
    Remove,
    Close,
}
#[derive(Serialize, Deserialize, Facet, Clone, Debug)]
#[repr(C)]
pub enum AssetTask {
    Fetch(String),
    Reset,
    Write {
        asset: String,
        point: Option<Coordinates>,
    },
}
impl Operation for AssetTask {
    type Output = AssetResult;
}
#[derive(Serialize, Deserialize, Facet, Clone, Debug)]
pub struct AssetResult {
    pub editable: bool,
    pub located: bool,
    pub error: Option<String>,
}
#[derive(Serialize, Default, Facet, Clone)]
pub struct Inspector {
    pub(crate) key: Option<String>,
    asset: Option<String>,
    busy: bool,
    editable: bool,
    located: bool,
    issue: Option<String>,
    sequence: u64,
}
impl Inspector {
    fn request(&mut self, op: AssetTask) -> Command<Effect, Event> {
        self.sequence += 1;
        let sequence = self.sequence;
        self.busy = !matches!(op, AssetTask::Reset);
        self.issue = None;
        render().and(
            Command::request_from_shell(op)
                .then_send(move |value| Event::AssetResult { sequence, value }),
        )
    }
    pub fn done(&mut self, sequence: u64, result: AssetResult) {
        if self.sequence != sequence {
            return;
        }
        self.busy = false;
        self.issue = result.error;
        self.editable = result.editable;
        self.located = result.located;
    }
    pub fn update(&mut self, input: Inspect, store: &Transfers) -> Command<Effect, Event> {
        match input {
            Inspect::Open(key) => {
                let archive = store.archive.lock().unwrap();
                let Some(item) = archive.items.iter().find(|r| r.item.id == key) else {
                    return Command::done();
                };
                self.key = Some(key);
                self.asset = item.asset_id.clone();
                self.editable = false;
                self.located = false;
                self.request(AssetTask::Reset)
            }
            Inspect::Close => {
                self.key = None;
                self.asset = None;
                self.editable = false;
                self.request(AssetTask::Reset)
            }
            _ if self.busy => Command::done(),
            Inspect::Load if self.asset.is_some() => {
                self.request(AssetTask::Fetch(self.asset.clone().unwrap()))
            }
            Inspect::Set(ref p)
                if !(-90.0..=90.0).contains(&p.latitude)
                    || !(-180.0..=180.0).contains(&p.longitude) =>
            {
                self.issue = Some("Invalid coordinates".into());
                render()
            }
            Inspect::Set(_) | Inspect::Remove if self.editable && self.asset.is_some() => {
                let point = if let Inspect::Set(point) = input {
                    Some(point)
                } else {
                    None
                };
                self.request(AssetTask::Write {
                    asset: self.asset.clone().unwrap(),
                    point,
                })
            }
            _ => Command::done(),
        }
    }
}
