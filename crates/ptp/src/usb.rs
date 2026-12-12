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
        let packet = checked_packet(&self.pipe)?;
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
        if (HEADER_LEN + container.payload.len()).is_multiple_of(packet) {
            self.pipe.write(&[]).await.map_err(Error::Transport)?;
        }
        Ok(())
    }

    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        let packet = checked_packet(&self.pipe)?;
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

fn checked_packet<P: UsbPipe>(pipe: &P) -> Result<usize> {
    let packet = pipe.packet_size();
    if packet == 0 || packet > CHUNK || !CHUNK.is_multiple_of(packet) {
        return Err(Error::Protocol("invalid USB endpoint packet size".into()));
    }
    Ok(packet)
}
impl<P: UsbPipe> crate::StreamingTransport for UsbTransport<P> {
    async fn receive_into<S: crate::ChunkSink>(&mut self, sink: &mut S) -> Result<()> {
        let packet = checked_packet(&self.pipe)?;
        let first = self.pipe.read(CHUNK).await.map_err(Error::Transport)?;
        if first.len() > CHUNK {
            return Err(Error::Protocol("USB read exceeded request".into()));
        }
        let header = Header::decode(&first)?;
        let total = header.length;
        if first.len() > total {
            return Err(Error::Protocol("USB container overrun".into()));
        }
        let mut received = first.len();
        let mut filled = first.len() == CHUNK;
        sink.begin(header.with_payload(total - HEADER_LEN))?;
        sink.write(&first[HEADER_LEN..])?;
        while received < total {
            if !received.is_multiple_of(packet) {
                return Err(Error::Protocol(
                    "USB short packet ended data phase early".into(),
                ));
            }
            let request = CHUNK.min(total - received).div_ceil(packet) * packet;
            let bytes = self.pipe.read(request).await.map_err(Error::Transport)?;
            if bytes.is_empty() || bytes.len() > request || bytes.len() > total - received {
                return Err(Error::Protocol("USB data phase length mismatch".into()));
            }
            filled = bytes.len() == request;
            received += bytes.len();
            sink.write(&bytes)?;
        }
        if filled
            && total.is_multiple_of(packet)
            && !self
                .pipe
                .read(packet)
                .await
                .map_err(Error::Transport)?
                .is_empty()
        {
            return Err(Error::Protocol("expected USB zero-length packet".into()));
        }
        Ok(())
    }
    async fn send_from<R: futures_lite::io::AsyncRead + Unpin>(
        &mut self,
        kind: crate::ContainerKind,
        code: u16,
        transaction: u32,
        length: u32,
        source: &mut R,
    ) -> Result<()> {
        use futures_lite::io::AsyncReadExt;
        let packet = checked_packet(&self.pipe)?;
        let header = crate::streaming::header(kind, code, transaction, length)?;
        let mut buffer = vec![0; CHUNK];
        buffer[..HEADER_LEN].copy_from_slice(&header);
        let first = (length as usize).min(CHUNK - HEADER_LEN);
        source
            .read_exact(&mut buffer[HEADER_LEN..HEADER_LEN + first])
            .await
            .map_err(|e| Error::Transport(e.to_string()))?;
        self.pipe
            .write(&buffer[..HEADER_LEN + first])
            .await
            .map_err(Error::Transport)?;
        let mut remaining = length as usize - first;
        while remaining > 0 {
            let n = remaining.min(CHUNK);
            source
                .read_exact(&mut buffer[..n])
                .await
                .map_err(|e| Error::Transport(e.to_string()))?;
            self.pipe
                .write(&buffer[..n])
                .await
                .map_err(Error::Transport)?;
            remaining -= n;
        }
        if (length as usize + HEADER_LEN).is_multiple_of(packet) {
            self.pipe.write(&[]).await.map_err(Error::Transport)?
        }
        Ok(())
    }
}
