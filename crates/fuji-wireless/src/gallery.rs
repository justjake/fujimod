//! Legacy Camera Remote and XApp gallery negotiation and transfer preparation.
//! Wire references: libfuji `fuji.c` / `fujiptp.h`; see GALLERY.md.
mod resized;
pub mod resized_batch;
pub use resized::{ResizedOptions, ResizedProgress, ResizedSink, download_resized_to};
mod battery;
pub use battery::XAppBattery;
mod batch;
mod catalog;
pub use catalog::{Catalog, CatalogEntry, CatalogLimits, CatalogOrder, CatalogPage};
mod filters;
pub use filters::{DateRange, FilterDate, StarRatings, TypedFilter, apply_typed_filter};
mod inspect;
mod metadata;
pub use batch::{BatchItem, BatchLimits, BatchProgress, BatchSelection, download_batch};
pub use inspect::{Inspection, inspect_original};
pub use metadata::{BrowseMetadata, MetadataReader, MetadataSource, resized_size_hint};

use crate::import::{Destination, Progress, save_original};
use crate::{CAMERA_STATE, CLIENT_STATE, CORRECT_FILE_SIZE, Error, OBJECT_COUNT, Result, events};
use fujimod_ptp::{
    GET_DEVICE_PROP_VALUE, GET_THUMB, ObjectInfo, SET_DEVICE_PROP_VALUE, Session, Transport,
};

pub const COMPRESS_SMALL: u16 = 0xd226;
pub const SD_CARD_SLOT: u16 = 0xd244;
pub const FILTER_COUNT: u16 = 0xd620;
pub const FILTER_HANDLES: u16 = 0xd621;
pub const SELECTED_IMAGES: u16 = 0xd220;
pub const AUTO_TRANSFER_REMAINING: u16 = 0xdf41;
pub const GET_FILTER_PROPERTIES: u16 = 0x9050;
pub const GET_IMPORT_DATES: u16 = 0x9053;
pub const GET_PREVIEW_INFO: u16 = 0x9054;
pub const GET_PREVIEW_THUMB: u16 = 0x9055;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Legacy,
    LegacyRemote,
    XApp,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferSize {
    Original,
    Resized { rate: u16 },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdCardSlot {
    Single,
    One,
    Two,
}
impl SdCardSlot {
    fn value(self) -> u8 {
        match self {
            Self::Single => 0,
            Self::One => 1,
            Self::Two => 2,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gallery {
    pub profile: Profile,
    pub sd_card_slot: SdCardSlot,
    pub handles: Vec<u32>,
    pub import: Option<ImportMetadata>,
}

pub(crate) async fn get<T: Transport>(s: &mut Session<T>, property: u16) -> Result<Vec<u8>> {
    Ok(s.call(GET_DEVICE_PROP_VALUE, &[u32::from(property)], None)
        .await?
        .data)
}
pub(crate) async fn set<T: Transport>(
    s: &mut Session<T>,
    property: u16,
    value: &[u8],
) -> Result<()> {
    s.call(SET_DEVICE_PROP_VALUE, &[u32::from(property)], Some(value))
        .await?;
    Ok(())
}
pub(crate) fn number(bytes: &[u8]) -> Result<u32> {
    match bytes {
        [v] => Ok(u32::from(*v)),
        [a, b] => Ok(u32::from(u16::from_le_bytes([*a, *b]))),
        [a, b, c, d] => Ok(u32::from_le_bytes([*a, *b, *c, *d])),
        _ => Err(Error::Protocol("invalid scalar property length".into())),
    }
}
pub(crate) async fn echo<T: Transport>(s: &mut Session<T>, property: u16) -> Result<()> {
    let value = get(s, property).await?;
    number(&value)?;
    set(s, property, &value).await
}

/// Select a gallery mode using the caller's detected wire profile, never its model name.
/// Maximum object count bounds both positional legacy lists and real XApp handle lists.
pub async fn switch_gallery<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    max_objects: usize,
) -> Result<Gallery> {
    match profile {
        Profile::Legacy => {
            set(s, CLIENT_STATE, &2u16.to_le_bytes()).await?;
            events(s).await?;
            echo(s, 0xdf22).await?;
        }
        Profile::LegacyRemote | Profile::XApp => {
            events(s).await?;
            set(s, CAMERA_STATE, &6u16.to_le_bytes()).await?;
            events(s).await?;
            events(s).await?;
            let mode: u16 = if profile == Profile::XApp { 20 } else { 11 };
            set(s, CLIENT_STATE, &mode.to_le_bytes()).await?;
            if profile == Profile::XApp {
                echo(s, 0xdf28).await?;
            } else {
                events(s).await?;
                get(s, 0xdf25).await?;
                set(s, 0xdf25, &5u32.to_le_bytes()).await?;
            }
        }
    }
    let sd_card_slot = if profile == Profile::Legacy {
        SdCardSlot::Single
    } else {
        current_sd_card_slot(s).await?
    };
    let import = if profile == Profile::XApp {
        Some(configure_xapp(s).await?)
    } else {
        None
    };
    let handles = list_handles(s, profile, max_objects).await?;
    events(s).await?;
    Ok(Gallery {
        profile,
        sd_card_slot,
        handles,
        import,
    })
}
/// Retain both responses from XApp initialization. New descriptor formats
/// should not prevent browsing. Parse the schema only when using filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportMetadata {
    /// A filter write was attempted for this SD card slot. Relisting must
    /// preserve filter scope even when the camera cannot return D620/D621.
    pub require_filtered_handles: bool,
    pub filter_properties: Vec<u8>,
    pub dates: Vec<u8>,
}
impl ImportMetadata {
    /// The count is followed by size-prefixed DevicePropDesc records.
    /// Each size includes its own four bytes (libfuji fujiptp.h).
    pub fn descriptors(&self) -> Result<std::collections::BTreeMap<u16, fujimod_ptp::Property>> {
        use fujimod_ptp::{Property, Reader};
        let mut r = Reader::new(&self.filter_properties);
        let count = r.u32()? as usize;
        if count > r.remaining() / 4 {
            return Err(Error::Protocol("invalid filter count".into()));
        }
        let mut descriptors = std::collections::BTreeMap::new();
        for _ in 0..count {
            let size = r
                .u32()?
                .checked_sub(4)
                .ok_or_else(|| Error::Protocol("short filter record".into()))?;
            let mut record = Reader::new(r.take(size as usize)?);
            let property = Property::read(&mut record)?;
            if record.remaining() != 0 || descriptors.insert(property.code, property).is_some() {
                return Err(Error::Protocol(
                    "invalid or duplicate filter descriptor".into(),
                ));
            }
        }
        if r.remaining() != 0 {
            return Err(Error::Protocol("trailing filter bytes".into()));
        }
        Ok(descriptors)
    }
}
async fn configure_xapp<T: Transport>(s: &mut Session<T>) -> Result<ImportMetadata> {
    set(s, COMPRESS_SMALL, &0u16.to_le_bytes()).await?;
    set(s, CORRECT_FILE_SIZE, &0u16.to_le_bytes()).await?;
    // The startup preview sentinel is defined by XApp, not a listed object's handle.
    s.call(GET_PREVIEW_INFO, &[0x10000001], None).await?;
    s.call(GET_PREVIEW_THUMB, &[0x10000001], None).await?;
    let filter_properties = filter_properties(s).await?;
    get(s, 0xd22b).await?;
    let dates = s.call(GET_IMPORT_DATES, &[0, 30000], None).await?.data;
    Ok(ImportMetadata {
        require_filtered_handles: false,
        filter_properties,
        dates,
    })
}
pub async fn current_sd_card_slot<T: Transport>(s: &mut Session<T>) -> Result<SdCardSlot> {
    let value = match get(s, SD_CARD_SLOT).await {
        // Single-slot X70 1.10 acknowledges D244 without a value.
        Ok(v) if v.is_empty() => 0,
        Ok(v) => number(&v)?,
        Err(Error::Ptp(fujimod_ptp::Error::Response {
            code: fujimod_ptp::DEVICE_PROP_NOT_SUPPORTED,
            ..
        })) => 0,
        Err(e) => return Err(e),
    };
    match value {
        0 | u32::MAX => Ok(SdCardSlot::Single),
        1 => Ok(SdCardSlot::One),
        2 => Ok(SdCardSlot::Two),
        _ => Err(Error::Protocol(format!("unknown SD card slot {value}"))),
    }
}
/// Invalidate old handles as soon as the camera accepts the SD card slot change.
pub async fn switch_sd_card<T: Transport>(
    s: &mut Session<T>,
    gallery: &mut Gallery,
    slot: SdCardSlot,
    max_objects: usize,
) -> Result<()> {
    if gallery.profile != Profile::XApp {
        return Err(Error::Protocol(
            "SD card switching requires XApp gallery".into(),
        ));
    }
    if slot == gallery.sd_card_slot {
        return Ok(());
    }
    if slot == SdCardSlot::Single {
        return Err(Error::Protocol("cannot select single-slot mode".into()));
    }
    set(s, SD_CARD_SLOT, &[slot.value()]).await?;
    // The previous list cannot be used after the camera accepted the slot change.
    gallery.handles.clear();
    gallery.sd_card_slot = slot;
    gallery.import = None;
    gallery.import = Some(configure_xapp(s).await?);
    gallery.handles = list_handles(s, Profile::XApp, max_objects).await?;
    Ok(())
}
pub fn parse_handles(data: &[u8], max_objects: usize) -> Result<Vec<u32>> {
    let count = number(
        data.get(..4)
            .ok_or_else(|| Error::Protocol("missing handle count".into()))?,
    )? as usize;
    if count > max_objects
        || count.checked_mul(4).and_then(|n| n.checked_add(4)) != Some(data.len())
    {
        return Err(Error::Protocol("handle count/length exceeds bounds".into()));
    }
    let handles: Vec<u32> = data[4..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let unique: std::collections::BTreeSet<_> = handles.iter().copied().collect();
    if handles.contains(&0) || handles.contains(&u32::MAX) || unique.len() != handles.len() {
        return Err(Error::Protocol("invalid or duplicate object handle".into()));
    }
    Ok(handles)
}
pub async fn list_handles<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    max_objects: usize,
) -> Result<Vec<u32>> {
    list_handles_with_fallback(s, profile, max_objects, true).await
}
async fn list_handles_with_fallback<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    max_objects: usize,
    fallback: bool,
) -> Result<Vec<u32>> {
    if profile == Profile::XApp {
        let count = match get(s, FILTER_COUNT).await {
            Ok(bytes) => match number(&bytes) {
                Ok(count) => count as usize,
                Err(_) => return standard_handles(s, max_objects, fallback).await,
            },
            Err(e) if unavailable(&e) => return standard_handles(s, max_objects, fallback).await,
            Err(e) => return Err(e),
        };
        if count > max_objects {
            return Err(Error::Protocol("object count exceeds limit".into()));
        }
        let bytes = match get(s, FILTER_HANDLES).await {
            Ok(bytes) => bytes,
            Err(e) if unavailable(&e) => return standard_handles(s, max_objects, fallback).await,
            Err(e) => return Err(e),
        };
        if bytes
            .get(..4)
            .is_some_and(|n| u32::from_le_bytes(n.try_into().unwrap()) as usize > max_objects)
        {
            return Err(Error::Protocol("object count exceeds limit".into()));
        }
        let handles = match parse_handles(&bytes, max_objects) {
            Ok(handles) => handles,
            Err(_) => return standard_handles(s, max_objects, fallback).await,
        };
        if count != handles.len() {
            return Err(Error::Protocol(
                "filtered handle count changed; refresh gallery".into(),
            ));
        }
        Ok(handles)
    } else {
        let count = number(&get(s, OBJECT_COUNT).await?)?;
        if count as usize > max_objects {
            return Err(Error::Protocol("object count exceeds limit".into()));
        }
        Ok((1..=count).collect())
    }
}
fn unavailable(error: &Error) -> bool {
    matches!(
        error,
        Error::Ptp(fujimod_ptp::Error::Response {
            code: fujimod_ptp::DEVICE_PROP_NOT_SUPPORTED | fujimod_ptp::OPERATION_NOT_SUPPORTED,
            ..
        })
    )
}
async fn standard_handles<T: Transport>(
    s: &mut Session<T>,
    max_objects: usize,
    allowed: bool,
) -> Result<Vec<u32>> {
    if !allowed {
        return Err(Error::Protocol(
            "filtered list unavailable; refusing unfiltered fallback".into(),
        ));
    }
    let reply = s
        .call(fujimod_ptp::GET_OBJECT_HANDLES, &[u32::MAX, 0, 0], None)
        .await?;
    parse_handles(&reply.data, max_objects)
}
/// Filter codes are shared across XApp cameras. Values come from the active slot.
#[derive(Debug, Clone, Copy)]
#[repr(u16)]
pub enum Filter {
    DateRange = 0xd601,
    Folder = 0xd602,
    StarRating = 0xd603,
    FileType = 0xd604,
    Subject = 0xd605,
}
pub async fn filter_properties<T: Transport>(s: &mut Session<T>) -> Result<Vec<u8>> {
    Ok(s.call(GET_FILTER_PROPERTIES, &[], None).await?.data)
}
pub async fn apply_filter<T: Transport>(
    s: &mut Session<T>,
    gallery: &mut Gallery,
    filter: Filter,
    value: &fujimod_ptp::Value,
    max_objects: usize,
) -> Result<()> {
    let bytes = prepare_filter(gallery, filter, value, max_objects)?;
    set_filter(s, gallery, filter, &bytes, max_objects).await
}

fn prepare_filter(
    gallery: &Gallery,
    filter: Filter,
    value: &fujimod_ptp::Value,
    max_objects: usize,
) -> Result<Vec<u8>> {
    if max_objects == 0 {
        return Err(Error::Protocol("empty filter object budget".into()));
    }
    if gallery.profile != Profile::XApp {
        return Err(Error::Protocol("filters require XApp".into()));
    }
    let metadata = gallery
        .import
        .as_ref()
        .ok_or_else(|| Error::Protocol("no active filter schema".into()))?;
    if !metadata
        .descriptors()?
        .get(&(filter as u16))
        .is_some_and(|p| p.accepts(value))
    {
        return Err(Error::Protocol("unsupported filter or value".into()));
    }
    Ok(value.encode()?)
}

async fn set_filter<T: Transport>(
    s: &mut Session<T>,
    gallery: &mut Gallery,
    filter: Filter,
    bytes: &[u8],
    max_objects: usize,
) -> Result<()> {
    // A missing response cannot prove the camera kept its old filter.
    gallery
        .import
        .as_mut()
        .ok_or_else(|| Error::Protocol("no active filter schema".into()))?
        .require_filtered_handles = true;
    gallery.handles.clear();
    set(s, filter as u16, bytes).await?;
    gallery.handles = list_handles_with_fallback(s, Profile::XApp, max_objects, false).await?;
    Ok(())
}
pub async fn preview_info<T: Transport>(s: &mut Session<T>, handle: u32) -> Result<Vec<u8>> {
    Ok(s.call(GET_PREVIEW_INFO, &[handle], None).await?.data)
}
pub async fn thumbnail<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    handle: u32,
) -> Result<Vec<u8>> {
    let code = if profile == Profile::XApp {
        GET_PREVIEW_THUMB
    } else {
        GET_THUMB
    };
    // Prime this exact handle immediately before the thumbnail request.
    s.object_info(handle).await?;
    Ok(s.call(code, &[handle], None).await?.data)
}
pub struct OriginalPreview {
    pub info: ObjectInfo,
    pub thumbnail: Option<Vec<u8>>,
    pub header: Vec<u8>,
}

/// Inspect an original and fetch its thumbnail and metadata. Camera Remote
/// requires ObjectInfo immediately before GetThumb. Keep the original identity
/// for later receipt lookup and checked batch downloads. Look up the thumbnail
/// only after reading current ObjectInfo. A hit still refreshes rating metadata.
pub async fn original_preview<T: fujimod_ptp::StreamingTransport>(
    s: &mut Session<T>,
    profile: Profile,
    handle: u32,
    max_bytes: usize,
    cached: impl FnOnce(&ObjectInfo) -> Option<Vec<u8>>,
) -> Result<OriginalPreview> {
    let info = prepare_download(s, profile, handle, TransferSize::Original).await?;
    let code = if profile == Profile::XApp {
        GET_PREVIEW_THUMB
    } else {
        GET_THUMB
    };
    let result = async {
        let thumbnail = if let Some(bytes) = cached(&info).filter(|b| b.len() <= max_bytes) {
            Some(bytes)
        } else {
            match s.download_bounded(code, &[handle], max_bytes).await {
                Ok(reply) => Some(reply.data),
                // PTP NoThumbnailPresent or a body without a thumbnail operation.
                Err(fujimod_ptp::Error::Response {
                    code: 0x2010 | fujimod_ptp::OPERATION_NOT_SUPPORTED,
                    ..
                }) => None,
                Err(error) => return Err(error.into()),
            }
        };

        // On the stock X70 the rating lives in the original's MakerNote,
        // outside GetThumb. Keep page traffic bounded even for large JPEGs.
        let header = if profile == Profile::LegacyRemote
            && info.size > 512
            && info.filename.to_ascii_lowercase().ends_with(".jpg")
        {
            let length = if info.size > 8192 { 8192 } else { 512 };
            match s.partial(handle, 0, length).await {
                Ok(bytes) => bytes,
                Err(fujimod_ptp::Error::Response { .. }) => Vec::new(),
                Err(error) => return Err(error.into()),
            }
        } else {
            Vec::new()
        };
        Ok(OriginalPreview {
            info,
            thumbnail,
            header,
        })
    }
    .await;
    with_cleanup(result, finish_download(s, profile).await)
}

/// Set transfer properties *before* reading ObjectInfo, so its size reflects the
/// requested representation. Resized images may still report original size;
/// the transfer reader must handle a shorter representation. Always call
/// `finish_download` when finished.
pub async fn prepare_download<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    handle: u32,
    size: TransferSize,
) -> Result<ObjectInfo> {
    if profile != Profile::XApp && matches!(size, TransferSize::Resized { .. }) {
        return Err(Error::Protocol(
            "legacy resized transfer has no qualified encoding".into(),
        ));
    }
    let result = async {
        match profile {
            Profile::XApp => {
                let compression = match size {
                    TransferSize::Original => 2u16,
                    TransferSize::Resized { rate } => {
                        set(s, 0xd22e, &rate.to_le_bytes()).await?;
                        1u16
                    }
                };
                set(s, COMPRESS_SMALL, &compression.to_le_bytes()).await?;
                set(s, CORRECT_FILE_SIZE, &1u16.to_le_bytes()).await?;
            }
            _ => {
                events(s).await?;
                set(s, CORRECT_FILE_SIZE, &1u16.to_le_bytes()).await?;
            }
        }
        Ok(s.object_info(handle).await?)
    }
    .await;
    match result {
        Ok(info) => Ok(info),
        Err(e) => with_cleanup(Err(e), finish_download(s, profile).await),
    }
}
fn with_cleanup<T>(result: Result<T>, cleanup: Result<()>) -> Result<T> {
    match (result, cleanup) {
        (Ok(data), Ok(())) => Ok(data),
        (Err(cause), Err(cleanup)) => Err(Error::Cleanup {
            cause: Box::new(cause),
            cleanup: Box::new(cleanup),
        }),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

/// Import one gallery, selected or automatically offered original. Shares
/// receipts and verified resume offsets with PC AUTO SAVE. A saved photo
/// returns total=0. Reset transfer mode even after an interrupted write.
pub async fn download_original<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    handle: u32,
    camera: &str,
    destination: &mut impl Destination,
    notify: impl FnMut(Progress) -> bool,
) -> Result<Progress> {
    download_checked(s, profile, handle, None, camera, destination, notify).await
}

async fn download_checked<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    handle: u32,
    expected: Option<&ObjectInfo>,
    camera: &str,
    destination: &mut impl Destination,
    mut notify: impl FnMut(Progress) -> bool,
) -> Result<Progress> {
    let info = prepare_download(s, profile, handle, TransferSize::Original).await?;
    let photo = crate::Photo::from(&info);
    let mut status = Progress {
        offered: 1,
        ..Default::default()
    };
    let result = async {
        if expected.is_some_and(|old| {
            old.storage != info.storage
                || old.format != info.format
                || crate::Photo::from(old) != photo
        }) {
            return Err(Error::Protocol("photo changed after inspection".into()));
        }
        if !destination.saved(camera, &photo) {
            status.total = 1;
            save_original(
                s,
                if profile == Profile::XApp {
                    crate::import::OriginalSource::XApp(handle)
                } else {
                    crate::import::OriginalSource::Exact(handle)
                },
                camera,
                &photo,
                destination,
                &mut status,
                &mut notify,
            )
            .await?;
            notify(status);
        }
        Ok(status)
    }
    .await;
    with_cleanup(result, finish_download(s, profile).await)
}
pub async fn finish_download<T: Transport>(s: &mut Session<T>, profile: Profile) -> Result<()> {
    if profile == Profile::XApp {
        set(s, COMPRESS_SMALL, &2u16.to_le_bytes()).await?;
        set(s, CORRECT_FILE_SIZE, &0u16.to_le_bytes()).await
    } else {
        events(s).await?;
        set(s, CORRECT_FILE_SIZE, &0u16.to_le_bytes()).await
    }
}
#[derive(Debug, Clone, Copy)]
pub enum SelectionMode {
    AcceptCameraSelection,
    RequestCameraSelection,
    XAppAutomatic,
}
pub async fn begin_selection<T: Transport>(s: &mut Session<T>, mode: SelectionMode) -> Result<()> {
    let value: u16 = match mode {
        SelectionMode::AcceptCameraSelection => 1,
        SelectionMode::RequestCameraSelection => 8,
        SelectionMode::XAppAutomatic => 21,
    };
    set(s, CLIENT_STATE, &value.to_le_bytes()).await?;
    Ok(())
}
/// Read the camera's next selection/remaining-count update. The caller schedules
/// polling. Counts/mode flags do not establish an offered handle or acknowledge
/// an automatic transfer; only the separately documented legacy receiver does.
pub async fn selection_status<T: Transport>(s: &mut Session<T>) -> Result<SelectionStatus> {
    let mut status = SelectionStatus {
        changes: events(s).await?,
        ..SelectionStatus::default()
    };
    for &(code, value) in &status.changes {
        match code {
            OBJECT_COUNT => status.object_count = Some(value),
            SELECTED_IMAGES => status.selection_mode = Some(value),
            AUTO_TRANSFER_REMAINING => status.automatic_remaining = Some(value),
            CAMERA_STATE => status.camera_state = Some(value),
            _ => {}
        }
    }
    Ok(status)
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionStatus {
    /// Every D212 entry, including unknown codes and duplicates, in camera order.
    /// Summary fields below contain the last occurrence in this response only.
    pub changes: Vec<(u16, u32)>,
    pub object_count: Option<u32>,
    pub selection_mode: Option<u32>,
    pub automatic_remaining: Option<u32>,
    pub camera_state: Option<u32>,
}

/// Observed access and advertised protocol revisions. Unsupported properties are
/// absent; transport errors and other camera refusals are never treated as absence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Negotiation {
    pub camera_state: u32,
    pub object_version: Option<u32>,
    pub remote_version: Option<u32>,
    pub remote_object_version: Option<u32>,
    pub xapp_view_version: Option<u32>,
    /// Most recent battery-bearing D212 sample during XApp access negotiation.
    pub xapp_battery: Option<XAppBattery>,
}
async fn optional_number<T: Transport>(s: &mut Session<T>, property: u16) -> Result<Option<u32>> {
    match get(s, property).await {
        // Stock X70 1.10 acknowledges the XApp-only revision with no
        // payload. Other malformed scalar replies remain protocol errors.
        Ok(bytes) if property == 0xdf28 && bytes.is_empty() => Ok(None),
        Ok(bytes) => number(&bytes).map(Some).map_err(|_| {
            Error::Protocol(format!(
                "revision {property:#06x} has {} bytes",
                bytes.len()
            ))
        }),
        Err(Error::Ptp(fujimod_ptp::Error::Response {
            code: fujimod_ptp::DEVICE_PROP_NOT_SUPPORTED,
            ..
        })) => Ok(None),
        Err(e) => Err(e),
    }
}
/// Wait for camera-granted access before mode writes, then discover revisions.
/// Poll budget and interval are caller inputs; each transport call also needs a deadline.
pub async fn negotiate<T: Transport>(
    s: &mut Session<T>,
    polls: usize,
    interval: std::time::Duration,
) -> Result<Negotiation> {
    let mut state = None;
    let mut battery = None;
    for index in 0..polls {
        let changes = events(s).await?;
        if let Some(sample) = XAppBattery::from_events(&changes) {
            battery = Some(sample);
        }
        for (code, value) in changes {
            if code == CAMERA_STATE {
                state = Some(value);
            }
        }
        if matches!(state, Some(1 | 2 | 3 | 6 | 11 | 20)) {
            break;
        }
        if let Some(other) = state.filter(|v| *v != 0) {
            return Err(Error::Protocol(format!(
                "unrecognized access state {other}"
            )));
        }
        if index + 1 < polls {
            futures_timer::Delay::new(interval).await;
        }
    }
    let camera_state = state
        .filter(|v| *v != 0)
        .ok_or_else(|| Error::Timeout("camera access was not granted".into()))?;
    let mut negotiated = Negotiation {
        camera_state,
        object_version: optional_number(s, 0xdf22).await?,
        remote_version: optional_number(s, 0xdf24).await?,
        remote_object_version: optional_number(s, 0xdf25).await?,
        xapp_view_version: optional_number(s, 0xdf28).await?,
        xapp_battery: None,
    };
    if negotiated.profile() == Profile::XApp {
        negotiated.xapp_battery = battery;
    }
    Ok(negotiated)
}
impl Negotiation {
    /// Select from properties actually advertised by the camera. An explicit
    /// override remains available for bodies that advertise ambiguous capabilities.
    pub fn profile(&self) -> Profile {
        if self
            .xapp_view_version
            .is_some_and(|v| v > 0 && v != u32::MAX)
        {
            Profile::XApp
        } else if self.remote_version.is_some_and(|v| v > 0 && v != u32::MAX) {
            Profile::LegacyRemote
        } else {
            Profile::Legacy
        }
    }
}
#[derive(Debug, Clone)]
pub struct NegotiatedGallery {
    pub negotiation: Negotiation,
    pub gallery: Gallery,
}
/// First-entry flow. XApp does not write DF00 before its first gallery entry;
/// later gallery/live-view switches use `switch_gallery` instead.
pub async fn open<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    max_objects: usize,
) -> Result<Gallery> {
    let n = negotiate(s, 100, std::time::Duration::from_millis(100)).await?;
    open_after_access(s, profile, max_objects, &n).await
}
pub async fn open_detected<T: Transport>(
    s: &mut Session<T>,
    max_objects: usize,
    polls: usize,
    interval: std::time::Duration,
) -> Result<NegotiatedGallery> {
    let negotiation = negotiate(s, polls, interval).await?;
    let gallery = open_after_access(s, negotiation.profile(), max_objects, &negotiation).await?;
    Ok(NegotiatedGallery {
        negotiation,
        gallery,
    })
}
async fn open_after_access<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    max_objects: usize,
    n: &Negotiation,
) -> Result<Gallery> {
    if n.camera_state == 1 || n.camera_state == 3 {
        return Err(Error::Protocol(
            "selected transfer or PC AUTO SAVE requires its own flow".into(),
        ));
    }
    if profile != Profile::XApp {
        return switch_gallery(s, profile, max_objects).await;
    }
    set(s, CLIENT_STATE, &20u16.to_le_bytes()).await?;
    events(s).await?;
    echo(s, 0xdf28).await?;
    let sd_card_slot = current_sd_card_slot(s).await?;
    let import = Some(configure_xapp(s).await?);
    let handles = list_handles(s, profile, max_objects).await?;
    Ok(Gallery {
        profile,
        sd_card_slot,
        handles,
        import,
    })
}

/// Download a resized XApp JPEG, using parsed JPEG EOI rather than the camera's
/// possibly original-sized ObjectInfo. Embedded EXIF thumbnails cannot terminate
/// this transfer. Cleanup runs after both transfer success and failure.
pub async fn download_resized<T: Transport>(
    s: &mut Session<T>,
    handle: u32,
    rate: u16,
    max_bytes: usize,
    part_bytes: u32,
) -> Result<Vec<u8>> {
    let max_bytes = u32::try_from(max_bytes)
        .map_err(|_| Error::Protocol("invalid resized transfer limits".into()))?;
    download_resized_to(
        s,
        handle,
        ResizedOptions {
            rate,
            max_bytes,
            part_bytes,
        },
        |_| Ok(resized::Buffered(Vec::new())),
        |_| true,
    )
    .await
}

/// Locate the real JPEG EOI by skipping marker-segment payloads and byte-stuffed
/// scan data. `None` means a valid prefix needs more data, not transfer success.
pub fn jpeg_end(data: &[u8]) -> Result<Option<usize>> {
    resized::Jpeg::default().feed(data)
}

/// Limits for the legacy camera-offered queue (DF00=1). Each offer reuses handle
/// 1; object count is not a queue length. Mode 8 and XApp mode 21 are distinct
/// protocols and deliberately excluded from this receiver.
#[derive(Debug, Clone, Copy)]
pub struct SelectedLimits {
    pub max_offers: u32,
    pub max_event_polls: usize,
    pub poll_interval: std::time::Duration,
    pub max_object_bytes: u32,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SelectedProgress {
    pub offers: u32,
    pub saved: u32,
    pub skipped: u32,
    pub bytes: u32,
    pub size: u32,
}
/// Receive camera-offered legacy images until the camera exits state 1. An
/// explicit DF00=1 event offers the current handle 1; empty polls do not repeat
/// a download. Already-saved offers are consumed without writing a duplicate,
/// because no separate skip acknowledgment is established by the public source.
/// Cancellation restores D227 if needed and leaves session closure to the caller.
/// Camera END and polling exhaustion remain errors, not inferred completion.
pub async fn receive_selected<T: Transport>(
    s: &mut Session<T>,
    camera: &str,
    destination: &mut impl Destination,
    limits: SelectedLimits,
    mut notify: impl FnMut(SelectedProgress) -> bool,
) -> Result<SelectedProgress> {
    if limits.max_offers == 0 || limits.max_event_polls == 0 || limits.max_object_bytes == 0 {
        return Err(Error::Protocol(
            "selected-transfer limits must be nonzero".into(),
        ));
    }
    let mut status = SelectedProgress::default();
    let mut entered = false;
    let mut pending_events = None;
    for _ in 0..limits.max_event_polls {
        if !notify(status) {
            return Err(Error::Canceled);
        }
        let changes = match pending_events.take() {
            Some(changes) => changes,
            None => events(s).await?,
        };
        let state = changes
            .iter()
            .rev()
            .find(|(code, _)| *code == CAMERA_STATE)
            .map(|(_, v)| *v);
        match state {
            Some(1) => {}
            Some(_) if entered => return Ok(status),
            Some(0) | None => {
                futures_timer::Delay::new(limits.poll_interval).await;
                continue;
            }
            Some(_) => {
                return Err(Error::Protocol(
                    "camera did not offer legacy selected transfer".into(),
                ));
            }
        }
        if status.offers >= limits.max_offers {
            return Err(Error::Protocol("selected offer limit reached".into()));
        }
        if !entered {
            begin_selection(s, SelectionMode::AcceptCameraSelection).await?;
            entered = true;
        }
        // libfuji's transfer path polls before D227 and again after data. Keep
        // end events for the next iteration instead of silently discarding them.
        let before = events(s).await?;
        if before
            .iter()
            .rev()
            .find(|(code, _)| *code == CAMERA_STATE)
            .is_some_and(|(_, state)| *state != 1)
        {
            return Ok(status);
        }
        set(s, CORRECT_FILE_SIZE, &1u16.to_le_bytes()).await?;
        let result = async {
            let info = s.object_info(1).await?;
            if info.size > limits.max_object_bytes {
                return Err(Error::Protocol("selected object exceeds byte limit".into()));
            }
            let photo = crate::Photo::from(&info);
            status.offers += 1;
            status.size = photo.size;
            status.bytes = 0;
            if destination.saved(camera, &photo) {
                // Reading completes the offered transfer; do not invent a skip command.
                while status.bytes < photo.size {
                    if !notify(status) {
                        return Err(Error::Canceled);
                    }
                    let data = crate::download_part(s, 1, status.bytes).await?;
                    if data.is_empty() || data.len() > (photo.size - status.bytes) as usize {
                        return Err(Error::Protocol("inconsistent selected photo length".into()));
                    }
                    status.bytes += data.len() as u32;
                }
                status.skipped += 1;
            } else {
                let mut progress = Progress {
                    offered: status.offers,
                    total: status.offers,
                    saved: status.saved,
                    ..Default::default()
                };
                save_original(
                    s,
                    crate::import::OriginalSource::Exact(1),
                    camera,
                    &photo,
                    destination,
                    &mut progress,
                    &mut |p| {
                        status.bytes = p.bytes;
                        status.size = p.size;
                        notify(status)
                    },
                )
                .await?;
                status.bytes = progress.bytes;
                status.saved = progress.saved;
            }
            Ok(())
        }
        .await;
        let cleanup = async {
            let changed = events(s).await;
            let reset = set(s, CORRECT_FILE_SIZE, &0u16.to_le_bytes()).await;
            let changed = with_cleanup(changed, reset)?;
            pending_events = Some(changed);
            Ok(())
        }
        .await;
        with_cleanup(result, cleanup)?;
    }
    Err(Error::Timeout(
        "selected transfer exhausted event poll budget".into(),
    ))
}
