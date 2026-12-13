//! An atomic snapshot of the stopped camera, radio schedule and SDK receive.
//! Sensitive guest state stays in a single local, create-only binary archive.
use super::{
    advertising::ConnectionEvents,
    phone::{Goal, Pending, Phone},
};
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_session::Session;
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Duration};

const KIND: &str = "bluetooth-wifi-session-v1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    pub origin: u64,
    pub events: ConnectionEvents,
    pub pending: Pending,
    pub captured: bool,
}

pub fn elapsed(origin: u64, now: u64, rate: u64) -> Result<Duration, String> {
    let ticks = now
        .checked_sub(origin)
        .ok_or("invalid phone clock origin")?;
    let ms = (u128::from(ticks) * 1000)
        .checked_div(rate.into())
        .ok_or("zero phone clock rate")?;
    Ok(Duration::from_millis(
        ms.try_into().map_err(|_| "invalid phone elapsed time")?,
    ))
}

impl Handoff {
    pub fn save(&self, session: &Session, path: &Path, rate: u64) -> Result<(), String> {
        self.events.validate(session.board.now(), rate)?;
        let snapshot = session.checkpoint(None)?.export_checkpoint()?;
        let bytes = Checkpoint::encode(KIND, self)?
            .with_children(vec![snapshot])
            .to_bytes()?;
        super::write_private(path, &bytes)
    }

    pub fn load(session: &mut Session, path: &Path) -> Result<Self, String> {
        let saved = Checkpoint::from_bytes(&std::fs::read(path).map_err(|e| e.to_string())?)?;
        let [board] = saved.children() else {
            return Err("expected one camera in phone checkpoint".into());
        };
        if !saved.blobs().is_empty() {
            return Err("unexpected phone checkpoint data".into());
        }
        let state: Self = saved.decode(KIND)?;
        let point = session.import_checkpoint(board)?;
        session.restore(&point)?;
        Ok(state)
    }

    pub fn resume(self, now: u64, rate: u64, goal: Goal, record: bool) -> Result<Phone, String> {
        if self.captured != (goal == Goal::WifiAfterCapture) {
            return Err("phone checkpoint and --require-jpeg disagree".into());
        }
        self.events.validate(now, rate)?;
        self.pending
            .restore(elapsed(self.origin, now, rate)?, goal, record)
    }
}
