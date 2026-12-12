//! Native USB backup files. File bytes remain separate from serializable metadata.
use crate::settings::{Identity, check};
use fujimod_ptp::{ObjectInfo, Session, Transport};

const MAGIC: &[u8] = b"FUJIFILMX-BACKUP";
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsFile {
    bytes: Vec<u8>,
    model: String,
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
            if !(1..=7).contains(&change.slot) {
                return Err("invalid slot".into());
            }
            let (offset, maximum) = change.field.layout();
            if change.raw > maximum {
                return Err("file field value outside qualified range".into());
            }
            let at = 0xf800 + usize::from(change.slot - 1) * 0x400 + offset;
            checksum = checksum
                .wrapping_sub(u16::from(output.bytes[at]))
                .wrapping_add(u16::from(change.raw));
            output.bytes[at] = change.raw;
        }
        output.bytes[0x108..0x10a].copy_from_slice(&checksum.to_le_bytes());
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
}
impl FileField {
    fn layout(self) -> (usize, u8) {
        match self {
            Self::Sharpness => (0x79, 8),
            Self::Highlight => (0x7b, 12),
            Self::Shadow => (0x7d, 12),
            Self::ColorChrome => (0x7f, 2),
            Self::ColorChromeBlue => (0x80, 2),
            Self::GrainStrength => (0x81, 2),
            Self::GrainSize => (0x82, 1),
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct FileEdit {
    pub slot: u8,
    pub field: FileField,
    pub raw: u8,
}
fn editable_offset(at: usize) -> bool {
    (0..7).any(|slot| {
        [0x79, 0x7b, 0x7d, 0x7f, 0x80, 0x81, 0x82]
            .iter()
            .any(|offset| at == 0xf800 + slot * 0x400 + offset)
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
    pub identity: Identity,
    pub file: SettingsFile,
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
#[derive(Debug)]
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
