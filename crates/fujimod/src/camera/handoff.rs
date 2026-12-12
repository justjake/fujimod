//! Keep Bluetooth registration, one camera network and all PTP sockets together.
//! The application supplies network selection and calls Link::close after every
//! attempt, including failure and cancellation.
use super::{
    bluetooth::{
        self, WifiCredentials, WifiFunction,
        workflow::{BlePlatform, SavedCamera, WifiHandoff},
    },
    ptp::StreamTransport,
    wireless::{
        self, Connection, Error, Result,
        gallery::{self, NegotiatedGallery, Profile},
        remote_session::{Connector, Entry, Shooting, Streams, bounded},
    },
};
use futures_lite::io::AsyncWrite;
use std::{
    future::{Future, pending},
    net::Ipv4Addr,
    time::Duration,
};

/// One camera network association. Pin every connector socket to the joined
/// network and the same camera, including event and video sockets. Keep Nagle on.
/// Return the local IPv4 address on this network. Never log credentials.
/// `leave` must release even a partially completed join and allow cleanup
/// after a canceled request. All platform operations need native deadlines.
#[allow(async_fn_in_trait)]
pub trait Network: Connector {
    async fn join(&mut self, credentials: &WifiCredentials) -> Result<Ipv4Addr>;
    async fn leave(&mut self) -> Result<()>;
}

#[derive(Clone, Copy, Debug)]
pub struct Access {
    pub polls: usize,
    pub interval: Duration,
}

/// Each cleanup step has its own deadline so one stalled device cannot
/// prevent teardown of the other transports.
#[derive(Debug)]
pub enum CleanupError {
    Capture(Error),
    Command(Error),
    Network(Error),
    Disconnect(bluetooth::Error),
    DisconnectTimeout,
}

/// Borrow commands and streams together for independent scheduling.
pub struct Remote<'a, S> {
    pub shooting: &'a mut Shooting<StreamTransport<S>>,
    pub streams: &'a mut Streams<S>,
}

enum Mode<S> {
    Fresh,
    Starting,
    Connected,
    Gallery(NegotiatedGallery),
    Remote(Streams<S>),
    Closed,
}

/// One launch attempt. After a failed or dropped setup future call `close`.
/// No canceled operation is replayed. Save the registration independently.
#[must_use = "call close before dropping the camera network and BLE link"]
pub struct Link<G, N: Network> {
    network: N,
    registration: SavedCamera,
    gatt: Option<G>,
    credentials: WifiCredentials,
    function: WifiFunction,
    client_name: String,
    leave_required: bool,
    camera: Option<wireless::Camera>,
    command: Option<Connection<N::Stream>>,
    shooting: Option<Shooting<StreamTransport<N::Stream>>>,
    mode: Mode<N::Stream>,
}

impl<G: bluetooth::GattClient, N: Network> Link<G, N>
where
    N::Stream: AsyncWrite,
{
    pub fn new(handoff: WifiHandoff<G>, network: N) -> Self {
        let client_name = handoff.registered.client_name().to_owned();
        let (camera, registration) = handoff.registered.into_parts();
        Self {
            network,
            registration,
            gatt: Some(camera.into_transport()),
            credentials: handoff.credentials,
            function: handoff.function,
            client_name,
            leave_required: false,
            camera: None,
            command: None,
            shooting: None,
            mode: Mode::Fresh,
        }
    }

    pub fn saved(&self) -> &SavedCamera {
        &self.registration
    }

    /// The PTP acknowledgment is metadata. Only the platform can check
    /// association with the requested network and peer.
    pub fn camera(&self) -> Option<&wireless::Camera> {
        self.camera.as_ref()
    }

    /// Associate, introduce the BLE client name and open PTP exactly once.
    pub async fn connect(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        if !matches!(self.mode, Mode::Fresh) {
            return Err(Error::Protocol("Wi-Fi handoff has already started".into()));
        }
        self.mode = Mode::Starting;
        bounded(timeout, canceled, async {
            // Refuse names that would be truncated before changing networks.
            let mut client =
                wireless::Client::camera_remote(&self.client_name, Ipv4Addr::UNSPECIFIED)?;
            self.leave_required = true;
            let address = self.network.join(&self.credentials).await?;
            client = wireless::Client::camera_remote(&client.name, address)?;
            let stream = self.network.connect(wireless::PTP_PORT).await?;
            let (session, camera) = wireless::connect_camera_remote(stream, &client).await?;
            self.command = Some(session);
            self.camera = Some(camera);
            self.mode = Mode::Connected;
            Ok(())
        })
        .await
    }

    /// For camera-offered transfers use the returned command channel with
    /// `gallery::receive_selected`. Do not consume its initial events in advance.
    pub fn import(&mut self) -> Option<&mut Connection<N::Stream>> {
        if self.function == WifiFunction::ImportImage && matches!(self.mode, Mode::Connected) {
            self.command.as_mut()
        } else {
            None
        }
    }

    pub async fn open_gallery(
        &mut self,
        access: Access,
        max_objects: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        if self.function != WifiFunction::InCameraViewing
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

    pub fn gallery(&mut self) -> Option<(&mut Connection<N::Stream>, &mut NegotiatedGallery)> {
        match &mut self.mode {
            Mode::Gallery(view) => Some((self.command.as_mut()?, view)),
            _ => None,
        }
    }

    /// A direct launch negotiates camera access. Legacy gallery transitions
    /// require an already-open remote-capable gallery on this same link.
    pub async fn start_remote(
        &mut self,
        entry: Entry,
        access: Access,
        max_frame: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        let direct = match (&self.mode, self.function, entry) {
            (Mode::Connected, WifiFunction::RemoteShooting, Entry::LegacyDirect | Entry::XApp) => {
                true
            }
            (Mode::Gallery(view), WifiFunction::InCameraViewing, Entry::LegacyGallery)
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
                .start(&mut self.network, max_frame, timeout, pending())
                .await?;
            self.mode = Mode::Remote(streams);
            Ok(())
        })
        .await
    }

    pub fn remote(&mut self) -> Option<Remote<'_, N::Stream>> {
        match &mut self.mode {
            Mode::Remote(streams) => Some(Remote {
                shooting: self.shooting.as_mut()?,
                streams,
            }),
            _ => None,
        }
    }

    /// Shut down active capture, PTP, network association and BLE in order.
    /// An in-flight PTP transaction prevents reuse, even for CloseSession.
    /// A subsequent call retries only outstanding network/BLE cleanup.
    pub async fn close<P: BlePlatform<Gatt = G>>(
        &mut self,
        platform: &mut P,
        per_step: Duration,
    ) -> std::result::Result<(), Vec<CleanupError>> {
        let mut errors = Vec::new();
        if let Some(owner) = &mut self.shooting
            && let Err(e) = owner.stop(per_step, pending()).await
        {
            errors.push(CleanupError::Capture(e));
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
            errors.push(CleanupError::Command(e));
        }
        if self.leave_required {
            match bounded(per_step, pending(), self.network.leave()).await {
                Ok(()) => self.leave_required = false,
                Err(e) => errors.push(CleanupError::Network(e)),
            }
        }
        if let Some(gatt) = &self.gatt {
            match bounded(per_step, pending(), async {
                Ok(platform.disconnect(gatt).await)
            })
            .await
            {
                Ok(Ok(())) => self.gatt = None,
                Ok(Err(e)) => errors.push(CleanupError::Disconnect(e)),
                Err(_) => errors.push(CleanupError::DisconnectTimeout),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}
