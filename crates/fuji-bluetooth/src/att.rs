//! A virtual phone on a connected LE link with bearer-provided security. This adapter runs
//! synchronously on a simulator worker and uses the bearer's virtual clock.
//! It expects a static GATT database for the lifetime of the link.
//!
//! Async trait methods execute synchronously on the simulator worker. A pending
//! bearer receive cannot be interrupted by dropping its future or polling a
//! cancellation future. Background synchronization should use short wait budgets
//! and run off the application's executor thread. Value waits use the caller's
//! budget, while ATT requests use the configured link timeout. Zero-time waits
//! drain immediately available events without advancing virtual time, bounded
//! by the event queue limit. Interleaved values remain queued for their consumer.
use super::{Error, GattClient, Uuid};
use async_trait::async_trait;
use std::{collections::VecDeque, sync::Mutex, time::Duration};

/// One exclusive connection. Frames include the basic L2CAP header. Route
/// other channels separately. Sending must be bounded and nonblocking.
/// Receive advances virtual time until a frame arrives or the budget expires.
/// A zero budget polls once. Return an error on loss of the link.
pub trait Bearer: Send {
    fn send(&mut self, frame: Vec<u8>) -> Result<(), Error>;
    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Error>;
    fn now(&self) -> Duration;
    /// Establish link security within the supplied budget. Return success only
    /// after the backend acknowledges security on this connection. Backends
    /// without security support refuse by default.
    fn secure(&mut self, _timeout: Duration) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
}

pub struct Client<B> {
    link: Mutex<Link<B>>,
    mtu: usize,
}
struct Link<B> {
    io: B,
    mtu: usize,
    timeout: Duration,
    characteristics: Vec<Characteristic>,
    events: VecDeque<(u16, Vec<u8>)>,
    failed: bool,
}

#[derive(Clone, Copy)]
struct Characteristic {
    uuid: Uuid,
    properties: u8,
    handle: u16,
    end: u16,
}

const MAX_EVENTS: usize = 128;
const MAX_ATTRIBUTES: usize = 4096;
const MAX_VALUE: usize = 512;

fn word(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}
fn uuid(bytes: &[u8]) -> Uuid {
    if bytes.len() == 2 {
        Uuid::from_u128((u128::from(word(bytes)) << 96) | 0x0000_0000_0000_1000_8000_0080_5f9b_34fb)
    } else {
        Uuid::from_u128(u128::from_le_bytes(bytes.try_into().expect("128-bit UUID")))
    }
}
fn range_request(op: u8, start: u16, end: u16) -> Vec<u8> {
    let mut pdu = vec![op];
    pdu.extend(start.to_le_bytes());
    pdu.extend(end.to_le_bytes());
    pdu
}

impl<B: Bearer> Client<B> {
    /// Exchange MTUs and enumerate all characteristic declarations, including
    /// 16-bit UUIDs. The timeout applies to each ATT request.
    pub fn discover(io: B, mtu: u16, timeout: Duration) -> Result<Self, Error> {
        if !(23..=517).contains(&mtu) || timeout.is_zero() || timeout > Duration::from_secs(30) {
            return Err(Error::Invalid("ATT MTU or request timeout"));
        }
        let mut link = Link {
            io,
            mtu: 23,
            timeout,
            characteristics: Vec::new(),
            events: VecDeque::new(),
            failed: false,
        };
        let [lo, hi] = mtu.to_le_bytes();
        let response = link.request(&[2, lo, hi])?;
        if response.len() != 3 || !(23..=517).contains(&word(&response[1..])) {
            return Err(Error::Malformed("Exchange MTU response"));
        }
        link.mtu = usize::from(mtu.min(word(&response[1..])));
        link.discover()?;
        Ok(Self {
            mtu: link.mtu,
            link: Mutex::new(link),
        })
    }

    pub fn into_inner(self) -> B {
        self.link.into_inner().unwrap_or_else(|e| e.into_inner()).io
    }

    fn access<T>(&self, f: impl FnOnce(&mut Link<B>) -> Result<T, Error>) -> Result<T, Error> {
        let mut link = self.link.try_lock().map_err(|_| Error::Busy)?;
        if link.failed {
            return Err(Error::Transport("ATT connection requires reconnect".into()));
        }
        let result = f(&mut link);
        if let Err(e) = &result
            && !matches!(
                e,
                Error::Missing(_) | Error::Invalid(_) | Error::Unsupported
            )
        {
            link.failed = true;
        }
        result
    }
}

impl<B: Bearer> Link<B> {
    fn send(&mut self, pdu: &[u8]) -> Result<(), Error> {
        let mut frame = Vec::with_capacity(pdu.len() + 4);
        frame.extend((pdu.len() as u16).to_le_bytes());
        frame.extend([4, 0]);
        frame.extend(pdu);
        self.io.send(frame)
    }

    fn receive(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Error> {
        let Some(mut frame) = self.io.receive(timeout)? else {
            return Ok(None);
        };
        if frame.len() < 5
            || frame.len() > self.mtu + 4
            || usize::from(word(&frame)) + 4 != frame.len()
            || frame[2..4] != [4, 0]
        {
            return Err(Error::Malformed("ATT frame"));
        }
        frame.drain(..4);
        Ok(Some(frame))
    }

    fn event(&mut self, pdu: &[u8]) -> Result<(), Error> {
        if !matches!(pdu[0], 0x1b | 0x1d) || !(3..=MAX_VALUE + 3).contains(&pdu.len()) {
            return Err(Error::Malformed("ATT notification or indication"));
        }
        let handle = word(&pdu[1..]);
        let property = if pdu[0] == 0x1d { 0x20 } else { 0x10 };
        if !self
            .characteristics
            .iter()
            .any(|c| c.handle == handle && c.properties & property != 0)
        {
            return Err(Error::Malformed("unexpected ATT event handle"));
        }
        if self.events.len() >= MAX_EVENTS {
            return Err(Error::Limit);
        }
        if pdu[0] == 0x1d {
            self.send(&[0x1e])?;
        }
        self.events.push_back((handle, pdu[3..].to_vec()));
        Ok(())
    }

    /// Only one outstanding request on this fixed bearer. A failed exchange
    /// invalidates the link so a late reply cannot satisfy a later request.
    fn request(&mut self, pdu: &[u8]) -> Result<Vec<u8>, Error> {
        self.failed = true;
        let deadline = self.io.now().saturating_add(self.timeout);
        self.send(pdu)?;
        loop {
            let remaining = deadline.saturating_sub(self.io.now());
            let response = self
                .receive(remaining)?
                .ok_or_else(|| Error::Transport("ATT response timeout".into()))?;
            if matches!(response[0], 0x1b | 0x1d) {
                self.event(&response)?;
                continue;
            }
            if response[0] == 1 {
                if response.len() != 5 || response[1] != pdu[0] || response[4] == 0 {
                    return Err(Error::Malformed("ATT error response"));
                }
                let handle = word(&response[2..]);
                if matches!(pdu[0], 4 | 8) && response[4] == 0x0a && handle == word(&pdu[1..]) {
                    self.failed = false;
                    return Ok(Vec::new());
                }
                if pdu[0] == 0x0c
                    && (response[4] == 7
                        || (response[4] == 0x0b && usize::from(word(&pdu[3..])) == self.mtu - 1))
                    && handle == word(&pdu[1..])
                {
                    self.failed = false;
                    return Ok(Vec::new());
                }
                return Err(Error::Transport(format!(
                    "ATT error {:#04x} for opcode {:#04x} at {handle:#06x}",
                    response[4], pdu[0]
                )));
            }
            if response[0] != pdu[0] + 1 {
                return Err(Error::Malformed("unexpected ATT response"));
            }
            self.failed = false;
            return Ok(response);
        }
    }

    fn discover(&mut self) -> Result<(), Error> {
        let mut start = 1;
        loop {
            let mut query = range_request(8, start, u16::MAX);
            query.extend([3, 0x28]);
            let response = self.request(&query)?;
            if response.is_empty() {
                return Ok(());
            }
            let size = usize::from(
                *response
                    .get(1)
                    .ok_or(Error::Malformed("ATT declaration list"))?,
            );
            if !matches!(size, 7 | 21)
                || response.len() == 2
                || !(response.len() - 2).is_multiple_of(size)
            {
                return Err(Error::Malformed("ATT declaration size"));
            }
            for row in response[2..].chunks_exact(size) {
                let declaration = word(row);
                let handle = word(&row[3..]);
                if declaration < start || handle <= declaration {
                    return Err(Error::Malformed("ATT declaration order"));
                }
                if let Some(c) = self.characteristics.last_mut() {
                    if declaration <= c.handle {
                        return Err(Error::Malformed("overlapping ATT handles"));
                    }
                    c.end = declaration - 1;
                }
                if self.characteristics.len() >= MAX_ATTRIBUTES {
                    return Err(Error::Limit);
                }
                self.characteristics.push(Characteristic {
                    uuid: uuid(&row[5..]),
                    properties: row[2],
                    handle,
                    end: u16::MAX,
                });
                start = declaration + 1;
            }
        }
    }

    fn find(&self, id: Uuid) -> Result<Option<Characteristic>, Error> {
        let mut matches = self.characteristics.iter().filter(|c| c.uuid == id);
        let first = matches.next().copied();
        if matches.next().is_some() {
            return Err(Error::Malformed("ambiguous ATT characteristic UUID"));
        }
        Ok(first)
    }
    fn require(&self, id: Uuid, property: u8) -> Result<Characteristic, Error> {
        let c = self.find(id)?.ok_or(Error::Missing(id))?;
        if c.properties & property == 0 {
            return Err(Error::Unsupported);
        }
        Ok(c)
    }

    fn cccd(&mut self, c: Characteristic) -> Result<u16, Error> {
        let mut last = c.handle;
        for _ in 0..MAX_ATTRIBUTES {
            if last >= c.end {
                return Err(Error::Unsupported);
            }
            let response = self.request(&range_request(4, last + 1, c.end))?;
            if response.is_empty() {
                return Err(Error::Unsupported);
            }
            let size = match response.get(1) {
                Some(1) => 4,
                Some(2) => 18,
                _ => return Err(Error::Malformed("ATT descriptor format")),
            };
            if response.len() == 2 || !(response.len() - 2).is_multiple_of(size) {
                return Err(Error::Malformed("ATT descriptor size"));
            }
            let mut found = None;
            for row in response[2..].chunks_exact(size) {
                let handle = word(row);
                if handle <= last || handle > c.end {
                    return Err(Error::Malformed("ATT descriptor order"));
                }
                last = handle;
                let kind = uuid(&row[2..]);
                if [uuid(&[0, 0x28]), uuid(&[1, 0x28]), uuid(&[3, 0x28])].contains(&kind) {
                    return found.ok_or(Error::Unsupported);
                }
                if kind == uuid(&[2, 0x29]) && found.replace(handle).is_some() {
                    return Err(Error::Malformed("duplicate ATT client configuration"));
                }
            }
            if let Some(handle) = found {
                return Ok(handle);
            }
        }
        Err(Error::Limit)
    }

    fn write(&mut self, handle: u16, value: &[u8]) -> Result<(), Error> {
        let mut pdu = vec![0x12];
        pdu.extend(handle.to_le_bytes());
        pdu.extend(value);
        if self.request(&pdu)? != [0x13] {
            return Err(Error::Malformed("ATT write response"));
        }
        Ok(())
    }
}

#[async_trait]
impl<B: Bearer> GattClient for Client<B> {
    async fn has(&self, id: Uuid) -> Result<bool, Error> {
        self.access(|l| Ok(l.find(id)?.is_some()))
    }
    async fn secure(&self) -> Result<(), Error> {
        self.access(|l| l.io.secure(l.timeout))
    }
    async fn read(&self, id: Uuid) -> Result<Vec<u8>, Error> {
        self.access(|l| {
            let handle = l.require(id, 2)?.handle;
            let [lo, hi] = handle.to_le_bytes();
            let mut value = Vec::new();
            let mut query = vec![0x0a, lo, hi];
            loop {
                let response = l.request(&query)?;
                if response.is_empty() {
                    return Ok(value);
                }
                value.extend(&response[1..]);
                if value.len() > MAX_VALUE {
                    return Err(Error::Malformed("ATT value length"));
                }
                if response.len() < l.mtu || value.len() == MAX_VALUE {
                    return Ok(value);
                }
                query = range_request(0x0c, handle, value.len() as u16);
            }
        })
    }
    async fn write(&self, id: Uuid, value: &[u8]) -> Result<(), Error> {
        if value.len() > self.maximum_write_len() {
            return Err(Error::Invalid("ATT write exceeds MTU"));
        }
        self.access(|l| l.write(l.require(id, 8)?.handle, value))
    }
    async fn subscribe(&self, id: Uuid, indication: bool) -> Result<(), Error> {
        self.access(|l| {
            let c = l.require(id, if indication { 32 } else { 16 })?;
            let handle = l.cccd(c)?;
            l.write(handle, &[if indication { 2 } else { 1 }, 0])
        })
    }
    async fn next_value(&self, id: Uuid, timeout: Duration) -> Result<Option<Vec<u8>>, Error> {
        self.access(|l| {
            let Some(c) = l.find(id)? else {
                return Ok(None);
            };
            let end = l.io.now().saturating_add(timeout);
            loop {
                if let Some(i) = l.events.iter().position(|e| e.0 == c.handle) {
                    return Ok(l.events.remove(i).map(|e| e.1));
                }
                let Some(pdu) = l.receive(end.saturating_sub(l.io.now()))? else {
                    return Ok(None);
                };
                l.event(&pdu)?;
            }
        })
    }
    async fn delay(&self, duration: Duration) -> Result<(), Error> {
        self.access(|l| {
            let end = l.io.now().saturating_add(duration);
            while l.io.now() < end {
                let Some(pdu) = l.receive(end.saturating_sub(l.io.now()))? else {
                    break;
                };
                l.event(&pdu)?;
            }
            Ok(())
        })
    }
    fn maximum_write_len(&self) -> usize {
        (self.mtu - 3).min(MAX_VALUE)
    }
}

#[async_trait]
impl<B: Bearer> crate::background_sync::SyncClient for Client<B> {
    async fn wait_prompt(
        &self,
        config: crate::background_sync::Config,
        location_first: bool,
    ) -> Result<Option<crate::device::SyncRequest>, Error> {
        use crate::{FujiBle, device::SyncRequest};
        self.access(|l| {
            let mut wanted = [
                (config.clock, FujiBle::DATE_SYNC_STATE, SyncRequest::Clock),
                (
                    config.location,
                    FujiBle::GEOTAG_UPDATE,
                    SyncRequest::Location,
                ),
            ];
            if location_first {
                wanted.reverse();
            }
            let mut handles = Vec::with_capacity(2);
            for (enabled, id, kind) in wanted {
                if enabled && let Some(c) = l.find(id)? {
                    handles.push((c.handle, kind));
                }
            }
            if handles.is_empty() {
                return Ok(None);
            }
            let deadline =
                l.io.now()
                    .checked_add(config.wait_timeout)
                    .ok_or(Error::Invalid("notification timeout"))?;
            // One synchronous receive budget covers both prompt handles. Queued
            // values use caller priority and retain FIFO within each handle.
            loop {
                for (handle, kind) in &handles {
                    if let Some(index) = l.events.iter().position(|event| event.0 == *handle) {
                        l.events.remove(index);
                        return Ok(Some(*kind));
                    }
                }
                let Some(pdu) = l.receive(deadline.saturating_sub(l.io.now()))? else {
                    return Ok(None);
                };
                l.event(&pdu)?;
            }
        })
    }

    async fn unsubscribe(&self, id: Uuid) -> Result<(), Error> {
        self.access(|l| {
            let characteristic = l.require(id, 16 | 32)?;
            let descriptor = l.cccd(characteristic)?;
            l.write(descriptor, &[0, 0])?;
            // Include values received while discovering/writing the CCCD, but
            // discard nothing until the peer has acknowledged the zero write.
            l.events
                .retain(|(handle, _)| *handle != characteristic.handle);
            Ok(())
        })
    }
}
