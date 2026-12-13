//! A PC on the virtual network that registers the station camera for PC
//! AUTO SAVE and accepts its imports.
//!
//! The messages are `fujimod_fuji_wireless::discovery`'s; this module carries
//! them over the virtual network's frames. The PC is the network's configured
//! host address. It consumes only the camera's frames, never camera state.
use crate::phone_tcp::{BridgeOptions, Connection, Endpoints, Listener};
use crate::virtual_network::{ipv4, ipv4_frame};
use fujimod_fuji_wireless::discovery::{
    Discover, NOTIFY_PORT, Purpose, Request, accepted, complete,
};
use serde::{Deserialize, Serialize};
use smoltcp::wire::{IpProtocol, TcpPacket, TcpSeqNumber};

/// The PC's local port for its NOTIFY connections.
const NOTIFY_LOCAL_PORT: u16 = 50000;
/// The PC's first local port for bridged connections.
const BRIDGE_LOCAL_PORT: u16 = 50100;
const SERVER_SEQUENCE: u32 = 0x5043_0000;
/// Network time between the camera's DISCOVER and the PC's connection: the
/// camera opens its NOTIFY listener only after it has sent the datagram.
const ANSWER_MS: u64 = 100;
const WINDOW: u16 = 8192;
/// Requests kept for the fingerprint, and bytes of a request a server keeps.
const REQUESTS_KEPT: usize = 8;
const REQUEST_LIMIT: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PcOptions {
    /// The importer name the PC announces in NOTIFY.
    pub name: String,
    /// The PC's own hardware address; the camera keeps it with the
    /// registered destination.
    #[serde(default = "default_mac")]
    pub mac: [u8; 6],
    /// Loopback ports whose native clients the PC carries to the camera's
    /// ports, such as its PTP port once an import starts.
    #[serde(default)]
    pub bridge: Vec<BridgeOptions>,
}

fn default_mac() -> [u8; 6] {
    [0x02, 0x50, 0x43, 0x00, 0x00, 0x02]
}

/// One accepted connection from the camera to a PC server port.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Server {
    camera: [u8; 4],
    camera_port: u16,
    port: u16,
    next: u32,
    camera_next: u32,
    request: Vec<u8>,
    answered: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Pc {
    discovers: u64,
    notifies: Vec<Connection>,
    servers: Vec<Server>,
    /// The first line of each request the camera sent the PC.
    requests: Vec<String>,
    /// The camera's latest DISCOVER datagram.
    discover: String,
    /// Frames the PC sends once their time comes (network milliseconds),
    /// timed from the first poll that sees them.
    pending: Vec<(Option<u64>, Vec<u8>)>,
    /// The camera's hardware and IP address, from its DISCOVER.
    #[serde(default)]
    camera: Option<([u8; 6], [u8; 4])>,
    /// Bridged connections, and one listener per bridge.
    #[serde(default)]
    bridged: Vec<Connection>,
    #[serde(skip)]
    listeners: Vec<Listener>,
}

impl Pc {
    /// Checkpoint support currently covers an unused PC peer only. Even queued
    /// purely virtual PC exchanges are refused until their state is validated.
    /// Check live listeners directly because serde omits their host resources.
    pub(crate) fn validate_checkpoint_state(&self) -> Result<(), String> {
        if self.discovers != 0
            || !self.notifies.is_empty()
            || !self.servers.is_empty()
            || !self.requests.is_empty()
            || !self.discover.is_empty()
            || !self.pending.is_empty()
            || self.camera.is_some()
            || !self.bridged.is_empty()
            || !self.listeners.is_empty()
        {
            return Err("PC relay or protocol state cannot be checkpointed".into());
        }
        Ok(())
    }

    pub fn fingerprint(&self) -> serde_json::Value {
        serde_json::json!({
            "discovers": self.discovers,
            "notifies": self.notifies.iter().map(Connection::fingerprint).collect::<Vec<_>>(),
            "requests": self.requests,
            "servers": self.servers.iter().map(|server| serde_json::json!({
                "port": server.port,
                "camera_port": server.camera_port,
                "request": String::from_utf8_lossy(&server.request),
                "answered": server.answered,
            })).collect::<Vec<_>>(),
            "discover": self.discover,
            "bridged": self.bridged.iter().map(Connection::fingerprint).collect::<Vec<_>>(),
            "bridge_failed": self.listeners.iter().any(Listener::failed),
        })
    }

    /// A UDP datagram the camera sent to the PC's `port`: on a DISCOVER for
    /// this PC, the PC connects to the camera's NOTIFY port.
    pub fn datagram(
        &mut self,
        options: &PcOptions,
        pc: ([u8; 6], [u8; 4]),
        camera: ([u8; 6], [u8; 4]),
        port: u16,
        payload: &[u8],
    ) -> Vec<Vec<u8>> {
        let Ok(discover) = Discover::parse(port, payload) else {
            return Vec::new();
        };
        if !discover.is_for(&options.name) {
            return Vec::new();
        }
        self.discovers += 1;
        self.camera = Some(camera);
        self.discover = String::from_utf8_lossy(&payload[..payload.len().min(512)]).into_owned();
        let endpoints = Endpoints {
            phone_mac: pc.0,
            phone: pc.1,
            host_mac: camera.0,
            host: camera.1,
        };
        let notify = discover.notify(&options.name);
        let local_port = NOTIFY_LOCAL_PORT.wrapping_add(self.notifies.len() as u16);
        let (connection, syn) = Connection::open(endpoints, NOTIFY_PORT, local_port, notify, None);
        self.notifies.push(connection);
        self.pending.push((None, syn));
        Vec::new()
    }

    /// Whether the PC has frames waiting to go out or bridges to look at.
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty() || !self.bridged.is_empty() || !self.listeners.is_empty()
    }

    /// Frames whose time has come, then bridged clients' frames. Bridges
    /// open once the camera has made itself known.
    pub fn poll(
        &mut self,
        options: &PcOptions,
        pc: ([u8; 6], [u8; 4]),
        now_ms: u64,
    ) -> Vec<Vec<u8>> {
        let mut due = self.bridge(options, pc);
        self.pending.retain_mut(|(at, frame)| {
            let at = *at.get_or_insert(now_ms.saturating_add(ANSWER_MS));
            if now_ms >= at {
                due.push(std::mem::take(frame));
                false
            } else {
                true
            }
        });
        due
    }

    fn bridge(&mut self, options: &PcOptions, pc: ([u8; 6], [u8; 4])) -> Vec<Vec<u8>> {
        let Some(camera) = self.camera else {
            return Vec::new();
        };
        let endpoints = Endpoints {
            phone_mac: pc.0,
            phone: pc.1,
            host_mac: camera.0,
            host: camera.1,
        };
        self.listeners
            .resize_with(options.bridge.len(), Listener::default);
        let mut frames = Vec::new();
        for (index, bridge) in options.bridge.iter().enumerate() {
            while let Some(stream) = self.listeners[index].accept(bridge.host_port) {
                let local_port = BRIDGE_LOCAL_PORT.wrapping_add(self.bridged.len() as u16);
                let (connection, syn) = Connection::open(
                    endpoints,
                    bridge.camera_port,
                    local_port,
                    Vec::new(),
                    Some(stream),
                );
                self.bridged.push(connection);
                frames.push(syn);
            }
        }
        for connection in &mut self.bridged {
            frames.extend(connection.pump());
        }
        frames
    }

    /// A TCP segment from the camera to the PC: `None` when it is for none
    /// of the PC's connections or servers.
    pub fn segment(
        &mut self,
        pc: ([u8; 6], [u8; 4]),
        camera: ([u8; 6], [u8; 4]),
        tcp: &TcpPacket<&[u8]>,
    ) -> Option<Vec<Vec<u8>>> {
        for connection in &mut self.notifies {
            if let Some(mut replies) = connection.receive(tcp.src_port(), tcp.dst_port(), tcp) {
                // Half-close after OK, retaining the receive side for cameras
                // that send a second response. Public observation only:
                // https://github.com/itsties/fujifilm-autosave/blob/d51759cafac27aeefee14fad2fc8538042a4476b/fuji_autosave/discovery.py#L172-L192
                if accepted(connection.received()) {
                    replies.extend(connection.half_close());
                }
                return Some(replies);
            }
        }
        if let Some(replies) = self
            .bridged
            .iter_mut()
            .find_map(|connection| connection.receive(tcp.src_port(), tcp.dst_port(), tcp))
        {
            return Some(replies);
        }
        let port = tcp.dst_port();
        Purpose::from_port(port)?;
        let index = self.servers.iter().position(|server| {
            server.camera == camera.1 && server.camera_port == tcp.src_port() && server.port == port
        });
        let sequence = tcp.seq_number().0 as u32;
        if tcp.syn() && !tcp.ack() {
            if let Some(index) = index {
                self.servers.remove(index);
            }
            let server = Server {
                camera: camera.1,
                camera_port: tcp.src_port(),
                port,
                next: SERVER_SEQUENCE.wrapping_add(self.servers.len() as u32 * 0x1_0000),
                camera_next: sequence.wrapping_add(1),
                request: Vec::new(),
                answered: false,
            };
            let syn_ack = server_segment(pc, camera, &server, Flags::SYN_ACK, &[]);
            let mut server = server;
            server.next = server.next.wrapping_add(1);
            self.servers.push(server);
            return Some(vec![syn_ack]);
        }
        let index = index?;
        let server = &mut self.servers[index];
        let payload = tcp.payload();
        let mut replies = Vec::new();
        if sequence == server.camera_next && (!payload.is_empty() || tcp.fin()) {
            let room = REQUEST_LIMIT.saturating_sub(server.request.len());
            server
                .request
                .extend_from_slice(&payload[..payload.len().min(room)]);
            server.camera_next = server.camera_next.wrapping_add(payload.len() as u32);
            if tcp.fin() {
                server.camera_next = server.camera_next.wrapping_add(1);
            }
            replies.push(server_segment(pc, camera, server, Flags::ACK, &[]));
        }
        if !server.answered && complete(&server.request) {
            server.answered = true;
            let request = String::from_utf8_lossy(&server.request).into_owned();
            // A request the PC cannot read gets no answer; the PC closes.
            if let Ok(request) = Request::parse(&server.request) {
                let answer = request.answer();
                replies.push(server_segment(pc, camera, server, Flags::ACK_PSH, answer));
                server.next = server.next.wrapping_add(answer.len() as u32);
            }
            replies.push(server_segment(pc, camera, server, Flags::ACK_FIN, &[]));
            server.next = server.next.wrapping_add(1);
            if self.requests.len() < REQUESTS_KEPT {
                self.requests
                    .push(request.lines().next().unwrap_or_default().to_owned());
            }
        }
        Some(replies)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Flags {
    syn: bool,
    psh: bool,
    fin: bool,
}

impl Flags {
    const SYN_ACK: Self = Self {
        syn: true,
        psh: false,
        fin: false,
    };
    const ACK: Self = Self {
        syn: false,
        psh: false,
        fin: false,
    };
    const ACK_PSH: Self = Self {
        syn: false,
        psh: true,
        fin: false,
    };
    const ACK_FIN: Self = Self {
        syn: false,
        psh: false,
        fin: true,
    };
}

fn server_segment(
    pc: ([u8; 6], [u8; 4]),
    camera: ([u8; 6], [u8; 4]),
    server: &Server,
    flags: Flags,
    data: &[u8],
) -> Vec<u8> {
    let mut payload = vec![0u8; 20 + data.len()];
    {
        let mut tcp = TcpPacket::new_unchecked(&mut payload[..]);
        tcp.set_src_port(server.port);
        tcp.set_dst_port(server.camera_port);
        tcp.set_seq_number(TcpSeqNumber(server.next as i32));
        tcp.set_ack_number(TcpSeqNumber(server.camera_next as i32));
        tcp.set_header_len(20);
        tcp.set_syn(flags.syn);
        tcp.set_ack(true);
        tcp.set_psh(flags.psh);
        tcp.set_fin(flags.fin);
        tcp.set_window_len(WINDOW);
        tcp.set_urgent_at(0);
        tcp.payload_mut().copy_from_slice(data);
        tcp.fill_checksum(&ipv4(pc.1), &ipv4(camera.1));
    }
    ipv4_frame(&pc.0, camera.0, pc.1, camera.1, IpProtocol::Tcp, &payload)
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;

    #[test]
    fn queues_and_even_unbound_listener_resources_refuse_capture() {
        let mut pc = Pc::default();
        pc.validate_checkpoint_state().unwrap();
        pc.pending.push((None, vec![0; 3]));
        assert!(pc.validate_checkpoint_state().is_err());
        pc.pending.clear();
        pc.listeners.push(Listener::default());
        assert!(pc.validate_checkpoint_state().is_err());
        // The guard must run before serialization: listener resources are skipped.
        let encoded = serde_json::to_value(&pc).unwrap();
        assert!(encoded.get("listeners").is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn bound_loopback_listener_refuses_capture() {
        let mut listener = Listener::default();
        assert!(listener.accept(0).is_none());
        assert!(!listener.failed());
        let pc = Pc {
            listeners: vec![listener],
            ..Default::default()
        };
        assert!(pc.validate_checkpoint_state().is_err());
    }
}

#[cfg(test)]
mod half_close_tests {
    use super::*;
    use smoltcp::wire::Ipv4Packet;

    fn tcp(frame: &[u8]) -> TcpPacket<&[u8]> {
        let ip = Ipv4Packet::new_checked(&frame[14..]).unwrap();
        let start = 14 + usize::from(ip.header_len());
        TcpPacket::new_checked(&frame[start..]).unwrap()
    }
    fn incoming(seq: u32, ack: u32, payload: &[u8], syn: bool, fin: bool) -> Vec<u8> {
        let mut bytes = vec![0; 20 + payload.len()];
        let mut p = TcpPacket::new_unchecked(&mut bytes[..]);
        p.set_src_port(NOTIFY_PORT);
        p.set_dst_port(NOTIFY_LOCAL_PORT);
        p.set_header_len(20);
        p.set_seq_number(TcpSeqNumber(seq as i32));
        p.set_ack_number(TcpSeqNumber(ack as i32));
        p.set_ack(true);
        p.set_syn(syn);
        p.set_fin(fin);
        p.set_window_len(8192);
        p.payload_mut().copy_from_slice(payload);
        bytes
    }
    fn receive(pc: &mut Pc, bytes: &[u8]) -> Vec<Vec<u8>> {
        pc.segment(
            ([2; 6], [192, 168, 1, 2]),
            ([4; 6], [192, 168, 1, 4]),
            &TcpPacket::new_checked(bytes).unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn notify_half_closes_once_and_drains_second_response() {
        let endpoints = Endpoints {
            phone_mac: [2; 6],
            phone: [192, 168, 1, 2],
            host_mac: [4; 6],
            host: [192, 168, 1, 4],
        };
        let (connection, syn) = Connection::open(
            endpoints,
            NOTIFY_PORT,
            NOTIFY_LOCAL_PORT,
            b"NOTIFY\r\n".to_vec(),
            None,
        );
        let initial = tcp(&syn).seq_number().0 as u32 + 1;
        let mut pc = Pc::default();
        pc.notifies.push(connection);
        let handshake = receive(&mut pc, &incoming(100, initial, &[], true, false));
        let request = handshake
            .iter()
            .map(|f| tcp(f))
            .find(|p| !p.payload().is_empty())
            .unwrap();
        let acknowledged = request.seq_number().0 as u32 + request.payload().len() as u32;
        let prefix = b"HTTP/1.1 200 OK";
        let first = receive(&mut pc, &incoming(101, acknowledged, prefix, false, false));
        assert!(first.iter().all(|f| !tcp(f).fin()));
        let first = receive(
            &mut pc,
            &incoming(
                101 + prefix.len() as u32,
                acknowledged,
                b"\r\n",
                false,
                false,
            ),
        );
        assert_eq!(first.iter().filter(|f| tcp(f).fin()).count(), 1);
        let fin = first.iter().map(|f| tcp(f)).find(|p| p.fin()).unwrap();
        let fin_ack = (fin.seq_number().0 as u32).wrapping_add(1);
        assert_eq!(pc.notifies[0].fingerprint()["fin_acked"], false);
        // An ACK of our FIN does not close the receive side.
        let next = 101 + prefix.len() as u32 + 2;
        assert!(receive(&mut pc, &incoming(next, fin_ack, &[], false, false)).is_empty());
        assert_eq!(pc.notifies[0].fingerprint()["fin_acked"], true);
        let second = b"HTTP/1.1 200 OK\r\n";
        let replies = receive(&mut pc, &incoming(next, fin_ack, second, false, false));
        assert_eq!(replies.len(), 1);
        let ack = tcp(&replies[0]);
        assert!(ack.ack() && !ack.fin() && !ack.rst());
        assert_eq!(ack.ack_number().0 as u32, next + second.len() as u32);
        let replies = receive(
            &mut pc,
            &incoming(next + second.len() as u32, fin_ack, &[], false, true),
        );
        assert_eq!(replies.len(), 1);
        assert!(!tcp(&replies[0]).fin());
        let end = next + second.len() as u32;
        for packet in [
            incoming(next, fin_ack, second, false, false),
            incoming(end, fin_ack, &[], false, true),
            incoming(end + 1, fin_ack, b"late", false, false),
        ] {
            let duplicate = receive(&mut pc, &packet);
            assert_eq!(duplicate.len(), 1);
            let ack = tcp(&duplicate[0]);
            assert!(ack.ack() && !ack.fin() && !ack.rst());
            assert_eq!(ack.ack_number().0 as u32, end + 1);
        }
        assert_eq!(
            pc.notifies[0].received(),
            [prefix.as_slice(), b"\r\n", second].concat()
        );
    }
}
