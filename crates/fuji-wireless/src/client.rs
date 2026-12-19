//! Camera Remote and XApp modes on a single Wi-Fi connection.
use crate::{
    Connection, Error, Result,
    gallery::{self, NegotiatedGallery, Profile},
    remote_session::{Connector, Entry, Shooting, Streams, bounded},
};
use fujimod_ptp::StreamTransport;
use futures_lite::io::{AsyncRead, AsyncWrite};
use std::{
    future::{Future, pending},
    time::Duration,
};

/// Match the camera or Bluetooth launch. Receive leaves the initial camera
/// offer untouched, Browse negotiates the gallery and Remote enters directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Receive,
    Browse,
    Remote,
    Geotag,
}

#[derive(Clone, Copy, Debug)]
pub struct Access {
    pub polls: usize,
    pub interval: Duration,
}

/// Failed phases in shutdown order.
#[derive(Debug)]
pub enum CloseError {
    Capture(Error),
    Command(Error),
}

/// Borrow commands and streams together for independent scheduling.
pub struct Remote<'a, S> {
    pub shooting: &'a mut Shooting<StreamTransport<S>>,
    pub streams: &'a mut Streams<S>,
}

enum Mode<S> {
    Starting,
    Connected,
    Gallery(NegotiatedGallery),
    Remote(Streams<S>),
    Closed,
}

/// Owns a Camera Remote introduction through shutdown, including partially
/// started capture. Call close on every exit, including a canceled mode change.
#[must_use = "call close to stop capture and close the camera session"]
pub struct CameraSession<S> {
    purpose: Purpose,
    command: Option<Connection<S>>,
    shooting: Option<Shooting<StreamTransport<S>>>,
    mode: Mode<S>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> CameraSession<S> {
    /// Adopt the command session returned by connect_camera_remote before
    /// polling events. Command, event and video sockets must use the same peer.
    pub fn new(command: Connection<S>, purpose: Purpose) -> Self {
        Self {
            purpose,
            command: Some(command),
            shooting: None,
            mode: Mode::Connected,
        }
    }

    /// For camera-offered transfers use the returned command channel with
    /// `gallery::receive_selected`. Do not consume its initial events in advance.
    pub fn import(&mut self) -> Option<&mut Connection<S>> {
        if self.purpose == Purpose::Receive && matches!(self.mode, Mode::Connected) {
            self.command.as_mut()
        } else {
            None
        }
    }

    /// Experimental legacy Wi-Fi transfer. Use a fresh command connection.
    /// Recheck consent and freshness after camera access, before disclosing the fix.
    /// Always close the session, including on timeout or cancellation.
    pub async fn send_location(
        &mut self,
        access: Access,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
        location: impl FnOnce() -> Option<crate::geotag::LegacyLocation>,
    ) -> Result<()> {
        if self.purpose != Purpose::Geotag || !matches!(self.mode, Mode::Connected) {
            return Err(Error::Protocol("expected a fresh geotag session".into()));
        }
        self.mode = Mode::Starting;
        let session = self.command.as_mut().expect("connected session");
        bounded(
            timeout,
            canceled,
            crate::geotag::send(session, access, location),
        )
        .await
    }

    pub async fn open_gallery(
        &mut self,
        access: Access,
        max_objects: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        if self.purpose != Purpose::Browse
            || !matches!(self.mode, Mode::Connected)
            || access.polls == 0
            || max_objects == 0
        {
            return Err(Error::Protocol(
                "gallery needs viewing mode and nonzero limits".into(),
            ));
        }
        self.mode = Mode::Starting;
        let session = self.command.as_mut().expect("connected session");
        let gallery = bounded(
            timeout,
            canceled,
            gallery::open_detected(session, max_objects, access.polls, access.interval),
        )
        .await?;
        self.mode = Mode::Gallery(gallery);
        Ok(())
    }

    pub fn gallery(&mut self) -> Option<(&mut Connection<S>, &mut NegotiatedGallery)> {
        match &mut self.mode {
            Mode::Gallery(view) => Some((self.command.as_mut()?, view)),
            _ => None,
        }
    }

    /// A direct launch negotiates camera access. Legacy gallery transitions
    /// require an already-open remote-capable gallery on this same link.
    pub async fn start_remote(
        &mut self,
        connector: &mut impl Connector<Stream = S>,
        entry: Entry,
        access: Access,
        max_frame: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        let direct = match (&self.mode, self.purpose, entry) {
            (Mode::Connected, Purpose::Remote, Entry::LegacyDirect | Entry::XApp) => true,
            (Mode::Gallery(view), Purpose::Browse, Entry::LegacyGallery)
                if view.negotiation.profile() == Profile::LegacyRemote =>
            {
                false
            }
            _ => {
                return Err(Error::Protocol(
                    "remote entry does not match Wi-Fi launch".into(),
                ));
            }
        };
        if max_frame == 0 || (direct && access.polls == 0) {
            return Err(Error::Protocol("remote requires nonzero limits".into()));
        }
        self.mode = Mode::Starting;
        bounded(timeout, canceled, async {
            if direct {
                let session = self.command.as_mut().expect("connected session");
                let n = gallery::negotiate(session, access.polls, access.interval).await?;
                if matches!(n.camera_state, 1 | 3)
                    || !matches!(
                        (entry, n.profile()),
                        (Entry::LegacyDirect, Profile::LegacyRemote) | (Entry::XApp, Profile::XApp)
                    )
                {
                    return Err(Error::Protocol(
                        "camera did not grant requested remote profile".into(),
                    ));
                }
            }
            let session = self.command.take().expect("connected session");
            let owner = self.shooting.insert(Shooting::new(session, entry));
            let streams = owner
                .start(connector, max_frame, timeout, pending())
                .await?;
            self.mode = Mode::Remote(streams);
            Ok(())
        })
        .await
    }

    pub fn remote(&mut self) -> Option<Remote<'_, S>> {
        match &mut self.mode {
            Mode::Remote(streams) => Some(Remote {
                shooting: self.shooting.as_mut()?,
                streams,
            }),
            _ => None,
        }
    }

    /// Stop capture before closing the PTP command session. Both steps have
    /// their own deadline. No implicit retry or asynchronous I/O in Drop.
    pub async fn close(&mut self, per_step: Duration) -> std::result::Result<(), Vec<CloseError>> {
        let mut errors = Vec::new();
        if let Some(owner) = &mut self.shooting
            && let Err(e) = owner.stop(per_step, pending()).await
        {
            errors.push(CloseError::Capture(e));
        }
        self.mode = Mode::Closed;
        if let Some(owner) = self.shooting.take() {
            self.command = Some(owner.into_session());
        }
        if let Some(session) = self.command.take()
            && let Err(e) = bounded(per_step, pending(), async {
                session.close().await?;
                Ok(())
            })
            .await
        {
            errors.push(CloseError::Command(e));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}
