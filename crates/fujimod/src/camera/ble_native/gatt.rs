//! Serialized acknowledged I/O for one discovered peripheral.
use super::{
    Bonds, Lease, Platform,
    catalog::{self, Catalog},
    inbox::Inbox,
    transport,
};
use crate::camera::bluetooth::{
    Error, FujiBle, GattClient, Uuid,
    background_sync::{Config, SyncClient},
    device::SyncRequest,
};
use async_trait::async_trait;
use btleplug::api::{Peripheral, WriteType};
use std::{
    future::Future,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    sync::{Mutex, MutexGuard, Semaphore},
    task::JoinHandle,
    time::{sleep, timeout},
};

struct State {
    lease: Option<Lease>,
    // A handoff may time out before the OS completes disconnect. A retry
    // joins this exact task even if another peripheral has since connected.
    closing: Option<JoinHandle<Result<(), Error>>>,
    usable: bool,
}

pub struct Gatt<P, B> {
    peer: P,
    slot: Arc<Semaphore>,
    bonds: Arc<B>,
    saved: Option<Vec<u8>>,
    verified: OnceLock<Vec<u8>>,
    catalog: Catalog,
    inbox: Mutex<Inbox>,
    limit: Duration,
    state: Mutex<State>,
}

impl<P: Peripheral, B: Bonds<P>> Gatt<P, B> {
    pub(super) fn new<C>(
        owner: &Platform<C, B>,
        peer: P,
        saved: Option<&[u8]>,
        catalog: Catalog,
        inbox: Inbox,
        lease: Lease,
    ) -> Self {
        Self {
            peer,
            slot: owner.slot.clone(),
            bonds: owner.bonds.clone(),
            saved: saved.map(<[u8]>::to_vec),
            verified: OnceLock::new(),
            catalog,
            inbox: Mutex::new(inbox),
            limit: owner.limits.io_timeout,
            state: Mutex::new(State {
                lease: Some(lease),
                closing: None,
                usable: true,
            }),
        }
    }

    fn ready(&self) -> Result<MutexGuard<'_, State>, Error> {
        let state = self.state.try_lock().map_err(|_| Error::Busy)?;
        if !state.usable || state.lease.is_none() {
            return Err(Error::Transport(
                "Bluetooth session requires reconnect".into(),
            ));
        }
        Ok(state)
    }

    fn owner(&self, slot: &Arc<Semaphore>) -> Result<(), Error> {
        if Arc::ptr_eq(slot, &self.slot) {
            Ok(())
        } else {
            Err(Error::Invalid("foreign Bluetooth connection"))
        }
    }

    pub(super) fn bond(&self, slot: &Arc<Semaphore>) -> Result<Vec<u8>, Error> {
        self.owner(slot)?;
        let _state = self.ready()?;
        self.verified.get().cloned().ok_or(Error::Unsupported)
    }

    pub(super) async fn close(&self, slot: &Arc<Semaphore>) -> Result<(), Error> {
        self.owner(slot)?;
        let mut state = self.state.try_lock().map_err(|_| Error::Busy)?;
        state.usable = false;
        if let Some(lease) = state.lease.take() {
            state.closing = Some(lease.spawn_close());
        }
        // Awaiting a borrowed JoinHandle is cancellation safe. If this
        // future is dropped the task continues, and a retry can observe its
        // result exactly once. Dropping the GATT owner detaches the task.
        let result = state
            .closing
            .as_mut()
            .ok_or(Error::Invalid("Bluetooth session already closed"))?
            .await;
        state.closing = None;
        result.unwrap_or(Err(Error::AdapterRetired))
    }

    // Cancellation or transport failure leaves the connection unusable. Only
    // a definite completion reopens it. Never retry an uncertain camera write.
    async fn operation<T>(&self, io: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
        let mut state = self.ready()?;
        if self.saved.is_some() && self.verified.get().is_none() {
            return Err(Error::Unsupported);
        }
        state.usable = false;
        let result = io.await;
        state.usable = result.is_ok();
        result
    }

    async fn bounded<T>(
        &self,
        uuid: Uuid,
        io: impl Future<Output = btleplug::Result<T>>,
    ) -> Result<T, Error> {
        timeout(self.limit, io)
            .await
            .map_err(|_| Error::Timeout(uuid))?
            .map_err(transport)
    }
}

#[async_trait]
impl<P: Peripheral, B: Bonds<P>> GattClient for Gatt<P, B> {
    async fn has(&self, uuid: Uuid) -> Result<bool, Error> {
        let _state = self.ready()?;
        Ok(self.catalog.has(uuid))
    }

    async fn secure(&self) -> Result<(), Error> {
        let mut state = self.ready()?;
        if self.verified.get().is_some() {
            return Ok(());
        }
        state.usable = false;
        let actual = timeout(
            self.limit,
            self.bonds.secure(&self.peer, self.saved.as_deref()),
        )
        .await
        .map_err(|_| Error::Transport("Bluetooth bond verification timed out".into()))??;
        if actual.is_empty()
            || self
                .saved
                .as_ref()
                .is_some_and(|expected| expected != &actual)
        {
            return Err(Error::Transport("Bluetooth bond mismatch".into()));
        }
        self.verified.set(actual).map_err(|_| Error::Busy)?;
        state.usable = true;
        Ok(())
    }

    async fn read(&self, uuid: Uuid) -> Result<Vec<u8>, Error> {
        let c = self.catalog.read(uuid)?;
        self.operation(async {
            let value = self.bounded(uuid, self.peer.read(c)).await?;
            if value.len() > 512 {
                return Err(Error::Limit);
            }
            Ok(value)
        })
        .await
    }

    async fn write(&self, uuid: Uuid, bytes: &[u8]) -> Result<(), Error> {
        let c = self.catalog.write(uuid)?;
        let max = self.maximum_write_len();
        if max == 0 || bytes.len() > max {
            return Err(Error::Limit);
        }
        self.operation(self.bounded(uuid, self.peer.write(c, bytes, WriteType::WithResponse)))
            .await
    }

    async fn subscribe(&self, uuid: Uuid, indication: bool) -> Result<(), Error> {
        let c = self.catalog.subscription(uuid, indication)?;
        self.operation(async {
            let mut inbox = self.inbox.lock().await;
            if inbox.subscribed(uuid, c.service_uuid, indication)? {
                return Ok(());
            }
            inbox.drain().await?;
            self.bounded(uuid, self.peer.subscribe(c)).await?;
            inbox.subscribe(uuid, c.service_uuid, indication)
        })
        .await
    }

    async fn next_value(&self, uuid: Uuid, wait: Duration) -> Result<Option<Vec<u8>>, Error> {
        let mut state = self.ready()?;
        if self.saved.is_some() && self.verified.get().is_none() {
            return Err(Error::Unsupported);
        }
        if !wait.is_zero() {
            super::check_duration(wait)?;
        }
        let result = self.inbox.lock().await.next(uuid, wait).await;
        if result.is_err() {
            state.usable = false;
        }
        result
    }

    async fn delay(&self, duration: Duration) -> Result<(), Error> {
        if !duration.is_zero() {
            super::check_duration(duration)?;
        }
        self.operation(async {
            sleep(duration).await;
            Ok(())
        })
        .await
    }

    fn maximum_write_len(&self) -> usize {
        catalog::write_limit(self.peer.mtu())
    }
}

#[async_trait]
impl<P: Peripheral, B: Bonds<P>> SyncClient for Gatt<P, B> {
    async fn wait_prompt(
        &self,
        config: Config,
        location_first: bool,
    ) -> Result<Option<SyncRequest>, Error> {
        // Hold serialization ownership, but do not poison a read-only queue
        // wait when Service cancels it. Inbox only removes a returned value.
        let mut state = self.ready()?;
        if self.saved.is_some() && self.verified.get().is_none() {
            return Err(Error::Unsupported);
        }
        super::check_duration(config.wait_timeout)?;
        let mut wanted = Vec::with_capacity(2);
        if config.clock {
            wanted.push(FujiBle::DATE_SYNC_STATE);
        }
        if config.location {
            wanted.push(FujiBle::GEOTAG_UPDATE);
        }
        if location_first {
            wanted.reverse();
        }
        let result = self
            .inbox
            .lock()
            .await
            .next_any(&wanted, config.wait_timeout)
            .await;
        if result.is_err() {
            state.usable = false;
        }
        result.map(|value| {
            value.map(|(id, _)| {
                if id == FujiBle::DATE_SYNC_STATE {
                    SyncRequest::Clock
                } else {
                    SyncRequest::Location
                }
            })
        })
    }

    async fn unsubscribe(&self, uuid: Uuid) -> Result<(), Error> {
        // Cleanup remains possible after an uncertain/canceled subscribe. Never
        // turn an unusable connection back into a healthy one during cleanup.
        let mut state = self.state.try_lock().map_err(|_| Error::Busy)?;
        if state.lease.is_none() {
            return Err(Error::Transport("Bluetooth session already closed".into()));
        }
        if self.saved.is_some() && self.verified.get().is_none() {
            return Err(Error::Unsupported);
        }
        let c = self
            .catalog
            .subscription(uuid, false)
            .or_else(|_| self.catalog.subscription(uuid, true))?;
        let healthy = state.usable;
        state.usable = false;
        self.bounded(uuid, self.peer.unsubscribe(c)).await?;
        self.inbox.lock().await.unsubscribe(uuid);
        state.usable = healthy;
        Ok(())
    }
}
