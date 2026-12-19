//! A PC AUTO SAVE import: the camera offers every photo on its SD card to the
//! registered PC.
//!
//! 1. [`begin_import`] accepts the offer and learns how many photos there are.
//!    Their handles are positions `1..=count`, newest last; the same photo can
//!    have another handle in the next import.
//! 2. The camera does not remember what it sent, so the PC keeps its own list of
//!    saved photos, keyed by the camera's name and [`Photo`]. [`unsaved`] finds
//!    the new ones.
//! 3. For each photo: [`download`], then [`progress`], which the camera shows.
//! 4. [`finish`] after the last photo, or [`abort`] after a failure. A camera
//!    whose user cancels ends the session itself, and the pending call fails
//!    with [`fujimod_ptp::Error::Ended`].
use crate::connection::Connection;
use crate::state::{
    AUTOSAVE_VERSION, CAMERA_STATE, CLIENT_STATE, CORRECT_FILE_SIZE, CameraState, OBJECT_COUNT,
    PROGRESS, events,
};
use crate::{Error, Result};
use fujimod_ptp::{
    GET_DEVICE_PROP_VALUE, ObjectInfo, SET_DEVICE_PROP_VALUE, Session, Transport, write_string,
};
use futures_lite::io::{AsyncRead, AsyncWrite};
use std::time::Duration;

/// Client state that accepts a PC AUTO SAVE import.
const IMPORT_CLIENT: u16 = 3;
const STATE_POLL: Duration = Duration::from_millis(100);
const STATE_POLLS: usize = 100;
/// The most bytes one [`download_part`] asks for.
pub const PART: u32 = 0x10_0000;

/// Wait for the offer without committing to an import. A camera may
/// report its object count before, during or after the state change.
pub(crate) async fn offer<T: Transport>(session: &mut Session<T>) -> Result<Option<u32>> {
    let mut state = None;
    let mut count = None;
    let mut note = |changes: Vec<(u16, u32)>, state: &mut Option<CameraState>| {
        for (code, value) in changes {
            match code {
                CAMERA_STATE => *state = Some(CameraState::from(value)),
                OBJECT_COUNT => count = Some(value),
                _ => {}
            }
        }
    };
    for _ in 0..STATE_POLLS {
        note(events(session).await?, &mut state);
        match state {
            Some(CameraState::PcAutoSave) => break,
            Some(CameraState::Other(other)) => {
                return Err(Error::Protocol(format!(
                    "camera state {other} is not PC AUTO SAVE"
                )));
            }
            _ => futures_timer::Delay::new(STATE_POLL).await,
        }
    }
    if state != Some(CameraState::PcAutoSave) {
        return Err(Error::Timeout(
            "the camera never offered PC AUTO SAVE".into(),
        ));
    }
    Ok(count)
}

/// Wait for the camera to offer an import, accept it, and return the number of
/// photos offered.
pub async fn begin_import<T: Transport>(session: &mut Session<T>) -> Result<u32> {
    let mut count = offer(session).await?;
    set(session, CLIENT_STATE, &IMPORT_CLIENT.to_le_bytes()).await?;
    for (code, value) in events(session).await? {
        if code == OBJECT_COUNT {
            count = Some(value);
        }
    }
    let version = session
        .call(GET_DEVICE_PROP_VALUE, &[u32::from(AUTOSAVE_VERSION)], None)
        .await?
        .data;
    set(session, AUTOSAVE_VERSION, &version).await?;
    set(session, CORRECT_FILE_SIZE, &1u16.to_le_bytes()).await?;
    count.ok_or_else(|| Error::Protocol("the camera offered no photo count".into()))
}

/// What identifies a photo from one import to the next.
#[derive(
    Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct Photo {
    pub filename: String,
    pub capture_date: String,
    pub size: u32,
}
impl From<&ObjectInfo> for Photo {
    fn from(info: &ObjectInfo) -> Self {
        Self {
            filename: info.filename.clone(),
            capture_date: info.capture_date.clone(),
            size: info.size,
        }
    }
}

/// Reconcile every offered position, newest first. A previous interrupted
/// import may already have saved the newest files but missed older ones.
pub async fn unsaved<T: Transport>(
    session: &mut Session<T>,
    count: u32,
    saved: impl Fn(&Photo) -> bool,
) -> Result<Vec<(u32, ObjectInfo)>> {
    scan(session, count, saved, || true, |info, _| info).await
}

pub(crate) async fn scan<T: Transport, U>(
    session: &mut Session<T>,
    count: u32,
    saved: impl Fn(&Photo) -> bool,
    mut proceed: impl FnMut() -> bool,
    map: impl Fn(ObjectInfo, Photo) -> U,
) -> Result<Vec<(u32, U)>> {
    let mut photos = Vec::new();
    for handle in (1..=count).rev() {
        if !proceed() {
            return Err(Error::Canceled);
        }
        let info = object_info(session, handle).await?;
        let photo = Photo::from(&info);
        if saved(&photo) {
            continue;
        }
        photos.push((handle, map(info, photo)));
    }
    Ok(photos)
}

pub async fn object_info<T: Transport>(
    session: &mut Session<T>,
    handle: u32,
) -> Result<ObjectInfo> {
    Ok(session.object_info(handle).await?)
}

/// The photo's bytes, read in parts of [`PART`] bytes.
pub async fn download<T: Transport>(
    session: &mut Session<T>,
    handle: u32,
    info: &ObjectInfo,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while bytes.len() < info.size as usize {
        let part = download_part(session, handle, bytes.len() as u32).await?;
        if part.len() > info.size as usize - bytes.len() {
            return Err(Error::Protocol("photo exceeded its advertised size".into()));
        }
        if part.is_empty() {
            return Err(Error::Protocol(format!(
                "{} ended at {} of {} bytes",
                info.filename,
                bytes.len(),
                info.size
            )));
        }
        bytes.extend(part);
    }
    Ok(bytes)
}

/// Up to [`PART`] bytes of the photo from `offset`.
pub async fn download_part<T: Transport>(
    session: &mut Session<T>,
    handle: u32,
    offset: u32,
) -> Result<Vec<u8>> {
    Ok(session.partial(handle, offset, PART).await?)
}

/// Show on the camera that `saved` of `total` photos are saved.
pub async fn progress<T: Transport>(
    session: &mut Session<T>,
    saved: u32,
    total: u32,
) -> Result<()> {
    show(session, &format!("{saved}/{total}")).await
}

/// End the import after saving every photo. The camera ends the session.
pub async fn finish<S: AsyncRead + AsyncWrite + Unpin>(mut session: Connection<S>) -> Result<()> {
    match set(&mut session, CORRECT_FILE_SIZE, &0u16.to_le_bytes()).await {
        Err(Error::Ptp(fujimod_ptp::Error::Ended)) => Ok(()),
        Err(error) => Err(error),
        Ok(()) => end(session).await,
    }
}

/// End the import after failing to save photo `saved + 1` of `total`; the
/// camera reports the import as interrupted.
pub async fn abort<S: AsyncRead + AsyncWrite + Unpin>(
    mut session: Connection<S>,
    saved: u32,
    total: u32,
) -> Result<()> {
    show(&mut session, &format!("{saved}/{total}:ERR(-1)")).await?;
    set(&mut session, CORRECT_FILE_SIZE, &0u16.to_le_bytes()).await?;
    end(session).await
}

async fn end<S: AsyncRead + AsyncWrite + Unpin>(session: Connection<S>) -> Result<()> {
    session.close().await?.end().await?;
    Ok(())
}

async fn show<T: Transport>(session: &mut Session<T>, text: &str) -> Result<()> {
    let mut value = Vec::new();
    write_string(&mut value, text);
    set(session, PROGRESS, &value).await
}

async fn set<T: Transport>(session: &mut Session<T>, code: u16, value: &[u8]) -> Result<()> {
    session
        .call(SET_DEVICE_PROP_VALUE, &[u32::from(code)], Some(value))
        .await?;
    Ok(())
}
