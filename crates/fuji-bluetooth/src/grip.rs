//! TG-BT1 accessory role: the host is a GATT peripheral, the camera is central.
//! See GRIP.md for the service contract, provenance and adapter obligations.
use crate::{Error, Uuid};
use async_trait::async_trait;
use std::time::Duration;

pub const SERVICE: Uuid = Uuid::from_u128(0xc6470001_b82b_4dfb_b0e4_964a62b0e1d6);
pub const STATE: Uuid = Uuid::from_u128(0xc6470002_b82b_4dfb_b0e4_964a62b0e1d6);
pub const CONTROL: Uuid = Uuid::from_u128(0xc6470003_b82b_4dfb_b0e4_964a62b0e1d6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    TeleSlow,
    TeleFast,
    WideSlow,
    WideFast,
}
/// One button action at a time; no speculative combined-button encodings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buttons {
    Released,
    Focus,
    Shutter,
    Movie,
    Zoom(Zoom),
}
impl Buttons {
    pub const fn packet(self) -> [u8; 3] {
        [
            0,
            0,
            match self {
                Self::Released => 0,
                Self::Focus => 0x10,
                Self::Shutter => 0x30,
                Self::Movie => 0x40,
                Self::Zoom(Zoom::TeleFast) => 1,
                Self::Zoom(Zoom::TeleSlow) => 3,
                Self::Zoom(Zoom::WideFast) => 4,
                Self::Zoom(Zoom::WideSlow) => 12,
            },
        ]
    }
}
/// Platform-owned, single-peer GATT server. Every call must have a finite native
/// deadline. First replace STATE's readable value, then notify that peer. An
/// error/canceled future may have delivered the notification. Never replay it.
#[async_trait]
pub trait Peripheral: Send {
    async fn notify_state(&mut self, value: [u8; 3]) -> Result<(), Error>;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonState {
    Released,
    Held(Buttons),
    ReleaseRequired,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handshake {
    Waiting,
    Started,
    Ready,
}
/// Failure of an attempted action; release is attempted once before returning.
/// Even if cleanup succeeds, the requested action may already have occurred.
pub struct ActionError {
    /// False for preflight rejection; true once notification may have started.
    pub action_may_have_run: bool,
    pub operation: Error,
    pub cleanup: Option<Error>,
}
impl std::fmt::Debug for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionError")
            .field("action_may_have_run", &self.action_may_have_run)
            .field("operation", &"failed")
            .field("cleanup_failed", &self.cleanup.is_some())
            .finish()
    }
}
impl std::fmt::Display for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.action_may_have_run {
            "grip action failed; delivery may have occurred"
        } else {
            "grip action rejected before notification"
        })
    }
}
impl std::error::Error for ActionError {}

/// Owns state for exactly one connected peer. Not Clone: pending or canceled
/// sends must retain their release obligation. No background tasks or clocks.
pub struct Session<P> {
    peripheral: P,
    connected: bool,
    subscribed: bool,
    handshake: Handshake,
    buttons: ButtonState,
    elapsed: Duration,
    maximum_hold: Duration,
}
impl<P> std::fmt::Debug for Session<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GripSession")
            .field("connected", &self.connected)
            .field("subscribed", &self.subscribed)
            .field("handshake", &self.handshake)
            .field("buttons", &self.buttons)
            .finish_non_exhaustive()
    }
}
impl<P: Peripheral> Session<P> {
    pub fn new(peripheral: P, maximum_hold: Duration) -> Result<Self, Error> {
        if maximum_hold.is_zero() {
            return Err(Error::Invalid("zero grip hold limit"));
        }
        Ok(Self {
            peripheral,
            connected: false,
            subscribed: false,
            handshake: Handshake::Waiting,
            buttons: ButtonState::ReleaseRequired,
            elapsed: Duration::ZERO,
            maximum_hold,
        })
    }
    /// Call only after admitting one authorized camera peer. Bond matching and
    /// explicit first-pairing authorization belong to the platform adapter.
    pub fn connected(&mut self) -> Result<(), Error> {
        if self.connected {
            return Err(Error::Busy);
        }
        self.connected = true;
        self.subscribed = false;
        self.handshake = Handshake::Waiting;
        self.buttons = ButtonState::ReleaseRequired;
        self.elapsed = Duration::ZERO;
        Ok(())
    }
    /// Invalidate queued callbacks/notifications for this link in the adapter,
    /// reset the readable STATE value to zero, then accept another connection.
    /// Disconnect does not establish that the camera observed release.
    pub fn disconnected(&mut self) {
        self.connected = false;
        self.subscribed = false;
        self.handshake = Handshake::Waiting;
        self.buttons = ButtonState::ReleaseRequired;
    }
    pub fn subscription(&mut self, enabled: bool) -> Result<(), Error> {
        if !self.connected {
            return Err(Error::Invalid("no grip peer"));
        }
        self.subscribed = enabled;
        if !enabled {
            self.buttons = ButtonState::ReleaseRequired;
        }
        Ok(())
    }
    /// Bounded interpretation of camera CONTROL writes. Only first-byte 1 and
    /// 2 have evidenced meaning. Trailing bytes are opaque, never echoed. The
    /// 20-byte bound is our conservative adapter limit, not a protocol length.
    pub fn control(&mut self, value: &[u8]) -> Result<Handshake, Error> {
        if !self.connected {
            return Err(Error::Invalid("no grip peer"));
        }
        if value.is_empty() || value.len() > 20 {
            return Err(Error::Malformed("grip control length"));
        }
        match value[0] {
            1 if self.handshake != Handshake::Ready => self.handshake = Handshake::Started,
            1 => {}
            2 => self.handshake = Handshake::Ready,
            _ => return Err(Error::Unsupported),
        }
        Ok(self.handshake)
    }
    pub fn handshake(&self) -> Handshake {
        self.handshake
    }
    pub fn buttons(&self) -> ButtonState {
        self.buttons
    }
    fn can_notify(&self) -> Result<(), Error> {
        if !self.connected || !self.subscribed {
            return Err(Error::Invalid("grip peer not subscribed"));
        }
        Ok(())
    }
    /// May also be used during handshake. Required once after each connection
    /// or subscription loss, and after cancellation. Failed release stays owed.
    pub async fn release(&mut self) -> Result<(), Error> {
        self.buttons = ButtonState::ReleaseRequired;
        self.can_notify()?;
        self.peripheral
            .notify_state(Buttons::Released.packet())
            .await?;
        self.buttons = ButtonState::Released;
        self.elapsed = Duration::ZERO;
        Ok(())
    }
    /// Set held state. Identical state is not retransmitted and does not renew
    /// the hold budget. A changed state requires release first, except focus →
    /// shutter. Movie is a button pulse; it does not expose recording status.
    pub async fn press(&mut self, buttons: Buttons) -> Result<(), ActionError> {
        let preflight = self.can_notify().and_then(|()| {
            if self.handshake != Handshake::Ready || self.buttons == ButtonState::ReleaseRequired {
                return Err(Error::Invalid("grip handshake or release pending"));
            }
            if buttons == Buttons::Released {
                return Err(Error::Invalid("use release for zero state"));
            }
            match self.buttons {
                ButtonState::Released => Ok(()),
                ButtonState::Held(previous)
                    if previous == buttons
                        || (previous == Buttons::Focus && buttons == Buttons::Shutter) =>
                {
                    Ok(())
                }
                _ => Err(Error::Busy),
            }
        });
        preflight.map_err(|operation| ActionError {
            action_may_have_run: false,
            operation,
            cleanup: None,
        })?;
        if self.buttons == ButtonState::Held(buttons) {
            return Ok(());
        }
        let already_held = matches!(self.buttons, ButtonState::Held(_));
        self.buttons = ButtonState::ReleaseRequired;
        if let Err(operation) = self.peripheral.notify_state(buttons.packet()).await {
            let cleanup = self.release().await.err();
            return Err(ActionError {
                action_may_have_run: true,
                operation,
                cleanup,
            });
        }
        self.buttons = ButtonState::Held(buttons);
        if !already_held {
            self.elapsed = Duration::ZERO;
        }
        Ok(())
    }
    /// Caller invokes on a reliable timer even when input stops. At the bound,
    /// release once; after failure/cancellation subsequent calls retry release.
    /// Returns true if release was sent. A stalled caller cannot enforce a timer.
    pub async fn advance(&mut self, elapsed: Duration) -> Result<bool, Error> {
        self.elapsed = self.elapsed.saturating_add(elapsed);
        if self.buttons == ButtonState::ReleaseRequired
            || (matches!(self.buttons, ButtonState::Held(_)) && self.elapsed >= self.maximum_hold)
        {
            self.release().await?;
            return Ok(true);
        }
        Ok(false)
    }
    /// Consume only after the platform has disconnected the peer and canceled
    /// pending work. No asynchronous cleanup is possible from Drop.
    pub fn into_peripheral(self) -> Result<P, Self> {
        if self.connected {
            Err(self)
        } else {
            Ok(self.peripheral)
        }
    }
}
