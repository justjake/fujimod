use crate::{
    Container, Error, Result, Transport,
    container::{HEADER_LEN, Header},
};
use futures_lite::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// PTP containers on a byte stream, framed by the little-endian length field.
pub struct StreamTransport<S> {
    stream: S,
}

impl<S> StreamTransport<S> {
    pub fn new(stream: S) -> Self {
        Self { stream }
    }

    pub fn into_inner(self) -> S {
        self.stream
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
        self.stream.read_exact(&mut bytes).await.map_err(io_error)?;
        let header = Header::decode(&bytes)?;
        let length = header.length - HEADER_LEN;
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
