//! The phone's TCP connection to a port of the host it joined.
//!
//! A client connection with a fixed local port and initial sequence number:
//! it opens once the phone has an address, sends the bytes the run gave it,
//! acknowledges and keeps what the host sends, and ends on the host's FIN or
//! reset. Frames are reliable in the emulator, so it does not retransmit.
use crate::virtual_network::{ipv4, ipv4_frame};
use serde::{Deserialize, Serialize};
use smoltcp::wire::{IpProtocol, TcpPacket, TcpSeqNumber};

/// The phone's first ephemeral port.
const LOCAL_PORT: u16 = 49152;
const INITIAL_SEQUENCE: u32 = 0x5048_0000;
const WINDOW: u16 = 8192;
const MSS: usize = 1024;
/// Bytes from the host the connection keeps.
const RECEIVED_LIMIT: usize = 64 * 1024;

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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Connection {
    endpoints: Endpoints,
    port: u16,
    state: State,
    /// Next sequence number the phone sends, and the host's next one.
    next: u32,
    host_next: u32,
    /// Bytes not yet sent.
    unsent: Vec<u8>,
    received: Vec<u8>,
    /// Received bytes beyond the kept limit.
    #[serde(default)]
    overflow: u64,
}

impl Connection {
    /// Open the connection: the SYN.
    pub fn open(endpoints: Endpoints, options: &TcpOptions) -> (Self, Vec<u8>) {
        let mut connection = Self {
            endpoints,
            port: options.port,
            state: State::SynSent,
            next: INITIAL_SEQUENCE,
            host_next: 0,
            unsent: options.send.clone(),
            received: Vec::new(),
            overflow: 0,
        };
        let syn = connection.segment(Flags::SYN, &[]);
        connection.next = connection.next.wrapping_add(1);
        (connection, syn)
    }

    pub fn fingerprint(&self) -> serde_json::Value {
        serde_json::json!({
            "port": self.port,
            "state": self.state,
            "unsent": self.unsent.len(),
            "received": fujimod_emulator_devices::state::bytes(&self.received),
            // The first received bytes, readable for a protocol exchange.
            "received_head": self.received[..self.received.len().min(64)]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            "overflow": self.overflow,
        })
    }

    pub fn received(&self) -> &[u8] {
        &self.received
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// A TCP segment from the host to the phone: the phone's answers.
    pub fn receive(
        &mut self,
        source_port: u16,
        destination_port: u16,
        segment: &TcpPacket<&[u8]>,
    ) -> Option<Vec<Vec<u8>>> {
        if source_port != self.port || destination_port != LOCAL_PORT {
            return None;
        }
        if matches!(self.state, State::Closed | State::Reset) {
            return Some(Vec::new());
        }
        if segment.rst() {
            self.state = State::Reset;
            return Some(Vec::new());
        }
        let mut replies = Vec::new();
        if self.state == State::SynSent {
            if !(segment.syn() && segment.ack() && segment.ack_number().0 as u32 == self.next) {
                return Some(Vec::new());
            }
            self.host_next = (segment.seq_number().0 as u32).wrapping_add(1);
            self.state = State::Established;
            replies.push(self.segment(Flags::ACK, &[]));
            replies.extend(self.flush());
            return Some(replies);
        }
        let payload = segment.payload();
        let sequence = segment.seq_number().0 as u32;
        if sequence == self.host_next && (!payload.is_empty() || segment.fin()) {
            let room = RECEIVED_LIMIT - self.received.len();
            let kept = payload.len().min(room);
            self.received.extend_from_slice(&payload[..kept]);
            self.overflow += (payload.len() - kept) as u64;
            self.host_next = self.host_next.wrapping_add(payload.len() as u32);
            if segment.fin() {
                self.host_next = self.host_next.wrapping_add(1);
                self.state = State::Closed;
            }
            replies.push(self.segment(Flags::ACK, &[]));
        }
        Some(replies)
    }

    /// Segments carrying every unsent byte.
    fn flush(&mut self) -> Vec<Vec<u8>> {
        let unsent = std::mem::take(&mut self.unsent);
        unsent
            .chunks(MSS)
            .map(|chunk| {
                let segment = self.segment(Flags::ACK | Flags::PSH, chunk);
                self.next = self.next.wrapping_add(chunk.len() as u32);
                segment
            })
            .collect()
    }

    fn segment(&self, flags: Flags, data: &[u8]) -> Vec<u8> {
        let Endpoints {
            phone_mac,
            phone,
            host_mac,
            host,
        } = self.endpoints;
        let mut payload = vec![0u8; 20 + data.len()];
        {
            let mut tcp = TcpPacket::new_unchecked(&mut payload[..]);
            tcp.set_src_port(LOCAL_PORT);
            tcp.set_dst_port(self.port);
            tcp.set_seq_number(TcpSeqNumber(self.next as i32));
            tcp.set_ack_number(TcpSeqNumber(self.host_next as i32));
            tcp.set_header_len(20);
            tcp.set_syn(flags.contains(Flags::SYN));
            tcp.set_ack(flags.contains(Flags::ACK));
            tcp.set_psh(flags.contains(Flags::PSH));
            tcp.set_window_len(WINDOW);
            tcp.set_urgent_at(0);
            tcp.payload_mut().copy_from_slice(data);
            tcp.fill_checksum(&ipv4(phone), &ipv4(host));
        }
        ipv4_frame(&phone_mac, host_mac, phone, host, IpProtocol::Tcp, &payload)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Flags(u8);

impl Flags {
    const SYN: Self = Self(1);
    const ACK: Self = Self(2);
    const PSH: Self = Self(4);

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
