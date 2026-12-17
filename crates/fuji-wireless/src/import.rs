//! Resumable PC AUTO SAVE batches. The caller chooses the persistence layer.
//! Save receipts use the camera's original size even after post-processing.
mod previews;
use crate::selection::{self, Plan};
use crate::{
    Connection, Error, Photo, Result, abort, begin_import, download_part, finish, object_info,
    progress,
};
use fujimod_ptp::{ObjectInfo, Session, Transport};
use futures_lite::io::{AsyncRead, AsyncWrite};
pub use previews::Previews;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedList(BTreeMap<String, BTreeSet<Photo>>);
impl SavedList {
    pub fn contains(&self, camera: &str, photo: &Photo) -> bool {
        self.0
            .get(camera)
            .is_some_and(|photos| photos.contains(photo))
    }
    pub fn record(&mut self, camera: &str, photo: Photo) -> bool {
        self.0.entry(camera.to_owned()).or_default().insert(photo)
    }
    pub fn forget(&mut self, camera: &str, photo: &Photo) -> bool {
        self.0
            .get_mut(camera)
            .is_some_and(|photos| photos.remove(photo))
    }
}

/// All offsets refer to the original file. The caller must validate a stored
/// prefix before returning its size, including after a change of object handle.
/// Publish and record the receipt durably in complete(), after any geotagging.
#[allow(async_fn_in_trait)]
pub trait Destination {
    fn saved(&self, camera: &str, photo: &Photo) -> bool;
    async fn resume(&mut self, camera: &str, photo: &Photo) -> Result<u32>;
    /// In-flight PC AUTO SAVE payload bytes. This is display-only. Only a
    /// validated transaction reaches write(), and only complete() saves a photo.
    fn receiving(&mut self, _progress: Progress) {}
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<()>;
    async fn complete(&mut self, camera: &str, photo: &Photo) -> Result<()>;
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub offered: u32,
    pub total: u32,
    pub saved: u32,
    pub bytes: u32,
    pub size: u32,
}
/// XApp offsets are aligned down after every short answer, not only on resume.
pub(crate) enum OriginalSource {
    Exact(u32),
    XApp(u32),
}
pub(crate) async fn save_original<T: Transport>(
    session: &mut Session<T>,
    source: OriginalSource,
    camera: &str,
    photo: &Photo,
    destination: &mut impl Destination,
    status: &mut Progress,
    notify: &mut impl FnMut(Progress) -> bool,
) -> Result<()> {
    save_parts(camera, photo, destination, status, notify, async |p, _| {
        let (handle, offset) = match source {
            OriginalSource::Exact(handle) => (handle, p.bytes),
            OriginalSource::XApp(handle) => (handle, p.bytes / 512 * 512),
        };
        let data = download_part(session, handle, offset).await?;
        Ok((data, (p.bytes - offset) as usize))
    })
    .await
}

/// Receive a primed PC AUTO SAVE original. Keep the full request size and
/// report progress inside the data phase, including for selected imports.
pub async fn receive_original<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    handle: u32,
    camera: &str,
    photo: &Photo,
    destination: &mut impl Destination,
    status: &mut Progress,
    notify: &mut impl FnMut(Progress) -> bool,
) -> Result<()> {
    save_parts(
        camera,
        photo,
        destination,
        status,
        notify,
        async |p, dest| {
            let mut part = Part {
                data: Vec::new(),
                start: p,
                destination: dest,
            };
            let params = session
                .download_to(
                    fujimod_ptp::GET_PARTIAL_OBJECT,
                    &[handle, p.bytes, crate::PART],
                    &mut part,
                )
                .await?;
            if params
                .first()
                .is_some_and(|&n| n as usize != part.data.len())
            {
                return Err(Error::Protocol("partial object length mismatch".into()));
            }
            Ok((part.data, 0))
        },
    )
    .await
}

struct Part<'a, D> {
    data: Vec<u8>,
    start: Progress,
    destination: &'a mut D,
}

impl<D: Destination> fujimod_ptp::ChunkSink for Part<'_, D> {
    fn begin(&mut self, header: fujimod_ptp::Container<usize>) -> fujimod_ptp::Result<()> {
        let limit = crate::PART.min(self.start.size - self.start.bytes);
        if header.payload > limit as usize {
            return Err(fujimod_ptp::Error::Protocol(
                "oversized original part".into(),
            ));
        }
        self.data.reserve_exact(header.payload);
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> fujimod_ptp::Result<()> {
        self.data.extend_from_slice(bytes);
        let mut sample = self.start;
        sample.bytes += self.data.len() as u32;
        // The final byte count is reserved for the durable save notification.
        if sample.bytes < sample.size {
            self.destination.receiving(sample);
        }
        Ok(())
    }
}

async fn save_parts<D: Destination>(
    camera: &str,
    photo: &Photo,
    destination: &mut D,
    status: &mut Progress,
    notify: &mut impl FnMut(Progress) -> bool,
    mut read: impl AsyncFnMut(Progress, &mut D) -> Result<(Vec<u8>, usize)>,
) -> Result<()> {
    status.size = photo.size;
    status.bytes = destination.resume(camera, photo).await?;
    if status.bytes > status.size {
        return Err(Error::Protocol(
            "resume offset exceeds original size".into(),
        ));
    }
    while status.bytes < status.size {
        if !notify(*status) {
            return Err(Error::Canceled);
        }
        let (data, overlap) = read(*status, destination).await?;
        // Reject empty/overlap-only answers immediately: an original with a
        // trusted size is incomplete, and retrying the same offset cannot be
        // allowed to spin. Validate the entire answer before writing its suffix.
        if data.len() <= overlap || data.len() - overlap > (status.size - status.bytes) as usize {
            return Err(Error::Protocol("inconsistent photo length".into()));
        }
        let fresh = &data[overlap..];
        destination.write(status.bytes, fresh).await?;
        status.bytes += fresh.len() as u32;
    }
    destination.complete(camera, photo).await?;
    status.saved += 1;
    Ok(())
}
async fn transfer<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    camera: &str,
    destination: &mut impl Destination,
    status: &mut Progress,
    plan: impl Plan,
    notify: &mut impl FnMut(Progress) -> bool,
) -> Result<()> {
    let pending = plan
        .select(session, camera, destination, status.offered, || {
            notify(*status)
        })
        .await?;
    status.total = pending.len() as u32;
    progress(session, 0, status.total).await?;
    for (handle, photo) in pending {
        // Prime this handle again immediately before partial reads. A handle
        // need not survive a reconnect or even an intervening media change.
        let current: ObjectInfo = object_info(session, handle).await?;
        if Photo::from(&current) != photo {
            return Err(Error::Protocol("photo changed after listing".into()));
        }
        if destination.saved(camera, &photo) {
            return Err(Error::Protocol("receipt changed after listing".into()));
        }
        receive_original(session, handle, camera, &photo, destination, status, notify).await?;
        progress(session, status.saved, status.total).await?;
        if !notify(*status) && status.saved < status.total {
            return Err(Error::Canceled);
        }
    }
    Ok(())
}

/// Fetch unsaved originals after the caller has opened the import with
/// `begin_import` and obtained a user decision. The caller owns finish/abort.
pub async fn receive_unsaved<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    camera: &str,
    destination: &mut impl Destination,
    status: &mut Progress,
    mut notify: impl FnMut(Progress) -> bool,
) -> Result<()> {
    transfer(
        session,
        camera,
        destination,
        status,
        selection::Automatic,
        &mut notify,
    )
    .await
}

/// Accept one camera offer, reconcile receipts, save newest first, then finish
/// or report an interrupted import. Return false from notify to cancel between
/// transactions. The socket owner supplies I/O deadlines.
pub async fn receive<S: AsyncRead + AsyncWrite + Unpin>(
    session: Connection<S>,
    camera: &str,
    destination: &mut impl Destination,
    notify: impl FnMut(Progress) -> bool,
) -> Result<Progress> {
    receive_plan(
        session,
        camera,
        destination,
        selection::Automatic,
        notify,
        |_| {},
    )
    .await
}

/// Let the host select photos from this offer before transferring originals.
/// The caller supplies socket deadlines and implements cancellation in the
/// picker while awaiting input. Done finishes with zero selected photos.
pub async fn receive_with_picker<S: AsyncRead + AsyncWrite + Unpin>(
    session: Connection<S>,
    camera: &str,
    destination: &mut impl Destination,
    limits: selection::Limits,
    picker: &mut impl selection::Picker,
    notify: impl FnMut(Progress) -> bool,
) -> Result<Progress> {
    limits.validate()?;
    let plan = selection::Interactive {
        limits,
        picker,
        stop: std::future::pending(),
    };
    receive_plan(session, camera, destination, plan, notify, |_| {}).await
}

pub(crate) async fn receive_plan<S: AsyncRead + AsyncWrite + Unpin>(
    mut session: Connection<S>,
    camera: &str,
    destination: &mut impl Destination,
    plan: impl Plan,
    mut notify: impl FnMut(Progress) -> bool,
    before_abort: impl FnOnce(&Error),
) -> Result<Progress> {
    let mut status = Progress {
        offered: begin_import(&mut session).await?,
        ..Default::default()
    };
    match transfer(
        &mut session,
        camera,
        destination,
        &mut status,
        plan,
        &mut notify,
    )
    .await
    {
        Ok(()) => {
            finish(session).await?;
            Ok(status)
        }
        Err(e @ Error::Ptp(fujimod_ptp::Error::Ended)) => Err(e),
        Err(cause) => {
            before_abort(&cause);
            if let Err(cleanup) = abort(session, status.saved, status.total).await {
                return Err(Error::Cleanup {
                    cause: Box::new(cause),
                    cleanup: Box::new(cleanup),
                });
            }
            Err(cause)
        }
    }
}
