use crate::{ContainerKind, Error, Result, Transport, container::Header};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub code: u16,
    pub transaction: u32,
    pub params: Vec<u32>,
}

impl Event {
    /// Decode a complete USB interrupt packet, including its container header.
    pub fn parse(packet: &[u8]) -> Result<Self> {
        if !(12..=24).contains(&packet.len()) {
            return Err(Error::Protocol(
                "USB event must contain 12..24 bytes".into(),
            ));
        }
        let header = Header::decode(packet)?;
        if header.length != packet.len() {
            return Err(Error::Protocol("invalid event length".into()));
        }
        Self::from_container(header.with_payload(&packet[super::container::HEADER_LEN..]))
    }

    pub(crate) fn from_container<P: AsRef<[u8]>>(c: crate::Container<P>) -> Result<Self> {
        let (words, tail) = c.payload.as_ref().as_chunks::<4>();
        if c.kind != ContainerKind::Event || words.len() > 3 || !tail.is_empty() {
            return Err(Error::Protocol("invalid event container".into()));
        }
        Ok(Self {
            code: c.code,
            transaction: c.transaction,
            params: words.iter().copied().map(u32::from_le_bytes).collect(),
        })
    }
}

/// Independently scheduled USB interrupt endpoint or dedicated event stream.
#[allow(async_fn_in_trait)]
pub trait EventSource {
    async fn next_event(&mut self) -> Result<Event>;
}
impl<T: Transport> EventSource for T {
    async fn next_event(&mut self) -> Result<Event> {
        Event::from_container(self.receive().await?)
    }
}

/// Standard PTP 1.0 event meanings. The original Event remains available to the
/// caller, including its transaction ID; vendor/unknown events retain all fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    CancelTransaction,
    ObjectAdded { handle: u32 },
    ObjectRemoved { handle: u32 },
    StoreAdded { storage: u32 },
    StoreRemoved { storage: u32 },
    DevicePropChanged { property: u16 },
    ObjectInfoChanged { handle: u32 },
    DeviceInfoChanged,
    RequestObjectTransfer { handle: u32 },
    StoreFull { storage: u32 },
    DeviceReset,
    StorageInfoChanged { storage: u32 },
    CaptureComplete,
    UnreportedStatus,
    Unknown(Event),
}
impl Event {
    /// Interpret known codes with exact standard parameter counts. Malformed
    /// known events return an error, without destroying the raw event. No event
    /// confirms a downloaded/saved photo or supplies an exposure-setting value.
    pub fn kind(&self) -> Result<EventKind> {
        if self.params.len() > 3 {
            return Err(Error::Protocol("too many event parameters".into()));
        }
        let count = match self.code {
            0x4001 | 0x4008 | 0x400b | 0x400d | 0x400e => 0,
            0x4002..=0x4007 | 0x4009 | 0x400a | 0x400c => 1,
            _ => return Ok(EventKind::Unknown(self.clone())),
        };
        if self.params.len() != count {
            return Err(Error::Protocol(
                "invalid standard event parameter count".into(),
            ));
        }
        let param = self.params.first().copied().unwrap_or(0);
        Ok(match self.code {
            0x4001 => EventKind::CancelTransaction,
            0x4002 => EventKind::ObjectAdded { handle: param },
            0x4003 => EventKind::ObjectRemoved { handle: param },
            0x4004 => EventKind::StoreAdded { storage: param },
            0x4005 => EventKind::StoreRemoved { storage: param },
            0x4006 => EventKind::DevicePropChanged {
                property: u16::try_from(param)
                    .map_err(|_| Error::Protocol("event property code exceeds u16".into()))?,
            },
            0x4007 => EventKind::ObjectInfoChanged { handle: param },
            0x4008 => EventKind::DeviceInfoChanged,
            0x4009 => EventKind::RequestObjectTransfer { handle: param },
            0x400a => EventKind::StoreFull { storage: param },
            0x400b => EventKind::DeviceReset,
            0x400c => EventKind::StorageInfoChanged { storage: param },
            0x400d => EventKind::CaptureComplete,
            0x400e => EventKind::UnreportedStatus,
            _ => unreachable!(),
        })
    }
}

/// A caller-owned USB interrupt IN endpoint, separate from the bulk transport.
/// Read one complete interrupt transfer into the provided 24-byte buffer. The
/// adapter must report truncation/overflow, enforce a deadline and cancel any
/// outstanding native read before returning or dropping a read future. Do not
/// return a fragment, silently truncate a larger event, or concatenate transfers.
#[allow(async_fn_in_trait)]
pub trait UsbInterruptPipe {
    async fn read_interrupt(&mut self, buffer: &mut [u8]) -> std::result::Result<usize, String>;
}
/// Bounded standard USB event reader. Cancellation or any malformed/failed read
/// poisons this reader because an event may have been consumed. Reestablish the
/// endpoint/session explicitly rather than silently resuming a possibly gapped stream.
pub struct UsbEventReader<P> {
    pipe: P,
    ready: bool,
}
impl<P> UsbEventReader<P> {
    pub fn new(pipe: P) -> Self {
        Self { pipe, ready: true }
    }
    pub fn is_usable(&self) -> bool {
        self.ready
    }
    /// Extraction does not repair a canceled native transfer or recover lost events.
    pub fn into_inner(self) -> P {
        self.pipe
    }
}
impl<P: UsbInterruptPipe> EventSource for UsbEventReader<P> {
    async fn next_event(&mut self) -> Result<Event> {
        if !self.ready {
            return Err(Error::Protocol("USB event reader requires recovery".into()));
        }
        self.ready = false;
        let mut packet = [0u8; 24];
        let length = self
            .pipe
            .read_interrupt(&mut packet)
            .await
            .map_err(Error::Transport)?;
        if length > packet.len() {
            return Err(Error::Protocol("oversized USB interrupt event".into()));
        }
        let event = Event::parse(&packet[..length])?;
        self.ready = true;
        Ok(event)
    }
}
