//! Durable platform photo library acknowledgments over a local Disk.
use super::{
    Destination, Disk, Identity, Photo, Publication, Result, atomic_json, err, key, read_record,
};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

/// Scoped to one private store. Persist the attempt with any native asset ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub camera: String,
    pub photo: Photo,
    pub attempt: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub file: Publication,
    pub pending: Pending,
}

/// Only report a known outcome. Return an error if the outcome is uncertain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    Saved,
    NotSaved,
}

#[allow(async_fn_in_trait)]
pub trait Publisher {
    /// Import the file without moving or modifying it. This future may be
    /// dropped on timeout. The app must reconcile ambiguous outcomes.
    async fn publish(&mut self, request: Request) -> Result<Decision>;
}

#[derive(Serialize, Deserialize)]
struct Record {
    pending: Pending,
    // Required even for unknown outcomes to reject truncated/missing state.
    state: State,
}

#[derive(Serialize, Deserialize, PartialEq)]
enum State {
    Waiting,
    Confirmed,
    Declined,
}

struct Transfer {
    id: Identity,
    local: bool,
}

/// One private Disk per target photo library. A local file can be reused
/// after rejection, while only a confirmed library import counts as saved.
pub struct Library<'a, 'disk, P> {
    disk: &'a mut Disk<'disk>,
    publisher: P,
    active: Option<Transfer>,
}

impl<'a, 'disk, P: Publisher> Library<'a, 'disk, P> {
    pub fn new(disk: &'a mut Disk<'disk>, publisher: P) -> Self {
        Self {
            disk,
            publisher,
            active: None,
        }
    }

    fn path(&self, camera: &str, photo: &Photo) -> Result<PathBuf> {
        let k = key(&Identity {
            camera: camera.into(),
            photo: photo.clone(),
        })?;
        Ok(self.disk.staging.join(format!("{k}.library.json")))
    }

    fn record(&self, camera: &str, photo: &Photo) -> Result<Option<Record>> {
        let record: Option<Record> = read_record(&self.path(camera, photo)?)?;
        if let Some(r) = &record
            && (r.pending.camera != camera || r.pending.photo != *photo || r.pending.attempt == 0)
        {
            return Err(err("library receipt mismatch"));
        }
        Ok(record)
    }

    fn next_attempt(&self, camera: &str, photo: &Photo) -> Result<u64> {
        let Some(record) = self.record(camera, photo)? else {
            return Ok(1);
        };
        match record.state {
            State::Confirmed => Err(err("already saved to library")),
            State::Waiting => Err(err("library import requires reconciliation")),
            State::Declined => record
                .pending
                .attempt
                .checked_add(1)
                .ok_or_else(|| err("too many library attempts")),
        }
    }

    /// List unresolved attempts after a restart, even if a local file is gone.
    pub fn pending(&self) -> Result<Vec<Pending>> {
        let mut result = Vec::new();
        for entry in fs::read_dir(&self.disk.staging).map_err(err)? {
            let entry = entry.map_err(err)?;
            if !entry
                .file_name()
                .as_encoded_bytes()
                .ends_with(b".library.json")
            {
                continue;
            }
            let r: Record =
                read_record(&entry.path())?.ok_or_else(|| err("missing library record"))?;
            if r.pending.attempt == 0
                || entry.path() != self.path(&r.pending.camera, &r.pending.photo)?
            {
                return Err(err("invalid library record"));
            }
            if r.state == State::Waiting {
                result.push(r.pending);
            }
        }
        Ok(result)
    }

    /// Record a verified result for exactly one outstanding attempt.
    pub fn resolve(&mut self, pending: &Pending, decision: Decision) -> Result<()> {
        let mut r = self
            .record(&pending.camera, &pending.photo)?
            .ok_or_else(|| err("unknown library import"))?;
        if r.state != State::Waiting || r.pending != *pending {
            return Err(err("stale library reply"));
        }
        r.state = match decision {
            Decision::Saved => State::Confirmed,
            Decision::NotSaved => State::Declined,
        };
        atomic_json(&self.path(&pending.camera, &pending.photo)?, &r)
    }

    /// Submit an existing file without reconnecting to the camera.
    pub async fn publish_local(&mut self, camera: &str, photo: &Photo) -> Result<()> {
        let attempt = self.next_attempt(camera, photo)?;
        let file = self
            .disk
            .lookup(camera, photo)?
            .ok_or_else(|| err("missing local photo"))?;
        let pending = Pending {
            camera: camera.into(),
            photo: photo.clone(),
            attempt,
        };
        let record = Record {
            pending: pending.clone(),
            state: State::Waiting,
        };
        // A dropped future or lost reply must never trigger an automatic replay.
        atomic_json(&self.path(camera, photo)?, &record)?;
        let decision = self.publisher.publish(Request { file, pending }).await?;
        self.resolve(&record.pending, decision)?;
        if decision == Decision::NotSaved {
            return Err(err("platform declined photo"));
        }
        Ok(())
    }
}

impl<P: Publisher> Destination for Library<'_, '_, P> {
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        matches!(
            self.record(camera, photo),
            Ok(Some(Record {
                state: State::Confirmed,
                ..
            }))
        )
    }

    async fn resume(&mut self, camera: &str, photo: &Photo) -> Result<u32> {
        self.active = None;
        self.next_attempt(camera, photo)?;
        let local = self.disk.lookup(camera, photo)?.is_some();
        let offset = if local {
            photo.size
        } else {
            self.disk.resume(camera, photo).await?
        };
        self.active = Some(Transfer {
            id: Identity {
                camera: camera.into(),
                photo: photo.clone(),
            },
            local,
        });
        Ok(offset)
    }

    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        if self.active.as_ref().is_none_or(|t| t.local) {
            return Err(err("no active library download"));
        }
        self.disk.write(offset, bytes).await
    }

    async fn complete(&mut self, camera: &str, photo: &Photo) -> Result<()> {
        let transfer = self
            .active
            .take()
            .ok_or_else(|| err("no active library transfer"))?;
        if transfer.id.camera != camera || transfer.id.photo != *photo {
            return Err(err("library transfer mismatch"));
        }
        if !transfer.local {
            self.disk.complete(camera, photo).await?;
        }
        self.publish_local(camera, photo).await
    }
}
