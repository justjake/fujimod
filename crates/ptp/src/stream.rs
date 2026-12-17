use crate::{
    Container, Error, Result, Transport,
    container::{HEADER_LEN, Header},
};
use futures_lite::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// PTP containers on a byte stream, framed by the little-endian length field.
///
/// Either side ends the session with [`END`] in place of a container; a
/// received one reads as [`Error::Ended`].
///
/// Fujifilm cameras drop a data phase that arrives in the same TCP read as its
/// command and then wait for it forever. Each container is written separately;
/// on TCP, keep Nagle's algorithm on (no `TCP_NODELAY`) so the data phase
/// leaves only after the camera acknowledges the command.
pub struct StreamTransport<S> {
    stream: S,
    max_buffered_payload: usize,
}

impl<S> StreamTransport<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            max_buffered_payload: 64 * 1024 * 1024,
        }
    }

    /// Limit the payload of each collected container before reading its body.
    /// Streaming reads use the destination's separate limit.
    pub fn with_max_buffered_payload(mut self, bytes: usize) -> Self {
        self.max_buffered_payload = bytes;
        self
    }

    pub fn into_inner(self) -> S {
        self.stream
    }
}

/// The 8 bytes that end a session on the stream: a length of 8, then `u32::MAX`.
pub const END: [u8; 8] = [8, 0, 0, 0, 0xff, 0xff, 0xff, 0xff];

impl<S: AsyncWrite + Unpin> StreamTransport<S> {
    /// Send [`END`], after which the stream carries nothing more.
    pub async fn end(mut self) -> Result<S> {
        self.stream.write_all(&END).await.map_err(io_error)?;
        self.stream.flush().await.map_err(io_error)?;
        Ok(self.stream)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Transport for StreamTransport<S> {
    async fn send(&mut self, container: Container<&[u8]>) -> Result<()> {
        let header = container.encode_header()?;
        self.stream.write_all(&header).await.map_err(io_error)?;
        self.stream
            .write_all(container.payload)
            .await
            .map_err(io_error)?;
        self.stream.flush().await.map_err(io_error)
    }

    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        let mut bytes = [0; HEADER_LEN];
        self.stream
            .read_exact(&mut bytes[..END.len()])
            .await
            .map_err(io_error)?;
        if bytes[..END.len()] == END {
            return Err(Error::Ended);
        }
        self.stream
            .read_exact(&mut bytes[END.len()..])
            .await
            .map_err(io_error)?;
        let header = Header::decode(&bytes)?;
        let length = header.length - HEADER_LEN;
        if length > self.max_buffered_payload {
            return Err(Error::Protocol(
                "stream container exceeds buffered payload limit".into(),
            ));
        }
        // Grow with the bytes received, so a length field alone cannot force
        // a large allocation.
        let mut payload = Vec::new();
        (&mut self.stream)
            .take(length as u64)
            .read_to_end(&mut payload)
            .await
            .map_err(io_error)?;
        if payload.len() != length {
            return Err(Error::Protocol("stream ended inside a container".into()));
        }
        Ok(header.with_payload(payload))
    }
}

fn io_error(error: std::io::Error) -> Error {
    Error::Transport(error.to_string())
}

impl<S: AsyncRead + AsyncWrite + Unpin> crate::StreamingTransport for StreamTransport<S> {
    async fn receive_into<K: crate::ChunkSink>(&mut self, sink: &mut K) -> Result<()> {
        let mut bytes = [0; HEADER_LEN];
        self.stream
            .read_exact(&mut bytes[..8])
            .await
            .map_err(io_error)?;
        if bytes[..8] == END {
            return Err(Error::Ended);
        }
        self.stream
            .read_exact(&mut bytes[8..])
            .await
            .map_err(io_error)?;
        let header = Header::decode(&bytes)?;
        let mut remaining = header.length - HEADER_LEN;
        sink.begin(header.with_payload(remaining))?;
        let mut buffer = vec![0; 64 * 1024];
        while remaining > 0 {
            let n = remaining.min(buffer.len());
            // Deliver available bytes without waiting for a full scratch buffer.
            let n = self.stream.read(&mut buffer[..n]).await.map_err(io_error)?;
            if n == 0 {
                return Err(Error::Transport("stream ended inside a container".into()));
            }
            sink.write(&buffer[..n])?;
            remaining -= n;
        }
        Ok(())
    }
    async fn send_from<R: AsyncRead + Unpin>(
        &mut self,
        kind: crate::ContainerKind,
        code: u16,
        transaction: u32,
        length: u32,
        source: &mut R,
    ) -> Result<()> {
        let header = crate::streaming::header(kind, code, transaction, length)?;
        self.stream.write_all(&header).await.map_err(io_error)?;
        let mut buffer = vec![0; 64 * 1024];
        let mut remaining = length as usize;
        while remaining > 0 {
            let n = remaining.min(buffer.len());
            source
                .read_exact(&mut buffer[..n])
                .await
                .map_err(io_error)?;
            self.stream
                .write_all(&buffer[..n])
                .await
                .map_err(io_error)?;
            remaining -= n;
        }
        self.stream.flush().await.map_err(io_error)
    }
}
