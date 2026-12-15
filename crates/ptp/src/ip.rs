//! Standard PTP/IP 1.0, distinct from Fujifilm's custom USB-container-over-TCP.
//! Caller-owned sockets, explicit bounds, no runtime or network discovery.
use crate::{
    ChunkSink, Container, ContainerKind, Error, Event, EventSource, Result, StreamingTransport,
    Transport,
};
use futures_lite::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const PORT: u16 = 15740;
pub const VERSION: u32 = 0x0001_0000;
const INIT_COMMAND: u32 = 1;
const COMMAND_ACK: u32 = 2;
const INIT_EVENT: u32 = 3;
const EVENT_ACK: u32 = 4;
const INIT_FAIL: u32 = 5;
const OPERATION_REQUEST: u32 = 6;
const OPERATION_RESPONSE: u32 = 7;
const EVENT: u32 = 8;
const START_DATA: u32 = 9;
const DATA: u32 = 10;
const CANCEL: u32 = 11;
const END_DATA: u32 = 12;
const PING: u32 = 13;
const PONG: u32 = 14;

#[derive(Clone, Debug)]
pub struct Initiator {
    pub guid: [u8; 16],
    pub name: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Responder {
    pub connection_number: u32,
    pub guid: [u8; 16],
    pub name: String,
    pub version: u32,
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Complete packet size, including the eight-byte PTP/IP header.
    pub packet_bytes: usize,
    /// Maximum total phase length, for collected and streamed operations.
    pub data_bytes: usize,
    /// Maximum packets per receive/probe/initialization, including keepalives.
    pub packets: usize,
    /// UTF-16 code units, excluding terminator, in either peer's friendly name.
    pub name_units: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            packet_bytes: 1024 * 1024,
            data_bytes: 64 * 1024 * 1024,
            packets: 65_536,
            name_units: 255,
        }
    }
}
impl Limits {
    fn validate(self) -> Result<()> {
        if !(38..=u32::MAX as usize).contains(&self.packet_bytes)
            || self.packets == 0
            || self.name_units == 0
            || self.name_units > 32767
        {
            return Err(protocol("invalid PTP/IP bounds"));
        }
        Ok(())
    }
}
struct Packet {
    kind: u32,
    body: Vec<u8>,
}
struct Wire<S> {
    stream: S,
    limits: Limits,
}
impl<S: AsyncRead + AsyncWrite + Unpin> Wire<S> {
    async fn write(&mut self, kind: u32, body: &[u8]) -> Result<()> {
        let total = body
            .len()
            .checked_add(8)
            .filter(|n| *n <= self.limits.packet_bytes)
            .ok_or_else(|| protocol("PTP/IP packet exceeds limit"))?;
        self.stream
            .write_all(&(total as u32).to_le_bytes())
            .await
            .map_err(io)?;
        self.stream
            .write_all(&kind.to_le_bytes())
            .await
            .map_err(io)?;
        self.stream.write_all(body).await.map_err(io)?;
        self.stream.flush().await.map_err(io)
    }
    async fn read(&mut self) -> Result<Packet> {
        let mut h = [0; 8];
        self.stream.read_exact(&mut h).await.map_err(io)?;
        let size = u32::from_le_bytes(h[..4].try_into().unwrap()) as usize;
        if size < 8 || size > self.limits.packet_bytes {
            return Err(protocol("PTP/IP packet length exceeds bounds"));
        }
        let kind = u32::from_le_bytes(h[4..].try_into().unwrap());
        let mut body = Vec::new();
        (&mut self.stream)
            .take((size - 8) as u64)
            .read_to_end(&mut body)
            .await
            .map_err(io)?;
        if body.len() != size - 8 {
            return Err(protocol("truncated PTP/IP packet"));
        }
        Ok(Packet { kind, body })
    }
    async fn next(&mut self, budget: &mut usize) -> Result<Packet> {
        loop {
            if *budget == 0 {
                return Err(protocol("PTP/IP packet budget exhausted"));
            }
            *budget -= 1;
            let p = self.read().await?;
            if p.kind == PING {
                if !p.body.is_empty() {
                    return Err(protocol("invalid Ping payload"));
                }
                self.write(PONG, &[]).await?;
            } else {
                return Ok(p);
            }
        }
    }
}

/// Initialize command and event sockets, in that order. This does not open a
/// PTP session: pass the returned transport to `Session::open`. Poll the event
/// channel independently during long transactions to service its Ping packets.
/// Caller adapters must apply deadlines; cancellation consumes these sockets.
pub async fn initialize<C, E>(
    command: C,
    event: E,
    initiator: &Initiator,
    limits: Limits,
) -> Result<(CommandChannel<C>, EventChannel<E>, Responder)>
where
    C: AsyncRead + AsyncWrite + Unpin,
    E: AsyncRead + AsyncWrite + Unpin,
{
    limits.validate()?;
    let units: Vec<u16> = initiator.name.encode_utf16().collect();
    if units.len() > limits.name_units || units.contains(&0) {
        return Err(protocol("invalid initiator friendly name"));
    }
    let mut body = initiator.guid.to_vec();
    for unit in units {
        body.extend(unit.to_le_bytes());
    }
    body.extend([0, 0]);
    body.extend(VERSION.to_le_bytes());
    let mut command = Wire {
        stream: command,
        limits,
    };
    let mut event = Wire {
        stream: event,
        limits,
    };
    command.write(INIT_COMMAND, &body).await?;
    let mut budget = limits.packets;
    let ack = command.next(&mut budget).await?;
    initialization_kind(&ack, COMMAND_ACK)?;
    let responder = parse_ack(&ack.body, limits.name_units)?;
    event
        .write(INIT_EVENT, &responder.connection_number.to_le_bytes())
        .await?;
    let ack = event.next(&mut budget).await?;
    initialization_kind(&ack, EVENT_ACK)?;
    if !ack.body.is_empty() {
        return Err(protocol("invalid InitEventAck length"));
    }
    Ok((
        CommandChannel {
            wire: command,
            buffered: None,
            active: None,
            poisoned: false,
        },
        EventChannel {
            wire: event,
            poisoned: false,
        },
        responder,
    ))
}
fn initialization_kind(packet: &Packet, expected: u32) -> Result<()> {
    if packet.kind == INIT_FAIL {
        if packet.body.len() != 4 {
            return Err(protocol("invalid InitFail length"));
        }
        return Err(protocol(&format!(
            "PTP/IP initialization refused ({:#010x})",
            u32_at(&packet.body, 0)?
        )));
    }
    if packet.kind != expected {
        return Err(protocol("unexpected PTP/IP initialization packet"));
    }
    Ok(())
}
fn parse_ack(bytes: &[u8], max_name: usize) -> Result<Responder> {
    if bytes.len() < 26 || !(bytes.len() - 24).is_multiple_of(2) {
        return Err(protocol("invalid InitCommandAck length"));
    }
    let name_end = bytes.len() - 4;
    let units: Vec<u16> = bytes[20..name_end]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    if units.last() != Some(&0)
        || units[..units.len() - 1].contains(&0)
        || units.len() - 1 > max_name
    {
        return Err(protocol("invalid responder friendly name"));
    }
    let name = String::from_utf16(&units[..units.len() - 1])
        .map_err(|_| protocol("invalid responder UTF-16"))?;
    let version = u32_at(bytes, name_end)?;
    if version != VERSION {
        return Err(protocol("unsupported PTP/IP version"));
    }
    Ok(Responder {
        connection_number: u32_at(bytes, 0)?,
        guid: bytes[4..20].try_into().unwrap(),
        name,
        version,
    })
}
#[derive(Clone, Copy)]
struct Active {
    code: u16,
    transaction: u32,
    data_done: bool,
    upload: bool,
}
/// Implements the existing container transport by deferring a command until its
/// direction is known: a following Data send means upload; receive means no
/// outbound data. Only one transaction may be outstanding.
pub struct CommandChannel<S> {
    wire: Wire<S>,
    buffered: Option<Container<Vec<u8>>>,
    active: Option<Active>,
    poisoned: bool,
}
impl<S> CommandChannel<S> {
    pub fn into_inner(self) -> S {
        self.wire.stream
    }
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }
}
impl<S: AsyncRead + AsyncWrite + Unpin> CommandChannel<S> {
    fn healthy(&self) -> Result<()> {
        if self.poisoned {
            Err(protocol("PTP/IP command channel requires reconnect"))
        } else {
            Ok(())
        }
    }
    async fn flush_command(&mut self, upload: bool) -> Result<()> {
        let Some(c) = self.buffered.take() else {
            return Err(protocol("missing buffered command"));
        };
        let mut body = (if upload { 2u32 } else { 1u32 }).to_le_bytes().to_vec();
        body.extend(c.code.to_le_bytes());
        body.extend(c.transaction.to_le_bytes());
        body.extend(c.payload);
        self.wire.write(OPERATION_REQUEST, &body).await?;
        self.active = Some(Active {
            code: c.code,
            transaction: c.transaction,
            data_done: upload,
            upload,
        });
        Ok(())
    }
    /// Probe an idle command connection. Incoming Ping is answered while waiting
    /// for Pong. Failure or cancellation requires reconnect.
    pub async fn ping(&mut self) -> Result<()> {
        self.healthy()?;
        if self.active.is_some() || self.buffered.is_some() {
            return Err(protocol("cannot probe during a transaction"));
        }
        self.poisoned = true;
        self.wire.write(PING, &[]).await?;
        let mut budget = self.wire.limits.packets;
        let p = self.wire.next(&mut budget).await?;
        if p.kind != PONG || !p.body.is_empty() {
            return Err(protocol("expected empty Pong"));
        }
        self.poisoned = false;
        Ok(())
    }
    async fn receive_inner(&mut self, sink: &mut impl ChunkSink) -> Result<()> {
        if self.buffered.is_some() {
            self.flush_command(false).await?;
        }
        let active = self
            .active
            .ok_or_else(|| protocol("receive without an operation"))?;
        let mut budget = self.wire.limits.packets;
        let p = self.wire.next(&mut budget).await?;
        match p.kind {
            OPERATION_RESPONSE => {
                let c = control_container(p, ContainerKind::Response, 5)?;
                if c.transaction != active.transaction {
                    return Err(protocol("response transaction mismatch"));
                }
                sink.begin(Container {
                    kind: c.kind,
                    code: c.code,
                    transaction: c.transaction,
                    payload: c.payload.len(),
                })?;
                if !c.payload.is_empty() {
                    sink.write(&c.payload)?;
                }
                self.active = None;
                Ok(())
            }
            START_DATA if !active.data_done && !active.upload => {
                if p.body.len() != 12 || u32_at(&p.body, 0)? != active.transaction {
                    return Err(protocol("invalid StartData packet"));
                }
                let declared = u64::from_le_bytes(p.body[4..12].try_into().unwrap());
                let length = usize::try_from(declared)
                    .ok()
                    .filter(|n| *n <= self.wire.limits.data_bytes)
                    .ok_or_else(|| protocol("PTP/IP data exceeds limit"))?;
                sink.begin(Container {
                    kind: ContainerKind::Data,
                    code: active.code,
                    transaction: active.transaction,
                    payload: length,
                })?;
                let mut remaining = length;
                loop {
                    let p = self.wire.next(&mut budget).await?;
                    if !matches!(p.kind, DATA | END_DATA)
                        || p.body.len() < 4
                        || u32_at(&p.body, 0)? != active.transaction
                    {
                        return Err(protocol("invalid data packet or transaction"));
                    }
                    let bytes = &p.body[4..];
                    remaining = remaining
                        .checked_sub(bytes.len())
                        .ok_or_else(|| protocol("PTP/IP data exceeds declared length"))?;
                    if p.kind == END_DATA && remaining != 0 {
                        return Err(protocol("PTP/IP data ended before declared length"));
                    }
                    if !bytes.is_empty() {
                        sink.write(bytes)?;
                    }
                    if p.kind == END_DATA {
                        self.active.as_mut().unwrap().data_done = true;
                        return Ok(());
                    }
                    if bytes.is_empty() {
                        return Err(protocol("empty intermediate data packet"));
                    }
                }
            }
            CANCEL => Err(protocol(
                "peer canceled PTP/IP transaction; reconnect required",
            )),
            _ => Err(protocol("unexpected PTP/IP command-channel packet")),
        }
    }
    async fn send_data<R: AsyncRead + Unpin>(
        &mut self,
        code: u16,
        transaction: u32,
        length: usize,
        source: &mut R,
    ) -> Result<()> {
        let command = self
            .buffered
            .as_ref()
            .ok_or_else(|| protocol("data without a buffered command"))?;
        if command.code != code
            || command.transaction != transaction
            || length > self.wire.limits.data_bytes
        {
            return Err(protocol("invalid outgoing data phase"));
        }
        self.poisoned = true;
        self.flush_command(true).await?;
        let mut start = [0; 12];
        start[..4].copy_from_slice(&transaction.to_le_bytes());
        start[4..].copy_from_slice(&(length as u64).to_le_bytes());
        self.wire.write(START_DATA, &start).await?;
        // Include the transaction in each packet. Even an empty source has
        // one EndData packet. Never consume the byte after the declared end.
        let chunk = (self.wire.limits.packet_bytes - 12).min(1024 * 1024);
        let mut packet = vec![0; 4 + length.min(chunk)];
        packet[..4].copy_from_slice(&transaction.to_le_bytes());
        let mut remaining = length;
        loop {
            let n = remaining.min(chunk);
            source.read_exact(&mut packet[4..4 + n]).await.map_err(io)?;
            remaining -= n;
            self.wire
                .write(
                    if remaining == 0 { END_DATA } else { DATA },
                    &packet[..4 + n],
                )
                .await?;
            if remaining == 0 {
                break;
            }
        }
        self.poisoned = false;
        Ok(())
    }
}

#[derive(Default)]
struct Collected(Option<Container<Vec<u8>>>);
impl ChunkSink for Collected {
    fn begin(&mut self, header: Container<usize>) -> Result<()> {
        self.0 = Some(Container {
            kind: header.kind,
            code: header.code,
            transaction: header.transaction,
            payload: Vec::new(),
        });
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.0
            .as_mut()
            .ok_or_else(|| protocol("missing PTP/IP phase header"))?
            .payload
            .extend_from_slice(bytes);
        Ok(())
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Transport for CommandChannel<S> {
    async fn send(&mut self, mut c: Container<&[u8]>) -> Result<()> {
        self.healthy()?;
        match c.kind {
            ContainerKind::Command => {
                if self.active.is_some() || self.buffered.is_some() {
                    return Err(protocol("PTP/IP transaction already pending"));
                }
                if c.payload.len() > 20 || !c.payload.len().is_multiple_of(4) {
                    return Err(protocol("invalid command parameters"));
                }
                self.buffered = Some(Container {
                    kind: c.kind,
                    code: c.code,
                    transaction: c.transaction,
                    payload: c.payload.to_vec(),
                });
                Ok(())
            }
            ContainerKind::Data => {
                self.send_data(c.code, c.transaction, c.payload.len(), &mut c.payload)
                    .await
            }
            _ => Err(protocol(
                "initiator can send only command or data containers",
            )),
        }
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        let mut container = Collected::default();
        self.receive_into(&mut container).await?;
        container
            .0
            .ok_or_else(|| protocol("missing PTP/IP container"))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> StreamingTransport for CommandChannel<S> {
    async fn receive_into<C: ChunkSink>(&mut self, sink: &mut C) -> Result<()> {
        self.healthy()?;
        self.poisoned = true;
        self.receive_inner(sink).await?;
        self.poisoned = false;
        Ok(())
    }
    async fn send_from<R: AsyncRead + Unpin>(
        &mut self,
        kind: ContainerKind,
        code: u16,
        transaction: u32,
        length: u32,
        source: &mut R,
    ) -> Result<()> {
        self.healthy()?;
        if kind != ContainerKind::Data {
            return Err(protocol("expected a PTP/IP data phase"));
        }
        self.send_data(code, transaction, length as usize, source)
            .await
    }
}

/// Independent event socket. Keep this future scheduled to answer camera Ping
/// requests; it never consumes operation responses from the command socket.
pub struct EventChannel<S> {
    wire: Wire<S>,
    poisoned: bool,
}
impl<S> EventChannel<S> {
    pub fn into_inner(self) -> S {
        self.wire.stream
    }
    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }
}
impl<S: AsyncRead + AsyncWrite + Unpin> EventSource for EventChannel<S> {
    async fn next_event(&mut self) -> Result<Event> {
        if self.poisoned {
            return Err(protocol("PTP/IP event channel requires reconnect"));
        }
        self.poisoned = true;
        let mut budget = self.wire.limits.packets;
        let p = self.wire.next(&mut budget).await?;
        if p.kind != EVENT {
            return Err(protocol("unexpected event-channel packet"));
        }
        let event = Event::from_container(control_container(p, ContainerKind::Event, 3)?)?;
        self.poisoned = false;
        Ok(event)
    }
}
fn control_container(
    p: Packet,
    kind: ContainerKind,
    max_params: usize,
) -> Result<Container<Vec<u8>>> {
    if p.body.len() < 6
        || p.body.len() > 6 + 4 * max_params
        || !(p.body.len() - 6).is_multiple_of(4)
    {
        return Err(protocol("invalid PTP/IP control packet length"));
    }
    Ok(Container {
        kind,
        code: u16::from_le_bytes(p.body[..2].try_into().unwrap()),
        transaction: u32_at(&p.body, 2)?,
        payload: p.body[6..].to_vec(),
    })
}
fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(at..at + 4)
            .ok_or_else(|| protocol("truncated u32"))?
            .try_into()
            .unwrap(),
    ))
}
fn protocol(message: &str) -> Error {
    Error::Protocol(message.into())
}
fn io(e: std::io::Error) -> Error {
    Error::Transport(e.to_string())
}
