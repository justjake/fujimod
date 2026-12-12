//! One-shot shutter actions over caller-selected, already-owned camera links.
use super::{bluetooth, fuji, ptp, wireless};
use std::{
    fmt,
    future::{Future, pending},
    pin::Pin,
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Bluetooth,
    LegacyWifi,
    Tether,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Attempted,
    Acknowledged,
    Failed,
}
/// Acknowledged trigger only: no saved object, exposure count, or durable file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Triggered {
    pub source: Source,
}

pub enum Cause {
    Invalid(&'static str),
    AlreadyAttempted,
    Bluetooth(bluetooth::remote::RemoteError),
    Wifi(wireless::Error),
    Ptp(ptp::Error),
}
/// Concrete errors remain available explicitly; formatting omits adapter text.
pub struct Failure {
    pub source: Source,
    pub cause: Cause,
    /// Separate tether button-release error. BLE cleanup stays in RemoteError.
    pub cleanup: Option<ptp::Error>,
    pub action_may_have_run: bool,
}
impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShutterFailure")
            .field("source", &self.source)
            .field("action_may_have_run", &self.action_may_have_run)
            .field("cleanup_failed", &self.cleanup.is_some())
            .finish_non_exhaustive()
    }
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("shutter action failed")
    }
}
impl std::error::Error for Failure {}
fn invalid(source: Source, message: &'static str) -> Failure {
    Failure {
        source,
        cause: Cause::Invalid(message),
        cleanup: None,
        action_may_have_run: false,
    }
}
/// One invocation, one chosen transport. Keep this owner after failure or future
/// cancellation to observe Attempted/Failed. Re-polling fire never retries.
/// The generic future preserves Send when its concrete transport permits it.
pub struct Action<F> {
    operation: Option<Pin<Box<F>>>,
    source: Source,
    state: State,
}
impl<F> fmt::Debug for Action<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShutterAction")
            .field("source", &self.source)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}
impl<F: Future<Output = Result<Triggered, Failure>>> Action<F> {
    fn new(source: Source, operation: F) -> Self {
        Self {
            operation: Some(Box::pin(operation)),
            source,
            state: State::Ready,
        }
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub async fn fire(&mut self) -> Result<Triggered, Failure> {
        let Some(operation) = self.operation.take() else {
            return Err(Failure {
                source: self.source,
                cause: Cause::AlreadyAttempted,
                cleanup: None,
                action_may_have_run: true,
            });
        };
        self.state = State::Attempted;
        let result = operation.await;
        self.state = if result.is_ok() {
            State::Acknowledged
        } else {
            State::Failed
        };
        result
    }
}

/// Borrow registered BLE button ownership. Pulse performs release on completion
/// and attempts it on errors. After dropping fire, explicitly recover through
/// RemoteButtons::release before returning its registration or disconnecting.
pub fn bluetooth<G: bluetooth::GattClient>(
    remote: &mut bluetooth::remote::RemoteButtons<G>,
    timing: bluetooth::remote::PulseTiming,
) -> Result<Action<impl Future<Output = Result<Triggered, Failure>> + '_>, Failure> {
    if remote.saved().is_none() || remote.state() != bluetooth::remote::ButtonState::Idle {
        return Err(invalid(
            Source::Bluetooth,
            "registered idle Bluetooth owner required",
        ));
    }
    Ok(Action::new(Source::Bluetooth, async move {
        remote.pulse(timing).await.map_err(|error| Failure {
            source: Source::Bluetooth,
            action_may_have_run: error.action_may_have_run,
            cause: Cause::Bluetooth(error),
            cleanup: None,
        })?;
        Ok(Triggered {
            source: Source::Bluetooth,
        })
    }))
}

/// Use the existing started legacy remote owner. XApp is rejected by Shooting;
/// no alternate opcode, fallback or retry is attempted. photo_pending stays set:
/// retain the owner/events to complete delivery or stop/disconnect explicitly.
pub fn legacy_wifi<T: ptp::Transport>(
    shooting: &mut wireless::remote_session::Shooting<T>,
    timeout: Duration,
) -> Result<Action<impl Future<Output = Result<Triggered, Failure>> + '_>, Failure> {
    if timeout.is_zero() || shooting.capture_pending() || shooting.is_recording() {
        return Err(invalid(
            Source::LegacyWifi,
            "idle remote owner and nonzero timeout required",
        ));
    }
    Ok(Action::new(Source::LegacyWifi, async move {
        let result = shooting.shutter(timeout, pending()).await;
        let may = shooting.capture_pending();
        result.map_err(|error| Failure {
            source: Source::LegacyWifi,
            cause: Cause::Wifi(error),
            cleanup: None,
            action_may_have_run: may,
        })?;
        Ok(Triggered {
            source: Source::LegacyWifi,
        })
    }))
}

/// One shot on an existing USB or wireless tether, with explicit button release.
/// Does not release host priority, stop caller-owned live view, read a pending
/// image or delete one. Caller continues pending/save and eventually release.
pub fn tether<'a, T: ptp::Transport>(
    tether: &'a mut fuji::tether::Tether<'_, T>,
) -> Result<Action<impl Future<Output = Result<Triggered, Failure>> + 'a>, Failure> {
    if tether.has_held_button() {
        return Err(invalid(
            Source::Tether,
            "release existing tether buttons first",
        ));
    }
    Ok(Action::new(Source::Tether, async move {
        let result = tether.shoot().await;
        let cleanup = tether.let_go().await.err();
        match (result, cleanup) {
            (Ok(()), None) => Ok(Triggered {
                source: Source::Tether,
            }),
            (Err(error), cleanup) => Err(Failure {
                source: Source::Tether,
                cause: Cause::Ptp(error),
                cleanup,
                action_may_have_run: true,
            }),
            (Ok(()), Some(error)) => Err(Failure {
                source: Source::Tether,
                cause: Cause::Ptp(error),
                cleanup: None,
                action_may_have_run: true,
            }),
        }
    }))
}
