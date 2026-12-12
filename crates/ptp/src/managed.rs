//! Adapter for hosts that submit a command and its optional data together,
//! such as an ImageCaptureCore delegate. The host owns the USB interface.
use crate::{Container, ContainerKind, Error, Result, Transport};
use std::collections::VecDeque;

#[allow(async_fn_in_trait)]
pub trait TransactionHandler {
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
