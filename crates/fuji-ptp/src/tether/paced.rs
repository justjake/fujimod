//! Destination-paced still capture. Uses the same per-exposure protocol as
//! sequence_streamed, with no camera-specific burst mode or buffer units.
use super::*;

/// Each count measures fully published and released exposures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacedOutcome {
    Complete(usize),
    Canceled(usize),
    /// Destination still unavailable after the configured polling budget.
    Backpressure(usize),
}

/// Progress confirmed before an error, including any partial RAW+JPEG pair.
/// A failed delete response leaves the actual camera state uncertain.
#[derive(Debug)]
pub struct PacedFailure {
    pub cause: Error,
    pub completed_frames: usize,
    /// Files whose sink confirmed durable publication.
    pub published_files: usize,
    /// Files whose camera deletion was acknowledged.
    pub released_files: usize,
}

impl<T: ptp::StreamingTransport> Tether<'_, T> {
    /// Take at most `max_frames` exposures, reserving destination space for
    /// all files of each exposure before autofocus. The nonblocking `reserve`
    /// callback receives the zero-based exposure index. Return `Ok(None)` to
    /// retry using the tether's poll interval and attempt limit. A permit is
    /// dropped before the next reservation and on every exit, including a
    /// dropped future. The sink must retain its own durable receipt.
    ///
    /// Cancellation after firing drains that exposure. Inspect pending files
    /// on error and explicitly call `release` when finished. No error retries
    /// a shutter command, file publication or deletion.
    pub async fn capture_paced<P, S: CaptureSink>(
        &mut self,
        max_frames: usize,
        files_per_frame: usize,
        mut canceled: impl FnMut() -> bool,
        mut reserve: impl FnMut(usize) -> Result<Option<P>>,
        mut open: impl FnMut(&mut P, &ObjectInfo) -> Result<S>,
    ) -> std::result::Result<PacedOutcome, PacedFailure> {
        let mut completed_frames = 0;
        let mut published_files = 0;
        let mut released_files = 0;
        let result = async {
            self.active()?;
            if self.held != Held::None {
                return Err(Error::Protocol(
                    "release held button before paced capture".into(),
                ));
            }
            if !matches!(max_frames.checked_mul(files_per_frame), Some(1..)) {
                return Err(Error::Protocol("invalid paced capture limits".into()));
            }
            let frame = Frame::default();
            while completed_frames < max_frames {
                let mut attempts = self.timing.attempts;
                let mut permit = loop {
                    if canceled() {
                        return Ok(PacedOutcome::Canceled(completed_frames));
                    }
                    if let Some(permit) = reserve(completed_frames)? {
                        break permit;
                    }
                    attempts -= 1;
                    if attempts == 0 {
                        return Ok(PacedOutcome::Backpressure(completed_frames));
                    }
                    Delay::new(self.timing.poll).await;
                };
                if canceled() {
                    return Ok(PacedOutcome::Canceled(completed_frames));
                }
                let captured = self
                    .run_frames(
                        std::slice::from_ref(&frame),
                        files_per_frame,
                        &mut canceled,
                        async |camera, _, handle| {
                            let info = camera
                                .publish_streamed(handle, |info| open(&mut permit, info))
                                .await?;
                            published_files += 1;
                            camera.release_saved(handle, &info).await?;
                            released_files += 1;
                            Ok(())
                        },
                    )
                    .await?;
                if captured == 0 {
                    return Ok(PacedOutcome::Canceled(completed_frames));
                }
                completed_frames += 1;
            }
            Ok(PacedOutcome::Complete(completed_frames))
        }
        .await;
        result.map_err(|cause| PacedFailure {
            cause,
            completed_frames,
            published_files,
            released_files,
        })
    }
}
