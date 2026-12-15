//! Single-consumer notification routing. The connection owner poisons/disconnects
//! the transport after any routing error; this object never retries a lost value.
use crate::camera::bluetooth::{Error, Uuid};
use btleplug::api::ValueNotification;
use futures_lite::{Stream, StreamExt, future::poll_once};
use std::{
    collections::{BTreeMap, VecDeque},
    pin::Pin,
    time::Duration,
};

// Bluetooth ATT attributes are at most 512 octets. Queue capacity counts values,
// so this also bounds retained payload bytes independently of camera behavior.
const MAX_VALUE_BYTES: usize = 512;
const MAX_SUBSCRIPTIONS: usize = 128;
const MAX_EVENTS_PER_WAIT: usize = 256;

pub(super) struct Inbox {
    stream: Pin<Box<dyn Stream<Item = ValueNotification> + Send>>,
    subscriptions: BTreeMap<Uuid, (Uuid, bool, VecDeque<Vec<u8>>)>,
    queued: usize,
    capacity: usize,
}
impl Inbox {
    pub(super) fn new(
        stream: Pin<Box<dyn Stream<Item = ValueNotification> + Send>>,
        capacity: usize,
    ) -> Self {
        Self {
            stream,
            subscriptions: BTreeMap::new(),
            queued: 0,
            capacity,
        }
    }

    /// Record only a peripheral subscription that has already succeeded.
    pub(super) fn subscribe(
        &mut self,
        uuid: Uuid,
        service: Uuid,
        indication: bool,
    ) -> Result<(), Error> {
        if self.subscribed(uuid, service, indication)? {
            return Ok(());
        }
        if self.subscriptions.len() == MAX_SUBSCRIPTIONS {
            return Err(Error::Limit);
        }
        self.subscriptions
            .insert(uuid, (service, indication, VecDeque::new()));
        Ok(())
    }

    pub(super) fn subscribed(
        &self,
        uuid: Uuid,
        service: Uuid,
        indication: bool,
    ) -> Result<bool, Error> {
        match self.subscriptions.get(&uuid) {
            Some((existing, mode, _)) if *existing == service && *mode == indication => Ok(true),
            Some(_) => Err(Error::Malformed("subscription service or mode mismatch")),
            None => Ok(false),
        }
    }

    /// Remove only after the platform acknowledges unsubscribe.
    pub(super) fn unsubscribe(&mut self, uuid: Uuid) {
        if let Some((_, _, queue)) = self.subscriptions.remove(&uuid) {
            self.queued -= queue.len();
        }
    }

    /// Before enabling a new subscription, discard buffered unsubscribed traffic.
    /// Platform events have no generation ID, so events delivered later cannot
    /// be distinguished from new events. A non-quiescent stream fails closed.
    pub(super) async fn drain(&mut self) -> Result<(), Error> {
        // Route all active values through the normal bounded receive loop.
        // With no target UUID it can only pend or return an error.
        match poll_once(self.receive(&[])).await {
            None => Ok(()),
            Some(result) => result.map(drop),
        }
    }

    pub(super) async fn next(
        &mut self,
        uuid: Uuid,
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>, Error> {
        Ok(self
            .next_any(&[uuid], timeout)
            .await?
            .map(|(_, value)| value))
    }

    pub(super) async fn next_any(
        &mut self,
        wanted: &[Uuid],
        timeout: Duration,
    ) -> Result<Option<(Uuid, Vec<u8>)>, Error> {
        for uuid in wanted {
            if !self.subscriptions.contains_key(uuid) {
                return Err(Error::Missing(*uuid));
            }
        }
        for uuid in wanted {
            let (_, _, queue) = self
                .subscriptions
                .get_mut(uuid)
                .expect("validated subscription");
            if let Some(value) = queue.pop_front() {
                self.queued -= 1;
                return Ok(Some((*uuid, value)));
            }
        }
        if wanted.is_empty() {
            return Ok(None);
        }
        if timeout.is_zero() {
            return match poll_once(self.receive(wanted)).await {
                Some(result) => result,
                None => Ok(None),
            };
        }
        // Reject unrepresentable deadlines rather than panicking in Tokio.
        let deadline = tokio::time::Instant::now()
            .checked_add(timeout)
            .ok_or(Error::Invalid("notification timeout"))?;
        match tokio::time::timeout_at(deadline, self.receive(wanted)).await {
            Ok(result) => result,
            Err(_) => Ok(None),
        }
    }

    async fn receive(&mut self, wanted: &[Uuid]) -> Result<Option<(Uuid, Vec<u8>)>, Error> {
        for _ in 0..MAX_EVENTS_PER_WAIT {
            let notification = self
                .stream
                .next()
                .await
                .ok_or_else(|| Error::Transport("notification stream ended".into()))?;
            if notification.value.len() > MAX_VALUE_BYTES {
                return Err(Error::Limit);
            }
            let Some((service, _, queue)) = self.subscriptions.get_mut(&notification.uuid) else {
                // Ignore unsubscribed traffic, but count it against the work bound.
                continue;
            };
            if *service != notification.service_uuid {
                return Err(Error::Malformed("notification service mismatch"));
            }
            if wanted.contains(&notification.uuid) {
                return Ok(Some((notification.uuid, notification.value)));
            }
            if self.queued >= self.capacity {
                return Err(Error::Limit);
            }
            queue.push_back(notification.value);
            self.queued += 1;
        }
        // Even an always-ready irrelevant stream must not monopolize the executor.
        Err(Error::Limit)
    }
}
