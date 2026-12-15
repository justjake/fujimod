//! The phone's TCP connections to ports of the host it joined.
//!
//! Client connections, each from its own local port with a fixed initial
//! sequence number. A connection sends the bytes the run gave it, or carries
//! a native client's host socket: the client's bytes go to the host within
//! the host's advertised window, the host's bytes go back to the client, and
//! either side's end of stream becomes a FIN. Frames are reliable in the
//! emulator, so connections do not retransmit.
use crate::virtual_network::{ipv4, ipv4_frame};
use serde::{Deserialize, Serialize};
use smoltcp::wire::{IpProtocol, TcpPacket, TcpSeqNumber};
#[cfg(not(target_arch = "wasm32"))]
use std::io::{ErrorKind, Read, Write};

/// The phone's first ephemeral port.
pub const FIRST_LOCAL_PORT: u16 = 49152;
const INITIAL_SEQUENCE: u32 = 0x5048_0000;
const WINDOW: u16 = 8192;
const MSS: usize = 1024;
/// Bytes from the host a connection keeps for its fingerprint.
const RECEIVED_LIMIT: usize = 64 * 1024;
/// Client bytes buffered while awaiting connection or send window.
const UNSENT_LIMIT: usize = 64 * 1024;

/// A native client's socket. Browser Wasm has no host sockets, so this type
/// has no values there.
#[cfg(not(target_arch = "wasm32"))]
pub type Stream = std::net::TcpStream;

#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
pub enum Stream {}

#[cfg(not(target_arch = "wasm32"))]
fn shutdown_write(stream: &mut Stream) {
    let _ = stream.shutdown(std::net::Shutdown::Write);
}

#[cfg(target_arch = "wasm32")]
fn shutdown_write(stream: &mut Stream) {
    match *stream {}
}

#[cfg(not(target_arch = "wasm32"))]
fn write_all(stream: &mut Stream, bytes: &[u8]) -> bool {
    stream.write_all(bytes).is_ok()
}

#[cfg(target_arch = "wasm32")]
fn write_all(stream: &mut Stream, _bytes: &[u8]) -> bool {
    match *stream {}
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TcpOptions {
    /// The host's TCP port the phone connects to.
    pub port: u16,
    /// Bytes the phone sends once connected.
    #[serde(default)]
    pub send: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    #[default]
    SynSent,
    Established,
    /// The host closed its side (FIN); the phone acknowledged it.
    Closed,
    /// The host refused or aborted the connection.
    Reset,
}

/// The addresses of one connection: the phone's and the host's.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Endpoints {
    pub phone_mac: [u8; 6],
    pub phone: [u8; 4],
    pub host_mac: [u8; 6],
    pub host: [u8; 4],
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Connection {
    endpoints: Endpoints,
    port: u16,
    local_port: u16,
    state: State,
    /// Next sequence number the phone sends, the host's next one, and the
    /// host's highest acknowledgement and advertised window.
    next: u32,
    host_next: u32,
    acknowledged: u32,
    window: u16,
    /// Bytes not yet sent.
    unsent: Vec<u8>,
    /// The client ended its stream; the phone sends FIN once `unsent` is out.
    client_closed: bool,
    fin_sent: bool,
    received: Vec<u8>,
    overflow: u64,
    #[serde(skip)]
    stream: Option<Stream>,
}

impl Connection {
    /// Open a connection from `local_port` to the host's `port`: the SYN.
    pub fn open(
        endpoints: Endpoints,
        port: u16,
        local_port: u16,
        send: Vec<u8>,
        stream: Option<Stream>,
    ) -> (Self, Vec<u8>) {
        let mut connection = Self {
            endpoints,
            port,
            local_port,
            state: State::SynSent,
            next: INITIAL_SEQUENCE,
            host_next: 0,
            acknowledged: INITIAL_SEQUENCE,
            window: 0,
            unsent: send,
            client_closed: false,
            fin_sent: false,
            received: Vec::new(),
            overflow: 0,
            stream,
        };
        let syn = connection.segment(Flags::SYN, &[]);
        connection.next = connection.next.wrapping_add(1);
        (connection, syn)
    }

    pub fn fingerprint(&self) -> serde_json::Value {
        serde_json::json!({
            "port": self.port,
            "local_port": self.local_port,
            "state": self.state,
            "unsent": self.unsent.len(),
            "fin_sent": self.fin_sent,
            "fin_acked": self.fin_sent && self.acknowledged == self.next,
            "send_next": self.next,
            "send_acked": self.acknowledged,
            "receive_next": self.host_next,
            "peer_window": self.window,
            "received": fujimod_emulator_devices::state::bytes(&self.received),
            // The first received bytes, readable for a protocol exchange.
            "received_head": self.received[..self.received.len().min(64)]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            "overflow": self.overflow,
            "bridged": self.stream.is_some(),
        })
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }

    pub fn received(&self) -> &[u8] {
        &self.received
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// A TCP segment from the host to the phone: `None` when it is for
    /// another connection, else the phone's answers.
    pub fn receive(
        &mut self,
        source_port: u16,
        destination_port: u16,
        segment: &TcpPacket<&[u8]>,
    ) -> Option<Vec<Vec<u8>>> {
        if source_port != self.port || destination_port != self.local_port {
            return None;
        }
        if self.state == State::Reset {
            return Some(Vec::new());
        }
        if segment.rst() {
            self.state = State::Reset;
            self.stream = None;
            return Some(Vec::new());
        }
        let mut replies = Vec::new();
        if self.state == State::SynSent {
            if !(segment.syn() && segment.ack() && segment.ack_number().0 as u32 == self.next) {
                return Some(Vec::new());
            }
            self.host_next = (segment.seq_number().0 as u32).wrapping_add(1);
            self.acknowledged = self.next;
            self.window = segment.window_len();
            self.state = State::Established;
            replies.push(self.segment(Flags::ACK, &[]));
            replies.extend(self.flush());
            return Some(replies);
        }
        if segment.ack() {
            let acknowledgement = segment.ack_number().0 as u32;
            // Accept an acknowledgement of bytes in flight only.
            let in_flight = self.next.wrapping_sub(self.acknowledged);
            if acknowledgement.wrapping_sub(self.acknowledged) <= in_flight {
                self.acknowledged = acknowledgement;
            }
            self.window = segment.window_len();
        }
        let payload = segment.payload();
        let sequence = segment.seq_number().0 as u32;
        if (!payload.is_empty() || segment.fin())
            && (sequence != self.host_next || self.state == State::Closed)
        {
            // Re-acknowledge the contiguous prefix on duplicate data, a
            // retransmitted FIN or a gap. Never deliver data twice or advance
            // the receive sequence after the peer closed its send side.
            replies.push(self.segment(Flags::ACK, &[]));
        } else if !payload.is_empty() || segment.fin() {
            let kept = payload.len().min(RECEIVED_LIMIT - self.received.len());
            self.received.extend_from_slice(&payload[..kept]);
            self.overflow += (payload.len() - kept) as u64;
            if let Some(stream) = self.stream.as_mut()
                && !payload.is_empty()
                && !write_all(stream, payload)
            {
                self.stream = None;
                self.client_closed = true;
            }
            self.host_next = self.host_next.wrapping_add(payload.len() as u32);
            if segment.fin() {
                self.host_next = self.host_next.wrapping_add(1);
                self.state = State::Closed;
                match self.stream.as_mut() {
                    Some(stream) => shutdown_write(stream),
                    // A scripted connection has nothing more to say once the
                    // host has closed: it closes too, as a client does.
                    None => self.client_closed = true,
                }
            }
            replies.push(self.segment(Flags::ACK, &[]));
        }
        replies.extend(self.flush());
        Some(replies)
    }

    /// End the local send side after queued bytes, while continuing to receive
    /// and acknowledge the peer. Repeated calls never send a second FIN.
    pub fn half_close(&mut self) -> Vec<Vec<u8>> {
        self.client_closed = true;
        self.flush()
    }

    /// Read what the client sent and send what the host's window allows.
    pub fn pump(&mut self) -> Vec<Vec<u8>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(stream) = self.stream.as_mut() {
            let mut buffer = [0u8; 4096];
            while self.unsent.len() < UNSENT_LIMIT {
                match stream.read(&mut buffer) {
                    Ok(0) => {
                        self.client_closed = true;
                        break;
                    }
                    Ok(read) => self.unsent.extend_from_slice(&buffer[..read]),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => {
                        self.client_closed = true;
                        break;
                    }
                }
            }
            if self.client_closed && self.state == State::Closed {
                self.stream = None;
            }
        }
        self.flush()
    }

    /// Validate both directions before consuming either buffer.
    pub(crate) fn exchange(&mut self, port: u16, outbound: &[u8]) -> Result<Vec<u8>, String> {
        if self.stream.is_some() || self.port != port || self.local_port != FIRST_LOCAL_PORT {
            return Err("expected the phone's configured TCP connection".into());
        }
        if self.state == State::Reset {
            return Err("phone TCP connection reset".into());
        }
        if self.state == State::Closed || self.client_closed || self.fin_sent {
            return Err("phone TCP connection closed".into());
        }
        if self.overflow != 0 || self.received.len() > RECEIVED_LIMIT {
            return Err("phone TCP receive buffer overflow".into());
        }
        if self.unsent.len().saturating_add(outbound.len()) > UNSENT_LIMIT {
            return Err("phone TCP send buffer full".into());
        }
        self.unsent.extend_from_slice(outbound);
        Ok(std::mem::take(&mut self.received))
    }

    /// Segments for the unsent bytes the host's window takes, then the FIN
    /// once the client has ended its stream and everything is out.
    pub(crate) fn flush(&mut self) -> Vec<Vec<u8>> {
        if !matches!(self.state, State::Established | State::Closed) {
            return Vec::new();
        }
        let in_flight = self.next.wrapping_sub(self.acknowledged) as usize;
        let room = usize::from(self.window).saturating_sub(in_flight);
        let count = room.min(self.unsent.len());
        let sending: Vec<u8> = self.unsent.drain(..count).collect();
        let mut segments: Vec<Vec<u8>> = sending
            .chunks(MSS)
            .map(|chunk| {
                let segment = self.segment(Flags::ACK | Flags::PSH, chunk);
                self.next = self.next.wrapping_add(chunk.len() as u32);
                segment
            })
            .collect();
        if self.client_closed && self.unsent.is_empty() && !self.fin_sent {
            segments.push(self.segment(Flags::ACK | Flags::FIN, &[]));
            self.next = self.next.wrapping_add(1);
            self.fin_sent = true;
        }
        segments
    }

    fn segment(&self, flags: Flags, data: &[u8]) -> Vec<u8> {
        let Endpoints {
            phone_mac,
            phone,
            host_mac,
            host,
        } = self.endpoints;
        // Advertise the receive MSS for a 1500-byte IPv4 MTU. Without
        // this SYN option a sender can fall back to 536-byte segments.
        let syn = flags.contains(Flags::SYN);
        let header = if syn { 24 } else { 20 };
        let mut payload = vec![0u8; header + data.len()];
        {
            let mut tcp = TcpPacket::new_unchecked(&mut payload[..]);
            tcp.set_src_port(self.local_port);
            tcp.set_dst_port(self.port);
            tcp.set_seq_number(TcpSeqNumber(self.next as i32));
            tcp.set_ack_number(TcpSeqNumber(self.host_next as i32));
            tcp.set_header_len(header as u8);
            tcp.set_syn(syn);
            if syn {
                tcp.options_mut().copy_from_slice(&[2, 4, 0x05, 0xb4]);
            }
            tcp.set_ack(flags.contains(Flags::ACK));
            tcp.set_psh(flags.contains(Flags::PSH));
            tcp.set_fin(flags.contains(Flags::FIN));
            tcp.set_window_len(WINDOW);
            tcp.set_urgent_at(0);
            tcp.payload_mut().copy_from_slice(data);
            tcp.fill_checksum(&ipv4(phone), &ipv4(host));
        }
        ipv4_frame(&phone_mac, host_mac, phone, host, IpProtocol::Tcp, &payload)
    }
}

/// A native host port whose clients the phone carries to a host port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BridgeOptions {
    /// The loopback port a native client connects to.
    pub host_port: u16,
    /// The host's TCP port each client's connection goes to.
    pub camera_port: u16,
}

/// A loopback listener, bound on first use. Browser Wasm has none.
#[derive(Debug, Default)]
pub struct Listener {
    #[cfg(not(target_arch = "wasm32"))]
    socket: Option<std::net::TcpListener>,
    failed: bool,
}

impl Listener {
    /// A client waiting on `port`, if any.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn accept(&mut self, port: u16) -> Option<Stream> {
        if self.socket.is_none() && !self.failed {
            match std::net::TcpListener::bind(("127.0.0.1", port)) {
                Ok(socket) if socket.set_nonblocking(true).is_ok() => self.socket = Some(socket),
                _ => self.failed = true,
            }
        }
        let (stream, _) = self.socket.as_ref()?.accept().ok()?;
        stream.set_nonblocking(true).ok()?;
        let _ = stream.set_nodelay(true);
        Some(stream)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn accept(&mut self, _port: u16) -> Option<Stream> {
        self.failed = true;
        None
    }

    /// Whether binding the port failed.
    pub fn failed(&self) -> bool {
        self.failed
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Flags(u8);

impl Flags {
    const SYN: Self = Self(1);
    const ACK: Self = Self(2);
    const PSH: Self = Self(4);
    const FIN: Self = Self(8);

    fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for Flags {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}
