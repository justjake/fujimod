//! Bounded EXIF reads for gallery browsing. See GALLERY.md for source and limits.
use super::{
    Destination, ObjectInfo, Profile, Progress, Result, Session, TransferSize, Transport,
    download_checked, finish_download, prepare_download, with_cleanup,
};
use fujimod_photo_metadata::{self as metadata, CaptureTime};

const JPEG_PREFIX: u32 = 64 * 1024;
const RAF_HEADER: u32 = 92;

/// The original ObjectInfo remains the source of the saved-photo identity.
/// A missing or malformed capture clock does not prevent manual selection.
#[derive(Debug, Clone)]
pub struct Inspection {
    profile: Profile,
    handle: u32,
    info: ObjectInfo,
    pub capture_time: metadata::Result<Option<CaptureTime>>,
}
impl Inspection {
    pub fn info(&self) -> &ObjectInfo {
        &self.info
    }
    pub fn handle(&self) -> u32 {
        self.handle
    }
    /// Use the same camera and gallery. Recheck the handle before consulting
    /// receipts, resuming a partial file or publishing any bytes.
    pub async fn download<T: Transport>(
        &self,
        s: &mut Session<T>,
        camera: &str,
        destination: &mut impl Destination,
        notify: impl FnMut(Progress) -> bool,
    ) -> Result<Progress> {
        download_checked(
            s,
            self.profile,
            self.handle,
            Some(&self.info),
            camera,
            destination,
            notify,
        )
        .await
    }
}

/// Probe one original without downloading its image data in full. Reads up to
/// 64 KiB of JPEG or the 92-byte RAF header and up to 64 KiB of its preview.
/// Callers choose the handle order and limit. Keep unknown dates visible.
/// Protocol errors, including cleanup failures, are returned separately from
/// EXIF errors in the inspection.
pub async fn inspect_original<T: Transport>(
    s: &mut Session<T>,
    profile: Profile,
    handle: u32,
) -> Result<Inspection> {
    let info = prepare_download(s, profile, handle, TransferSize::Original).await?;
    let result = probe(s, handle, &info).await;
    let capture_time = with_cleanup(result, finish_download(s, profile).await)?;
    Ok(Inspection {
        profile,
        handle,
        info,
        capture_time,
    })
}

async fn probe<T: Transport>(
    s: &mut Session<T>,
    handle: u32,
    info: &ObjectInfo,
) -> Result<metadata::Result<Option<CaptureTime>>> {
    let ext = info.filename.rsplit_once('.').map_or("", |(_, ext)| ext);
    let range = if ext.eq_ignore_ascii_case("raf") {
        if info.size < RAF_HEADER {
            return Ok(Err(metadata::Error::Invalid("short RAF header")));
        }
        let header = s.partial(handle, 0, RAF_HEADER).await?;
        match metadata::raf_preview_range(&header, info.size) {
            Ok(range) => range,
            Err(error) => return Ok(Err(error)),
        }
    } else if ext.eq_ignore_ascii_case("jpg")
        || ext.eq_ignore_ascii_case("jpeg")
        || (ext.is_empty() && info.format == 0x3801)
    {
        0..info.size
    } else {
        return Ok(Err(metadata::Error::Unsupported(
            "gallery EXIF probe requires JPEG or RAF",
        )));
    };
    if range.is_empty() {
        return Ok(Err(metadata::Error::Invalid("empty JPEG")));
    }
    let bytes = s
        .partial(
            handle,
            range.start,
            JPEG_PREFIX.min(range.end - range.start),
        )
        .await?;
    Ok(metadata::read_jpeg_prefix(&bytes).and_then(|m| m.capture_time()))
}
