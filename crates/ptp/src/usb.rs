use crate::{
    Container, Error, Result, Transport,
    container::{HEADER_LEN, Header},
};

/// Whole packets for every supported bulk endpoint packet size.
const CHUNK: usize = 1 << 20;

/// The bulk endpoint pair of a claimed still-image interface.
#[allow(async_fn_in_trait)]
pub trait UsbPipe {
    /// Writes one bulk transfer. An empty slice sends a zero-length packet.
    async fn write(&mut self, bytes: &[u8]) -> std::result::Result<(), String>;
    /// Reads one bulk transfer of at most `maximum` bytes.
    async fn read(&mut self, maximum: usize) -> std::result::Result<Vec<u8>, String>;
    /// The endpoint packet size in bytes, a nonzero divisor of 1 MiB.
    fn packet_size(&self) -> usize;
}

/// PTP containers over a USB bulk endpoint pair.
pub struct UsbTransport<P> {
    pipe: P,
}

impl<P> UsbTransport<P> {
    pub fn new(pipe: P) -> Self {
        Self { pipe }
    }

    pub fn into_inner(self) -> P {
        self.pipe
    }
}

impl<P: UsbPipe> Transport for UsbTransport<P> {
    async fn send(&mut self, container: Container<&[u8]>) -> Result<()> {
        let header = container.encode_header()?;
        let (first_payload, rest) = container
            .payload
            .split_at(container.payload.len().min(CHUNK - HEADER_LEN));
        let mut first = Vec::with_capacity(HEADER_LEN + first_payload.len());
        first.extend_from_slice(&header);
        first.extend_from_slice(first_payload);
        self.pipe.write(&first).await.map_err(Error::Transport)?;
        for chunk in rest.chunks(CHUNK) {
            self.pipe.write(chunk).await.map_err(Error::Transport)?;
        }
        // A transfer that fills its last packet ends with a zero-length packet.
        if (HEADER_LEN + container.payload.len()).is_multiple_of(self.pipe.packet_size()) {
            self.pipe.write(&[]).await.map_err(Error::Transport)?;
        }
        Ok(())
    }

    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        let packet = self.pipe.packet_size();
        let mut bytes = self.pipe.read(CHUNK).await.map_err(Error::Transport)?;
        // A transfer ends early at a short or zero-length packet; one that
        // filled its whole request leaves a terminating zero-length packet unread.
        let mut filled = bytes.len() == CHUNK;
        let header = Header::decode(&bytes)?;
        let length = header.length;
        while bytes.len() < length {
            let request = CHUNK.min(length - bytes.len()).div_ceil(packet) * packet;
            let more = self.pipe.read(request).await.map_err(Error::Transport)?;
            if more.is_empty() {
                return Err(Error::Protocol("data phase ended early".into()));
            }
            filled = more.len() == request;
            bytes.extend_from_slice(&more);
        }
        if bytes.len() != length {
            return Err(Error::Protocol(format!(
                "{} bytes for a {length}-byte container",
                bytes.len()
            )));
        }
        if filled && length.is_multiple_of(packet) {
            let zlp = self.pipe.read(packet).await.map_err(Error::Transport)?;
            if !zlp.is_empty() {
                return Err(Error::Protocol("expected a zero-length packet".into()));
            }
        }
        Ok(header.with_payload(bytes.split_off(HEADER_LEN)))
    }
}
