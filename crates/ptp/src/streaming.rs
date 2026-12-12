//! Bounded container streaming. Sink failures cancel the transaction; reconnect
//! before reuse. Dropping a session streaming future has the same requirement.
use crate::{Container, ContainerKind, Error, Result, Transport};
use futures_lite::io::AsyncRead;
/// A caller-owned sink. `begin` runs before payload delivery and may reject the
/// header. Returning an error from either method aborts without draining data.
pub trait ChunkSink {
    fn begin(&mut self, header: Container<usize>) -> Result<()>;
    /// USB GetObject may use a length sentinel. Accept only when an independent
    /// source establishes the exact payload length. Check application limits
    /// here before returning the length. No ordinary begin call follows.
    fn begin_unknown(&mut self, _: Container<()>) -> Result<u64> {
        Err(Error::Protocol(
            "unknown data length requires an exact object size".into(),
        ))
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()>;
}
#[allow(async_fn_in_trait)]
pub trait StreamingTransport: Transport {
    async fn receive_into<S: ChunkSink>(&mut self, sink: &mut S) -> Result<()>;
    /// Read exactly `length` bytes; leave later source bytes untouched.
    async fn send_from<R: AsyncRead + Unpin>(
        &mut self,
        kind: ContainerKind,
        code: u16,
        transaction: u32,
        length: u32,
        source: &mut R,
    ) -> Result<()>;
}
pub(crate) fn header(
    kind: ContainerKind,
    code: u16,
    transaction: u32,
    length: u32,
) -> Result<[u8; 12]> {
    let total = length
        .checked_add(12)
        .ok_or_else(|| Error::Protocol("streamed container too large".into()))?;
    let mut out = [0; 12];
    out[..4].copy_from_slice(&total.to_le_bytes());
    out[4..6].copy_from_slice(&(kind as u16).to_le_bytes());
    out[6..8].copy_from_slice(&code.to_le_bytes());
    out[8..].copy_from_slice(&transaction.to_le_bytes());
    Ok(out)
}
