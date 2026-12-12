//! Keep Bluetooth registration, one camera network and all PTP sockets together.
//! The application supplies network selection and calls Link::close after every
//! attempt, including failure and cancellation.
use super::{
    bluetooth::{
        self, WifiCredentials, WifiFunction,
        workflow::{BlePlatform, SavedCamera, WifiHandoff},
    },
    wireless::{
        self, Connection, Error, Result,
        client::{Access, CameraSession, CloseError, Purpose, Remote},
        gallery::NegotiatedGallery,
        remote_session::{Connector, Entry, bounded},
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
    attempted: bool,
    session: Option<CameraSession<N::Stream>>,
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
            attempted: false,
            session: None,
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
        if self.attempted {
            return Err(Error::Protocol("Wi-Fi handoff has already started".into()));
        }
        self.attempted = true;
        bounded(timeout, canceled, async {
            // Refuse names that would be truncated before changing networks.
            let mut client =
                wireless::Client::camera_remote(&self.client_name, Ipv4Addr::UNSPECIFIED)?;
            self.leave_required = true;
            let address = self.network.join(&self.credentials).await?;
            client = wireless::Client::camera_remote(&client.name, address)?;
            let stream = self.network.connect(wireless::PTP_PORT).await?;
            let (session, camera) = wireless::connect_camera_remote(stream, &client).await?;
            let purpose = match self.function {
                WifiFunction::ImportImage => Purpose::Receive,
                WifiFunction::InCameraViewing => Purpose::Browse,
                WifiFunction::RemoteShooting => Purpose::Remote,
            };
            self.session = Some(CameraSession::new(session, purpose));
            self.camera = Some(camera);
            Ok(())
        })
        .await
    }

    /// For camera-offered transfers use the returned command channel with
    /// `gallery::receive_selected`. Do not consume its initial events in advance.
    pub fn import(&mut self) -> Option<&mut Connection<N::Stream>> {
        self.session.as_mut()?.import()
    }

    pub async fn open_gallery(
        &mut self,
        access: Access,
        max_objects: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.session
            .as_mut()
            .ok_or_else(|| Error::Protocol("camera is not connected".into()))?
            .open_gallery(access, max_objects, timeout, canceled)
            .await
    }

    pub fn gallery(&mut self) -> Option<(&mut Connection<N::Stream>, &mut NegotiatedGallery)> {
        self.session.as_mut()?.gallery()
    }

    /// Browse the open gallery using this connection's camera name for receipts.
    pub fn photos(
        &mut self,
        limits: super::photos::CatalogLimits,
    ) -> Result<super::photos::Library<'_, super::ptp::StreamTransport<N::Stream>>> {
        let (Some(session), Some(camera)) = (&mut self.session, &self.camera) else {
            return Err(Error::Protocol("camera is not connected".into()));
        };
        super::photos::Library::connected(session, camera, limits)
    }

    pub async fn start_remote(
        &mut self,
        entry: Entry,
        access: Access,
        max_frame: usize,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
    ) -> Result<()> {
        self.session
            .as_mut()
            .ok_or_else(|| Error::Protocol("camera is not connected".into()))?
            .start_remote(
                &mut self.network,
                entry,
                access,
                max_frame,
                timeout,
                canceled,
            )
            .await
    }

    pub fn remote(&mut self) -> Option<Remote<'_, N::Stream>> {
        self.session.as_mut()?.remote()
    }

    /// Shut down active capture, PTP, network association and BLE in order.
    /// An in-flight PTP transaction prevents reuse, even for CloseSession.
    /// A subsequent call retries only outstanding network/BLE cleanup.
    pub async fn close<P: BlePlatform<Gatt = G>>(
        &mut self,
        platform: &mut P,
        per_step: Duration,
    ) -> std::result::Result<(), Vec<CleanupError>> {
        self.attempted = true;
        let mut errors = Vec::new();
        if let Some(session) = &mut self.session
            && let Err(failed) = session.close(per_step).await
        {
            errors.extend(failed.into_iter().map(|e| match e {
                CloseError::Capture(e) => CleanupError::Capture(e),
                CloseError::Command(e) => CleanupError::Command(e),
            }));
        }
        self.session = None;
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
