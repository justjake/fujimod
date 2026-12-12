//! Optional XApp object-property browsing with session-local fallback.
use super::{Error, Profile, Result, Session, Transport};
use fujimod_ptp::GET_OBJECT_PROP_VALUE;

pub const OBJECT_SIZE: u16 = 0xdc04;
pub const OBJECT_FILENAME: u16 = 0xdc07;
pub const DATE_CREATED: u16 = 0xdc08;
pub const COMPRESSED_OBJECT_SIZE: u16 = 0xd802;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataSource {
    ObjectProperties,
    ObjectInfo,
}
/// Browsing data, not a substitute for the original ObjectInfo identity used
/// by downloads/receipts. Size reflects the camera's current transfer settings;
/// an ObjectInfo fallback can contain its default placeholder size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowseMetadata {
    pub handle: u32,
    pub size: u64,
    /// Untrusted camera text, preserved without path normalization.
    pub filename: String,
    /// Raw PTP date text; absence is not inferred to mean a particular date.
    pub capture_date: Option<String>,
    pub source: MetadataSource,
}

/// Bind fallback state to one borrowed session. Retain this reader while
/// browsing that session; a new connection gets a new reader. Only XApp uses
/// the fast path. ObjectInfo priming for thumbnails/downloads remains required.
pub struct MetadataReader<'a, T> {
    session: &'a mut Session<T>,
    fast: bool,
    dates: bool,
}
impl<'a, T: Transport> MetadataReader<'a, T> {
    pub fn new(session: &'a mut Session<T>, profile: Profile) -> Self {
        Self {
            session,
            fast: profile == Profile::XApp,
            dates: true,
        }
    }
    pub fn into_session(self) -> &'a mut Session<T> {
        self.session
    }
    pub fn uses_object_properties(&self) -> bool {
        self.fast
    }
    /// Access the same session for primed thumbnails or other gallery work
    /// without losing the per-session property fallback decision.
    pub fn session(&mut self) -> &mut Session<T> {
        self.session
    }
    pub async fn read(&mut self, handle: u32) -> Result<BrowseMetadata> {
        if handle == 0 || handle == u32::MAX {
            return Err(Error::Protocol("invalid gallery metadata handle".into()));
        }
        if self.fast {
            if let Some(metadata) = self.quick(handle).await? {
                return Ok(metadata);
            }
            self.fast = false;
        }
        let info = self.session.object_info(handle).await?;
        Ok(BrowseMetadata {
            handle,
            size: u64::from(info.size),
            filename: info.filename,
            capture_date: nonempty(info.capture_date),
            source: MetadataSource::ObjectInfo,
        })
    }
    async fn quick(&mut self, handle: u32) -> Result<Option<BrowseMetadata>> {
        let Some(size) = property(self.session, handle, OBJECT_SIZE)
            .await?
            .and_then(|b| size_value(&b))
            .filter(|n| *n > 0)
        else {
            return Ok(None);
        };
        let Some(filename) = property(self.session, handle, OBJECT_FILENAME)
            .await?
            .and_then(|b| string_value(&b))
            .and_then(nonempty)
        else {
            return Ok(None);
        };
        let capture_date = if self.dates {
            match property(self.session, handle, DATE_CREATED).await? {
                Some(bytes) => match string_value(&bytes) {
                    Some(date) => nonempty(date),
                    None => {
                        self.dates = false;
                        None
                    }
                },
                None => {
                    self.dates = false;
                    None
                }
            }
        } else {
            None
        };
        Ok(Some(BrowseMetadata {
            handle,
            size,
            filename,
            capture_date,
            source: MetadataSource::ObjectProperties,
        }))
    }
}
fn nonempty(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}
fn size_value(bytes: &[u8]) -> Option<u64> {
    match bytes.len() {
        4 => Some(u64::from(u32::from_le_bytes(bytes.try_into().ok()?))),
        8 => Some(u64::from_le_bytes(bytes.try_into().ok()?)),
        _ => None,
    }
}
fn string_value(bytes: &[u8]) -> Option<String> {
    let count = usize::from(*bytes.first()?);
    if bytes.len() != 1 + count * 2 {
        return None;
    }
    if count == 0 {
        return Some(String::new());
    }
    let units: Vec<u16> = bytes[1..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes([v[0], v[1]]))
        .collect();
    if units.last() != Some(&0) || units[..count - 1].contains(&0) {
        return None;
    }
    String::from_utf16(&units[..count - 1]).ok()
}
async fn property<T: Transport>(
    s: &mut Session<T>,
    handle: u32,
    code: u16,
) -> Result<Option<Vec<u8>>> {
    match s
        .call(GET_OBJECT_PROP_VALUE, &[handle, u32::from(code)], None)
        .await
    {
        Ok(reply) => Ok(Some(reply.data)),
        // MTP InvalidObjectPropCode, plus standard unsupported responses.
        Err(fujimod_ptp::Error::Response {
            code: 0xa801 | 0x200a | 0x2005,
            ..
        }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
/// Optional XApp size hint after selecting a resized representation. Accepts
/// only a positive value smaller than the reported original size. Unsupported
/// or malformed values give None; transport/handle/access errors propagate.
/// This hint never replaces bounded reads and JPEG completion validation.
pub async fn resized_size_hint<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    handle: u32,
    original_size: u64,
) -> Result<Option<u64>> {
    if profile != Profile::XApp {
        return Ok(None);
    }
    if handle == 0 || handle == u32::MAX {
        return Err(Error::Protocol("invalid gallery metadata handle".into()));
    }
    Ok(property(s, handle, COMPRESSED_OBJECT_SIZE)
        .await?
        .and_then(|b| size_value(&b))
        .filter(|size| *size > 0 && *size < original_size))
}
