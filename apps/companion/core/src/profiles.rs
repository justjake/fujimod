//! A camera is chosen by the user. Its transport IDs and body are independent.
use crate::bodies::BODIES;
use facet::Facet;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct CameraDirectory {
    pub selected: String,
    pub entries: Vec<CameraEntry>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Facet)]
pub struct CameraEntry {
    pub id: String,
    pub sync: Option<String>,
    pub playback: Option<String>,
    pub peer: Option<String>,
    pub address: String,
    pub body: Option<String>,
    pub manual: bool,
    pub reported: Option<String>,
}

impl Default for CameraDirectory {
    fn default() -> Self {
        let selected = "primary".to_string();
        Self {
            entries: vec![CameraEntry {
                id: selected.clone(),
                ..Default::default()
            }],
            selected,
        }
    }
}

impl CameraDirectory {
    pub fn current(&self) -> &CameraEntry {
        self.entries.iter().find(|e| e.id == self.selected).unwrap()
    }

    pub fn current_mut(&mut self) -> &mut CameraEntry {
        self.entries
            .iter_mut()
            .find(|e| e.id == self.selected)
            .unwrap()
    }

    pub fn valid(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        let mut endpoints = std::collections::HashSet::new();
        self.entries.iter().any(|e| e.id == self.selected)
            && self.entries.iter().all(|e| {
                !e.id.is_empty()
                    && ids.insert(&e.id)
                    && e.sync
                        .iter()
                        .chain(e.playback.iter())
                        .all(|id| !id.is_empty() && endpoints.insert(id))
            })
    }

    pub fn add(&mut self, id: String) {
        self.entries.push(CameraEntry {
            id,
            ..Default::default()
        });
    }

    // Import established registrations once. A single saved pair of endpoints
    // starts on the initial camera. Multiple existing registrations stay distinct.
    pub fn initialize(&mut self, sync: Option<String>, names: &[String]) {
        let first = sync.as_ref().or_else(|| names.first());
        if let Some(first) = first {
            self.selected = first.clone();
            self.entries[0].id = first.clone();
        }
        self.entries[0].sync = sync;
        for (index, name) in names.iter().enumerate() {
            if index != 0 || (self.entries[0].sync.is_some() && names.len() > 1) {
                self.add(name.clone());
            }
            let entry = self.entries.last_mut().unwrap();
            entry.playback = Some(name.clone());
            entry.learn(name);
        }
    }
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn identify(name: &str) -> Option<&'static str> {
    let name = name.trim().to_ascii_uppercase();
    let raw = name
        .strip_prefix("FUJIFILM-")
        .or_else(|| name.strip_prefix("FUJIFILM "))
        .unwrap_or(&name);
    let model = match raw.rsplit_once('-') {
        Some((model, suffix))
            if suffix.len() == 4 && suffix.bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            model
        }
        _ => raw,
    };
    let model = compact(model);
    BODIES
        .iter()
        .find(|(id, ..)| compact(id) == model)
        .map(|row| row.0)
}

impl CameraEntry {
    pub fn learn(&mut self, name: &str) {
        if name.trim().is_empty() || self.manual {
            return;
        }
        if let Some(body) = identify(name) {
            self.body = Some(body.into());
        }
        self.reported = Some(name.trim().into());
    }

    pub fn name(&self) -> String {
        self.body
            .as_ref()
            .and_then(|body| {
                BODIES
                    .iter()
                    .find(|row| row.0 == body)
                    .map(|row| row.1.to_owned())
            })
            .or_else(|| self.reported.clone())
            .unwrap_or_else(|| "Camera".into())
    }

    pub fn choose(&mut self, body: Option<String>) {
        if body
            .as_ref()
            .is_some_and(|id| !BODIES.iter().any(|row| row.0 == id))
        {
            return;
        }
        self.manual = body.is_some();
        self.body = body.or_else(|| {
            self.reported
                .as_deref()
                .and_then(identify)
                .map(str::to_owned)
        });
    }

    pub fn source(&self) -> Option<&String> {
        self.sync.as_ref().or(self.playback.as_ref())
    }
}

#[derive(Serialize, Facet)]
pub struct BodyOption {
    asset: String,
    title: String,
    generation: String,
    wireless: String,
}

pub fn catalog(query: &str) -> Vec<BodyOption> {
    let query = compact(query);
    let mut matches: Vec<_> = BODIES
        .iter()
        .filter(|(asset, name, generation, wireless)| {
            compact(asset).contains(&query)
                || compact(name).contains(&query)
                || compact(generation).contains(&query)
                || compact(wireless).contains(&query)
        })
        .map(|&(asset, title, generation, wireless)| BodyOption {
            asset: asset.into(),
            title: title.into(),
            generation: generation.into(),
            wireless: wireless.into(),
        })
        .collect();
    // Keep newest-first order within each group. A search for X100 should
    // start with the X100 series before matching the middle of GFX100.
    if !query.is_empty() {
        matches.sort_by_key(|row| !compact(&row.title).starts_with(&query));
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_identification_is_exact_and_honors_manual_choice() {
        let mut c = CameraEntry::default();
        assert_eq!(c.name(), "Camera");
        c.learn("FUJIFILM-X70-ABCD");
        assert_eq!(c.name(), "X70");
        c.choose(Some("X100VI".into()));
        c.learn("X100V");
        assert_eq!(c.name(), "X100VI");
        c.choose(None);
        assert_eq!(c.name(), "X70");
        assert_eq!(identify("FUJIFILM X-T30 II"), Some("X-T30-II"));
        assert_eq!(identify("Pocket X70"), None);
        assert!(catalog("x100 vi").iter().any(|row| row.asset == "X100VI"));
        assert_eq!(catalog("x100")[0].asset, "X100VI");
        let rows = catalog("");
        assert_eq!(
            rows.len(),
            rows.iter()
                .map(|b| &b.asset)
                .collect::<std::collections::HashSet<_>>()
                .len()
        );
        for row in rows {
            assert_eq!(identify(&row.title), Some(row.asset.as_str()));
        }
    }
}
