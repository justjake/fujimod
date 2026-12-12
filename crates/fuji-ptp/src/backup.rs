//! Native USB backup files. File bytes remain separate from serializable metadata.
mod look;
mod original;
mod recipe;
mod verification;
pub use look::NativeLook;
pub use original::Receipt;
pub use recipe::{RecipeDependency, RecipePlan};

pub use verification::{Differences, RestorePlan, RestoreRequest, Verification};

pub mod legacy;
pub mod xe5;
pub mod xt5;

use crate::settings::{Identity, check};
use fujimod_ptp::{ObjectInfo, Session, Transport};

fn slot_anchor(slot: u8) -> Result<usize, String> {
    if !(1..=7).contains(&slot) {
        return Err("invalid slot".into());
    }
    Ok(0xf800 + usize::from(slot - 1) * 0x400)
}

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
        for slot in 1..=7 {
            let anchor = slot_anchor(slot)?;
            if output.bytes[anchor + 0x123] == 0
                && output.bytes[anchor + 0x11d] != 0
                && changes.iter().any(|change| {
                    change.slot == slot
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// Fields currently mapped by this bounded inspector/editor.
    pub fn mapped() -> &'static [Self] {
        use FileField::*;
        &[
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
            AutoIsoDefault(1),
            AutoIsoDefault(2),
            AutoIsoDefault(3),
            AutoIsoMaximum(1),
            AutoIsoMaximum(2),
            AutoIsoMaximum(3),
            AutoIsoMinimumShutter(1),
            AutoIsoMinimumShutter(2),
            AutoIsoMinimumShutter(3),
        ]
    }
    pub fn label(self) -> String {
        match self {
            Self::AutoIsoDefault(bank) => format!("Auto ISO {bank} default"),
            Self::AutoIsoMaximum(bank) => format!("Auto ISO {bank} maximum"),
            Self::AutoIsoMinimumShutter(bank) => format!("Auto ISO {bank} minimum shutter"),
            _ => {
                let name = format!("{self:?}");
                let mut label = String::new();
                for (i, c) in name.chars().enumerate() {
                    if i != 0 && c.is_ascii_uppercase() {
                        label.push(' ');
                    }
                    label.push(c);
                }
                label
            }
        }
    }
    fn position(self, slot: u8) -> Result<usize, String> {
        slot_anchor(slot)?
            .checked_add_signed(self.offset()?)
            .ok_or_else(|| "invalid field position".into())
    }
    fn meaning(self, raw: u8) -> Option<String> {
        use FileField::*;
        // Read-only legacy shutter code 3 is documented; the write range stays 0..1.
        if self == ShutterType && raw == 3 {
            return Some("Mechanical (legacy encoding)".into());
        }
        if !self.allowed(raw) {
            return None;
        }
        let pair = |a: &str, b: &str| {
            if raw == 0 {
                a.to_string()
            } else {
                b.to_string()
            }
        };
        Some(match self {
            Sharpness => format!("{:+}", 4 - i16::from(raw)),
            Highlight | Shadow => format!("{:+.1}", f32::from(raw) / 2.0 - 2.0),
            ColorChrome | ColorChromeBlue => ["Off", "Weak", "Strong"][usize::from(raw)].into(),
            GrainStrength => ["Strong", "Weak", "Off"][usize::from(raw)].into(),
            GrainSize => pair("Small", "Large"),
            IsMode => pair("Continuous", "Shooting only"),
            WrapFocusPoint => pair("Enable", "Disable"),
            AfIlluminator
            | FocusCheck
            | LongExposureNoiseReduction
            | CorrectedAfFrame
            | NdFilter
            | PreAf
            | SubjectDetection => pair("On", "Off"),
            ColorSpace => pair("sRGB", "Adobe RGB"),
            MfAssist => pair("Off", "Split"),
            ConversionLens => pair("Off", "Wide"),
            TouchScreenMode => if raw == 1 { "Touch shooting" } else { "AF" }.into(),
            OperationSound => if raw == 1 { "On" } else { "Off" }.into(),
            SmoothSkin => pair("Off", "Weak"),
            AfMode => match raw {
                0 => "Wide/Tracking",
                2 => "Single point",
                _ => "Zone",
            }
            .into(),
            SelfTimer => ["Off", "2 s", "10 s"][usize::from(raw)].into(),
            ReleasePriorityAfs => pair("Release", "Focus"),
            RawRecording => ["Uncompressed", "Lossless", "Compressed"][usize::from(raw)].into(),
            Heif => pair("JPEG", "HEIF"),
            FlickerReduction => pair("Off", "All frames"),
            NumberFocusPoints => pair("117", "425"),
            AfcCustom => format!("Set {}", raw + 1),
            InstantAf => pair("AF-S", "AF-C"),
            DepthOfFieldScale => pair("Pixel", "Film format"),
            ShutterType => pair("Mechanical", "Electronic"),
            AutoIsoDefault(_) => "125".into(),
            AutoIsoMaximum(_) => (12800u16 >> raw).to_string(),
            AutoIsoMinimumShutter(_) => match raw {
                10 => "1/125 s",
                13 => "1/60 s",
                _ => "Auto",
            }
            .into(),
            InterlockMfAssist | AfMf | AfAll | SaveSelfTimer | SelfTimerLamp | InterlockSpotAe
            | IntervalPriority | FaceEyeDetection | AfPointDisplay => pair("Off", "On"),
        })
    }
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
        self.field.position(self.slot)
    }
}
fn editable_offset(at: usize) -> bool {
    (1..=7).any(|slot| {
        FileField::mapped()
            .iter()
            .any(|field| field.position(slot) == Ok(at))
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
    downloaded: bool,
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
            downloaded: false,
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
            downloaded: false,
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
        downloaded: true,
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
    backup.check_restore_source()?;
    if !s.is_unused() {
        return Err("restore requires a new, unused PTP session".into());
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

/// One mapped byte. Unknown encodings stay raw and are never guessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldReadout {
    pub field: FileField,
    pub offset: usize,
    pub raw: u8,
    pub meaning: Option<String>,
    /// Whether this encoding is in the existing edit allowlist, not write authorization.
    pub editable: bool,
}
impl std::fmt::Display for FieldReadout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}: {} (raw 0x{:02x}, @0x{:x})",
            self.field.label(),
            self.meaning.as_deref().unwrap_or("Unknown"),
            self.raw,
            self.offset
        )
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotReadout {
    pub slot: u8,
    /// None when the bounded name field is not printable ASCII.
    pub name: Option<String>,
    pub fields: Vec<FieldReadout>,
}
impl std::fmt::Display for SlotReadout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "C{}: {}",
            self.slot,
            self.name.as_deref().unwrap_or("Unknown name")
        )?;
        for field in &self.fields {
            writeln!(f, "  {field}")?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub slot: u8,
    pub before: FieldReadout,
    pub after: FieldReadout,
}
impl std::fmt::Display for FileChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "C{} {}: {} [0x{:02x}] -> {} [0x{:02x}]",
            self.slot,
            self.before.field.label(),
            self.before.meaning.as_deref().unwrap_or("Unknown"),
            self.before.raw,
            self.after.meaning.as_deref().unwrap_or("Unknown"),
            self.after.raw
        )
    }
}
impl SettingsFile {
    /// Inspect only the documented X100VI 1.31 layout; never infer firmware from bytes.
    pub fn inspect_field(
        &self,
        firmware: &str,
        slot: u8,
        field: FileField,
    ) -> Result<FieldReadout, String> {
        self.qualify(firmware)?;
        let offset = field.position(slot)?;
        let raw = self.bytes[offset];
        Ok(FieldReadout {
            field,
            offset,
            raw,
            meaning: field.meaning(raw),
            editable: field.allowed(raw),
        })
    }
    fn slot_name(&self, anchor: usize) -> Option<String> {
        let at = anchor + 0x1e5;
        let bytes = &self.bytes[at..at + 26];
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        bytes[..end]
            .iter()
            .all(|b| (0x20..=0x7e).contains(b))
            .then(|| String::from_utf8(bytes[..end].to_vec()).unwrap())
    }
    /// Inspect the mapped fields and bounded 26-byte name of one C1–C7 slot.
    pub fn inspect_slot(&self, firmware: &str, slot: u8) -> Result<SlotReadout, String> {
        self.qualify(firmware)?;
        let name = self.slot_name(slot_anchor(slot)?);
        let fields = FileField::mapped()
            .iter()
            .map(|&field| self.inspect_field(firmware, slot, field))
            .collect::<Result<_, _>>()?;
        Ok(SlotReadout { slot, name, fields })
    }
    /// Validate an edit through the existing editor, then report its net mapped changes.
    /// Repeated edits to the same byte use the editor's last-value-wins behavior.
    /// This pure offline plan neither authorizes nor performs a camera write.
    pub fn plan_edit(&self, firmware: &str, edits: &[FileEdit]) -> Result<Vec<FileChange>, String> {
        let result = self.edit(firmware, edits)?;
        self.diff_fields(firmware, &result)
    }
    /// Compare mapped fields on the same body/layout. This is not a whole-file
    /// diff or checksum verification; unmapped bytes and slot names are excluded.
    pub fn diff_fields(&self, firmware: &str, other: &Self) -> Result<Vec<FileChange>, String> {
        self.qualify(firmware)?;
        other.qualify(firmware)?;
        if self.bytes[..0xa8] != other.bytes[..0xa8] {
            return Err("settings headers differ; field diff requires the same body/layout".into());
        }
        let mut changes = Vec::new();
        for slot in 1..=7 {
            for &field in FileField::mapped() {
                let before = self.inspect_field(firmware, slot, field)?;
                let after = other.inspect_field(firmware, slot, field)?;
                if before.raw != after.raw {
                    changes.push(FileChange {
                        slot,
                        before,
                        after,
                    });
                }
            }
        }
        Ok(changes)
    }
}
