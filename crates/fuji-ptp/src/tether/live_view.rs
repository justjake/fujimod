//! Bounded preview reads and explicit preview-object release. See LIVE_VIEW.md.
use super::*;
use ptp::StreamingTransport;
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum LiveViewSize {
    Xga = 1,
    Vga = 2,
    Qvga = 3,
}
#[derive(Debug, Clone, Copy)]
pub struct PreviewLimits {
    pub max_handles: usize,
    pub max_frame_bytes: usize,
}
/// Owns release obligations for precisely the preview objects observed by a read.
/// Dropping this value performs no I/O and does not delete camera objects.
#[must_use = "explicitly release preview objects when the frame is no longer needed"]
pub struct PreviewFrame {
    jpeg: Vec<u8>,
    pending: VecDeque<(u32, ObjectInfo)>,
    owner: Arc<()>,
}
impl std::fmt::Debug for PreviewFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewFrame")
            .field("jpeg_bytes", &self.jpeg.len())
            .field("pending_releases", &self.pending.len())
            .finish()
    }
}
impl PreviewFrame {
    pub fn jpeg(&self) -> &[u8] {
        &self.jpeg
    }
    pub fn pending_releases(&self) -> usize {
        self.pending.len()
    }
}
fn canceled(check: &mut impl FnMut() -> bool) -> Result<()> {
    if check() {
        Err(Error::Protocol("preview canceled".into()))
    } else {
        Ok(())
    }
}
fn valid(info: &ObjectInfo) -> bool {
    info.storage == PREVIEWS
        && info.association_type == 0
        && crate::media::kind(info) != crate::media::Kind::Folder
}
impl<T: Transport> Tether<'_, T> {
    pub async fn set_live_view_size(&mut self, size: LiveViewSize) -> Result<controls::Observed> {
        self.active()?;
        if self.held != Held::None {
            return Err(Error::Protocol(
                "release held button before changing live view size".into(),
            ));
        }
        self.change(Control::LiveViewSize, &Value::U16(size as u16))
            .await
    }
    // Once a handle is known to have disappeared or changed owners, a
    // later metadata match cannot establish that it is the original frame.
    fn check_handle<R>(&mut self, result: Result<R>) -> Result<R> {
        if matches!(
            result,
            Err(Error::Response {
                code: ptp::INVALID_OBJECT_HANDLE,
                ..
            })
        ) {
            self.preview_owner = Arc::new(());
        }
        result
    }

    async fn verify_preview(&mut self, handle: u32, expected: &ObjectInfo) -> Result<()> {
        let current = self.session.object_info(handle).await;
        if self.check_handle(current)? != *expected {
            self.preview_owner = Arc::new(());
            return Err(Error::Protocol("preview identity changed".into()));
        }
        Ok(())
    }

    /// All pending identities are checked before the first delete, then again at
    /// each delete. Successful deletes are removed immediately, so retry cannot
    /// delete an already-released handle that the camera may have reused.
    pub async fn release_preview(
        &mut self,
        frame: &mut PreviewFrame,
        mut check: impl FnMut() -> bool,
    ) -> Result<()> {
        self.active()?;
        if !Arc::ptr_eq(&frame.owner, &self.preview_owner) {
            return Err(Error::Protocol("preview belongs to another tether".into()));
        }
        for (handle, expected) in &frame.pending {
            canceled(&mut check)?;
            self.verify_preview(*handle, expected).await?;
        }
        while let Some((handle, expected)) = frame.pending.front() {
            canceled(&mut check)?;
            self.verify_preview(*handle, expected).await?;
            canceled(&mut check)?;
            let result = self.session.delete_object(*handle).await;
            self.check_handle(result)?;
            frame.pending.pop_front();
        }
        Ok(())
    }

    /// Read the latest preview and eagerly release the observed preview queue.
    pub async fn preview(&mut self) -> Result<Option<Vec<u8>>> {
        let limits = PreviewLimits {
            max_handles: (u32::MAX as usize / 4) - 1,
            max_frame_bytes: u32::MAX as usize,
        };
        let Some(mut frame) = self.preview_frame_buffered(limits, || false).await? else {
            return Ok(None);
        };
        self.release_preview(&mut frame, || false).await?;
        Ok(Some(frame.jpeg))
    }

    /// Explicit preview ownership on transports that return whole replies.
    /// Limits validate the replies after transport allocation. Prefer
    /// preview_frame on streaming transports for pre-allocation bounds.
    pub async fn preview_frame_buffered(
        &mut self,
        limits: PreviewLimits,
        check: impl FnMut() -> bool,
    ) -> Result<Option<PreviewFrame>> {
        self.read_preview(limits, check, async |session, operation, params, _| {
            session.call(operation, params, None).await
        })
        .await
    }

    async fn read_preview(
        &mut self,
        limits: PreviewLimits,
        mut check: impl FnMut() -> bool,
        mut download: impl AsyncFnMut(&mut Session<T>, u16, &[u32], usize) -> Result<ptp::Reply>,
    ) -> Result<Option<PreviewFrame>> {
        self.active()?;
        if !self.live.is_live()? {
            return Err(Error::Protocol("live view is off".into()));
        }
        if limits.max_handles == 0 || limits.max_frame_bytes < 4 {
            return Err(Error::Protocol("invalid preview limits".into()));
        }
        let cap = limits
            .max_handles
            .checked_add(1)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Error::Protocol("preview handle limit overflow".into()))?;
        canceled(&mut check)?;
        self.preview_owner = Arc::new(());
        let reply = download(
            self.session,
            ptp::GET_OBJECT_HANDLES,
            &[PREVIEWS, 0, 0],
            cap,
        )
        .await?;
        if reply.data.len() > cap {
            return Err(Error::Protocol("preview handle limit exceeded".into()));
        }
        let mut reader = ptp::Reader::new(&reply.data);
        let handles = reader.u32_array()?;
        if reader.remaining() != 0 || !reply.params.is_empty() || handles.len() > limits.max_handles
        {
            return Err(Error::Protocol("invalid preview handle list".into()));
        }
        let mut seen = BTreeSet::new();
        let mut pending = Vec::new();
        for handle in handles {
            if handle == 0 || handle == u32::MAX || !seen.insert(handle) {
                return Err(Error::Protocol("invalid preview handle".into()));
            }
            canceled(&mut check)?;
            let info = self.session.object_info(handle).await?;
            if !valid(&info) {
                return Err(Error::Protocol("unexpected preview store".into()));
            }
            pending.push((handle, info));
        }
        let Some((latest, info)) = pending.last() else {
            return Ok(None);
        };
        if info.size < 4 || info.size == u32::MAX || info.size as usize > limits.max_frame_bytes {
            return Err(Error::Protocol("preview size outside limit".into()));
        }
        canceled(&mut check)?;
        let reply = download(
            self.session,
            ptp::GET_OBJECT,
            &[*latest],
            limits.max_frame_bytes,
        )
        .await?;
        if !reply.params.is_empty()
            || reply.data.len() != info.size as usize
            || !reply.data.starts_with(&[255, 216])
            || !reply.data.ends_with(&[255, 217])
        {
            return Err(Error::Protocol("invalid live preview".into()));
        }
        canceled(&mut check)?;
        if self.session.object_info(*latest).await? != *info {
            return Err(Error::Protocol("preview identity changed".into()));
        }
        Ok(Some(PreviewFrame {
            jpeg: reply.data,
            pending: pending.into(),
            owner: self.preview_owner.clone(),
        }))
    }
}

impl<T: StreamingTransport> Tether<'_, T> {
    /// Bound the handle list and JPEG payload before allocation.
    pub async fn preview_frame(
        &mut self,
        limits: PreviewLimits,
        check: impl FnMut() -> bool,
    ) -> Result<Option<PreviewFrame>> {
        self.read_preview(limits, check, async |session, operation, params, cap| {
            session.download_bounded(operation, params, cap).await
        })
        .await
    }
}
