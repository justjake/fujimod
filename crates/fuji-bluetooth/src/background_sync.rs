//! Opt-in, prompt-driven XApp clock/location synchronization. See SYNC.md.
use crate::{
    Camera, Error, FujiBle, GattClient, LOCATION, LocationFix, Uuid,
    device::{SyncRequest, UTC_TIMEZONE, XAppTime},
};
use async_trait::async_trait;
use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
    time::Duration,
};

/// Dedicated prompt subscriptions owned by this service. Queue waits must be
/// independently cancel-safe: dropping an unready wait must not consume a value.
/// All GATT calls, including unsubscribe, must enforce finite native deadlines.
#[async_trait]
pub trait SyncClient: GattClient {
    async fn unsubscribe(&self, characteristic: Uuid) -> Result<(), Error>;
    /// Consume at most one enabled prompt. Adapters with a shared event stream
    /// can override this to wait on both characteristics under one deadline.
    async fn wait_prompt(
        &self,
        config: Config,
        location_first: bool,
    ) -> Result<Option<SyncRequest>, Error> {
        wait_prompt(self, config, location_first).await
    }
}
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub clock: bool,
    pub location: bool,
    pub maximum_fix_age: Duration,
    pub wait_timeout: Duration,
}
impl Config {
    fn valid(self) -> bool {
        (self.clock || self.location)
            && !self.wait_timeout.is_zero()
            && (!self.location || !self.maximum_fix_age.is_zero())
    }
}
/// Sample timestamp and `Provider::now` share the caller's monotonic epoch.
/// Debug intentionally excludes coordinates and time.
pub struct LocationSample {
    pub fix: LocationFix,
    pub measured_at: Duration,
    /// None means unavailable, not stationary. No speed is inferred.
    pub speed_cm_per_sec: Option<u32>,
}
impl std::fmt::Debug for LocationSample {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LocationSample { <redacted> }")
    }
}
/// Synchronous snapshots: refresh platform providers outside the GATT loop.
/// Each prompt obtains a new snapshot, never a service-cached fix or clock.
pub trait Provider {
    fn clock(&mut self) -> Result<Option<XAppTime>, Error>;
    fn location(&mut self) -> Result<Option<LocationSample>, Error>;
    fn location_allowed(&self) -> bool;
    fn now(&self) -> Duration;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Idle,
    ClockSent,
    LocationSent,
    NoClock,
    PermissionDenied,
    NoLocation,
    StaleLocation,
    NoSpeed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    New,
    Active,
    CleanupRequired,
    Stopped,
}
/// Raw errors are available explicitly; diagnostic formatting never exposes
/// platform messages which could contain a location or device identity.
pub enum SyncError {
    Canceled,
    State,
    Protocol(Error),
}
impl std::fmt::Debug for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Canceled => "Canceled",
            Self::State => "InvalidState",
            Self::Protocol(_) => "Protocol(<redacted>)",
        })
    }
}
pub struct Service<G> {
    camera: Camera<G>,
    saved: Option<(crate::workflow::SavedCamera, String)>,
    config: Config,
    state: State,
    clock_subscription: bool,
    location_subscription: bool,
    location_first: bool,
}
impl<G> std::fmt::Debug for Service<G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncService")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}
impl<G: SyncClient> Service<G> {
    pub fn new(camera: Camera<G>, config: Config) -> Result<Self, Error> {
        if !config.valid() {
            return Err(Error::Invalid(
                "invalid background synchronization configuration",
            ));
        }
        Ok(Self {
            camera,
            saved: None,
            config,
            state: State::New,
            clock_subscription: false,
            location_subscription: false,
            location_first: false,
        })
    }
    /// Retain the exact registration while the service owns its camera link.
    pub fn from_registered(
        registered: crate::workflow::Registered<G>,
        config: Config,
    ) -> Result<Self, Box<(Error, crate::workflow::Registered<G>)>> {
        if !config.valid() {
            return Err(Box::new((
                Error::Invalid("invalid background synchronization configuration"),
                registered,
            )));
        }
        let crate::workflow::Registered {
            camera,
            saved,
            client_name,
        } = registered;
        let mut service = Self::new(camera, config).expect("validated configuration");
        service.saved = Some((saved, client_name));
        Ok(service)
    }
    pub fn saved(&self) -> Option<&crate::workflow::SavedCamera> {
        self.saved.as_ref().map(|(saved, _)| saved)
    }
    pub fn into_registered(mut self) -> Result<crate::workflow::Registered<G>, Box<Self>> {
        if matches!(self.state, State::New | State::Stopped) && self.saved.is_some() {
            let (saved, client_name) = self.saved.take().expect("checked registration");
            Ok(crate::workflow::Registered {
                camera: self.camera,
                saved,
                client_name,
            })
        } else {
            Err(Box::new(self))
        }
    }
    pub fn state(&self) -> State {
        self.state
    }
    /// Start once. Location enable uses the existing source-backed read/01 00
    /// operation. It is separate from permission to send any particular fix.
    pub async fn start(&mut self, canceled: impl Future<Output = ()>) -> Result<(), SyncError> {
        if self.state != State::New {
            return Err(SyncError::State);
        }
        self.state = State::CleanupRequired;
        cancel(canceled, async {
            if self.config.clock {
                self.camera
                    .require(&[FujiBle::DATE_SYNC_STATE, UTC_TIMEZONE])
                    .await?;
                self.clock_subscription = true;
                self.camera
                    .gatt
                    .subscribe(FujiBle::DATE_SYNC_STATE, false)
                    .await?;
            }
            if self.config.location {
                self.camera
                    .require(&[FujiBle::GEOTAG_UPDATE, LOCATION])
                    .await?;
                self.location_subscription = true;
                self.camera
                    .gatt
                    .subscribe(FujiBle::GEOTAG_UPDATE, false)
                    .await?;
                self.camera.enable_xapp_location_sync().await?;
            }
            Ok(())
        })
        .await?;
        self.state = State::Active;
        Ok(())
    }
    /// One bounded iteration, at most one update. Alternating priority prevents
    /// either busy queue starving the other. Cancellation precedes any I/O.
    /// Any error or dropped iteration leaves cleanup required, never auto-replays.
    pub async fn step(
        &mut self,
        provider: &mut impl Provider,
        canceled: impl Future<Output = ()>,
    ) -> Result<Outcome, SyncError> {
        if self.state != State::Active {
            return Err(SyncError::State);
        }
        self.state = State::CleanupRequired;
        let result = cancel(canceled, async {
            let request = self
                .camera
                .gatt
                .wait_prompt(self.config, self.location_first)
                .await?;
            let Some(request) = request else {
                return Ok(Outcome::Idle);
            };
            self.location_first = request == SyncRequest::Clock;
            self.respond(request, provider).await
        })
        .await;
        if result.is_ok() {
            self.state = State::Active;
        }
        result
    }
    /// Send one enabled value on the host's own schedule without consuming
    /// pending camera requests. Uses the same consent and freshness rules.
    pub async fn sync_now(
        &mut self,
        request: SyncRequest,
        provider: &mut impl Provider,
        canceled: impl Future<Output = ()>,
    ) -> Result<Outcome, SyncError> {
        let enabled = match request {
            SyncRequest::Clock => self.config.clock,
            SyncRequest::Location => self.config.location,
        };
        if self.state != State::Active || !enabled {
            return Err(SyncError::State);
        }
        self.state = State::CleanupRequired;
        let result = cancel(canceled, self.respond(request, provider)).await;
        if result.is_ok() {
            self.state = State::Active;
        }
        result
    }

    async fn respond(
        &mut self,
        request: SyncRequest,
        provider: &mut impl Provider,
    ) -> Result<Outcome, Error> {
        match request {
            SyncRequest::Clock => {
                let Some(time) = provider.clock()? else {
                    return Ok(Outcome::NoClock);
                };
                self.camera
                    .gatt
                    .write(UTC_TIMEZONE, &time.encode()?)
                    .await?;
                Ok(Outcome::ClockSent)
            }
            SyncRequest::Location => {
                if !provider.location_allowed() {
                    return Ok(Outcome::PermissionDenied);
                }
                let Some(sample) = provider.location()? else {
                    return Ok(Outcome::NoLocation);
                };
                let Some(speed) = sample.speed_cm_per_sec else {
                    return Ok(Outcome::NoSpeed);
                };
                let bytes = crate::device::xapp_location(sample.fix, speed)?;
                if !provider
                    .now()
                    .checked_sub(sample.measured_at)
                    .is_some_and(|age| age <= self.config.maximum_fix_age)
                {
                    return Ok(Outcome::StaleLocation);
                }
                // No intervening await between permission/freshness checks and write.
                if !provider.location_allowed() {
                    return Ok(Outcome::PermissionDenied);
                }
                self.camera.gatt.write(LOCATION, &bytes).await?;
                Ok(Outcome::LocationSent)
            }
        }
    }
    /// Explicit cleanup, also after failed/canceled start/step. Attempts both
    /// owned subscriptions independently; failed unsubscriptions remain owed.
    /// No invented camera-side disable encoding is sent.
    pub async fn stop(&mut self) -> Vec<(SyncRequest, Error)> {
        self.state = State::CleanupRequired;
        let mut errors = Vec::new();
        if self.clock_subscription {
            match self.camera.gatt.unsubscribe(FujiBle::DATE_SYNC_STATE).await {
                Ok(()) => self.clock_subscription = false,
                Err(error) => errors.push((SyncRequest::Clock, error)),
            }
        }
        if self.location_subscription {
            match self.camera.gatt.unsubscribe(FujiBle::GEOTAG_UPDATE).await {
                Ok(()) => self.location_subscription = false,
                Err(error) => errors.push((SyncRequest::Location, error)),
            }
        }
        if errors.is_empty() {
            self.state = State::Stopped;
        }
        errors
    }
    pub fn into_camera(self) -> Result<Camera<G>, Box<Self>> {
        if matches!(self.state, State::New | State::Stopped) && self.saved.is_none() {
            Ok(self.camera)
        } else {
            Err(Box::new(self))
        }
    }
}
async fn cancel<T>(
    canceled: impl Future<Output = ()>,
    operation: impl Future<Output = Result<T, Error>>,
) -> Result<T, SyncError> {
    let mut canceled = pin!(canceled);
    let mut operation = pin!(operation);
    poll_fn(|cx| {
        if canceled.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(SyncError::Canceled));
        }
        operation
            .as_mut()
            .poll(cx)
            .map(|r| r.map_err(SyncError::Protocol))
    })
    .await
}
async fn wait_prompt<G: GattClient + ?Sized>(
    gatt: &G,
    config: Config,
    location_first: bool,
) -> Result<Option<SyncRequest>, Error> {
    let mut clock = pin!(async {
        if config.clock {
            gatt.next_value(FujiBle::DATE_SYNC_STATE, config.wait_timeout)
                .await
        } else {
            Ok(None)
        }
    });
    let mut location = pin!(async {
        if config.location {
            gatt.next_value(FujiBle::GEOTAG_UPDATE, config.wait_timeout)
                .await
        } else {
            Ok(None)
        }
    });
    let mut done = [false; 2];
    poll_fn(|cx| {
        for index in if location_first { [1, 0] } else { [0, 1] } {
            if done[index] {
                continue;
            }
            let result = if index == 0 {
                clock.as_mut().poll(cx)
            } else {
                location.as_mut().poll(cx)
            };
            match result {
                Poll::Ready(Ok(Some(_))) => {
                    return Poll::Ready(Ok(Some(if index == 0 {
                        SyncRequest::Clock
                    } else {
                        SyncRequest::Location
                    })));
                }
                Poll::Ready(Ok(None)) => done[index] = true,
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => {}
            }
        }
        if done == [true, true] {
            Poll::Ready(Ok(None))
        } else {
            Poll::Pending
        }
    })
    .await
}

impl<G: SyncClient> Camera<G> {
    /// Stop a caller-owned low-level prompt subscription. This does not disable
    /// camera-side location settings or affect another request characteristic.
    pub async fn unsubscribe_sync_request(&self, request: SyncRequest) -> Result<(), Error> {
        let id = match request {
            SyncRequest::Clock => FujiBle::DATE_SYNC_STATE,
            SyncRequest::Location => FujiBle::GEOTAG_UPDATE,
        };
        self.gatt.unsubscribe(id).await
    }
}
