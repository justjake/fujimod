//! Host-priority capture on cameras exposing Fujifilm's tethering stores.
//! Session owner must call release, including after a failed sequence.
mod autofocus;
mod live_view;
mod manual_focus;
pub use live_view::{LiveViewSize, PreviewFrame, PreviewLimits};
mod recording;
pub use autofocus::{FocusArea, FocusAreaDescriptor, FocusResult};
pub use manual_focus::FocusPosition;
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

#[must_use = "call release to return control to the camera"]
pub struct Tether<'a, T> {
    session: &'a mut Session<T>,
    timing: Timing,
    held: Held,
    live: bool,
    preview_owner: std::sync::Arc<()>,
    active: bool,
}
async fn read16<T: Transport>(s: &mut Session<T>, control: Control) -> Result<u16> {
    match s.value(control as u16, DataType::U16).await? {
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
                    result => {
                        let cleanup = write16(s, Control::Priority as u32, 1).await;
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
            live: false,
            preview_owner: std::sync::Arc::new(()),
            active: true,
        })
    }
    /// Whether a button or exposure owned by this session still needs release.
    /// A failed cleanup can leave an obligation even after priority changes.
    pub fn has_held_button(&self) -> bool {
        self.held != Held::None
    }

    fn active(&self) -> Result<()> {
        if self.active {
            Ok(())
        } else {
            Err(Error::Protocol("tether has been released".into()))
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
    async fn gesture(&mut self, code: u16) -> Result<()> {
        self.active()?;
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
    pub async fn pending(&mut self) -> Result<Vec<u32>> {
        self.active()?;
        self.session.handles(STILLS, 0, 0).await
    }
    async fn still_info(&mut self, handle: u32) -> Result<ObjectInfo> {
        self.active()?;
        if matches!(handle, 0 | u32::MAX) || !self.pending().await?.contains(&handle) {
            return Err(Error::Protocol("no such pending frame".into()));
        }
        let info = self.session.object_info(handle).await?;
        if info.storage != STILLS || info.size == 0 || info.size == u32::MAX {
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
        if !self.live {
            self.session.open_capture(0, 0).await?;
            self.live = true;
        }
        Ok(())
    }
    pub async fn preview(&mut self) -> Result<Option<Vec<u8>>> {
        self.active()?;
        self.preview_owner = std::sync::Arc::new(());
        if !self.live {
            return Err(Error::Protocol("live view is off".into()));
        }
        let handles = self.session.handles(PREVIEWS, 0, 0).await?;
        let Some(&latest) = handles.last() else {
            return Ok(None);
        };
        // Validate the entire list before any data read or destructive release.
        let mut identities = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for &handle in &handles {
            if handle == 0 || handle == u32::MAX || !seen.insert(handle) {
                return Err(Error::Protocol("invalid preview handles".into()));
            }
            let info = self.session.object_info(handle).await?;
            if info.storage != PREVIEWS || info.association_type != 0 {
                return Err(Error::Protocol("unexpected preview store".into()));
            }
            identities.push((handle, info));
        }
        let jpeg = self.session.object(latest).await?;
        if !jpeg.starts_with(&[0xff, 0xd8]) || !jpeg.ends_with(&[0xff, 0xd9]) {
            return Err(Error::Protocol("invalid live preview".into()));
        }
        for (handle, info) in identities {
            if self.session.object_info(handle).await? != info {
                return Err(Error::Protocol("preview identity changed".into()));
            }
            self.session.delete_object(handle).await?;
        }
        Ok(Some(jpeg))
    }
    pub async fn stop_live_view(&mut self) -> Result<()> {
        self.preview_owner = std::sync::Arc::new(());
        if self.live {
            // The USB tether implementation uses zero, unlike Wi-Fi remote.
            self.session.stop_capture(0).await?;
            self.live = false;
        }
        Ok(())
    }

    /// Attempt every cleanup step, even if an earlier step was refused.
    /// A priority refusal may mean pending frames must be saved before retrying.
    /// No pending frame is discarded automatically.
    pub async fn release(&mut self) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        let shutter = self.let_go().await;
        let preview = self.stop_live_view().await;
        let priority = match read16(self.session, Control::Priority).await {
            Ok(1) => Ok(()),
            Ok(2) => match write16(self.session, Control::Priority as u32, 1).await {
                Ok(()) => match read16(self.session, Control::Priority).await {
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
        };
        if priority.is_ok() && shutter.is_ok() && preview.is_ok() {
            self.active = false;
        }
        priority.and(shutter).and(preview)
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
            return Err(Error::Protocol(
                "capture size differs from ObjectInfo".into(),
            ));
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
        self.release_saved(handle, &info).await
    }

    /// Like sequence, streaming each file to a fresh sink. Cancellation is
    /// checked between exposures so all files for a started frame are drained.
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
