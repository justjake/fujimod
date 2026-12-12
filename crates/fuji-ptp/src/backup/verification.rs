//! Bind one immutable restore to a recovery download. See RESTORE.md for the
//! separate download, upload, and post-reconnect verification sessions.
use super::{
    Backup, BackupCapability, FileEdit, Receipt, RecipePlan, RestorePermit, SettingsFile, download,
    legacy, restore, xe5,
};
use fujimod_ptp::{Session, Transport};

/// An original saved with its receipt, or a reviewed modification of the exact
/// current download. An arbitrary modified settings file is never an edit plan.
pub enum RestoreRequest<'a> {
    Original(SettingsFile, &'a Receipt),
    X100viFields(&'a [FileEdit]),
    X100viRecipe(&'a RecipePlan),
    LegacyBanks(&'a legacy::EditPlan),
    Xe5Dial(&'a xe5::EditPlan),
}

/// Keep this plan until after reconnect, including if the USB response is lost.
/// The original download remains available for independent recovery.
pub struct RestorePlan {
    before: Backup,
    target: Backup,
}

/// Counts and offsets only. Settings bytes can contain private data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Differences {
    pub count: usize,
    pub first_offset: Option<usize>,
}
impl Differences {
    fn record(&mut self, at: usize) {
        self.count += 1;
        self.first_offset.get_or_insert(at);
    }
}

/// Comparison of the requested bytes with a new object-zero download.
/// Unrelated differences include any camera-maintained counters. No undocumented
/// range is silently discarded. Checksum bytes are counted separately.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Verification {
    pub matched_changes: usize,
    /// The desired value differs from the original but the original remains.
    pub unchanged: Differences,
    /// The readback differs from both the original and the requested value.
    pub unexpected: Differences,
    /// The camera changed bytes outside the requested modifications.
    pub unrelated: Differences,
    pub checksum: Differences,
}
impl Verification {
    /// All requested non-checksum changes match. Inspect unrelated differences
    /// separately before accepting the overall result.
    pub fn requested_changes_match(&self) -> bool {
        self.matched_changes != 0 && self.unchanged.count == 0 && self.unexpected.count == 0
    }

    pub fn exact_match(&self) -> bool {
        self.requested_changes_match() && self.unrelated.count == 0 && self.checksum.count == 0
    }
}

impl Backup {
    /// Start with a fresh download from the connected body. The caller should
    /// save it for recovery before uploading anything.
    pub fn plan_restore(&self, request: RestoreRequest<'_>) -> Result<RestorePlan, String> {
        if !self.downloaded {
            return Err("restore planning requires the current camera download".into());
        }
        self.check_restore_source()?;
        let file = match request {
            RestoreRequest::Original(file, receipt) => self.reopen_original(file, receipt)?.file,
            RestoreRequest::X100viFields(edits) => {
                self.file.edit(&self.identity.firmware, edits)?
            }
            RestoreRequest::X100viRecipe(plan) => plan.apply(&self.file)?,
            RestoreRequest::LegacyBanks(plan) => plan.apply(&self.file)?,
            RestoreRequest::Xe5Dial(plan) => plan.apply(&self.file)?,
        };
        let target = Backup {
            downloaded: false,
            identity: self.identity.clone(),
            file,
        };
        target.check_restore_source()?;
        let plan = RestorePlan {
            before: self.clone(),
            target,
        };
        if plan.change_count() == 0 {
            return Err("no changed settings to restore".into());
        }
        Ok(plan)
    }
}

impl RestorePlan {
    pub fn recovery(&self) -> &Backup {
        &self.before
    }

    /// Full replacement bytes, for caller review. Store separately from the
    /// original. This view does not grant permission to restore a different file.
    pub fn candidate(&self) -> &SettingsFile {
        &self.target.file
    }

    /// Only use checksum positions for observed layouts. Other backups get
    /// strict whole-file comparison, even when the body has a known name.
    fn checksum_offset(&self) -> Option<usize> {
        match (self.target.file.model(), self.target.file.bytes.len()) {
            ("X100VI", 70524) => Some(0x108),
            ("X-T3", 33404) => Some(176),
            ("X-E5", 70524) => Some(0x120),
            _ => None,
        }
    }

    /// Count intended byte differences excluding known checksum words.
    pub fn change_count(&self) -> usize {
        let checksum = self.checksum_offset();
        self.before
            .file
            .bytes
            .iter()
            .zip(&self.target.file.bytes)
            .enumerate()
            .filter(|(at, (old, new))| {
                old != new && !checksum.is_some_and(|start| (start..start + 2).contains(at))
            })
            .count()
    }

    /// Call after reviewing the candidate and preserving the recovery download.
    pub fn approve(&self) -> RestorePermit {
        RestorePermit::approve(&self.target)
    }

    /// Send exactly the approved bytes in a new session. A successful response
    /// does not establish persistence. Never retry an ambiguous upload blindly.
    pub async fn upload<T: Transport>(
        &self,
        session: &mut Session<T>,
        caps: &BackupCapability,
        permit: &RestorePermit,
    ) -> Result<(), String> {
        restore(session, caps, &self.target, permit).await
    }

    /// Download once after reconnect. Return the actual file alongside the
    /// comparison so a host can inspect individual settings without another read.
    pub async fn readback<T: Transport>(
        &self,
        session: &mut Session<T>,
        caps: &BackupCapability,
    ) -> Result<(Backup, Verification), String> {
        if !session.is_unused() || caps.identity != self.target.identity {
            return Err("verification requires a fresh session with the same camera".into());
        }
        let actual = download(session, caps).await?;
        let report = self.compare(&actual)?;
        Ok((actual, report))
    }

    /// Compare an independently obtained camera download. Reject truncated,
    /// foreign, edited or reopened input before accessing individual bytes.
    pub fn compare(&self, actual: &Backup) -> Result<Verification, String> {
        if !actual.downloaded
            || actual.identity != self.target.identity
            || actual.file.body_identity() != self.target.file.body_identity()
            || actual.file.bytes.len() != self.target.file.bytes.len()
        {
            return Err("readback requires a matching camera download and layout".into());
        }
        actual.check_restore_source()?;
        let mut report = Verification::default();
        let checksum = self.checksum_offset();
        for (at, ((&old, &expected), &seen)) in self
            .before
            .file
            .bytes
            .iter()
            .zip(&self.target.file.bytes)
            .zip(&actual.file.bytes)
            .enumerate()
        {
            if checksum.is_some_and(|start| (start..start + 2).contains(&at)) {
                if expected != seen {
                    report.checksum.record(at);
                }
            } else if expected == old {
                if seen != expected {
                    report.unrelated.record(at);
                }
            } else if seen == expected {
                report.matched_changes += 1;
            } else if seen == old {
                report.unchanged.record(at);
            } else {
                report.unexpected.record(at);
            }
        }
        Ok(report)
    }
}
