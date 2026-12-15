//! Tokio-backed Bluetooth central. See BLUETOOTH_NATIVE.md for platform setup.
//!
//! A dropped scan or connection schedules cleanup on its original runtime.
//! The owner stays busy until cleanup succeeds. If cleanup fails or the runtime
//! abandons it, retire that owner and inspect native state before starting over.
//! A lost connection can be closed normally when the backend independently
//! confirms disconnection. Start a fresh connection without replaying writes.
mod catalog;
mod gatt;
mod inbox;
use crate::camera::bluetooth::{
    Error,
    workflow::{BlePlatform, Candidate, Connection},
};
use async_trait::async_trait;
use btleplug::api::{Central, CentralEvent, CentralState, Peripheral, ScanFilter};
use futures_lite::StreamExt;
pub use gatt::Gatt;
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::{
    runtime::Handle,
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Instant, timeout},
};

pub use btleplug;

/// Enumerate native adapters after OS authorization. Android callers must first
/// initialize the btleplug JNI support on an application class-loader thread.
pub async fn adapters(wait: Duration) -> Result<Vec<btleplug::platform::Adapter>, Error> {
    use btleplug::api::Manager;
    check_duration(wait)?;
    timeout(wait, async {
        let manager = btleplug::platform::Manager::new().await?;
        manager.adapters().await
    })
    .await
    .map_err(|_| Error::Transport("Bluetooth adapter enumeration timed out".into()))?
    .map_err(transport)
}

/// A platform must only return an OS-verified bond for this peripheral.
/// With a saved identity, refuse replacement or pairing with a new device.
#[async_trait]
pub trait Bonds<P>: Send + Sync {
    async fn secure(&self, peer: &P, saved: Option<&[u8]>) -> Result<Vec<u8>, Error>;
}

pub struct NoBonds;
#[async_trait]
impl<P: Sync> Bonds<P> for NoBonds {
    async fn secure(&self, _: &P, _: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        Err(Error::Unsupported)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub io_timeout: Duration,
    pub cleanup_timeout: Duration,
    /// Global maximum number of retained out-of-order notifications.
    pub queue_capacity: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            io_timeout: Duration::from_secs(15),
            cleanup_timeout: Duration::from_secs(5),
            queue_capacity: 128,
        }
    }
}

fn check_duration(duration: Duration) -> Result<(), Error> {
    if duration.is_zero() || Instant::now().checked_add(duration).is_none() {
        Err(Error::Invalid("invalid Bluetooth deadline"))
    } else {
        Ok(())
    }
}

// Avoid passing backend error strings containing camera identifiers or values.
fn transport(error: btleplug::Error) -> Error {
    use btleplug::Error as Backend;
    Error::Transport(
        match error {
            Backend::PermissionDenied => return Error::PermissionDenied,
            Backend::DeviceNotFound => "Bluetooth device unavailable",
            Backend::NotConnected => return Error::Disconnected,
            Backend::NoAdapterAvailable => "no Bluetooth adapter",
            Backend::TimedOut(_) => "Bluetooth operation timed out",
            Backend::NotSupported(_) => return Error::Unsupported,
            _ => "Bluetooth operation failed",
        }
        .into(),
    )
}

type Cleanup = Pin<Box<dyn Future<Output = Result<(), Error>> + Send>>;

// Construct this guard before creating the future. Runtime shutdown can
// discard the spawned task without polling it even once.
struct PendingCleanup(Option<OwnedSemaphorePermit>);

impl PendingCleanup {
    fn confirm(mut self) {
        self.0.take();
    }
}

impl Drop for PendingCleanup {
    fn drop(&mut self) {
        if let Some(permit) = &self.0 {
            permit.semaphore().close();
        }
    }
}

/// Keep the adapter reserved until cleanup actually finishes, including
/// cancellation in the middle of cleanup. A failed cleanup retires this owner.
struct Lease {
    task: Option<Cleanup>,
    runtime: Handle,
}
impl Lease {
    fn new(
        permit: OwnedSemaphorePermit,
        limit: Duration,
        action: impl Future<Output = btleplug::Result<()>> + Send + 'static,
    ) -> Self {
        let pending = PendingCleanup(Some(permit));
        let task = async move {
            timeout(limit, action)
                .await
                .map_err(|_| Error::Transport("Bluetooth cleanup timed out".into()))?
                .map_err(transport)?;
            pending.confirm();
            Ok(())
        };
        Self {
            task: Some(Box::pin(task)),
            runtime: Handle::current(),
        }
    }
    // Both errors have already passed through the adapter's redaction.
    // A permission failure must stay visible if cleanup also fails.
    async fn finish<T>(self, operation: Result<T, Error>) -> Result<T, Error> {
        match (operation, self.close().await) {
            (Err(operation), Err(cleanup)) => Err(Error::OperationAndCleanup {
                operation: Box::new(operation),
                cleanup: Box::new(cleanup),
            }),
            (result, Ok(())) => result,
            (Ok(_), Err(cleanup)) => Err(cleanup),
        }
    }

    fn spawn_close(mut self) -> tokio::task::JoinHandle<Result<(), Error>> {
        self.runtime.spawn(self.task.take().expect("active lease"))
    }

    async fn close(mut self) -> Result<(), Error> {
        let result = self.task.as_mut().expect("active lease").await;
        self.task = None;
        result
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            self.runtime.spawn(task);
        }
    }
}

/// Use one owner per adapter. Run inside a live Tokio runtime with time enabled.
pub struct Platform<C = btleplug::platform::Adapter, B = NoBonds> {
    central: C,
    limits: Limits,
    bonds: Arc<B>,
    slot: Arc<Semaphore>,
}

impl<C: Central> Platform<C> {
    /// Support basic registration and reconnect without any OS pairing hook.
    pub fn new(central: C, limits: Limits) -> Result<Self, Error> {
        Self::with_bonds(central, limits, NoBonds)
    }
}
impl<C: Central, B: Bonds<C::Peripheral>> Platform<C, B> {
    pub fn with_bonds(central: C, limits: Limits, bonds: B) -> Result<Self, Error> {
        check_duration(limits.io_timeout)?;
        check_duration(limits.cleanup_timeout)?;
        if limits.queue_capacity == 0 {
            return Err(Error::Invalid("empty Bluetooth queue"));
        }
        Ok(Self {
            central,
            limits,
            bonds: Arc::new(bonds),
            slot: Arc::new(Semaphore::new(1)),
        })
    }
    fn reserve(&self) -> Result<OwnedSemaphorePermit, Error> {
        self.slot.clone().try_acquire_owned().map_err(|e| match e {
            tokio::sync::TryAcquireError::Closed => Error::AdapterRetired,
            tokio::sync::TryAcquireError::NoPermits => Error::Busy,
        })
    }
}

#[async_trait]
impl<C, B> BlePlatform for Platform<C, B>
where
    C: Central + 'static,
    C::Peripheral: 'static,
    B: Bonds<C::Peripheral> + 'static,
{
    type Peer = C::Peripheral;
    type Gatt = Gatt<C::Peripheral, B>;

    async fn next_candidate(
        &mut self,
        wait: Duration,
    ) -> Result<Option<Candidate<Self::Peer>>, Error> {
        self.scan_until(wait, &mut |_| true).await
    }

    async fn scan_until(
        &mut self,
        wait: Duration,
        select: &mut (dyn for<'a> FnMut(&'a Candidate<Self::Peer>) -> bool + Send),
    ) -> Result<Option<Candidate<Self::Peer>>, Error> {
        check_duration(wait)?;
        let permit = self.reserve()?;
        let deadline = Instant::now() + wait;
        let power = tokio::time::timeout_at(deadline, self.central.adapter_state())
            .await
            .map_err(|_| Error::Transport("Bluetooth adapter state timed out".into()))?
            .map_err(transport)?;
        // BlueZ attempts to power the radio on when starting discovery.
        // Some platforms can only report Unknown until the first scan.
        if power == CentralState::PoweredOff {
            return Err(Error::PoweredOff);
        }
        let mut events = tokio::time::timeout_at(deadline, self.central.events())
            .await
            .map_err(|_| Error::Transport("Bluetooth event setup timed out".into()))?
            .map_err(transport)?;
        // BlueZ synthesizes an initial batch for known devices. A cached
        // pairing advertisement is insufficient evidence for a new connection.
        while let Some(event) = futures_lite::future::poll_once(events.next()).await {
            match event {
                None => return Err(Error::Transport("Bluetooth events ended".into())),
                Some(CentralEvent::StateUpdate(CentralState::PoweredOff)) => {
                    return Err(Error::PoweredOff);
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
        let central = self.central.clone();
        let scan = Lease::new(permit, self.limits.cleanup_timeout, async move {
            central.stop_scan().await
        });
        let observe = async {
            self.central
                .start_scan(ScanFilter::default())
                .await
                .map_err(transport)?;
            while let Some(event) = events.next().await {
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                let id = match event {
                    CentralEvent::DeviceDiscovered(id)
                    | CentralEvent::DeviceUpdated(id)
                    | CentralEvent::RssiUpdate { id, .. }
                    | CentralEvent::ManufacturerDataAdvertisement { id, .. }
                    | CentralEvent::ServicesAdvertisement { id, .. } => id,
                    CentralEvent::StateUpdate(CentralState::PoweredOff) => {
                        return Err(Error::PoweredOff);
                    }
                    _ => continue,
                };
                let peer = match self.central.peripheral(&id).await {
                    Ok(peer) => peer,
                    Err(btleplug::Error::DeviceNotFound) => continue,
                    Err(e) => return Err(transport(e)),
                };
                if let Some(props) = peer.properties().await.map_err(transport)?
                    && let Some(candidate) = catalog::candidate(peer, &props)
                    && select(&candidate)
                {
                    return Ok(Some(candidate));
                }
            }
            Err(Error::Transport("Bluetooth events ended".into()))
        };
        let result = tokio::time::timeout_at(deadline, observe)
            .await
            .unwrap_or(Ok(None));
        scan.finish(result).await
    }

    async fn connect(
        &mut self,
        peer: &Self::Peer,
        saved: Option<&[u8]>,
        wait: Duration,
    ) -> Result<Connection<Self::Gatt>, Error> {
        check_duration(wait)?;
        if saved.is_some_and(<[u8]>::is_empty) {
            return Err(Error::Invalid("empty saved Bluetooth bond"));
        }
        let permit = self.reserve()?;
        let deadline = Instant::now() + wait;
        if tokio::time::timeout_at(deadline, peer.is_connected())
            .await
            .map_err(|_| Error::Transport("Bluetooth state timed out".into()))?
            .map_err(transport)?
        {
            return Err(Error::Busy);
        }
        let remote = peer.clone();
        let lease = Lease::new(permit, self.limits.cleanup_timeout, async move {
            match remote.disconnect().await {
                // A peripheral may disappear before the explicit disconnect.
                // Require a fresh state check under the same cleanup deadline.
                Err(btleplug::Error::NotConnected) if !remote.is_connected().await? => Ok(()),
                result => result,
            }
        });
        let open = async {
            peer.connect().await.map_err(transport)?;
            peer.discover_services().await.map_err(transport)?;
            let catalog = catalog::Catalog::new(peer.characteristics())?;
            let stream = peer.notifications().await.map_err(transport)?;
            Ok((
                catalog,
                inbox::Inbox::new(stream, self.limits.queue_capacity),
            ))
        };
        let result = tokio::time::timeout_at(deadline, open)
            .await
            .unwrap_or_else(|_| Err(Error::Transport("Bluetooth connection timed out".into())));
        match result {
            Ok((catalog, inbox)) => Ok(Connection::Connected(Gatt::new(
                self,
                peer.clone(),
                saved,
                catalog,
                inbox,
                lease,
            ))),
            Err(e) => lease.finish(Err(e)).await,
        }
    }
    async fn bond(&mut self, gatt: &Self::Gatt) -> Result<Vec<u8>, Error> {
        gatt.bond(&self.slot)
    }
    async fn disconnect(&mut self, gatt: &Self::Gatt) -> Result<(), Error> {
        gatt.close(&self.slot).await
    }
}
