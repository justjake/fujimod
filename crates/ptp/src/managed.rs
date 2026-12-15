//! Adapter for hosts that submit a command and its optional data together,
//! such as an ImageCaptureCore delegate. The host owns the USB interface.
use crate::{Container, ContainerKind, Error, Result, Transport};
use std::collections::VecDeque;

#[allow(async_fn_in_trait)]
pub trait TransactionHandler {
    /// Limit checked before copying the outgoing payload into the request.
    fn max_data_out(&self) -> usize {
        usize::MAX
    }

    /// Return the data phase (if any) and the response, in wire order.
    async fn transact(
        &mut self,
        command: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>>;
}

pub struct ManagedTransport<H> {
    handler: H,
    command: Option<Container<Vec<u8>>>,
    data: Option<Vec<u8>>,
    replies: VecDeque<Container<Vec<u8>>>,
}
impl<H> ManagedTransport<H> {
    pub fn new(handler: H) -> Self {
        Self {
            handler,
            command: None,
            data: None,
            replies: VecDeque::new(),
        }
    }
    pub fn into_inner(self) -> H {
        self.handler
    }
}
impl<H: TransactionHandler> Transport for ManagedTransport<H> {
    async fn send(&mut self, c: Container<&[u8]>) -> Result<()> {
        match c.kind {
            ContainerKind::Command if self.command.is_none() && self.replies.is_empty() => {
                self.command = Some(Container {
                    kind: c.kind,
                    code: c.code,
                    transaction: c.transaction,
                    payload: c.payload.to_vec(),
                });
            }
            ContainerKind::Data
                if self.data.is_none()
                    && self.command.as_ref().is_some_and(|cmd| {
                        cmd.code == c.code && cmd.transaction == c.transaction
                    }) =>
            {
                if c.payload.len() > self.handler.max_data_out() {
                    return Err(Error::Protocol("managed data exceeds output limit".into()));
                }
                self.data = Some(c.payload.to_vec());
            }
            _ => return Err(Error::Protocol("unexpected managed transport phase".into())),
        }
        Ok(())
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        if let Some(command) = self.command.take() {
            self.replies = self
                .handler
                .transact(command, self.data.take())
                .await?
                .into();
        }
        self.replies
            .pop_front()
            .ok_or_else(|| Error::Protocol("missing managed response".into()))
    }
}

/// A callback's unframed incoming data (if present) and complete PTP response.
#[derive(Debug)]
pub struct PacketReply {
    pub data: Option<Vec<u8>>,
    pub response: Vec<u8>,
}

/// Host framework bridge. Enforce the data cap before copying callback bytes.
/// Complete each request exactly once, including disconnection and timeout.
#[allow(async_fn_in_trait)]
pub trait PacketHandler {
    async fn submit(
        &mut self,
        command: Vec<u8>,
        data_out: Option<Vec<u8>>,
        max_data_in: usize,
    ) -> Result<PacketReply>;
}

/// Encode command packets and validate complete responses from an OS-owned session.
pub struct HostPackets<H> {
    host: H,
    max_data_in: usize,
    max_data_out: usize,
}
impl<H> HostPackets<H> {
    pub fn new(host: H, max_data_in: usize, max_data_out: usize) -> Self {
        Self {
            host,
            max_data_in,
            max_data_out,
        }
    }
    pub fn into_inner(self) -> H {
        self.host
    }
}
impl<H: PacketHandler> TransactionHandler for HostPackets<H> {
    fn max_data_out(&self) -> usize {
        self.max_data_out
    }
    async fn transact(
        &mut self,
        command: Container<Vec<u8>>,
        data: Option<Vec<u8>>,
    ) -> Result<Vec<Container<Vec<u8>>>> {
        use crate::container::{HEADER_LEN, Header};
        if command.kind != ContainerKind::Command
            || command.payload.len() > 20
            || !command.payload.len().is_multiple_of(4)
            || data.as_ref().is_some_and(|d| d.len() > self.max_data_out)
        {
            return Err(Error::Protocol("invalid managed PTP request".into()));
        }
        let mut bytes = Vec::with_capacity(HEADER_LEN + command.payload.len());
        bytes.extend_from_slice(&command.encode_header()?);
        bytes.extend_from_slice(&command.payload);
        let outgoing = data.is_some();
        let limit = if outgoing { 0 } else { self.max_data_in };
        let reply = self.host.submit(bytes, data, limit).await?;
        let header = Header::decode(&reply.response)?;
        if header.length != reply.response.len()
            || header.length > HEADER_LEN + 20
            || !(header.length - HEADER_LEN).is_multiple_of(4)
        {
            return Err(Error::Protocol("invalid managed response length".into()));
        }
        let response = header.with_payload(reply.response[HEADER_LEN..].to_vec());
        if response.kind != ContainerKind::Response || response.transaction != command.transaction {
            return Err(Error::Protocol("unexpected managed response".into()));
        }
        let mut phases = Vec::with_capacity(2);
        if let Some(payload) = reply.data {
            if outgoing || payload.len() > limit {
                return Err(Error::Protocol(
                    "unexpected managed data phase or size".into(),
                ));
            }
            phases.push(Container {
                kind: ContainerKind::Data,
                code: command.code,
                transaction: command.transaction,
                payload,
            });
        }
        phases.push(response);
        Ok(phases)
    }
}
