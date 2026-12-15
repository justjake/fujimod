//! Native file receipts and same-camera reopening. See SETTINGS.md for the
//! different scopes of original-file transfer and model-specific editing.
use super::{Backup, SettingsFile, legacy};
use sha2::{Digest, Sha256};

/// Store alongside a trusted record of the download, separately from any
/// user-supplied files. This digest detects damage and mix-ups. An attacker
/// who can replace the receipt can forge it. It grants no upload permission.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    sha256: [u8; 32],
}

impl Backup {
    /// Bind the complete binary to the camera identity observed over USB.
    /// File identity bytes and the PTP serial can use different encodings.
    pub fn receipt(&self) -> Receipt {
        let mut hash = Sha256::new();
        hash.update(b"Fujifilm native settings backup v1\0");
        for field in [
            self.identity.model.as_bytes(),
            self.identity.firmware.as_bytes(),
            self.identity.serial.as_bytes(),
            self.file.bytes(),
        ] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field);
        }
        Receipt {
            sha256: hash.finalize().into(),
        }
    }

    /// Compare a previously saved original and trusted receipt against a fresh
    /// download. Keep the fresh download for recovery. End that session before
    /// requesting approval and restoring in a new session.
    pub fn reopen_original(&self, saved: SettingsFile, receipt: &Receipt) -> Result<Self, String> {
        self.check_restore_source()?;
        if self.file.model() != saved.model()
            || self.file.body_identity() != saved.body_identity()
            || self.file.bytes().len() != saved.bytes().len()
        {
            return Err("backup belongs to a different camera or layout".into());
        }
        let candidate = Self {
            downloaded: false,
            identity: self.identity.clone(),
            file: saved,
        };
        if candidate.receipt() != *receipt {
            return Err("backup bytes or camera identity differ from the recorded download".into());
        }
        candidate.check_restore_source()?;
        Ok(candidate)
    }

    // On bodies without an editor, only a camera download or receipt-checked
    // original can become a Backup. Do not turn arbitrary SettingsFiles into
    // upload candidates or reuse the X100VI checksum for a different model.
    pub(super) fn check_restore_source(&self) -> Result<(), String> {
        if self.identity.serial.trim().is_empty()
            || self.identity.firmware.trim().is_empty()
            || self
                .file
                .body_identity()
                .iter()
                .all(|b| matches!(b, 0 | 0xff | b' '))
        {
            return Err("restore requires camera firmware and body identifiers".into());
        }
        if self.file.bytes().len() == 0xa8 {
            return Err("restore requires a nonempty settings payload".into());
        }
        match self.file.model() {
            "X100VI" => self.file.qualify(&self.identity.firmware),
            "X100F" | "X-T3" => {
                let view = legacy::Inspector::new(&self.file)?;
                if view.checksum().is_some_and(|sum| !sum.matches) {
                    return Err("X-T3 backup checksum mismatch".into());
                }
                Ok(())
            }
            // Publicly reported whole-object round trips. Do not infer the
            // existence of a particular layout from the camera name.
            "X-T5" | "X-S20" | "X-E5" => Ok(()),
            _ => Err("no published native restore transport for this body".into()),
        }
    }
}
