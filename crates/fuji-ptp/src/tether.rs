//! Host-priority capture on cameras exposing Fujifilm's tethering stores.
//! Session owner must call release, including after a failed sequence.
mod autofocus;
mod live_view;
mod manual_focus;
mod paced;
pub use live_view::{LiveViewSize, PreviewFrame, PreviewLimits};
mod recording;
pub use autofocus::{FocusArea, FocusAreaDescriptor, FocusResult};
pub use manual_focus::FocusPosition;
pub use paced::{PacedFailure, PacedOutcome};
pub use recording::ExposureOutcome;

use crate::controls::{self, Control, UsbMode};
use fujimod_ptp::{self as ptp, DataType, Error, ObjectInfo, Result, Session, Transport, Value};
use futures_timer::Delay;
use std::time::Duration;

const ACTION: u32 = 0xd208;
const STILLS: u32 = 0x10000001;
const PREVIEWS: u32 = 0x10000002;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum SdRecording {
    RawAndJpeg = 1,
    Raw = 2,
    Jpeg = 3,
    HostOnly = 4,
}

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub settle: Duration,
    pub poll: Duration,
    pub attempts: u16,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            settle: Duration::from_millis(100),
            poll: Duration::from_millis(50),
            attempts: 200,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    None,
    Half,
    Autofocus(u16),
    Bulb,
    Movie,
}

/// All failures from one [`Tether::release`] attempt. An absent error
/// indicates that the step succeeded or was unnecessary. Formatting names
/// the failed steps without exposing transport messages.
pub struct ReleaseError {
    pub shutter: Option<Error>,
    pub preview: Option<Error>,
    pub priority: Option<Error>,
}

impl std::fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("tether cleanup failed")?;
        let mut separator = " for ";
        for (step, error) in [
            ("shutter release", &self.shutter),
            ("preview shutdown", &self.preview),
            ("camera priority", &self.priority),
        ] {
            if error.is_some() {
                write!(f, "{separator}{step}")?;
                separator = ", ";
            }
        }
        Ok(())
    }
}
impl std::fmt::Debug for ReleaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for ReleaseError {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveView {
    Off,
    Live,
    // A command may have reached the camera. Only cleanup can resolve it.
    Unresolved,
}

impl LiveView {
    fn is_live(self) -> Result<bool> {
        match self {
            Self::Off => Ok(false),
            Self::Live => Ok(true),
            Self::Unresolved => Err(Error::Protocol(
                "live view unresolved, stop or reconnect before reuse".into(),
            )),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lifecycle {
    Active,
    ReturningPriority,
    PriorityReturned,
    Released,
}

#[must_use = "call release to return control to the camera"]
pub struct Tether<'a, T> {
    session: &'a mut Session<T>,
    timing: Timing,
    held: Held,
    live: LiveView,
    preview_owner: std::sync::Arc<()>,
    lifecycle: Lifecycle,
}
async fn read16<T: Transport>(s: &mut Session<T>, control: Control) -> Result<u16> {
    let reply = s
        .call(ptp::GET_DEVICE_PROP_VALUE, &[control as u32], None)
        .await?;
    // These reads authorize priority writes and button gestures. Require
    // one scalar in the data phase and no additional response parameters.
    if !reply.params.is_empty() {
        return Err(Error::Protocol(
            "unexpected tether property response parameters".into(),
        ));
    }
    match DataType::U16.decode(&reply.data)? {
        Value::U16(v) => Ok(v),
        _ => Err(Error::Protocol("expected a 16-bit camera property".into())),
    }
}
async fn write16<T: Transport>(s: &mut Session<T>, code: u32, value: u16) -> Result<()> {
    s.call(
        ptp::SET_DEVICE_PROP_VALUE,
        &[code],
        Some(&value.to_le_bytes()),
    )
    .await?;
    Ok(())
}
fn busy(e: &Error) -> bool {
    matches!(
        e,
        Error::Response {
            code: ptp::DEVICE_BUSY,
            ..
        }
    )
}

impl<'a, T: Transport> Tether<'a, T> {
    pub async fn usb(s: &'a mut Session<T>, timing: Timing) -> Result<Self> {
        if controls::usb_mode(s).await? != UsbMode::Tether {
            return Err(Error::Protocol("select USB tether shooting".into()));
        }
        Self::acquire(s, timing).await
    }

    /// Call after the wireless tether handshake, never in phone gallery mode.
    pub async fn wireless(s: &'a mut Session<T>, timing: Timing) -> Result<Self> {
        let info = s.device_info().await?;
        if !info.properties.contains(&(Control::Priority as u16))
            || !info.properties.contains(&(ACTION as u16))
        {
            return Err(Error::Protocol(
                "wireless session lacks tether controls".into(),
            ));
        }
        Self::acquire(s, timing).await
    }
    async fn acquire(s: &'a mut Session<T>, timing: Timing) -> Result<Self> {
        if timing.attempts == 0 {
            return Err(Error::Protocol("no polling attempts".into()));
        }
        match read16(s, Control::Priority).await? {
            1 => {
                write16(s, Control::Priority as u32, 2).await?;
                match read16(s, Control::Priority).await {
                    Ok(2) => {}
                    Ok(other) => {
                        return Err(Error::Protocol(format!(
                            "host priority did not verify: read {other}"
                        )));
                    }
                    Err(result) => {
                        let cleanup = Self::return_priority(s).await;
                        return Err(Error::Protocol(format!(
                            "host priority did not verify: {result:?}; recovery: {cleanup:?}"
                        )));
                    }
                }
            }
            2 => {}
            _ => return Err(Error::Protocol("unknown priority mode".into())),
        }
        Ok(Self {
            session: s,
            timing,
            held: Held::None,
            live: LiveView::Off,
            preview_owner: std::sync::Arc::new(()),
            lifecycle: Lifecycle::Active,
        })
    }
    /// Whether a button or exposure owned by this session still needs release.
    /// A failed cleanup can leave an obligation even after priority changes.
    pub fn has_held_button(&self) -> bool {
        self.held != Held::None
    }

    fn active(&self) -> Result<()> {
        if self.lifecycle == Lifecycle::Active {
            Ok(())
        } else {
            Err(Error::Protocol("tether release has started".into()))
        }
    }
    /// Host priority can change both the available controls and their choices.
    pub async fn inspect(&mut self, selected: &[Control]) -> Result<Vec<controls::Observed>> {
        self.active()?;
        let info = self.session.device_info().await?;
        controls::inspect(self.session, &info, selected).await
    }

    /// Poll selected controls without releasing host priority or consuming events.
    pub async fn poll_controls(
        &mut self,
        monitor: &mut crate::monitor::Monitor,
        canceled: impl FnMut() -> bool,
    ) -> std::result::Result<crate::monitor::Poll, crate::monitor::PollError> {
        self.active()
            .map_err(|_| crate::monitor::PollError::Released)?;
        monitor.poll(self.session, canceled).await
    }

    /// Sample advertised battery descriptors in this host-priority session.
    pub async fn batteries(
        &mut self,
        limits: crate::battery::Limits,
        canceled: impl FnMut() -> bool,
    ) -> Result<Vec<crate::battery::Reading>> {
        self.active()?;
        crate::battery::read(self.session, limits, canceled).await
    }

    /// Enumerate the active host-priority control set without releasing the session.
    pub async fn visit_descriptors(
        &mut self,
        visit: impl FnMut(u16, controls::Descriptor) -> bool,
    ) -> Result<()> {
        self.active()?;
        let info = self.session.device_info().await?;
        controls::visit_descriptors(self.session, &info, visit).await
    }

    pub async fn change(&mut self, control: Control, value: &Value) -> Result<controls::Observed> {
        self.active()?;
        controls::change(self.session, control, value).await
    }
    /// Change the depth-of-field indicator on a qualified tethered camera.
    pub async fn set_depth_of_field_scale(
        &mut self,
        scale: controls::DepthOfFieldScale,
    ) -> Result<controls::Observed> {
        self.change(Control::DepthOfFieldScale, &Value::U16(scale as u16))
            .await
    }

    pub async fn set_shutter(
        &mut self,
        value: controls::ShutterMicros,
    ) -> Result<controls::Observed> {
        self.change(Control::ExposureTime, &value.value()).await
    }
    pub async fn set_aperture(
        &mut self,
        value: controls::ApertureHundredths,
    ) -> Result<controls::Observed> {
        self.change(Control::FNumber, &value.value()).await
    }
    pub async fn set_compensation(
        &mut self,
        value: controls::CompensationMilliEv,
    ) -> Result<controls::Observed> {
        self.change(Control::Compensation, &value.value()).await
    }
    pub async fn set_iso(&mut self, value: u16) -> Result<controls::Observed> {
        self.change(Control::Iso, &Value::U16(value)).await
    }
    pub async fn set_exposure_program(
        &mut self,
        value: controls::ExposureProgram,
    ) -> Result<controls::Observed> {
        self.change(Control::ExposureProgram, &Value::U16(value as u16))
            .await
    }
    pub async fn set_focus_mode(
        &mut self,
        value: controls::FocusMode,
    ) -> Result<controls::Observed> {
        self.change(Control::FocusMode, &Value::U16(value as u16))
            .await
    }
    pub async fn set_drive_mode(
        &mut self,
        value: controls::DriveMode,
    ) -> Result<controls::Observed> {
        self.change(Control::Drive, &Value::U16(value as u16)).await
    }
    pub async fn record_to(&mut self, mode: SdRecording) -> Result<()> {
        self.change(Control::MediaRecord, &Value::U16(mode as u16))
            .await?;
        Ok(())
    }
    pub async fn free_buffer(&mut self) -> Result<u16> {
        self.active()?;
        read16(self.session, Control::FreeBuffer).await
    }
    // Opening actions check active() before assuming a button obligation.
    // Closing gestures remain available throughout release.
    async fn gesture(&mut self, code: u16) -> Result<()> {
        write16(self.session, ACTION, code).await?;
        for i in 0..self.timing.attempts {
            match self.session.capture(0, 0).await {
                Err(e) if busy(&e) && i + 1 < self.timing.attempts => {
                    Delay::new(self.timing.poll).await
                }
                result => return result,
            }
        }
        Err(Error::Protocol("capture timed out".into()))
    }
    async fn wait_focus(&mut self) -> Result<FocusResult> {
        for _ in 0..self.timing.attempts {
            match read16(self.session, Control::AfStatus).await {
                Ok(1) => Delay::new(self.timing.poll).await,
                Ok(2) => return Ok(FocusResult::Locked),
                Ok(3) => return Err(Error::Protocol("focus failed".into())),
                Ok(_)
                | Err(Error::Response {
                    code: ptp::DEVICE_PROP_NOT_SUPPORTED,
                    ..
                }) => return Ok(FocusResult::Unconfirmed),
                Err(e) => return Err(e),
            }
        }
        Err(Error::Protocol("camera remained busy focusing".into()))
    }

    async fn start(&mut self, held: Held, code: u16) -> Result<()> {
        self.active()?;
        if self.held != Held::None {
            return Err(Error::Protocol("a button is already held".into()));
        }
        self.held = held;
        if let Err(e) = self.gesture(code).await {
            return self.recover(e).await;
        }
        Ok(())
    }
    async fn recover(&mut self, e: Error) -> Result<()> {
        match self.let_go().await {
            Ok(()) => Err(e),
            Err(cleanup) => Err(Error::Protocol(format!(
                "{e}. Release also failed: {cleanup}"
            ))),
        }
    }
    pub async fn half_press(&mut self) -> Result<()> {
        self.start(Held::Half, 0x0200).await?;
        Delay::new(self.timing.settle).await;
        if let Err(e) = self.wait_focus().await {
            return self.recover(e).await;
        }
        Ok(())
    }
    /// Request one exposure. A successful command does not identify a saved
    /// photo. Use pending() and save() to complete delivery.
    pub async fn shoot(&mut self) -> Result<()> {
        self.active()?;
        if self.held == Held::None {
            self.half_press().await?;
        }
        if self.held != Held::Half {
            return Err(Error::Protocol("cannot shoot during recording".into()));
        }
        if let Err(e) = self.gesture(0x0304).await {
            return self.recover(e).await;
        }
        self.held = Held::None;
        self.wait_focus().await.map(|_| ())
    }
    pub async fn let_go(&mut self) -> Result<()> {
        let action = match self.held {
            Held::None => return Ok(()),
            Held::Half => 4,
            Held::Autofocus(stop) => stop,
            Held::Bulb => 0x0c,
            Held::Movie => 0x80,
        };
        self.gesture(action).await?;
        self.held = Held::None;
        Ok(())
    }
    /// Validate the entire queue before any caller can publish and release
    /// its first object. A duplicate could otherwise count twice in a pair.
    pub async fn pending(&mut self) -> Result<Vec<u32>> {
        if self.lifecycle == Lifecycle::PriorityReturned || self.lifecycle == Lifecycle::Released {
            return Err(Error::Protocol("camera priority already returned".into()));
        }
        let reply = self
            .session
            .call(ptp::GET_OBJECT_HANDLES, &[STILLS, 0, 0], None)
            .await?;
        let mut reader = ptp::Reader::new(&reply.data);
        let handles = reader.u32_array()?;
        let mut seen = std::collections::BTreeSet::new();
        if reader.remaining() != 0
            || !reply.params.is_empty()
            || handles
                .iter()
                .any(|&handle| matches!(handle, 0 | u32::MAX) || !seen.insert(handle))
        {
            return Err(Error::Protocol("invalid pending capture list".into()));
        }
        Ok(handles)
    }
    async fn still_info(&mut self, handle: u32) -> Result<ObjectInfo> {
        if matches!(handle, 0 | u32::MAX) || !self.pending().await?.contains(&handle) {
            return Err(Error::Protocol("no such pending frame".into()));
        }
        let info = self.session.object_info(handle).await?;
        if info.storage != STILLS
            || info.association_type != 0
            || crate::media::kind(&info) == crate::media::Kind::Folder
            || matches!(info.size, 0 | u32::MAX)
        {
            return Err(Error::Protocol(
                "expected a volatile still of known size".into(),
            ));
        }
        Ok(info)
    }
    async fn release_saved(&mut self, handle: u32, saved: &ObjectInfo) -> Result<()> {
        // A destination can take time to publish its file. Recheck the handle
        // before authorizing deletion, without downloading the object twice.
        if self.session.object_info(handle).await? != *saved {
            return Err(Error::Protocol("capture changed before release".into()));
        }
        self.session.delete_object(handle).await
    }

    /// Release only a validated volatile object, after the destination
    /// confirms a durable save. Failure leaves the frame on the camera.
    pub async fn save(
        &mut self,
        handle: u32,
        persist: impl FnOnce(&ObjectInfo, &[u8]) -> Result<()>,
    ) -> Result<()> {
        let info = self.still_info(handle).await?;
        let data = self.session.object(handle).await?;
        if data.len() != info.size as usize {
            return Err(Error::Protocol("incomplete capture".into()));
        }
        persist(&info, &data)?;
        self.release_saved(handle, &info).await
    }
    /// Read a single camera histogram without changing live view or priority.
    pub async fn histogram(&mut self) -> Result<crate::histogram::Histogram> {
        self.active()?;
        crate::histogram::read(self.session).await
    }
    pub async fn start_live_view(&mut self) -> Result<()> {
        self.active()?;
        if self.live.is_live()? {
            return Ok(());
        }
        // A dropped future cannot tell whether OpenCapture took effect.
        self.live = LiveView::Unresolved;
        match self.session.open_capture(0, 0).await {
            Ok(_) => {
                self.live = LiveView::Live;
                Ok(())
            }
            Err(
                error @ Error::Response {
                    operation: ptp::INITIATE_OPEN_CAPTURE,
                    ..
                },
            ) => {
                // A camera refusal acquired no preview for us to terminate.
                self.live = LiveView::Off;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
    pub async fn stop_live_view(&mut self) -> Result<()> {
        self.preview_owner = std::sync::Arc::new(());
        if self.live != LiveView::Off {
            // Do not report an idempotent start after an interrupted stop.
            self.live = LiveView::Unresolved;
            // The USB tether implementation uses zero, unlike Wi-Fi remote.
            self.session.stop_capture(0).await?;
            self.live = LiveView::Off;
        }
        Ok(())
    }

    async fn return_priority(session: &mut Session<T>) -> Result<()> {
        match read16(session, Control::Priority).await {
            Ok(1) => Ok(()),
            Ok(2) => match write16(session, Control::Priority as u32, 1).await {
                Ok(()) => match read16(session, Control::Priority).await {
                    Ok(1) => Ok(()),
                    Ok(other) => Err(Error::Protocol(format!(
                        "camera priority reads {other} after release"
                    ))),
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            },
            Ok(other) => Err(Error::Protocol(format!("unknown priority mode {other}"))),
            Err(e) => Err(e),
        }
    }

    /// Attempt every cleanup step, even if an earlier step was refused.
    /// A priority refusal may mean pending frames must be saved before retrying.
    /// No pending frame is discarded automatically.
    pub async fn release(&mut self) -> std::result::Result<(), ReleaseError> {
        if self.lifecycle == Lifecycle::Released {
            return Ok(());
        }
        // Record cleanup before awaiting any command, including when a
        // caller drops the release future while a response is in flight.
        if self.lifecycle == Lifecycle::Active {
            self.lifecycle = Lifecycle::ReturningPriority;
        }
        let shutter = self.let_go().await;
        let preview = self.stop_live_view().await;
        let priority = if self.lifecycle == Lifecycle::PriorityReturned {
            Ok(())
        } else {
            Self::return_priority(self.session).await
        };
        if priority.is_ok() {
            self.lifecycle = Lifecycle::PriorityReturned;
        }
        if priority.is_ok() && shutter.is_ok() && preview.is_ok() {
            self.lifecycle = Lifecycle::Released;
            Ok(())
        } else {
            Err(ReleaseError {
                shutter: shutter.err(),
                preview: preview.err(),
                priority: priority.err(),
            })
        }
    }
}

/// Each step sets only the controls listed. Use repeated empty steps for a
/// timed sequence, exposure values for bracketing, or focus positions for a stack.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub changes: Vec<(Control, Value)>,
    pub delay_before: Duration,
}

impl<T: Transport> Tether<'_, T> {
    /// Capture and drain the volatile store after each exposure. Require an
    /// empty starting store to avoid attributing a previous photo to this run.
    /// The caller specifies how many files each exposure produces (RAW+JPEG
    /// can produce two). Stop on the first failure without discarding a file.
    pub async fn sequence(
        &mut self,
        frames: &[Frame],
        files_per_frame: usize,
        canceled: impl FnMut() -> bool,
        mut persist: impl FnMut(usize, &ObjectInfo, &[u8]) -> Result<()>,
    ) -> Result<usize> {
        self.run_frames(
            frames,
            files_per_frame,
            canceled,
            async |camera, index, handle| {
                camera
                    .save(handle, |info, bytes| persist(index, info, bytes))
                    .await
            },
        )
        .await
    }

    async fn run_frames(
        &mut self,
        frames: &[Frame],
        files_per_frame: usize,
        mut canceled: impl FnMut() -> bool,
        mut deliver: impl AsyncFnMut(&mut Self, usize, u32) -> Result<()>,
    ) -> Result<usize> {
        self.active()?;
        if files_per_frame == 0 || !self.pending().await?.is_empty() {
            return Err(Error::Protocol(
                "expected an empty store and positive file count".into(),
            ));
        }
        let mut completed = 0;
        for (index, frame) in frames.iter().enumerate() {
            if canceled() {
                break;
            }
            Delay::new(frame.delay_before).await;
            if canceled() {
                break;
            }
            for (control, value) in &frame.changes {
                if let (Control::FocusPosition, Value::I16(target)) = (control, value) {
                    let position = self.set_focus_position(*target).await?;
                    if !position.reached() {
                        return Err(Error::Protocol(format!(
                            "frame {index} requested focus {target}, observed {}",
                            position.observed
                        )));
                    }
                } else {
                    self.change(*control, value).await?;
                }
            }
            if !frame.changes.is_empty() && canceled() {
                break;
            }
            // The initial empty-store check only covers an immediate first
            // shot. A delayed file may arrive while a sink finishes, while
            // waiting between shots or while the camera applies changes.
            if index != 0 || !frame.delay_before.is_zero() || !frame.changes.is_empty() {
                if !self.pending().await?.is_empty() {
                    return Err(Error::Protocol(format!(
                        "unexpected pending capture before frame {index}"
                    )));
                }
                if canceled() {
                    break;
                }
            }
            // Autofocus can span multiple camera polls. Give the caller a
            // final chance to cancel before converting our half press into
            // an exposure. A failed release leaves the button held for cleanup.
            if self.held == Held::None {
                self.half_press().await?;
                if canceled() {
                    self.let_go().await?;
                    break;
                }
            }
            self.shoot().await?;
            let mut saved = 0;
            for _ in 0..self.timing.attempts {
                let handles = self.pending().await?;
                if handles.len() > files_per_frame - saved {
                    return Err(Error::Protocol(
                        "unexpected additional capture files".into(),
                    ));
                }
                for handle in handles {
                    deliver(self, index, handle).await?;
                    saved += 1;
                }
                if saved == files_per_frame {
                    break;
                }
                Delay::new(self.timing.poll).await;
            }
            if saved != files_per_frame {
                return Err(Error::Protocol(
                    "timed out waiting for capture files".into(),
                ));
            }
            completed += 1;
        }
        Ok(completed)
    }
}

/// One unpublished capture. A sink must discard unfinished output on drop.
/// Only return success from finish after the entire file is durable.
pub trait CaptureSink {
    fn write(&mut self, bytes: &[u8]) -> Result<()>;
    fn finish(self) -> Result<()>;
}

struct Delivery<S> {
    expected: usize,
    sink: S,
    failure: Option<Error>,
}

impl<S: CaptureSink> ptp::ChunkSink for Delivery<S> {
    fn begin(&mut self, header: ptp::Container<usize>) -> Result<()> {
        if header.payload != self.expected {
            // Drain a known-length mismatch only within the size accepted
            // by open plus a fixed recovery budget. An unchecked header
            // could otherwise make a tiny capture consume gigabytes.
            const MAX_EXCESS: usize = 64 * 1024;
            let error = Error::Protocol("capture size differs from ObjectInfo".into());
            if header.payload.saturating_sub(self.expected) > MAX_EXCESS {
                return Err(error);
            }
            self.failure = Some(error);
        }
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        // A local write error need not desynchronize PTP. Drain the rest of
        // this validated data phase and its response so release remains usable.
        if self.failure.is_none() {
            self.failure = self.sink.write(bytes).err();
        }
        Ok(())
    }
}

impl<T: ptp::StreamingTransport> Tether<'_, T> {
    /// Stream one exposure file without a whole-image allocation. The caller
    /// can reject the name or size before GetObject by returning an error.
    pub async fn save_streamed<S: CaptureSink>(
        &mut self,
        handle: u32,
        open: impl FnOnce(&ObjectInfo) -> Result<S>,
    ) -> Result<()> {
        let info = self.publish_streamed(handle, open).await?;
        self.release_saved(handle, &info).await
    }

    async fn publish_streamed<S: CaptureSink>(
        &mut self,
        handle: u32,
        open: impl FnOnce(&ObjectInfo) -> Result<S>,
    ) -> Result<ObjectInfo> {
        let info = self.still_info(handle).await?;
        let mut delivery = Delivery {
            expected: info.size as usize,
            sink: open(&info)?,
            failure: None,
        };
        self.session
            .download_to(ptp::GET_OBJECT, &[handle], &mut delivery)
            .await?;
        if let Some(error) = delivery.failure {
            return Err(error);
        }
        delivery.sink.finish()?;
        Ok(info)
    }

    /// Like sequence, streaming each file to a fresh sink. Cancellation is
    /// checked before exposure, including after autofocus. Once the shutter
    /// fires, drain the expected files before checking cancellation again.
    pub async fn sequence_streamed<S: CaptureSink>(
        &mut self,
        frames: &[Frame],
        files_per_frame: usize,
        canceled: impl FnMut() -> bool,
        mut open: impl FnMut(usize, &ObjectInfo) -> Result<S>,
    ) -> Result<usize> {
        self.run_frames(
            frames,
            files_per_frame,
            canceled,
            async |camera, index, handle| {
                camera.save_streamed(handle, |info| open(index, info)).await
            },
        )
        .await
    }
}
