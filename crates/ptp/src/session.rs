use crate::{
    CLOSE_SESSION, Container, ContainerKind, Error, OPEN_SESSION, RESPONSE_OK, Result,
    SESSION_ALREADY_OPEN, Transport,
};

#[derive(Debug)]
pub struct Reply {
    pub params: Vec<u32>,
    pub data: Vec<u8>,
}

pub struct Session<T> {
    transport: T,
    transaction: u32,
    events: std::collections::VecDeque<crate::Event>,
    pending: bool,
    unused: bool,
}

impl<T: Transport> Session<T> {
    /// Opens session 1. OpenSession itself carries transaction id 0. A
    /// session left open by an interrupted run is reused.
    pub async fn open(transport: T) -> Result<Self> {
        Self::open_at(transport, 0).await
    }

    /// Opens session 1 with OpenSession carrying transaction id `first`;
    /// Fujifilm's Wi-Fi connection starts at 1.
    pub async fn open_at(transport: T, first: u32) -> Result<Self> {
        let mut session = Self {
            transport,
            transaction: first,
            events: Default::default(),
            pending: false,
            unused: false,
        };
        match session.call(OPEN_SESSION, &[1], None).await {
            Ok(_) => {
                session.unused = true;
                Ok(session)
            }
            Err(Error::Response {
                code: SESSION_ALREADY_OPEN,
                ..
            }) => Ok(session),
            Err(e) => Err(e),
        }
    }

    /// Adopt a session already opened by the OS. The caller owns its lifetime.
    pub fn attached(transport: T, next_transaction: u32) -> Self {
        Self {
            transport,
            transaction: next_transaction,
            events: Default::default(),
            pending: false,
            unused: true,
        }
    }
    /// True before the first command following a successful OpenSession, or
    /// immediately after attachment. False for SessionAlreadyOpen and after
    /// any command attempt, including failed or interrupted transfers. On an
    /// attached session the platform is responsible for prior command history.
    pub fn is_unused(&self) -> bool {
        self.unused
    }
    pub fn into_inner(self) -> T {
        self.transport
    }
    pub fn next_transaction(&self) -> u32 {
        self.transaction
    }
    pub fn take_event(&mut self) -> Option<crate::Event> {
        self.events.pop_front()
    }

    pub async fn close(mut self) -> Result<T> {
        self.call(CLOSE_SESSION, &[], None).await?;
        Ok(self.transport)
    }

    async fn start_command(&mut self, operation: u16, params: &[u32]) -> Result<u32> {
        if self.pending {
            return Err(Error::Protocol(
                "unfinished transaction, reconnect before reuse".into(),
            ));
        }
        if params.len() > 5 {
            return Err(Error::Protocol("more than five command parameters".into()));
        }
        self.unused = false;
        self.pending = true;
        let transaction = self.transaction;
        self.transaction = self.transaction.wrapping_add(1);
        let payload: Vec<_> = params.iter().flat_map(|p| p.to_le_bytes()).collect();
        self.transport
            .send(Container {
                kind: ContainerKind::Command,
                code: operation,
                transaction,
                payload: &payload,
            })
            .await?;
        Ok(transaction)
    }

    /// One transaction. `send` is the host-to-device data phase. A device
    /// data phase is collected whenever the device sends one.
    pub async fn call(&mut self, code: u16, params: &[u32], send: Option<&[u8]>) -> Result<Reply> {
        let transaction = self.start_command(code, params).await?;
        if let Some(payload) = send {
            self.transport
                .send(Container {
                    kind: ContainerKind::Data,
                    code,
                    transaction,
                    payload,
                })
                .await?;
        }
        let mut data = None;
        loop {
            let reply = self.transport.receive().await?;
            if reply.kind == ContainerKind::Event {
                if self.events.len() >= 256 {
                    return Err(Error::Protocol("event queue full".into()));
                }
                self.events.push_back(crate::Event::from_container(reply)?);
                continue;
            }
            if reply.transaction != transaction {
                return Err(Error::Protocol(format!(
                    "transaction {} answered while {transaction} was pending",
                    reply.transaction
                )));
            }
            match reply.kind {
                ContainerKind::Data
                    if data.is_none()
                        && send.is_none()
                        && (reply.code == 0 || reply.code == code) =>
                {
                    data = Some(reply.payload)
                }
                ContainerKind::Response => {
                    if reply.payload.len() > 20 || !reply.payload.len().is_multiple_of(4) {
                        return Err(Error::Protocol("invalid response parameters".into()));
                    }
                    self.pending = false;
                    if reply.code != RESPONSE_OK {
                        return Err(Error::Response {
                            operation: code,
                            code: reply.code,
                        });
                    }
                    let (params, _) = reply.payload.as_chunks::<4>();
                    let params = params.iter().copied().map(u32::from_le_bytes).collect();
                    return Ok(Reply {
                        params,
                        data: data.unwrap_or_default(),
                    });
                }
                other => return Err(Error::Protocol(format!("unexpected {other:?} container"))),
            }
        }
    }
}

struct PhaseSink<'a, S> {
    sink: &'a mut S,
    transaction: u32,
    operation: u16,
    allow_data: bool,
    kind: Option<ContainerKind>,
    code: u16,
    control: Vec<u8>,
    length: u64,
    received: u64,
    event_transaction: u32,
}
impl<S: crate::ChunkSink> crate::ChunkSink for PhaseSink<'_, S> {
    fn begin(&mut self, h: Container<usize>) -> Result<()> {
        if self.kind.is_some() {
            return Err(Error::Protocol("duplicate streamed header".into()));
        }
        if h.kind != ContainerKind::Event && h.transaction != self.transaction {
            return Err(Error::Protocol("stream transaction mismatch".into()));
        }
        match h.kind {
            ContainerKind::Data if self.allow_data && (h.code == 0 || h.code == self.operation) => {
                self.sink.begin(Container {
                    kind: h.kind,
                    code: h.code,
                    transaction: h.transaction,
                    payload: h.payload,
                })?
            }
            ContainerKind::Response if h.payload <= 20 => {}
            ContainerKind::Event if h.payload <= 12 => {}
            _ => {
                return Err(Error::Protocol(
                    "unexpected streamed container or length".into(),
                ));
            }
        }
        self.event_transaction = h.transaction;
        self.kind = Some(h.kind);
        self.code = h.code;
        self.length = h.payload as u64;
        Ok(())
    }
    fn begin_unknown(&mut self, h: Container<()>) -> Result<u64> {
        if self.kind.is_some()
            || !self.allow_data
            || self.operation != crate::GET_OBJECT
            || h.kind != ContainerKind::Data
            || h.transaction != self.transaction
            || !matches!(h.code, 0 | crate::GET_OBJECT)
        {
            return Err(Error::Protocol(
                "unexpected size sentinel in streamed container".into(),
            ));
        }
        self.kind = Some(h.kind);
        self.code = h.code;
        self.length = self.sink.begin_unknown(h)?;
        Ok(self.length)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        if self.kind.is_none() {
            return Err(Error::Protocol("payload before streamed header".into()));
        }
        self.received = self
            .received
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| Error::Protocol("stream size overflow".into()))?;
        if self.received > self.length {
            return Err(Error::Protocol("streamed data overrun".into()));
        }
        if self.kind == Some(ContainerKind::Data) {
            self.sink.write(bytes)
        } else {
            self.control.extend_from_slice(bytes);
            Ok(())
        }
    }
}
struct RejectData;
impl crate::ChunkSink for RejectData {
    fn begin(&mut self, _: Container<usize>) -> Result<()> {
        Err(Error::Protocol("unexpected upload response data".into()))
    }
    fn write(&mut self, _: &[u8]) -> Result<()> {
        Err(Error::Protocol("unexpected upload response data".into()))
    }
}
impl<T: crate::StreamingTransport> Session<T> {
    /// Collect one bounded incoming data phase, retaining response parameters.
    /// Rejects an oversized advertised length before allocating payload storage.
    /// Session transaction checks and cancellation/reconnect rules match download_to.
    pub async fn download_bounded(
        &mut self,
        operation: u16,
        params: &[u32],
        max_bytes: usize,
    ) -> Result<Reply> {
        let mut sink = BoundedBuffer {
            data: Vec::new(),
            maximum: max_bytes,
        };
        let params = self.download_to(operation, params, &mut sink).await?;
        Ok(Reply {
            params,
            data: sink.data,
        })
    }
    /// Download a whole data phase with bounded memory. The sink validates its
    /// advertised size in `begin` and can cancel by returning an error. Errors
    /// or dropping this future leave the session pending; reconnect before reuse.
    pub async fn download_to<S: crate::ChunkSink>(
        &mut self,
        operation: u16,
        params: &[u32],
        sink: &mut S,
    ) -> Result<Vec<u32>> {
        let transaction = self.start_command(operation, params).await?;
        self.finish_stream(operation, transaction, true, sink).await
    }
    /// Send exactly `length` source bytes as one data phase, then validate the
    /// response. This supports SendObject following a successful SendObjectInfo.
    pub async fn upload_from<R: futures_lite::io::AsyncRead + Unpin>(
        &mut self,
        operation: u16,
        params: &[u32],
        length: u32,
        source: &mut R,
    ) -> Result<Vec<u32>> {
        crate::streaming::header(ContainerKind::Data, operation, self.transaction, length)?;
        let transaction = self.start_command(operation, params).await?;
        self.transport
            .send_from(ContainerKind::Data, operation, transaction, length, source)
            .await?;
        self.finish_stream(operation, transaction, false, &mut RejectData)
            .await
    }
    async fn finish_stream<S: crate::ChunkSink>(
        &mut self,
        operation: u16,
        transaction: u32,
        expect_data: bool,
        sink: &mut S,
    ) -> Result<Vec<u32>> {
        let mut data_seen = false;
        loop {
            let mut phase = PhaseSink {
                sink,
                transaction,
                operation,
                allow_data: expect_data && !data_seen,
                kind: None,
                code: 0,
                control: Vec::new(),
                length: 0,
                received: 0,
                event_transaction: 0,
            };
            self.transport.receive_into(&mut phase).await?;
            if phase.received != phase.length {
                return Err(Error::Protocol("incomplete streamed payload".into()));
            }
            match phase.kind {
                Some(ContainerKind::Data) => {
                    data_seen = true;
                }
                Some(ContainerKind::Event) => {
                    if self.events.len() >= 256 {
                        return Err(Error::Protocol("event queue full".into()));
                    }
                    self.events
                        .push_back(crate::Event::from_container(Container {
                            kind: ContainerKind::Event,
                            code: phase.code,
                            transaction: phase.event_transaction,
                            payload: phase.control,
                        })?);
                }
                Some(ContainerKind::Response) => {
                    let (params, trailing) = phase.control.as_chunks::<4>();
                    if !trailing.is_empty() {
                        return Err(Error::Protocol("incomplete response parameter".into()));
                    }
                    if phase.code != RESPONSE_OK {
                        self.pending = false;
                        return Err(Error::Response {
                            operation,
                            code: phase.code,
                        });
                    }
                    if expect_data && !data_seen {
                        return Err(Error::Protocol("missing download data phase".into()));
                    }
                    self.pending = false;
                    return Ok(params.iter().copied().map(u32::from_le_bytes).collect());
                }
                _ => return Err(Error::Protocol("missing streamed header".into())),
            }
        }
    }
}

struct BoundedBuffer {
    data: Vec<u8>,
    maximum: usize,
}
impl crate::ChunkSink for BoundedBuffer {
    fn begin(&mut self, header: Container<usize>) -> Result<()> {
        if header.payload > self.maximum {
            return Err(Error::Protocol("download byte limit".into()));
        }
        self.data
            .try_reserve_exact(header.payload)
            .map_err(|_| Error::Protocol("download allocation failed".into()))?;
        self.maximum = header.payload;
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > self.maximum.saturating_sub(self.data.len()) {
            return Err(Error::Protocol("download byte limit".into()));
        }
        self.data.extend_from_slice(bytes);
        Ok(())
    }
}
