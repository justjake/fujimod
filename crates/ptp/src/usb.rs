use crate::{
    Container, ContainerKind, Error, Result, StreamingTransport, Transport,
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
    /// OUT endpoint packet size in bytes, a nonzero divisor of 1 MiB.
    fn packet_size(&self) -> usize;
    /// IN endpoint packet size, if different from OUT.
    fn input_packet_size(&self) -> usize {
        self.packet_size()
    }
    /// Payload limit for collected replies. Streaming transfers use the sink's
    /// own limit instead. The transport also needs one bulk transfer buffer.
    fn max_buffered_payload(&self) -> usize {
        64 * 1024 * 1024
    }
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
        let packet = checked_packet(self.pipe.packet_size())?;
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
        let mut collector = Collected {
            limit: self.pipe.max_buffered_payload(),
            container: None,
        };
        self.receive_into(&mut collector).await?;
        collector
            .container
            .ok_or_else(|| Error::Protocol("missing USB header".into()))
    }
}

struct Collected {
    limit: usize,
    container: Option<Container<Vec<u8>>>,
}
impl crate::ChunkSink for Collected {
    fn begin(&mut self, header: Container<usize>) -> Result<()> {
        let limit = match header.kind {
            ContainerKind::Response | ContainerKind::Command => 20,
            ContainerKind::Event => 12,
            ContainerKind::Data => self.limit,
        };
        if header.payload > limit {
            return Err(Error::Protocol(
                "USB container exceeds buffered payload limit".into(),
            ));
        }
        let mut payload = Vec::new();
        payload
            .try_reserve_exact(header.payload)
            .map_err(|_| Error::Protocol("USB payload allocation failed".into()))?;
        self.container = Some(Container {
            kind: header.kind,
            code: header.code,
            transaction: header.transaction,
            payload,
        });
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.container
            .as_mut()
            .expect("USB header precedes payload")
            .payload
            .extend_from_slice(bytes);
        Ok(())
    }
}

fn checked_packet(packet: usize) -> Result<usize> {
    if packet == 0 || packet > CHUNK || !CHUNK.is_multiple_of(packet) {
        return Err(Error::Protocol("invalid USB endpoint packet size".into()));
    }
    Ok(packet)
}
impl<P: UsbPipe> crate::StreamingTransport for UsbTransport<P> {
    async fn receive_into<S: crate::ChunkSink>(&mut self, sink: &mut S) -> Result<()> {
        let packet = checked_packet(self.pipe.input_packet_size())?;
        let first = self.pipe.read(CHUNK).await.map_err(Error::Transport)?;
        if first.len() > CHUNK {
            return Err(Error::Protocol("USB read exceeded request".into()));
        }
        let header = Header::decode(&first)?;
        let mut remaining = if header.length == u32::MAX as usize {
            let unknown = header.with_payload(());
            if unknown.kind != ContainerKind::Data || !matches!(unknown.code, 0 | crate::GET_OBJECT)
            {
                return Err(Error::Protocol("invalid USB length sentinel".into()));
            }
            sink.begin_unknown(unknown)?
        } else {
            let payload = header.length - HEADER_LEN;
            sink.begin(header.with_payload(payload))?;
            payload as u64
        };
        let mut chunk = first;
        let mut skip = HEADER_LEN;
        let mut request = CHUNK;
        loop {
            let payload = &chunk[skip..];
            if chunk.len() > request || payload.len() as u64 > remaining {
                return Err(Error::Protocol("USB data phase overrun".into()));
            }
            remaining -= payload.len() as u64;
            // A completed read shorter than its requested transfer has already
            // consumed a terminating short packet or ZLP. Do not read the next
            // container to fill in a truncated data phase.
            let short = chunk.len() < request;
            if short && remaining != 0 {
                return Err(Error::Protocol(
                    "USB short packet ended data phase early".into(),
                ));
            }
            sink.write(payload)?;
            if remaining == 0 {
                if !short
                    && !self
                        .pipe
                        .read(packet)
                        .await
                        .map_err(Error::Transport)?
                        .is_empty()
                {
                    return Err(Error::Protocol("expected USB zero-length packet".into()));
                }
                return Ok(());
            }
            request = (remaining.min(CHUNK as u64) as usize).div_ceil(packet) * packet;
            skip = 0;
            chunk = self.pipe.read(request).await.map_err(Error::Transport)?;
        }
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
        let packet = checked_packet(self.pipe.packet_size())?;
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
