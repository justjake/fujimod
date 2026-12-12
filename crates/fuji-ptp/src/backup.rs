//! Native USB backup files. File bytes remain separate from serializable metadata.
use crate::settings::{Identity, check};
use fujimod_ptp::{ObjectInfo, Session, Transport};

const MAGIC: &[u8] = b"FUJIFILMX-BACKUP";
#[derive(Clone, PartialEq, Eq)]
pub struct SettingsFile {
    bytes: Vec<u8>,
    model: String,
}
impl std::fmt::Debug for SettingsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsFile")
            .field("model", &self.model)
            .field("length", &self.bytes.len())
            .finish_non_exhaustive()
    }
}
impl SettingsFile {
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() < 0xa8 || &bytes[..16] != MAGIC || &bytes[16..20] != b"0100" {
            return Err("unsupported settings file header".into());
        }
        let word = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        if word(0x98) != 0xa8 || word(0xa0).checked_add(0xa8) != Some(bytes.len()) {
            return Err("settings payload bounds mismatch".into());
        }
        let model = ascii_field(&bytes[0x14..0x34])?;
        Ok(Self { bytes, model })
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
    pub fn model(&self) -> &str {
        &self.model
    }
    /// Opaque body identity; do not publish it or infer it equals PTP's serial string.
    pub fn body_identity(&self) -> &[u8] {
        &self.bytes[0x34..0x54]
    }
    fn qualify(&self, firmware: &str) -> Result<(), String> {
        if self.model != "X100VI" || firmware != "1.31" || self.bytes.len() != 70524 {
            return Err("no qualified editable layout for this model/firmware/size".into());
        }
        Ok(())
    }
    // X100VI 1.31 only. The checksum and two volatile ranges are excluded
    // from the payload sum (FujiKit protocol §4.6).
    fn checksum_bias(&self) -> u16 {
        let stored = u16::from_le_bytes(self.bytes[0x108..0x10a].try_into().unwrap());
        [
            &self.bytes[0xa8..0x108],
            &self.bytes[0x10c..0xf6bc],
            &self.bytes[0xf6c6..0xf71e],
            &self.bytes[0xf72a..],
        ]
        .into_iter()
        .flatten()
        .fold(stored, |sum, &b| sum.wrapping_sub(u16::from(b)))
    }
    /// Incremental checksum consistency relative to a trusted same-body original.
    /// This is not an independent whole-file checksum validation: the constant is body-specific.
    pub fn verify_edit(&self, original: &Self, firmware: &str) -> Result<(), String> {
        self.qualify(firmware)?;
        original.qualify(firmware)?;
        let mut expected = u16::from_le_bytes(original.bytes[0x108..0x10a].try_into().unwrap());
        for (at, (&old, &new)) in original.bytes.iter().zip(&self.bytes).enumerate() {
            if old == new || (0x108..0x10a).contains(&at) {
                continue;
            }
            if !editable_offset(at) {
                return Err(format!("unqualified edit at {at:#x}"));
            }
            expected = expected
                .wrapping_sub(u16::from(old))
                .wrapping_add(u16::from(new));
        }
        if self.bytes[0x108..0x10a] != expected.to_le_bytes() {
            return Err("incremental checksum mismatch".into());
        }
        Ok(())
    }
    /// Only independently documented, single-byte look fields are editable here.
    pub fn edit(&self, firmware: &str, changes: &[FileEdit]) -> Result<Self, String> {
        self.qualify(firmware)?;
        let mut output = self.clone();
        let mut checksum = u16::from_le_bytes(self.bytes[0x108..0x10a].try_into().unwrap());
        for change in changes {
            let at = change.position()?;
            checksum = checksum
                .wrapping_sub(u16::from(output.bytes[at]))
                .wrapping_add(u16::from(change.raw));
            output.bytes[at] = change.raw;
        }
        output.bytes[0x108..0x10a].copy_from_slice(&checksum.to_le_bytes());
        for slot in 0..7 {
            let anchor = 0xf800 + slot * 0x400;
            if output.bytes[anchor + 0x123] == 0
                && output.bytes[anchor + 0x11d] != 0
                && changes.iter().any(|change| {
                    usize::from(change.slot - 1) == slot
                        && matches!(
                            change.field,
                            FileField::SubjectDetection | FileField::FaceEyeDetection
                        )
                })
            {
                return Err("subject detection requires face/eye detection off".into());
            }
        }
        output.verify_edit(self, firmware)?;
        Ok(output)
    }
}
fn ascii_field(bytes: &[u8]) -> Result<String, String> {
    let end = bytes
        .iter()
        .position(|b| *b == 0)
        .ok_or("unterminated settings field")?;
    if !bytes[..end].iter().all(u8::is_ascii) {
        return Err("non-ASCII settings field".into());
    }
    String::from_utf8(bytes[..end].to_vec()).map_err(|e| e.to_string())
}
#[derive(Debug, Clone, Copy)]
pub enum FileField {
    Sharpness,
    Highlight,
    Shadow,
    ColorChrome,
    ColorChromeBlue,
    GrainStrength,
    GrainSize,
    IsMode,
    WrapFocusPoint,
    AfIlluminator,
    FocusCheck,
    ColorSpace,
    LongExposureNoiseReduction,
    CorrectedAfFrame,
    MfAssist,
    InterlockMfAssist,
    AfMf,
    NdFilter,
    ConversionLens,
    TouchScreenMode,
    OperationSound,
    SmoothSkin,
    AfMode,
    AfAll,
    SelfTimer,
    SaveSelfTimer,
    SelfTimerLamp,
    PreAf,
    ReleasePriorityAfs,
    InterlockSpotAe,
    IntervalPriority,
    RawRecording,
    Heif,
    FlickerReduction,
    FaceEyeDetection,
    SubjectDetection,
    AfPointDisplay,
    NumberFocusPoints,
    AfcCustom,
    InstantAf,
    DepthOfFieldScale,
    ShutterType,
    AutoIsoDefault(u8),
    AutoIsoMaximum(u8),
    AutoIsoMinimumShutter(u8),
}
impl FileField {
    fn offset(self) -> Result<isize, String> {
        use FileField::*;
        Ok(match self {
            Sharpness => 0x79,
            Highlight => 0x7b,
            Shadow => 0x7d,
            ColorChrome => 0x7f,
            ColorChromeBlue => 0x80,
            GrainStrength => 0x81,
            GrainSize => 0x82,
            IsMode => -0x52,
            WrapFocusPoint => -0x4e,
            AfIlluminator => -0x4d,
            FocusCheck => -0x4a,
            ColorSpace => -0x48,
            LongExposureNoiseReduction => -0x47,
            CorrectedAfFrame => -0x45,
            MfAssist => -0x44,
            InterlockMfAssist => -0x3e,
            AfMf => -0x3a,
            NdFilter => -0x27,
            ConversionLens => -0x25,
            TouchScreenMode => -0x24,
            OperationSound => -0x22,
            SmoothSkin => 0x83,
            AfMode => 0x84,
            AfAll => 0x88,
            SelfTimer => 0x9e,
            SaveSelfTimer => 0xa0,
            SelfTimerLamp => 0xa1,
            PreAf => 0xa2,
            ReleasePriorityAfs => 0xa3,
            InterlockSpotAe => 0xb7,
            IntervalPriority => 0x100,
            RawRecording => 0x101,
            Heif => 0x103,
            FlickerReduction => 0x104,
            FaceEyeDetection => 0x11d,
            SubjectDetection => 0x123,
            AfPointDisplay => 0x125,
            NumberFocusPoints => 0x126,
            AfcCustom => 0x127,
            InstantAf => 0x141,
            DepthOfFieldScale => 0x143,
            ShutterType => 0x144,
            AutoIsoDefault(bank) | AutoIsoMaximum(bank) | AutoIsoMinimumShutter(bank) => {
                if !(1..=3).contains(&bank) {
                    return Err("AUTO ISO bank outside 1..3".into());
                }
                // Three parallel arrays of AUTO1, AUTO2, AUTO3 (settings map §6).
                isize::from(bank - 1)
                    + match self {
                        AutoIsoDefault(_) => 0xaa,
                        AutoIsoMaximum(_) => 0xad,
                        _ => 0xb0,
                    }
            }
        })
    }
    fn allowed(self, raw: u8) -> bool {
        use FileField::*;
        match self {
            Sharpness => raw <= 8,
            Highlight | Shadow => raw <= 12,
            ColorChrome | ColorChromeBlue | GrainStrength | SelfTimer | RawRecording => raw <= 2,
            AfMode => matches!(raw, 0 | 2 | 3),
            TouchScreenMode => matches!(raw, 1 | 3),
            OperationSound => matches!(raw, 1 | 2),
            AfcCustom => raw <= 5,
            AutoIsoDefault(_) => raw == 20,
            AutoIsoMaximum(_) => raw <= 1,
            AutoIsoMinimumShutter(_) => matches!(raw, 10 | 13 | 26),
            _ => raw <= 1,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct FileEdit {
    pub slot: u8,
    pub field: FileField,
    pub raw: u8,
}
impl FileEdit {
    fn position(&self) -> Result<usize, String> {
        if !(1..=7).contains(&self.slot) {
            return Err("invalid slot".into());
        }
        if !self.field.allowed(self.raw) {
            return Err("file field value outside qualified range".into());
        }
        Ok((0xf800isize + isize::from(self.slot - 1) * 0x400 + self.field.offset()?) as usize)
    }
}
fn editable_offset(at: usize) -> bool {
    const OFFSETS: &[isize] = &[
        -0x52, -0x4e, -0x4d, -0x4a, -0x48, -0x47, -0x45, -0x44, -0x3e, -0x3a, -0x27, -0x25, -0x24,
        -0x22, 0x79, 0x7b, 0x7d, 0x7f, 0x80, 0x81, 0x82, 0x83, 0x84, 0x88, 0x9e, 0xa0, 0xa1, 0xa2,
        0xa3, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf, 0xb0, 0xb1, 0xb2, 0xb7, 0x100, 0x101, 0x103,
        0x104, 0x11d, 0x123, 0x125, 0x126, 0x127, 0x141, 0x143, 0x144,
    ];
    (0..7).any(|slot| {
        OFFSETS
            .iter()
            .any(|offset| at == (0xf800isize + slot * 0x400 + offset) as usize)
    })
}

/// Caller policy for a separately qualified native USB backup/restore transport.
#[derive(Debug, Clone)]
pub struct BackupCapability {
    pub identity: Identity,
    pub maximum_bytes: u32,
    pub qualification: String,
}
#[derive(Debug, Clone)]
pub struct Backup {
    identity: Identity,
    file: SettingsFile,
}
impl Backup {
    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    pub fn file(&self) -> &SettingsFile {
        &self.file
    }

    /// Build a restore candidate only from qualified edits to a known backup.
    pub fn edit(&self, changes: &[FileEdit]) -> Result<Self, String> {
        Ok(Self {
            identity: self.identity.clone(),
            file: self.file.edit(&self.identity.firmware, changes)?,
        })
    }

    /// Reopen a previously stored, trusted camera backup using a fresh download
    /// as the reference. The checksum detects accidents, not malicious edits.
    /// Use a separate, freshly powered session for the actual upload.
    pub fn reopen_trusted(&self, saved: SettingsFile) -> Result<Self, String> {
        self.file.qualify(&self.identity.firmware)?;
        saved.qualify(&self.identity.firmware)?;
        if saved.bytes[..0xa8] != self.file.bytes[..0xa8]
            || saved.bytes[0x10a..0x10c] != self.file.bytes[0x10a..0x10c]
            || saved.checksum_bias() != self.file.checksum_bias()
        {
            return Err("saved header or checksum differs from this body and firmware".into());
        }
        Ok(Self {
            identity: self.identity.clone(),
            file: saved,
        })
    }

    /// Compare a post-power-cycle download with the expected values at the
    /// requested fields. Unrelated counters can change across a restart.
    pub fn verify_fields(&self, readback: &Self, fields: &[FileEdit]) -> Result<(), String> {
        if self.identity != readback.identity
            || self.file.body_identity() != readback.file.body_identity()
        {
            return Err("readback is from a different camera".into());
        }
        self.file.qualify(&self.identity.firmware)?;
        readback.file.qualify(&self.identity.firmware)?;
        if fields.is_empty() {
            return Err("no fields to verify".into());
        }
        for change in fields {
            let at = change.position()?;
            if self.file.bytes[at] != change.raw || readback.file.bytes[at] != change.raw {
                return Err(format!(
                    "C{} {:?} differs from requested value",
                    change.slot, change.field
                ));
            }
        }
        Ok(())
    }
}
pub async fn download<T: Transport>(
    s: &mut Session<T>,
    caps: &BackupCapability,
) -> Result<Backup, String> {
    check(s, &caps.identity, 6).await?;
    let reply = s
        .call(0x1008, &[0], None)
        .await
        .map_err(|e| e.to_string())?;
    let info = ObjectInfo::parse(&reply.data).map_err(|e| e.to_string())?;
    if info.format != 0x5000 || info.size > caps.maximum_bytes || info.size < 0xa8 {
        return Err("unexpected backup object format/size".into());
    }
    let bytes = s
        .call(0x1009, &[0], None)
        .await
        .map_err(|e| e.to_string())?
        .data;
    if bytes.len() != info.size as usize {
        return Err("backup object length mismatch".into());
    }
    let file = SettingsFile::parse(bytes)?;
    if file.model() != caps.identity.model {
        return Err("backup model mismatch".into());
    }
    Ok(Backup {
        identity: caps.identity.clone(),
        file,
    })
}
/// Explicit approval of a whole-camera replacement, scoped to exact bytes and identity.
pub struct RestorePermit {
    identity: Identity,
    bytes: Vec<u8>,
}
impl RestorePermit {
    pub fn approve(backup: &Backup) -> Self {
        Self {
            identity: backup.identity.clone(),
            bytes: backup.file.bytes.clone(),
        }
    }
}
/// Upload requires a caller-qualified body/firmware and approval of these exact bytes.
/// The caller must arrange the documented fresh power-on session and power-cycle afterward.
/// Acceptance is reported separately from persistent verification (which requires reconnect/readback).
pub async fn restore<T: Transport>(
    s: &mut Session<T>,
    caps: &BackupCapability,
    backup: &Backup,
    permit: &RestorePermit,
) -> Result<(), String> {
    if caps.qualification.trim().is_empty()
        || caps.identity != backup.identity
        || permit.identity != backup.identity
        || permit.bytes != backup.file.bytes
        || backup.file.model() != caps.identity.model
    {
        return Err("restore lacks matching qualification, identity, or byte approval".into());
    }
    let size = u32::try_from(backup.file.bytes.len()).map_err(|_| "backup too large")?;
    if size > caps.maximum_bytes {
        return Err("backup exceeds transfer limit".into());
    }
    backup.file.qualify(&caps.identity.firmware)?;
    if caps.identity.serial.trim().is_empty() || backup.file.body_identity().iter().all(|&b| b == 0)
    {
        return Err("restore requires camera serial identity".into());
    }
    check(s, &caps.identity, 6).await?;
    let mut info = vec![0u8; 1076];
    info[4..6].copy_from_slice(&0x5000u16.to_le_bytes());
    info[8..12].copy_from_slice(&size.to_le_bytes());
    s.call(0x100c, &[0, 0], Some(&info))
        .await
        .map_err(|e| e.to_string())?;
    s.call(0x100d, &[], Some(backup.file.bytes()))
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}
