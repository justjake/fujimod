use crate::{
    CLOSE_SESSION, Container, ContainerKind, Error, OPEN_SESSION, RESPONSE_OK, Result,
    SESSION_ALREADY_OPEN, Transport,
};

pub struct Reply {
    pub params: Vec<u32>,
    pub data: Vec<u8>,
}

pub struct Session<T> {
    transport: T,
    transaction: u32,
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
        };
        match session.call(OPEN_SESSION, &[1], None).await {
            Ok(_)
            | Err(Error::Response {
                code: SESSION_ALREADY_OPEN,
                ..
            }) => Ok(session),
            Err(e) => Err(e),
        }
    }

    pub async fn close(mut self) -> Result<T> {
        self.call(CLOSE_SESSION, &[], None).await?;
        Ok(self.transport)
    }

    /// One transaction. `send` is the host-to-device data phase. A device
    /// data phase is collected whenever the device sends one.
    pub async fn call(&mut self, code: u16, params: &[u32], send: Option<&[u8]>) -> Result<Reply> {
        let transaction = self.transaction;
        self.transaction = self.transaction.wrapping_add(1);
        let command: Vec<u8> = params.iter().flat_map(|p| p.to_le_bytes()).collect();
        self.transport
            .send(Container {
                kind: ContainerKind::Command,
                code,
                transaction,
                payload: &command,
            })
            .await?;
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
        let mut data = Vec::new();
        loop {
            let reply = self.transport.receive().await?;
            if reply.transaction != transaction {
                return Err(Error::Protocol(format!(
                    "transaction {} answered while {transaction} was pending",
                    reply.transaction
                )));
            }
            match reply.kind {
                ContainerKind::Data => data = reply.payload,
                ContainerKind::Response => {
                    if reply.code != RESPONSE_OK {
                        return Err(Error::Response {
                            operation: code,
                            code: reply.code,
                        });
                    }
                    let (params, trailing) = reply.payload.as_chunks::<4>();
                    if !trailing.is_empty() {
                        return Err(Error::Protocol("incomplete response parameter".into()));
                    }
                    let params = params.iter().copied().map(u32::from_le_bytes).collect();
                    return Ok(Reply { params, data });
                }
                other => return Err(Error::Protocol(format!("unexpected {other:?} container"))),
            }
        }
    }
}
