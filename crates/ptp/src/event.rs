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
