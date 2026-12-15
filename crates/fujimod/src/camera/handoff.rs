//! Keep Bluetooth registration, one camera network and all PTP sockets together.
//! The application supplies network selection. Use Link::connect_or_close to
//! clean up failed launches, or explicitly call Link::close after every attempt.
//! A dropped future always requires explicit cleanup.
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
/// after a canceled request. Restore any prior network selection owned by
/// this adapter. Retrying an interrupted leave must not undo a later network
/// choice by the user. All platform operations need native deadlines.
#[allow(async_fn_in_trait)]
pub trait Network: Connector {
    async fn join(&mut self, credentials: &WifiCredentials) -> Result<Ipv4Addr>;
    async fn leave(&mut self) -> Result<()>;
}

/// The last stage entered before a launch failed or cancellation won.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchStage {
    Preflight,
    Join,
    CommandSocket,
    CameraSession,
}

/// A rejected repeat call leaves the existing link untouched. A failed first
/// launch includes the original typed error and any independent cleanup errors.
#[derive(Debug)]
pub enum LaunchError {
    AlreadyAttempted,
    Failed {
        stage: LaunchStage,
        cause: Error,
        cleanup: Vec<CleanupError>,
    },
}

/// Each cleanup step has its own deadline so one stalled device cannot
/// prevent teardown of the other transports.
#[derive(Debug)]
pub enum CleanupError {
    /// PTP shutdown was dropped before its outcome could be confirmed.
    /// The session is gone and no stop or close command will be replayed.
    InterruptedSession,
    Capture(Error),
    Command(Error),
    /// The latest network release attempt failed. Retry with close.
    Network(Error),
    /// A dropped close could not report a network release failure. A later
    /// retry succeeded, so the network no longer needs cleanup.
    RecoveredNetwork(Error),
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
    unreported_leave_error: Option<Error>,
    camera: Option<wireless::Camera>,
    attempted: bool,
    session: Option<CameraSession<N::Stream>>,
    session_errors: Vec<CleanupError>,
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
            unreported_leave_error: None,
            camera: None,
            attempted: false,
            session: None,
            session_errors: Vec::new(),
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
        let mut stage = LaunchStage::Preflight;
        self.launch(timeout, canceled, &mut stage).await
    }

    /// Join once and release acquired resources on any returned setup error,
    /// including cancellation. Cleanup uses separate deadlines. If this future
    /// is dropped, call close explicitly. Reconnect with a fresh handoff.
    pub async fn connect_or_close<P: BlePlatform<Gatt = G>>(
        &mut self,
        platform: &mut P,
        timeout: Duration,
        per_step: Duration,
        canceled: impl Future<Output = ()>,
    ) -> std::result::Result<(), LaunchError> {
        if self.attempted {
            return Err(LaunchError::AlreadyAttempted);
        }
        let mut stage = LaunchStage::Preflight;
        if let Err(cause) = self.launch(timeout, canceled, &mut stage).await {
            let cleanup = self
                .close(platform, per_step)
                .await
                .err()
                .unwrap_or_default();
            return Err(LaunchError::Failed {
                stage,
                cause,
                cleanup,
            });
        }
        Ok(())
    }

    async fn launch(
        &mut self,
        timeout: Duration,
        canceled: impl Future<Output = ()>,
        stage: &mut LaunchStage,
    ) -> Result<()> {
        self.attempted = true;
        bounded(timeout, canceled, async {
            // Refuse names that would be truncated before changing networks.
            let mut client =
                wireless::Client::camera_remote(&self.client_name, Ipv4Addr::UNSPECIFIED)?;
            *stage = LaunchStage::Join;
            self.leave_required = true;
            let address = self.network.join(&self.credentials).await?;
            client = wireless::Client::camera_remote(&client.name, address)?;
            *stage = LaunchStage::CommandSocket;
            let stream = self.network.connect(wireless::PTP_PORT).await?;
            *stage = LaunchStage::CameraSession;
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
    /// If dropped during Bluetooth disconnect, the latest network release
    /// error is reported once, even when the next release succeeds.
    pub async fn close<P: BlePlatform<Gatt = G>>(
        &mut self,
        platform: &mut P,
        per_step: Duration,
    ) -> std::result::Result<(), Vec<CleanupError>> {
        self.attempted = true;
        // Consume the command owner before the first await. An interrupted
        // shutdown cannot be resumed safely. Retain its outcome across dropped
        // network or Bluetooth cleanup until a caller can receive the report.
        if let Some(mut session) = self.session.take() {
            self.session_errors.push(CleanupError::InterruptedSession);
            let result = session.close(per_step).await;
            self.session_errors.clear();
            if let Err(failed) = result {
                self.session_errors
                    .extend(failed.into_iter().map(|e| match e {
                        CloseError::Capture(e) => CleanupError::Capture(e),
                        CloseError::Command(e) => CleanupError::Command(e),
                    }));
            }
        }
        if self.leave_required {
            match bounded(per_step, pending(), self.network.leave()).await {
                Ok(()) => self.leave_required = false,
                // A canceled BLE wait must not discard the network outcome.
                // Retain only the latest failure across repeated interruptions.
                Err(e) => self.unreported_leave_error = Some(e),
            }
        }
        let mut disconnect_error = None;
        if let Some(gatt) = &self.gatt {
            match bounded(per_step, pending(), async {
                Ok(platform.disconnect(gatt).await)
            })
            .await
            {
                Ok(Ok(())) => self.gatt = None,
                Ok(Err(e)) => disconnect_error = Some(CleanupError::Disconnect(e)),
                Err(_) => disconnect_error = Some(CleanupError::DisconnectTimeout),
            }
        }
        let mut errors = std::mem::take(&mut self.session_errors);
        if let Some(error) = self.unreported_leave_error.take() {
            errors.push(if self.leave_required {
                CleanupError::Network(error)
            } else {
                CleanupError::RecoveredNetwork(error)
            });
        }
        errors.extend(disconnect_error);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}
