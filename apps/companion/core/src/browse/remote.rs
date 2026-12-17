//! Phone-initiated browsing on the camera's own Wi-Fi. A gallery and its
//! handles are valid only on the user-approved PTP session that opened it.
use super::*;
use crate::{camera_remote, transfer::RemoteRequest};
use std::future::pending;
use wifi::{
    client::{Access, Purpose},
    gallery::{self, BatchItem, BatchLimits, BatchSelection, TransferSize},
};

const MAX_OBJECTS: usize = 1_000_000;

pub(super) struct Source<'a> {
    pub request: &'a RemoteRequest,
    pub gallery: &'a gallery::Gallery,
    pub originals: BTreeMap<u32, fujimod_ptp::ObjectInfo>,
}

impl Source<'_> {
    // D227 before ObjectInfo gives the original's size, even when the
    // camera normally resizes wireless transfers. Do not read original bytes.
    pub async fn row<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        session: &mut Connection<S>,
        handle: u32,
    ) -> Result<(Photo, Option<Vec<u8>>)> {
        let profile = self.gallery.profile;
        let info =
            gallery::prepare_download(session, profile, handle, TransferSize::Original).await?;
        let code = if profile == gallery::Profile::XApp {
            gallery::GET_PREVIEW_THUMB
        } else {
            fujimod_ptp::GET_THUMB
        };
        let thumb = session.download_bounded(code, &[handle], MAX_PREVIEW).await;
        gallery::finish_download(session, profile).await?;
        let preview = match thumb {
            Ok(data) => Some(data.data),
            Err(fujimod_ptp::Error::Response { .. }) => None,
            Err(err) => return Err(err.into()),
        };
        let photo = Photo::from(&info);
        self.originals.insert(handle, info);
        Ok((photo, preview))
    }
}

async fn browse<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    gallery: &gallery::Gallery,
    request: &RemoteRequest,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    actions: &Actions,
) -> Result<Progress> {
    let camera = &request.camera;
    let offered = gallery.handles.len() as u32;
    let mut source = Source {
        request,
        gallery,
        originals: BTreeMap::new(),
    };
    let selected = select(
        session,
        camera,
        inbox,
        shell,
        actions,
        offered,
        Some(&mut source),
    )
    .await?;
    let mut status = Progress {
        offered,
        total: selected.len() as u32,
        ..Default::default()
    };
    if selected.is_empty() {
        return Ok(status);
    }
    let mut items = Vec::with_capacity(selected.len());
    for (handle, photo) in selected.into_iter().rev() {
        let expected = source
            .originals
            .remove(&handle)
            .filter(|i| Photo::from(i) == photo)
            .ok_or_else(|| Error::Protocol("Camera selection changed".into()))?;
        items.push(BatchItem { handle, expected });
    }
    let limits = BatchLimits {
        max_items: MAX_OBJECTS,
        max_object_bytes: u32::MAX - 1,
        max_total_bytes: u64::MAX,
        item_timeout: Duration::from_secs(300),
        cleanup_timeout: Duration::from_secs(3),
    };
    // After Import, navigating away is allowed. Pause still cancels the transfer.
    shell.event(AppEvent::Transfer(status));
    let batch = gallery::download_batch(
        session,
        BatchSelection {
            gallery,
            items: &items,
            camera,
        },
        inbox,
        limits,
        |progress| {
            status.saved = progress.completed;
            status.bytes = progress.current.bytes;
            status.size = progress.current.size;
            shell.stock_progress(status);
            !shell.stopped()
        },
    )
    .await?;
    status.saved = batch.saved;
    Ok(status)
}

async fn run(
    request: &RemoteRequest,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    actions: &Actions,
) -> std::result::Result<Progress, String> {
    let mut link = camera_remote::open(Purpose::Browse, Some(request.local)).await?;
    let result = async {
        if !shell.core.current_remote(request) || shell.stopped() {
            return Err(Error::Canceled);
        }
        let access = Access {
            polls: 150,
            interval: Duration::from_millis(200),
        };
        link.session
            .open_gallery(access, MAX_OBJECTS, Duration::from_secs(35), pending())
            .await?;
        let (session, view) = link
            .session
            .gallery()
            .ok_or_else(|| Error::Protocol("Camera did not open its gallery".into()))?;
        browse(session, &view.gallery, request, inbox, shell, actions).await
    }
    .await;
    let closed = link.session.close(Duration::from_secs(3)).await;
    let progress = result.map_err(|e| e.to_string())?;
    closed.map_err(|_| "The camera did not confirm closing the gallery.")?;
    Ok(progress)
}

/// Run on the receiver thread, serialized with PC AUTO SAVE and Fujimod Sync.
pub(crate) fn serve(folder: &std::path::Path, shell: &Shell<'_>, actions: &Actions) {
    let Some(request) = shell.core.take_remote() else {
        return;
    };
    {
        let mut monitor = shell.core.monitor();
        monitor.activate(&request.camera);
        monitor.stop();
        monitor.receiving_stock = true;
        monitor.last_stock = None;
        monitor.history("Camera Remote", "Opening gallery");
    }
    shell.event(AppEvent::Connecting(request.camera.clone()));
    let result = (|| {
        let mut inbox = Inbox::new(folder, shell).map_err(|e| e.to_string())?;
        let _guard = camera_remote::SESSION
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if shell.stopped() || !shell.core.current_remote(&request) {
            return Ok(Progress::default());
        }
        futures_lite::future::block_on(run(&request, &mut inbox, shell, actions))
    })();
    if !shell.core.current_remote(&request) || shell.stopped() {
        shell.event(AppEvent::Listen);
    } else {
        shell.event(match result {
            Ok(p) => AppEvent::Finished(p),
            Err(message) => AppEvent::Failed(message),
        });
    }
}
