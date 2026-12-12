//! Stateful remote button ownership, not camera focus/recording-status inference.
use crate::{Camera, Error, GattClient, ShutterAction};
use std::{fmt, time::Duration};

/// Host-side state of commands owned by this controller. Idle means no owned
/// button is held; it does not assert the camera's physical button state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonState {
    Idle,
    FocusHeld,
    ShutterHeld,
    ReleaseRequired,
}
/// The cause and cleanup error are available explicitly; Debug omits transport
/// strings, which may contain device identifiers.
pub struct RemoteError {
    /// A button command may have reached the camera; successful cleanup does
    /// not prove a photo was not taken or a movie toggle did not happen.
    pub action_may_have_run: bool,
    pub cause: Error,
    pub release_error: Option<Error>,
}
impl fmt::Debug for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteError")
            .field("action_may_have_run", &self.action_may_have_run)
            .field("release_failed", &self.release_error.is_some())
            .finish_non_exhaustive()
    }
}
impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("remote button operation failed")
    }
}
impl std::error::Error for RemoteError {}
impl RemoteError {
    fn new(cause: Error) -> Self {
        Self {
            action_may_have_run: false,
            cause,
            release_error: None,
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct PulseTiming {
    /// None skips focus. Some requests focus then waits this long; no autofocus
    /// completion is inferred from elapsed time.
    pub focus_hold: Option<Duration>,
    pub shutter_hold: Duration,
}
/// Own this object outside each operation future. A canceled future leaves
/// ReleaseRequired; call release() before another press. Do not share the BLE
/// link with another controller. GattClient::delay must enforce its duration and
/// I/O must have deadlines. Hold limits bound each requested pulse delay.
pub struct RemoteButtons<G> {
    camera: Camera<G>,
    state: ButtonState,
    max_hold: Duration,
}
impl<G> fmt::Debug for RemoteButtons<G> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteButtons")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}
impl<G: GattClient> RemoteButtons<G> {
    pub fn new(camera: Camera<G>, max_hold: Duration) -> Result<Self, Error> {
        if max_hold.is_zero() {
            return Err(Error::Invalid("maximum pulse hold must be nonzero"));
        }
        Ok(Self {
            camera,
            state: ButtonState::Idle,
            max_hold,
        })
    }
    pub fn state(&self) -> ButtonState {
        self.state
    }
    /// Return the camera only after owned holds have been released. On refusal,
    /// ownership of this controller is returned so the caller can recover.
    pub fn into_camera(self) -> Result<Camera<G>, Self> {
        if self.state == ButtonState::Idle {
            Ok(self.camera)
        } else {
            Err(self)
        }
    }
    fn require_state(&self, allowed: &[ButtonState]) -> Result<(), RemoteError> {
        if allowed.contains(&self.state) {
            Ok(())
        } else {
            Err(RemoteError::new(Error::Invalid(
                "release owned buttons before this operation",
            )))
        }
    }
    async fn action(
        &mut self,
        action: ShutterAction,
        success: ButtonState,
    ) -> Result<(), RemoteError> {
        // Set before the first await: cancellation never leaves a falsely idle
        // owner, even if canceled during the command preamble or acknowledgment.
        self.state = ButtonState::ReleaseRequired;
        match self.camera.shutter(action).await {
            Ok(()) => {
                self.state = success;
                Ok(())
            }
            Err(cause) => Err(self.cleanup(cause).await),
        }
    }
    async fn cleanup(&mut self, cause: Error) -> RemoteError {
        self.state = ButtonState::ReleaseRequired;
        let release_error = self.camera.shutter(ShutterAction::Release).await.err();
        if release_error.is_none() {
            self.state = ButtonState::Idle;
        }
        RemoteError {
            action_may_have_run: true,
            cause,
            release_error,
        }
    }
    /// Explicit focus hold. The caller must eventually release; max_hold applies
    /// to timed pulses, not to a manually held button.
    pub async fn focus(&mut self) -> Result<(), RemoteError> {
        self.require_state(&[ButtonState::Idle])?;
        self.action(ShutterAction::Focus, ButtonState::FocusHeld)
            .await
    }
    /// Full press may follow an owned focus hold. An uncertain press is never retried.
    pub async fn press(&mut self) -> Result<(), RemoteError> {
        self.require_state(&[ButtonState::Idle, ButtonState::FocusHeld])?;
        self.action(ShutterAction::Press, ButtonState::ShutterHeld)
            .await
    }
    /// Release/recover even after cancellation or an uncertain write. A failed
    /// release leaves ReleaseRequired and is not automatically retried.
    pub async fn release(&mut self) -> Result<(), RemoteError> {
        self.state = ButtonState::ReleaseRequired;
        self.camera
            .shutter(ShutterAction::Release)
            .await
            .map_err(|cause| RemoteError {
                action_may_have_run: true,
                ..RemoteError::new(cause)
            })?;
        self.state = ButtonState::Idle;
        Ok(())
    }
    async fn hold(&mut self, duration: Duration, held: ButtonState) -> Result<(), RemoteError> {
        self.state = ButtonState::ReleaseRequired;
        match self.camera.gatt.delay(duration).await {
            Ok(()) => {
                self.state = held;
                Ok(())
            }
            Err(cause) => Err(self.cleanup(cause).await),
        }
    }
    /// Focus (optional), full press, and release with caller-selected delays.
    /// Validate the entire timing before I/O. Errors attempt one release and
    /// retain both errors if cleanup fails; cancellation requires explicit release.
    pub async fn pulse(&mut self, timing: PulseTiming) -> Result<(), RemoteError> {
        self.require_state(&[ButtonState::Idle])?;
        if timing.shutter_hold.is_zero()
            || timing.shutter_hold > self.max_hold
            || timing.focus_hold.is_some_and(|d| d > self.max_hold)
        {
            return Err(RemoteError::new(Error::Invalid(
                "pulse timing exceeds configured hold limit",
            )));
        }
        if let Some(duration) = timing.focus_hold {
            self.focus().await?;
            self.hold(duration, ButtonState::FocusHeld).await?;
        }
        self.press().await?;
        self.hold(timing.shutter_hold, ButtonState::ShutterHeld)
            .await?;
        self.release().await
    }
    /// Ordinary shutter pulse while the user has selected movie mode on the
    /// camera. This toggles recording where supported; it does not set mode or
    /// distinguish started/stopped. Never retry an uncertain toggle automatically.
    pub async fn toggle_movie_in_camera_movie_mode(
        &mut self,
        shutter_hold: Duration,
    ) -> Result<(), RemoteError> {
        self.pulse(PulseTiming {
            focus_hold: None,
            shutter_hold,
        })
        .await
    }
}
