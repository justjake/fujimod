//! A camera is chosen by the user. Its transport IDs and body are independent.
use crate::bodies::{find, identify};
use facet::Facet;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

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

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Facet)]
#[repr(C)]
pub enum PairingKind {
    Sync,
    Playback,
    Remote,
}

// Keychain accounts and Remote receipt hashes are stable even when their
// owning profile changes. Each slot remains assigned to exactly one profile.
#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct CameraSlot {
    pub profile: String,
    pub sync: String,
    pub remote: String,
    pub remote_name: Option<String>,
    pub contact: f64,
}

impl CameraSlot {
    pub fn new(id: &str) -> Self {
        Self {
            profile: id.into(),
            sync: id.into(),
            remote: id.into(),
            remote_name: None,
            contact: 0.,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Facet)]
pub struct CameraBook {
    pub directory: CameraDirectory,
    pub slots: Vec<CameraSlot>,
}

impl CameraBook {
    pub fn valid(&self) -> bool {
        let ids: HashSet<_> = self.directory.entries.iter().map(|e| &e.id).collect();
        self.directory.valid()
            && self.slots.len() == ids.len()
            && self.slots.iter().map(|s| &s.profile).eq(self
                .directory
                .entries
                .iter()
                .map(|e| &e.id))
            && self.slots.iter().map(|s| &s.sync).collect::<HashSet<_>>() == ids
            && self.slots.iter().map(|s| &s.remote).collect::<HashSet<_>>() == ids
    }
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

    // Move exactly one endpoint. A stale menu must never replace a pairing.
    pub fn move_pairing(
        &mut self,
        slots: &mut Vec<CameraSlot>,
        kind: PairingKind,
        from: &str,
        to: &str,
        create: bool,
    ) -> bool {
        if self.selected != from
            || to.is_empty()
            || from == to
            || self.entries.iter().any(|e| e.id == to) == create
        {
            return false;
        }
        let slot = |id: &str| slots.iter().position(|s| s.profile == id);
        let Some(i) = slot(from) else { return false };
        let j = slot(to);
        let src = self.current();
        let dst = self.entries.iter().find(|e| e.id == to);
        let allowed = match kind {
            PairingKind::Sync => src.sync.is_some() && dst.is_none_or(|e| e.sync.is_none()),
            PairingKind::Playback => {
                src.playback.is_some() && dst.is_none_or(|e| e.playback.is_none())
            }
            PairingKind::Remote => {
                slots[i].remote_name.is_some() && j.is_none_or(|j| slots[j].remote_name.is_none())
            }
        };
        if !allowed {
            return false;
        }
        if create {
            self.add(to.into());
            slots.push(CameraSlot::new(to));
        }
        let j = j.unwrap_or(slots.len() - 1);
        let [a, b] = slots.get_disjoint_mut([i, j]).unwrap();
        let [src, dst] = self.entries.get_disjoint_mut([i, j]).unwrap();
        match kind {
            PairingKind::Sync => {
                std::mem::swap(&mut a.sync, &mut b.sync);
                dst.sync = src.sync.take();
                dst.peer = src.peer.take();
            }
            PairingKind::Playback => {
                let name = src.playback.take().unwrap();
                dst.learn(&name);
                dst.playback = Some(name);
                if dst.address.is_empty() {
                    dst.address = std::mem::take(&mut src.address);
                }
            }
            PairingKind::Remote => {
                std::mem::swap(&mut a.remote, &mut b.remote);
                b.remote_name = a.remote_name.take();
                b.contact = std::mem::take(&mut a.contact);
                dst.learn(b.remote_name.as_deref().unwrap());
            }
        }
        true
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

impl CameraEntry {
    pub fn learn_from_imports(&mut self, archive: &crate::transfer::Archive) {
        if self.manual {
            return;
        }
        if let Some(name) = archive
            .items
            .iter()
            .rev()
            .filter(|r| {
                self.sync.as_ref() == Some(&r.item.camera)
                    || self.playback.as_ref() == Some(&r.item.camera)
            })
            .find_map(|r| r.model.as_deref())
        {
            self.learn(name);
        }
    }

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
            .and_then(|id| find(id))
            .map(|row| row.title.clone())
            .or_else(|| self.reported.clone())
            .unwrap_or_else(|| "Camera".into())
    }

    pub fn choose(&mut self, body: Option<String>) {
        if body.as_ref().is_some_and(|id| find(id).is_none()) {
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
    }
}
