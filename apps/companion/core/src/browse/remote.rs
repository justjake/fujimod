//! Phone-initiated browsing on the camera's own Wi-Fi. A gallery and its
//! handles are valid only on the user-approved PTP session that opened it.
use super::*;
use crate::{camera_remote, transfer::RemoteRequest};
use std::future::pending;
use wifi::{
    client::{Access, Purpose},
    gallery::{self, BatchItem, BatchLimits, BatchSelection},
};

const MAX_OBJECTS: usize = 1_000_000;

pub(super) struct Source<'a> {
    pub request: &'a RemoteRequest,
    pub gallery: &'a gallery::Gallery,
    pub completed: u32,
    pub originals: BTreeMap<u32, fujimod_ptp::ObjectInfo>,
}

impl Source<'_> {
    pub(super) async fn metadata<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        session: &mut Connection<S>,
        handle: u32,
    ) -> Result<fujimod_ptp::ObjectInfo> {
        if let Some(info) = self.originals.get(&handle) {
            return Ok(info.clone());
        }
        let profile = self.gallery.profile;
        let info =
            gallery::prepare_download(session, profile, handle, gallery::TransferSize::Original)
                .await?;
        gallery::finish_download(session, profile).await?;
        self.originals.insert(handle, info.clone());
        Ok(info)
    }

    // D227 before ObjectInfo gives the original's size, even when the
    // camera normally resizes wireless transfers. Only inspect the header.
    pub async fn row<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        session: &mut Connection<S>,
        handle: u32,
        cached: impl FnOnce(&fujimod_ptp::ObjectInfo) -> Option<Vec<u8>>,
    ) -> Result<gallery::OriginalPreview> {
        let preview =
            gallery::original_preview(session, self.gallery.profile, handle, MAX_PREVIEW, cached)
                .await?;
        self.originals.insert(handle, preview.info.clone());
        Ok(preview)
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
        completed: 0,
        originals: BTreeMap::new(),
    };
    select(
        session,
        camera,
        inbox,
        shell,
        actions,
        offered,
        Some(&mut source),
    )
    .await?;
    Ok(Progress {
        offered,
        total: source.completed,
        saved: source.completed,
        ..Default::default()
    })
}

pub(super) async fn download<S: AsyncRead + AsyncWrite + Unpin>(
    session: &mut Connection<S>,
    source: &mut Source<'_>,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    selected: BTreeMap<u32, Photo>,
) -> Result<u32> {
    inbox.begin_import();
    let camera = &source.request.camera;
    let gallery = source.gallery;
    let mut status = Progress {
        offered: gallery.handles.len() as u32,
        total: selected.len() as u32,
        ..Default::default()
    };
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
    Ok(batch.saved)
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
