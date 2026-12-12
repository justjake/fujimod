//! Camera-bound backup artifacts and explicit review/approval for restore.
use crate::{
    Backup, Camera, Error, GattClient, PayloadLimits, TransferFormat, Uuid, checksum,
    decode_payload,
    workflow::{Registered, SavedCamera},
};
use sha2::{Digest, Sha256};
use std::fmt;

/// Error details are available explicitly; formatting never exposes adapter strings.
pub struct BoundError(pub Error);
impl fmt::Debug for BoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BoundError { <redacted> }")
    }
}
impl fmt::Display for BoundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("camera-bound backup/restore failed")
    }
}
impl std::error::Error for BoundError {}

/// Optional exact observations from the standard Device Information service.
/// Selecting a field requires its presence; there is no silent downgrade.
#[derive(Debug, Clone, Copy, Default)]
pub struct BindingChecks {
    pub model: bool,
    pub serial: bool,
    pub firmware: bool,
}
const MODEL: Uuid = Uuid::from_u128(0x00002a24_0000_1000_8000_00805f9b34fb);
const SERIAL: Uuid = Uuid::from_u128(0x00002a25_0000_1000_8000_00805f9b34fb);
const FIRMWARE: Uuid = Uuid::from_u128(0x00002a26_0000_1000_8000_00805f9b34fb);
const META_LIMIT: usize = 4096;
#[derive(Clone, PartialEq, Eq)]
struct Binding {
    registered: SavedCamera,
    observations: Vec<(Uuid, Vec<u8>)>,
}
fn validate_registered(registered: &SavedCamera) -> Result<(), Error> {
    let (identity, secret): (&[u8], &[u8]) = match registered {
        SavedCamera::Basic { local_name, token } => (local_name, token),
        SavedCamera::Secure { tag, bond } => (tag, bond),
    };
    if identity.is_empty() || secret.is_empty() {
        return Err(Error::Invalid("empty registered identity"));
    }
    if identity.len() > META_LIMIT || secret.len() > META_LIMIT {
        return Err(Error::Limit);
    }
    Ok(())
}
// Bind the whole record, including any optional observations, to the
// separately stored registration. This detects mix-ups and corruption. The
// short legacy token is not a signing key. Use trusted application storage.
fn fingerprint(record: &[u8], registered: &SavedCamera) -> Result<[u8; 32], Error> {
    validate_registered(registered)?;
    let (kind, identity, secret): (u8, &[u8], &[u8]) = match registered {
        SavedCamera::Basic { local_name, token } => (0, local_name, token),
        SavedCamera::Secure { tag, bond } => (1, tag, bond),
    };
    Ok(Sha256::new()
        .chain_update(b"FujiMod BLE backup v1")
        .chain_update([kind])
        .chain_update((identity.len() as u32).to_le_bytes())
        .chain_update(identity)
        .chain_update((secret.len() as u32).to_le_bytes())
        .chain_update(secret)
        .chain_update(record)
        .finalize()
        .into())
}

/// Sensitive settings, tied to the registration that received them.
#[derive(Clone)]
pub struct BoundBackup {
    binding: Binding,
    backup: Backup,
}
/// Owns the exact immutable bytes and identity shown to the reviewer.
pub struct RestoreReview {
    artifact: BoundBackup,
}
/// Created only by explicitly approving a review. Not serializable; reopening
/// an artifact requires a fresh review and approval.
pub struct ApprovedRestore {
    artifact: BoundBackup,
}
macro_rules! redacted {
    ($t:ident) => {
        impl fmt::Debug for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($t), " { <redacted> }"))
            }
        }
    };
}
redacted!(BoundBackup);
redacted!(RestoreReview);
redacted!(ApprovedRestore);
fn validate(backup: &Backup, limits: PayloadLimits) -> Result<(), Error> {
    if backup.name.len() > 40 || backup.name.contains('\0') {
        return Err(Error::Malformed("backup name"));
    }
    if checksum(&backup.wire_data) != backup.transport_checksum {
        return Err(Error::Checksum);
    }
    let decoded = decode_payload(
        &backup.wire_data,
        Some(backup.reported_size),
        Some(backup.format),
        limits,
    )?;
    if decoded.data != backup.data {
        return Err(Error::Malformed("backup representations disagree"));
    }
    // Validate frame count before any remote identity reads.
    if backup.wire_data.len().div_ceil(120) > 65535 {
        return Err(Error::Limit);
    }
    Ok(())
}
impl BoundBackup {
    pub fn backup(&self) -> &Backup {
        &self.backup
    }
    pub fn registered(&self) -> &SavedCamera {
        &self.binding.registered
    }
    pub fn observations(&self) -> &[(Uuid, Vec<u8>)] {
        &self.binding.observations
    }
    pub fn review(&self, limits: PayloadLimits) -> Result<RestoreReview, Error> {
        validate(&self.backup, limits)?;
        Ok(RestoreReview {
            artifact: self.clone(),
        })
    }
    /// Versioned binary container, not an authenticity signature. No approval is
    /// persisted. Applications must protect the artifact and its provenance.
    pub fn to_bytes(&self, limits: PayloadLimits) -> Result<Vec<u8>, Error> {
        validate_registered(&self.binding.registered)?;
        validate(&self.backup, limits)?;
        let mut out = b"FMBLEBK\x01".to_vec();
        out.push(self.binding.observations.len() as u8);
        for (id, value) in &self.binding.observations {
            out.extend(id.as_bytes());
            put(&mut out, value)?;
        }
        put(&mut out, self.backup.name.as_bytes())?;
        out.push(match self.backup.format {
            TransferFormat::Plain => 0,
            TransferFormat::Zlib => 1,
        });
        out.extend(
            u32::try_from(self.backup.reported_size)
                .map_err(|_| Error::Limit)?
                .to_le_bytes(),
        );
        out.extend(self.backup.transport_checksum.to_le_bytes());
        put(&mut out, &self.backup.wire_data)?;
        let digest = fingerprint(&out, &self.binding.registered)?;
        out.extend(digest);
        Ok(out)
    }
    /// Recover an unchanged backup using the original saved registration.
    pub fn from_bytes(
        bytes: &[u8],
        registered: &SavedCamera,
        limits: PayloadLimits,
    ) -> Result<Self, Error> {
        let bound = limits
            .wire_bytes
            .checked_add(4 * META_LIMIT)
            .ok_or(Error::Limit)?;
        if bytes.len() > bound {
            return Err(Error::Limit);
        }
        let (record, stored) = bytes.split_at(bytes.len().saturating_sub(32));
        if fingerprint(record, registered)? != stored {
            return Err(Error::Checksum);
        }
        let mut p = Parser(record);
        if p.take(8)? != b"FMBLEBK\x01" {
            return Err(Error::Malformed("backup artifact version"));
        }
        let count = p.take(1)?[0];
        if count > 3 {
            return Err(Error::Malformed("backup observations"));
        }
        let mut observations = Vec::new();
        for _ in 0..count {
            let id =
                Uuid::from_slice(p.take(16)?).map_err(|_| Error::Malformed("identity UUID"))?;
            if ![MODEL, SERIAL, FIRMWARE].contains(&id)
                || observations.iter().any(|(prior, _)| *prior == id)
            {
                return Err(Error::Malformed("identity observations"));
            }
            let value = p.blob(META_LIMIT)?;
            if value.is_empty() {
                return Err(Error::Malformed("empty identity observation"));
            }
            observations.push((id, value.to_vec()));
        }
        let name = std::str::from_utf8(p.blob(40)?)
            .map_err(|_| Error::Malformed("backup name UTF-8"))?
            .into();
        let format = match p.take(1)?[0] {
            0 => TransferFormat::Plain,
            1 => TransferFormat::Zlib,
            _ => return Err(Error::Malformed("backup format")),
        };
        let reported_size = u32::from_le_bytes(p.take(4)?.try_into().unwrap()) as usize;
        let transport_checksum = u16::from_le_bytes(p.take(2)?.try_into().unwrap());
        let wire_data = p.blob(limits.wire_bytes)?.to_vec();
        if checksum(&wire_data) != transport_checksum {
            return Err(Error::Checksum);
        }
        let data = decode_payload(&wire_data, Some(reported_size), Some(format), limits)?.data;
        if !p.0.is_empty() {
            return Err(Error::Malformed("trailing backup artifact data"));
        }
        let backup = Backup {
            name,
            data,
            wire_data,
            format,
            reported_size,
            transport_checksum,
        };
        if backup.name.contains('\0') {
            return Err(Error::Malformed("backup name"));
        }
        Ok(Self {
            binding: Binding {
                registered: registered.clone(),
                observations,
            },
            backup,
        })
    }
}
impl RestoreReview {
    pub fn artifact(&self) -> &BoundBackup {
        &self.artifact
    }
    /// Call only after the application/user approves these exact displayed bytes
    /// and identity. Consuming the review prevents later edits to its payload.
    pub fn approve(self) -> ApprovedRestore {
        ApprovedRestore {
            artifact: self.artifact,
        }
    }
}
/// Counts over expanded settings bytes only. No fields or ranges are ignored.
/// Differences establish inequality, not which camera setting caused it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreVerification {
    pub expected_bytes: usize,
    pub observed_bytes: usize,
    /// Unequal byte positions, including unmatched bytes in a longer payload.
    pub differing_bytes: usize,
}
impl RestoreVerification {
    pub fn is_exact(&self) -> bool {
        self.differing_bytes == 0
    }
}
/// A fresh bound download and its comparison with the exact approved artifact.
/// Debug exposes neither settings nor registration/observation values.
#[derive(Debug)]
pub struct VerifiedReadback {
    verification: RestoreVerification,
    artifact: BoundBackup,
}
impl VerifiedReadback {
    pub fn verification(&self) -> &RestoreVerification {
        &self.verification
    }
    pub fn artifact(&self) -> &BoundBackup {
        &self.artifact
    }
    pub fn into_artifact(self) -> BoundBackup {
        self.artifact
    }
}
impl ApprovedRestore {
    pub fn artifact(&self) -> &BoundBackup {
        &self.artifact
    }
    /// Compare a separately downloaded/reopened bound backup. This local method
    /// cannot prove freshness or that a restore occurred. Both representations
    /// are validated against the supplied limits before comparing expanded bytes.
    /// Requires identical registration and the same exact observation set.
    pub fn verify_readback(
        &self,
        observed: &BoundBackup,
        limits: PayloadLimits,
    ) -> Result<RestoreVerification, BoundError> {
        let expected = &self.artifact;
        if expected.binding.registered != observed.binding.registered
            || expected.binding.observations.len() != observed.binding.observations.len()
            || !expected
                .binding
                .observations
                .iter()
                .all(|entry| observed.binding.observations.contains(entry))
        {
            return Err(BoundError(Error::Invalid("backup camera binding mismatch")));
        }
        validate_registered(&expected.binding.registered).map_err(BoundError)?;
        validate(&expected.backup, limits).map_err(BoundError)?;
        validate(&observed.backup, limits).map_err(BoundError)?;
        let left = &expected.backup.data;
        let right = &observed.backup.data;
        Ok(RestoreVerification {
            expected_bytes: left.len(),
            observed_bytes: right.len(),
            differing_bytes: left.iter().zip(right).filter(|(a, b)| a != b).count()
                + left.len().abs_diff(right.len()),
        })
    }
}
impl<G: GattClient> Registered<G> {
    /// Capture optional model/serial/firmware observations before downloading.
    pub async fn backup_bound(&mut self, checks: BindingChecks) -> Result<BoundBackup, BoundError> {
        self.backup_bound_inner(checks).await.map_err(BoundError)
    }
    async fn backup_bound_inner(&mut self, checks: BindingChecks) -> Result<BoundBackup, Error> {
        validate_registered(&self.saved)?;
        let mut observations = Vec::new();
        for (enabled, id) in [
            (checks.model, MODEL),
            (checks.serial, SERIAL),
            (checks.firmware, FIRMWARE),
        ] {
            if enabled {
                observations.push((id, observe(&self.camera, id).await?));
            }
        }
        let backup = self.camera.backup_settings().await?;
        Ok(BoundBackup {
            binding: Binding {
                registered: self.saved.clone(),
                observations,
            },
            backup,
        })
    }
    /// After the caller reconnects, download a fresh backup and compare it to
    /// the exact approved restore. This does not reconnect, restore, or claim
    /// that settings were applied to active camera behavior. Optional identity
    /// observations must match before requesting a backup; missing fields fail.
    /// Download request/acknowledgment writes are the normal readback protocol,
    /// never restore or settings writes. Drop follows backup_settings cleanup
    /// rules; retain the registration and recover/disconnect on interruption.
    pub async fn verify_restored(
        &mut self,
        approval: &ApprovedRestore,
    ) -> Result<VerifiedReadback, BoundError> {
        self.verify_restored_inner(approval)
            .await
            .map_err(BoundError)
    }
    async fn verify_restored_inner(
        &mut self,
        approval: &ApprovedRestore,
    ) -> Result<VerifiedReadback, Error> {
        let expected = &approval.artifact;
        if self.saved != expected.binding.registered {
            return Err(Error::Invalid("registered camera mismatch"));
        }
        validate_registered(&self.saved)?;
        let limits = PayloadLimits {
            wire_bytes: self.camera.options.max_file_size,
            expanded_bytes: self.camera.options.max_expanded_size,
        };
        validate(&expected.backup, limits)?;
        let mut observations = Vec::new();
        for (id, value) in &expected.binding.observations {
            let actual = observe(&self.camera, *id).await?;
            if actual != *value {
                return Err(Error::Invalid("camera identity or firmware changed"));
            }
            observations.push((*id, actual));
        }
        let artifact = BoundBackup {
            binding: Binding {
                registered: self.saved.clone(),
                observations,
            },
            backup: self.camera.backup_settings().await?,
        };
        let verification = approval
            .verify_readback(&artifact, limits)
            .map_err(|e| e.0)?;
        Ok(VerifiedReadback {
            verification,
            artifact,
        })
    }
    /// Local identity/metadata checks precede all I/O. Optional remote observations
    /// are then compared exactly before any restore write. Acceptance is not a
    /// read-back verification of the resulting camera settings.
    pub async fn restore_approved(&mut self, approval: &ApprovedRestore) -> Result<(), BoundError> {
        self.restore_approved_inner(approval)
            .await
            .map_err(BoundError)
    }
    async fn restore_approved_inner(&mut self, approval: &ApprovedRestore) -> Result<(), Error> {
        let artifact = &approval.artifact;
        if self.saved != artifact.binding.registered {
            return Err(Error::Invalid("registered camera mismatch"));
        }
        validate(
            &artifact.backup,
            PayloadLimits {
                wire_bytes: self.camera.options.max_file_size,
                expanded_bytes: self.camera.options.max_expanded_size,
            },
        )?;
        for (id, expected) in &artifact.binding.observations {
            if observe(&self.camera, *id).await? != *expected {
                return Err(Error::Invalid("camera identity or firmware changed"));
            }
        }
        self.camera.restore_backup(&artifact.backup).await
    }
}
async fn observe<G: GattClient>(camera: &Camera<G>, id: Uuid) -> Result<Vec<u8>, Error> {
    if !camera.gatt.has(id).await? {
        return Err(Error::Missing(id));
    }
    let value = camera.gatt.read(id).await?;
    if value.is_empty() {
        return Err(Error::Malformed("empty camera identity"));
    }
    if value.len() > META_LIMIT {
        return Err(Error::Limit);
    }
    Ok(value)
}
fn put(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Error> {
    out.extend(
        u32::try_from(bytes.len())
            .map_err(|_| Error::Limit)?
            .to_le_bytes(),
    );
    out.extend(bytes);
    Ok(())
}
struct Parser<'a>(&'a [u8]);
impl<'a> Parser<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let value = self
            .0
            .get(..n)
            .ok_or(Error::Malformed("truncated backup artifact"))?;
        self.0 = &self.0[n..];
        Ok(value)
    }
    fn blob(&mut self, max: usize) -> Result<&'a [u8], Error> {
        let n = u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize;
        if n > max {
            return Err(Error::Limit);
        }
        self.take(n)
    }
}
