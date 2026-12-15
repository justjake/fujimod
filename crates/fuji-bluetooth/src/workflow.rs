//! Discovery/connection orchestration over caller-owned platform adapters.
use crate::{
    AdvertKind, Advertisement, Camera, Error, GattClient, Options, Registration, WifiCredentials,
    WifiFunction, WifiRequest,
};
use async_trait::async_trait;
use std::{fmt, time::Duration};

/// Saved identifiers are exact bytes; neither display-name prefixes nor RSSI select a body.
#[derive(Clone, PartialEq, Eq)]
pub enum SavedCamera {
    Basic { local_name: Vec<u8>, token: [u8; 4] },
    Secure { tag: Vec<u8>, bond: Vec<u8> },
}
#[derive(Clone)]
pub enum ConnectRequest {
    RegisterBasic { local_name: Vec<u8> },
    RegisterSecure { tag: Vec<u8> },
    Reconnect(SavedCamera),
}
pub struct Candidate<P> {
    pub peer: P,
    pub local_name: Vec<u8>,
    pub advertisement: Advertisement,
}
/// A temporary failure means no link survives. Only this explicit result is retried.
pub enum Connection<G> {
    Connected(G),
    Rediscover,
}
#[async_trait]
pub trait BlePlatform: Send {
    type Peer: Send + Sync;
    type Gatt: GattClient;
    /// One bounded scan observation. None ends this workflow with NotFound.
    /// Return complete advertised names/identity bytes, not synthesized display labels.
    async fn next_candidate(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<Candidate<Self::Peer>>, Error>;
    /// Continue observing until the caller selects a candidate or ends its
    /// observation budget. A native scanner can keep one scan open across
    /// rejected observations instead of replaying the same cached device.
    async fn scan_until(
        &mut self,
        timeout: Duration,
        select: &mut (dyn for<'a> FnMut(&'a Candidate<Self::Peer>) -> bool + Send),
    ) -> Result<Option<Candidate<Self::Peer>>, Error> {
        while let Some(candidate) = self.next_candidate(timeout).await? {
            if select(&candidate) {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }
    /// With a saved bond, configure GattClient::secure to reuse that exact bond
    /// and refuse replacement/new pairing. Without one, secure registration may
    /// create a bond. Errors and Rediscover must release any partial connection.
    async fn connect(
        &mut self,
        peer: &Self::Peer,
        saved_bond: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Connection<Self::Gatt>, Error>;
    /// After secure registration, return the actual platform bond identity.
    async fn bond(&mut self, gatt: &Self::Gatt) -> Result<Vec<u8>, Error>;
    async fn disconnect(&mut self, gatt: &Self::Gatt) -> Result<(), Error>;
}
#[derive(Debug, Clone, Copy)]
pub struct WorkflowLimits {
    pub observations: usize,
    pub connection_attempts: usize,
    pub scan_timeout: Duration,
    pub connect_timeout: Duration,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Validate,
    Scan,
    Connect,
    Register,
    Bond,
    WakeWifi,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowReason {
    InvalidInput,
    NotFound,
    Exhausted,
    BondMismatch,
    Protocol,
}
/// Raw adapter errors remain accessible explicitly, but Debug/Display do not
/// print them: OS messages can contain addresses, tokens or Wi-Fi credentials.
pub struct WorkflowError {
    pub phase: Phase,
    pub reason: WorkflowReason,
    pub cause: Option<Error>,
    pub cleanup_error: Option<Error>,
    /// A completed registration survives a later Wi-Fi launch failure.
    /// Persist it before attempting a fresh reconnect.
    pub saved: Option<Box<SavedCamera>>,
}
impl fmt::Debug for WorkflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowError")
            .field("phase", &self.phase)
            .field("reason", &self.reason)
            .field("has_cause", &self.cause.is_some())
            .field("cleanup_failed", &self.cleanup_error.is_some())
            .finish()
    }
}
impl fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BLE workflow {:?}: {:?}", self.phase, self.reason)
    }
}
impl std::error::Error for WorkflowError {}
impl WorkflowError {
    fn new(phase: Phase, reason: WorkflowReason) -> Self {
        Self {
            phase,
            reason,
            cause: None,
            cleanup_error: None,
            saved: None,
        }
    }
    fn protocol(phase: Phase, cause: Error) -> Self {
        let mut error = Self::new(phase, WorkflowReason::Protocol);
        match (phase, cause) {
            (Phase::Scan | Phase::Connect, Error::OperationAndCleanup { operation, cleanup }) => {
                error.cause = Some(*operation);
                error.cleanup_error = Some(*cleanup);
            }
            (_, cause) => error.cause = Some(cause),
        }
        error
    }
}
pub struct Registered<G> {
    pub(crate) camera: Camera<G>,
    pub(crate) saved: SavedCamera,
    pub(crate) client_name: String,
}
impl<G> Registered<G> {
    /// The immutable identity originally registered on this link.
    pub fn saved(&self) -> &SavedCamera {
        &self.saved
    }
    /// Name written to the camera during BLE registration.
    pub fn client_name(&self) -> &str {
        &self.client_name
    }
    /// Consume the binding when returning to low-level camera operations.
    pub fn into_parts(self) -> (Camera<G>, SavedCamera) {
        (self.camera, self.saved)
    }
}
/// AP readiness and fresh credentials; caller owns network selection/socket setup.
/// The registered BLE link remains open, so callers can retain it as their platform requires.
pub struct WifiHandoff<G> {
    pub registered: Registered<G>,
    pub credentials: WifiCredentials,
    pub function: WifiFunction,
}
macro_rules! redacted_debug {
    ($name:ident) => {
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), " { <redacted> }"))
            }
        }
    };
}
redacted_debug!(SavedCamera);
redacted_debug!(ConnectRequest);
impl<P> fmt::Debug for Candidate<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Candidate")
            .field("kind", &self.advertisement.kind)
            .finish_non_exhaustive()
    }
}
impl<G> fmt::Debug for Registered<G> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Registered { <redacted> }")
    }
}
impl<G> fmt::Debug for WifiHandoff<G> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WifiHandoff { <redacted> }")
    }
}
impl ConnectRequest {
    fn valid(&self) -> bool {
        match self {
            Self::RegisterBasic { local_name }
            | Self::Reconnect(SavedCamera::Basic { local_name, .. }) => !local_name.is_empty(),
            Self::RegisterSecure { tag } => !tag.is_empty(),
            Self::Reconnect(SavedCamera::Secure { tag, bond }) => {
                !tag.is_empty() && !bond.is_empty()
            }
        }
    }
    /// Pure selection predicate, reusable by a native scanner. Advertisements
    /// locate a body; they do not constitute cryptographic authentication.
    pub fn matches<P>(&self, candidate: &Candidate<P>) -> bool {
        if !self.valid() {
            return false;
        }
        let a = &candidate.advertisement;
        match self {
            Self::RegisterBasic { local_name } => {
                candidate.local_name == *local_name
                    && a.kind == AdvertKind::BasicPairing
                    && a.token.is_some()
            }
            Self::RegisterSecure { tag } => {
                a.kind == AdvertKind::SecurePairing && a.matches_saved_identity(tag)
            }
            Self::Reconnect(SavedCamera::Basic { local_name, token }) => {
                candidate.local_name == *local_name
                    && matches!(
                        a.kind,
                        AdvertKind::Basic | AdvertKind::BasicPairing | AdvertKind::BasicStandby
                    )
                    && a.token.is_none_or(|advertised| advertised == *token)
            }
            Self::Reconnect(SavedCamera::Secure { tag, .. }) => {
                a.kind == AdvertKind::Reconnect && a.matches_saved_identity(tag)
            }
        }
    }
}
/// Select, connect and register once. Only pre-registration Rediscover outcomes
/// retry. No registration write or Wi-Fi launch is replayed after an uncertain error.
/// Adapter timeouts bound each operation; counts also bound immediate/noisy events.
/// Cancellation requires the adapter's GATT handle to release its link on drop.
pub async fn connect_registered<P: BlePlatform>(
    platform: &mut P,
    request: &ConnectRequest,
    client_name: &str,
    options: Options,
    limits: WorkflowLimits,
) -> Result<Registered<P::Gatt>, WorkflowError> {
    if !request.valid()
        || client_name.is_empty()
        || client_name.len() > 29
        || client_name.contains('\0')
        || limits.observations == 0
        || limits.connection_attempts == 0
        || limits.scan_timeout.is_zero()
        || limits.connect_timeout.is_zero()
        || options.timeout.is_zero()
    {
        return Err(WorkflowError::new(
            Phase::Validate,
            WorkflowReason::InvalidInput,
        ));
    }
    let mut attempts = 0;
    let mut remaining = limits.observations;
    while remaining > 0 {
        let previous = remaining;
        let candidate = platform
            .scan_until(limits.scan_timeout, &mut |candidate| {
                remaining = remaining.saturating_sub(1);
                remaining == 0 || request.matches(candidate)
            })
            .await
            .map_err(|e| WorkflowError::protocol(Phase::Scan, e))?
            .ok_or_else(|| WorkflowError::new(Phase::Scan, WorkflowReason::NotFound))?;
        if remaining == previous || !request.matches(&candidate) {
            return Err(WorkflowError::new(Phase::Scan, WorkflowReason::Exhausted));
        }
        let bond = match request {
            ConnectRequest::Reconnect(SavedCamera::Secure { bond, .. }) => Some(bond.as_slice()),
            _ => None,
        };
        attempts += 1;
        let gatt = match platform
            .connect(&candidate.peer, bond, limits.connect_timeout)
            .await
            .map_err(|e| WorkflowError::protocol(Phase::Connect, e))?
        {
            Connection::Connected(gatt) => gatt,
            Connection::Rediscover => {
                if attempts >= limits.connection_attempts {
                    return Err(WorkflowError::new(
                        Phase::Connect,
                        WorkflowReason::Exhausted,
                    ));
                }
                continue;
            }
        };
        let registration = match request {
            ConnectRequest::RegisterBasic { .. } => {
                Registration::Basic(candidate.advertisement.token.expect("matched basic token"))
            }
            ConnectRequest::Reconnect(SavedCamera::Basic { token, .. }) => {
                Registration::Basic(*token)
            }
            _ => Registration::Secure,
        };
        let mut camera = Camera::new(gatt, options);
        let saved = match registration {
            Registration::Basic(token) => SavedCamera::Basic {
                local_name: candidate.local_name,
                token,
            },
            Registration::Secure => {
                if let Err(e) = camera.gatt.secure().await {
                    return Err(cleanup(
                        platform,
                        &camera,
                        WorkflowError::protocol(Phase::Bond, e),
                    )
                    .await);
                }
                let actual = match platform.bond(&camera.gatt).await {
                    Ok(bond) => bond,
                    Err(e) => {
                        return Err(cleanup(
                            platform,
                            &camera,
                            WorkflowError::protocol(Phase::Bond, e),
                        )
                        .await);
                    }
                };
                if actual.is_empty() || bond.is_some_and(|expected| expected != actual) {
                    return Err(cleanup(
                        platform,
                        &camera,
                        WorkflowError::new(Phase::Bond, WorkflowReason::BondMismatch),
                    )
                    .await);
                }
                SavedCamera::Secure {
                    tag: candidate.advertisement.tag,
                    bond: actual,
                }
            }
        };
        if let Err(e) = camera
            .register_after_security(registration, client_name)
            .await
        {
            return Err(cleanup(
                platform,
                &camera,
                WorkflowError::protocol(Phase::Register, e),
            )
            .await);
        }
        // X-E5 1.12 remains on the confirmation screen until both prompt
        // subscriptions are present. Do not enable sync or send personal data.
        if matches!(request, ConnectRequest::RegisterSecure { .. })
            && let Err(e) = camera.subscribe_pairing_prompts().await
        {
            return Err(cleanup(
                platform,
                &camera,
                WorkflowError::protocol(Phase::Register, e),
            )
            .await);
        }
        return Ok(Registered {
            camera,
            saved,
            client_name: client_name.into(),
        });
    }
    Err(WorkflowError::new(Phase::Scan, WorkflowReason::Exhausted))
}
async fn cleanup<P: BlePlatform>(
    platform: &mut P,
    camera: &Camera<P::Gatt>,
    mut error: WorkflowError,
) -> WorkflowError {
    error.cleanup_error = platform.disconnect(&camera.gatt).await.err();
    error
}
/// Reconnect/register, launch the requested camera function, wait for AP readiness,
/// then read current credentials. On failure disconnect BLE without retrying launch.
pub async fn prepare_wifi_handoff<P: BlePlatform>(
    platform: &mut P,
    request: &ConnectRequest,
    client_name: &str,
    wifi: WifiRequest,
    options: Options,
    limits: WorkflowLimits,
) -> Result<WifiHandoff<P::Gatt>, WorkflowError> {
    connect_registered(platform, request, client_name, options, limits)
        .await?
        .launch_wifi(platform, wifi)
        .await
}

impl<G: GattClient> Registered<G> {
    /// Launch after the caller has persisted saved(). This lets the application
    /// recover registration even if Wi-Fi startup is canceled before returning.
    pub async fn launch_wifi<P: BlePlatform<Gatt = G>>(
        mut self,
        platform: &mut P,
        wifi: WifiRequest,
    ) -> Result<WifiHandoff<G>, WorkflowError> {
        let credentials = match self.camera.wake_wifi(wifi).await {
            Ok(credentials) => credentials,
            Err(e) => {
                let mut error = WorkflowError::protocol(Phase::WakeWifi, e);
                error.saved = Some(Box::new(self.saved));
                return Err(cleanup(platform, &self.camera, error).await);
            }
        };
        Ok(WifiHandoff {
            registered: self,
            credentials,
            function: wifi.function,
        })
    }
}
