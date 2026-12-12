//! In-camera RAF development without a filesystem or a batch manifest.
//! One exclusive RAW conversion session owns the camera's working image.
use crate::{
    output::{Format, PREFIX_LIMIT},
    profile::{Profile, ProfilePass, Settings},
    run::{self, Camera, RAW_CONVERSION_PROFILE, SEND_OBJECT, START_RAW_CONVERSION},
};
use fujimod_fuji_ptp::controls::{UsbMode, usb_mode};
use fujimod_ptp::{self as ptp, ChunkSink, Session, StreamingTransport, Transport};
use futures_lite::io::AsyncRead;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Rendering,
    Available(u32),
    Downloaded(u32),
    /// Result ownership or a transaction is uncertain. Reconnect before resuming.
    Uncertain,
}

/// An in-memory result. Check the returned type before choosing the file name.
/// A camera can substitute another format after accepting the D185 request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub format: Format,
    pub bytes: Vec<u8>,
}

/// One uploaded RAF. Each look starts from the original D185 profile.
/// Dropping this value does no I/O. Resolve outstanding conversions before
/// reusing the camera or a late result could be mistaken for the next one.
pub struct Development<'a, T> {
    session: &'a mut Session<T>,
    camera: Camera,
    original: Profile,
    pass: ProfilePass,
    before: BTreeSet<u32>,
    state: State,
}

async fn check<T: Transport>(session: &mut Session<T>) -> Result<Camera, String> {
    let camera = run::identify(session).await?;
    if !camera.manufacturer.eq_ignore_ascii_case("FUJIFILM") {
        return Err("expected a Fujifilm camera".into());
    }
    if usb_mode(session).await.map_err(|e| e.to_string())? != UsbMode::RawConversion {
        return Err("expected USB RAW conversion mode".into());
    }
    Ok(camera)
}

impl<'a, T: Transport> Development<'a, T> {
    /// Upload from memory, including over an OS-managed PTP session.
    pub async fn upload(session: &'a mut Session<T>, raf: &[u8]) -> Result<Self, String> {
        let camera = check(session).await?;
        run::upload(session, raf).await?;
        Self::loaded(session, camera).await
    }

    async fn loaded(session: &'a mut Session<T>, camera: Camera) -> Result<Self, String> {
        let original = run::get_profile(session).await?;
        original.validate_layout()?;
        Ok(Self {
            session,
            camera,
            original,
            pass: ProfilePass::Initial,
            before: BTreeSet::new(),
            state: State::Ready,
        })
    }
    pub fn camera(&self) -> &Camera {
        &self.camera
    }
    pub fn as_shot(&self) -> &Profile {
        &self.original
    }
    pub fn state(&self) -> State {
        self.state
    }

    /// Require every requested profile word, including the output type. Refuse a
    /// missing or camera-adjusted word before issuing the start command.
    pub async fn start(&mut self, settings: &Settings) -> Result<(), String> {
        self.render(settings, 1).await
    }

    /// Request a camera-sized draft JPEG (D183 = 0). It follows the same
    /// wait, download and explicit save acknowledgment as a full conversion.
    pub async fn preview(&mut self, settings: &Settings) -> Result<(), String> {
        if settings.format() != Format::Jpeg {
            return Err("preview requires JPEG output".into());
        }
        self.render(settings, 0).await
    }

    async fn render(&mut self, settings: &Settings, mode: u16) -> Result<(), String> {
        if self.state != State::Ready {
            return Err("previous conversion has not been resolved".into());
        }
        let words = settings.words()?;
        let (sent, missing) = self.original.patch(&words);
        if !missing.is_empty() {
            return Err(format!("profile does not support {missing:?}"));
        }
        let sent = sent.for_write(self.pass)?;
        self.session
            .call(
                ptp::SET_DEVICE_PROP_VALUE,
                &[RAW_CONVERSION_PROFILE],
                Some(&sent.0),
            )
            .await
            .map_err(|e| e.to_string())?;
        self.pass = ProfilePass::Edit;
        let readback = run::get_profile(self.session).await?;
        self.original.validate_readback(&sent, &readback)?;
        for (field, value) in words {
            if readback.get(field) != Some(value) {
                return Err(format!("camera did not accept {field:?}"));
            }
        }
        self.before = run::handles(self.session).await?;
        self.state = State::Uncertain;
        match self
            .session
            .call(
                ptp::SET_DEVICE_PROP_VALUE,
                &[START_RAW_CONVERSION],
                Some(&mode.to_le_bytes()),
            )
            .await
        {
            Ok(_) => {
                self.state = State::Rendering;
                Ok(())
            }
            Err(e) => {
                if matches!(e, ptp::Error::Response { .. }) {
                    self.state = State::Ready;
                }
                Err(e.to_string())
            }
        }
    }

    /// Wait for a unique new handle. Zero duration polls once. A timeout
    /// returns None and leaves this conversion active for a later wait.
    /// Transport deadlines for each PTP transaction belong to the caller.
    pub async fn wait(&mut self, timeout: Duration) -> Result<Option<u32>, String> {
        if self.state != State::Rendering {
            return Err("no pending conversion".into());
        }
        let started = Instant::now();
        loop {
            // Do not accept a later, different handle after ambiguous ownership.
            self.state = State::Uncertain;
            if let Some(handle) = run::result_handle(self.session, &self.before).await? {
                self.state = State::Available(handle);
                return Ok(Some(handle));
            }
            self.state = State::Rendering;
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Ok(None);
            }
            futures_timer::Delay::new(remaining.min(Duration::from_millis(500))).await;
        }
    }

    /// Stay uncertain until the dependent transfer or deletion succeeds.
    async fn verify(&mut self, handle: u32) -> Result<(), String> {
        self.state = State::Uncertain;
        if run::result_handle(self.session, &self.before).await? != Some(handle) {
            return Err("conversion output changed".into());
        }
        Ok(())
    }
    async fn available(&mut self) -> Result<u32, String> {
        let State::Available(handle) = self.state else {
            return Err("no available conversion".into());
        };
        self.verify(handle).await?;
        Ok(handle)
    }

    /// Receive a complete in-memory object. The caller must save the bytes
    /// before calling acknowledge_saved. The transport bounds allocation.
    pub async fn download(&mut self) -> Result<Image, String> {
        let handle = self.available().await?;
        let image = self
            .session
            .object(handle)
            .await
            .map_err(|e| e.to_string())?;
        let format = Format::identify(&image[..image.len().min(PREFIX_LIMIT)])?;
        self.state = State::Downloaded(handle);
        Ok(Image {
            format,
            bytes: image,
        })
    }

    /// Call only after the complete image is durable. Check the handle set
    /// again, then release the camera's temporary result for the next look.
    pub async fn acknowledge_saved(&mut self) -> Result<(), String> {
        let State::Downloaded(handle) = self.state else {
            return Err("no downloaded conversion".into());
        };
        self.verify(handle).await?;
        match self.session.delete_object(handle).await {
            Ok(()) => {
                self.state = State::Ready;
                Ok(())
            }
            Err(e) => {
                if matches!(e, ptp::Error::Response { .. }) {
                    self.state = State::Downloaded(handle);
                }
                Err(e.to_string())
            }
        }
    }
}

impl<'a, T: StreamingTransport> Development<'a, T> {
    /// Send exactly length bytes through a single vendor data phase.
    pub async fn upload_from<R: AsyncRead + Unpin>(
        session: &'a mut Session<T>,
        length: u32,
        source: &mut R,
    ) -> Result<Self, String> {
        let camera = check(session).await?;
        run::announce_raf(session, length).await?;
        session
            .upload_from(SEND_OBJECT, &[], length, source)
            .await
            .map_err(|e| e.to_string())?;
        Self::loaded(session, camera).await
    }

    /// Stream to temporary storage. Validate the size in ChunkSink::begin.
    /// Use the returned format for the saved file, even if the camera substituted
    /// a different type. Commit only after success, then call acknowledge_saved.
    pub async fn download_to<S: ChunkSink>(&mut self, sink: &mut S) -> Result<Format, String> {
        let handle = self.available().await?;
        let mut checked = ImageSink {
            sink,
            prefix: Vec::new(),
        };
        self.session
            .download_to(ptp::GET_OBJECT, &[handle], &mut checked)
            .await
            .map_err(|e| e.to_string())?;
        let format = Format::identify(&checked.prefix)?;
        self.state = State::Downloaded(handle);
        Ok(format)
    }
}

// File headers can straddle arbitrary transport chunk boundaries.
struct ImageSink<'a, S> {
    sink: &'a mut S,
    prefix: Vec<u8>,
}
impl<S: ChunkSink> ChunkSink for ImageSink<'_, S> {
    fn begin(&mut self, header: ptp::Container<usize>) -> ptp::Result<()> {
        self.sink.begin(header)
    }
    fn write(&mut self, bytes: &[u8]) -> ptp::Result<()> {
        let n = bytes.len().min(PREFIX_LIMIT - self.prefix.len());
        self.prefix.extend_from_slice(&bytes[..n]);
        self.sink.write(bytes)
    }
}

#[cfg(test)]
mod tests;
