//! Bounded PC AUTO SAVE worker; see RECEIVER.md. Call on a worker thread.
use crate::{
    self as wireless, Client,
    discovery::{
        Discover, Purpose, Request,
        listener::{Camera, Listener},
    },
    import::{self, Destination, Progress},
    selection,
};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Total wait, handshake, connect and import budget.
    pub overall: Duration,
    pub handshake: Duration,
    /// Additional best-effort protocol cleanup budget after cancellation or timeout.
    pub cleanup: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            overall: Duration::from_secs(600),
            handshake: Duration::from_secs(30),
            cleanup: Duration::from_secs(2),
        }
    }
}
#[derive(Debug)]
pub enum Outcome {
    Registered(Camera),
    Imported {
        discovery: Camera,
        camera_name: String,
        progress: Progress,
    },
}
#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Protocol(wireless::Error),
    Canceled,
    TimedOut,
    InvalidLimits,
    Cleanup {
        cause: Box<Error>,
        cleanup: Box<wireless::Error>,
    },
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Protocol(e) => write!(f, "{e}"),
            Self::Canceled => write!(f, "receiver canceled"),
            Self::TimedOut => write!(f, "receiver timed out"),
            Self::InvalidLimits => write!(f, "invalid receiver limits"),
            Self::Cleanup { cause, cleanup } => write!(f, "{cause}; cleanup failed: {cleanup}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub struct Receiver {
    listener: Listener,
    purpose: Purpose,
    client: Client,
    limits: Limits,
    ptp_port: u16,
}
impl Receiver {
    pub fn bind(purpose: Purpose, client: Client, limits: Limits) -> Result<Self, Error> {
        Self::bind_at(
            purpose,
            client,
            limits,
            SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, purpose.port()),
            wireless::discovery::NOTIFY_PORT,
            wireless::PTP_PORT,
        )
    }
    /// Explicit test/network ports. DSCPORT in a callback is never used as PTP port.
    pub fn bind_at(
        purpose: Purpose,
        client: Client,
        limits: Limits,
        bind: SocketAddrV4,
        notify_port: u16,
        ptp_port: u16,
    ) -> Result<Self, Error> {
        if limits.overall.is_zero()
            || limits.handshake.is_zero()
            || limits.cleanup.is_zero()
            || ptp_port == 0
            || Instant::now().checked_add(limits.handshake).is_none()
            || Instant::now()
                .checked_add(limits.overall)
                .and_then(|v| v.checked_add(limits.cleanup))
                .is_none()
        {
            return Err(Error::InvalidLimits);
        }
        let listener = Listener::bind_at(purpose, &client.name, bind, notify_port)?;
        Ok(Self {
            listener,
            purpose,
            client,
            limits,
            ptp_port,
        })
    }
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Receive one approved registration or import. Approval is called before
    /// NOTIFY with no request, then before callback acceptance with its identity.
    /// Hooks and Destination methods must not block this worker; pending async
    /// destination operations are bounded by the operation and cleanup deadlines. Destination
    /// owns validated resume, durable receipts, optional geotagging and no-clobber
    /// publication (wireless::storage::Disk supplies these policies).
    /// Cancellation and progress=false stop imports; protocol abort is attempted
    /// within cleanup budget, then the socket closes. Partial data remains owned
    /// by Destination. A callback approval is not transport authentication.
    pub fn receive(
        &mut self,
        destination: &mut impl Destination,
        approve: impl FnMut(&Discover, SocketAddr, Option<&Request>) -> bool,
        canceled: &AtomicBool,
        progress: impl FnMut(Progress) -> bool,
    ) -> Result<Outcome, Error> {
        self.receive_using(
            destination,
            approve,
            canceled,
            self.deadline()?,
            selection::Automatic,
            progress,
        )
    }

    /// As in [Self::receive], with host selection for import offers. Registration
    /// does not invoke the picker. Both the overall and per-reply budgets apply.
    pub fn receive_with_picker(
        &mut self,
        destination: &mut impl Destination,
        approve: impl FnMut(&Discover, SocketAddr, Option<&Request>) -> bool,
        canceled: &AtomicBool,
        limits: selection::Limits,
        picker: &mut impl selection::Picker,
        progress: impl FnMut(Progress) -> bool,
    ) -> Result<Outcome, Error> {
        limits.validate().map_err(|_| Error::InvalidLimits)?;
        let deadline = self.deadline()?;
        let stop = async {
            loop {
                match stop_reason(deadline, canceled) {
                    Some(Stop::Canceled) => return wireless::Error::Canceled,
                    Some(Stop::TimedOut) => {
                        return wireless::Error::Timeout("receiver expired".into());
                    }
                    None => futures_timer::Delay::new(Duration::from_millis(10)).await,
                }
            }
        };
        let plan = selection::Interactive {
            limits,
            picker,
            stop,
        };
        self.receive_using(destination, approve, canceled, deadline, plan, progress)
    }

    fn deadline(&self) -> Result<Instant, Error> {
        Instant::now()
            .checked_add(self.limits.overall)
            .ok_or(Error::InvalidLimits)
    }

    fn receive_using(
        &mut self,
        destination: &mut impl Destination,
        mut approve: impl FnMut(&Discover, SocketAddr, Option<&Request>) -> bool,
        canceled: &AtomicBool,
        deadline: Instant,
        plan: impl selection::Plan,
        mut progress: impl FnMut(Progress) -> bool,
    ) -> Result<Outcome, Error> {
        let camera = self
            .listener
            .wait_approved(
                self.limits.overall,
                self.limits.handshake,
                |offer, peer, request| approve(offer, peer, request),
                || canceled.load(Ordering::Relaxed),
            )
            .map_err(map_io)?;
        check(deadline, canceled)?;
        if self.purpose == Purpose::Register {
            return Ok(Outcome::Registered(camera));
        }
        let address = SocketAddr::from((camera.offer.camera, self.ptp_port));
        // Setup is canceled immediately, with no cleanup grace in which a new
        // command session could open after the caller withdrew authorization.
        let setup = async {
            let socket = async_net::TcpStream::connect(address)
                .await
                .map_err(|e| wireless::Error::Protocol(e.to_string()))?;
            if socket
                .nodelay()
                .map_err(|e| wireless::Error::Protocol(e.to_string()))?
            {
                return Err(wireless::Error::Protocol(
                    "camera socket has Nagle disabled".into(),
                ));
            }
            wireless::connect(socket, &self.client).await
        };
        let (session, identity) =
            futures_lite::future::block_on(wireless::remote_session::bounded(
                self.limits
                    .handshake
                    .min(deadline.saturating_duration_since(Instant::now())),
                wait_cancel(canceled),
                setup,
            ))
            .map_err(protocol_error)?;
        check(deadline, canceled)?;
        let camera_name = identity.name;
        let reason = std::cell::Cell::new(None);
        let operation = async {
            import::receive_plan(
                session,
                &camera_name,
                destination,
                plan,
                |p| {
                    let stop = stop_reason(deadline, canceled).or_else(|| {
                        let keep = progress(p);
                        // A progress callback cannot cancel an already published final item.
                        let last = p.total > 0 && p.saved == p.total;
                        stop_reason(deadline, canceled)
                            .or_else(|| (!keep && !last).then_some(Stop::Canceled))
                    });
                    if let Some(stop) = stop {
                        reason.set(Some(stop));
                        false
                    } else {
                        true
                    }
                },
                |error| {
                    if reason.get().is_none() {
                        match error {
                            wireless::Error::Canceled => reason.set(Some(Stop::Canceled)),
                            wireless::Error::Timeout(_) => reason.set(Some(Stop::TimedOut)),
                            _ => {}
                        }
                    }
                },
            )
            .await
        };
        let stop = async {
            loop {
                if let Some(stop) = reason.get().or_else(|| stop_reason(deadline, canceled)) {
                    reason.set(Some(stop));
                    futures_timer::Delay::new(self.limits.cleanup).await;
                    return Err(stop.error());
                }
                futures_timer::Delay::new(Duration::from_millis(10)).await;
            }
        };
        let result = futures_lite::future::block_on(futures_lite::future::or(stop, async {
            let result = operation.await;
            match (reason.get(), result) {
                (Some(stop), Err(wireless::Error::Cleanup { cleanup, .. })) => {
                    Err(Error::Cleanup {
                        cause: Box::new(stop.error()),
                        cleanup,
                    })
                }
                (Some(stop), _) => Err(stop.error()),
                (None, result) => result.map_err(protocol_error),
            }
        }));
        let status = result?;
        Ok(Outcome::Imported {
            discovery: camera,
            camera_name,
            progress: status,
        })
    }
}
fn map_io(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::Interrupted => Error::Canceled,
        io::ErrorKind::TimedOut => Error::TimedOut,
        _ => Error::Io(error),
    }
}
fn check(deadline: Instant, canceled: &AtomicBool) -> Result<(), Error> {
    if canceled.load(Ordering::Relaxed) {
        Err(Error::Canceled)
    } else if Instant::now() >= deadline {
        Err(Error::TimedOut)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Stop {
    Canceled,
    TimedOut,
}
impl Stop {
    fn error(self) -> Error {
        match self {
            Self::Canceled => Error::Canceled,
            Self::TimedOut => Error::TimedOut,
        }
    }
}
fn stop_reason(deadline: Instant, canceled: &AtomicBool) -> Option<Stop> {
    if canceled.load(Ordering::Relaxed) {
        Some(Stop::Canceled)
    } else if Instant::now() >= deadline {
        Some(Stop::TimedOut)
    } else {
        None
    }
}
async fn wait_cancel(canceled: &AtomicBool) {
    while !canceled.load(Ordering::Relaxed) {
        futures_timer::Delay::new(Duration::from_millis(10)).await;
    }
}
fn protocol_error(error: wireless::Error) -> Error {
    match error {
        wireless::Error::Canceled => Error::Canceled,
        wireless::Error::Timeout(_) => Error::TimedOut,
        wireless::Error::Cleanup { cause, cleanup } => Error::Cleanup {
            cause: Box::new(protocol_error(*cause)),
            cleanup,
        },
        error => Error::Protocol(error),
    }
}
