//! Resumable PC AUTO SAVE batches. The caller chooses the persistence layer.
//! Save receipts use the camera's original size even after post-processing.
use crate::{
    Connection, Error, Photo, Result, abort, begin_import, download_part, finish, object_info,
    progress,
};
use fujimod_ptp::{ObjectInfo, Session, Transport};
use futures_lite::io::{AsyncRead, AsyncWrite};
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
pub(crate) async fn save_original<T: Transport>(
    session: &mut Session<T>,
    handle: u32,
    camera: &str,
    photo: &Photo,
    destination: &mut impl Destination,
    status: &mut Progress,
    notify: &mut impl FnMut(Progress) -> bool,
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
        let data = download_part(session, handle, status.bytes).await?;
        if data.is_empty() || data.len() > (status.size - status.bytes) as usize {
            return Err(Error::Protocol("inconsistent photo length".into()));
        }
        destination.write(status.bytes, &data).await?;
        status.bytes += data.len() as u32;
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
    notify: &mut impl FnMut(Progress) -> bool,
) -> Result<()> {
    let pending = crate::autosave::scan(
        session,
        status.offered,
        |photo| destination.saved(camera, photo),
        || notify(*status),
    )
    .await?;
    status.total = pending.len() as u32;
    progress(session, 0, status.total).await?;
    for (handle, info) in pending {
        let photo = Photo::from(&info);
        // Prime this handle again immediately before partial reads. A handle
        // need not survive a reconnect or even an intervening media change.
        let current: ObjectInfo = object_info(session, handle).await?;
        if Photo::from(&current) != photo {
            return Err(Error::Protocol("photo changed after listing".into()));
        }
        save_original(session, handle, camera, &photo, destination, status, notify).await?;
        progress(session, status.saved, status.total).await?;
        if !notify(*status) && status.saved < status.total {
            return Err(Error::Canceled);
        }
    }
    Ok(())
}

/// Accept one camera offer, reconcile receipts, save newest first, then finish
/// or report an interrupted import. Return false from notify to cancel between
/// transactions. The socket owner supplies I/O deadlines.
pub async fn receive<S: AsyncRead + AsyncWrite + Unpin>(
    mut session: Connection<S>,
    camera: &str,
    destination: &mut impl Destination,
    mut notify: impl FnMut(Progress) -> bool,
) -> Result<Progress> {
    let mut status = Progress {
        offered: begin_import(&mut session).await?,
        ..Default::default()
    };
    match transfer(&mut session, camera, destination, &mut status, &mut notify).await {
        Ok(()) => {
            finish(session).await?;
            Ok(status)
        }
        Err(e @ Error::Ptp(fujimod_ptp::Error::Ended)) => Err(e),
        Err(cause) => {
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
