//! A virtual phone that joins the access point the host serves.
//!
//! When a hosted network starts beaconing, the phone authenticates (open
//! system) and associates with it, the way a phone joins a camera's network
//! for its companion app. Its frames arrive as received management frames;
//! the host's answers, transmitted as management frames addressed to the
//! phone, advance it. Once associated, it takes an address from the host's
//! DHCP server and answers ARP for it, then opens the TCP connection the run
//! gives it. It consumes only what the host transmits and the board time,
//! never host state.
use crate::phone_tcp::{
    BridgeOptions, Connection, Endpoints, FIRST_LOCAL_PORT, Listener, TcpOptions,
};
use crate::virtual_network::{ethernet_frame, udp_frame};
use serde::{Deserialize, Serialize};
use smoltcp::wire::{
    DhcpMessageType, DhcpPacket, DhcpRepr, EthernetAddress, IpProtocol, Ipv4Address, Ipv4Packet,
    TcpPacket, UdpPacket,
};

/// Received-frame kinds: data (Ethernet-format) and management.
pub const DATA: u8 = 0;
pub const MANAGEMENT: u8 = 3;
const ETHERTYPE_IPV4: u16 = 0x0800;
const ETHERTYPE_ARP: u16 = 0x0806;
const DHCP_CLIENT_PORT: u16 = 68;
const DHCP_SERVER_PORT: u16 = 67;
const BROADCAST: [u8; 6] = [0xff; 6];
/// DHCP messages a phone sends for one exchange before it gives up.
const DHCP_ATTEMPTS: u8 = 8;

const AUTHENTICATION: u16 = 0x00b0;
const ASSOCIATION_REQUEST: u16 = 0x0000;
const ASSOCIATION_RESPONSE: u16 = 0x0010;
const DISASSOCIATION: u16 = 0x00a0;
const DEAUTHENTICATION: u16 = 0x00c0;
/// ESS, short preamble and short slot time.
const CAPABILITY: u16 = 0x0421;
const LISTEN_INTERVAL: u16 = 10;
/// 802.11b basic rates and the 802.11g rates, in 500 kb/s units.
const SUPPORTED_RATES: [u8; 8] = [0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24];
const EXTENDED_RATES: [u8; 4] = [0x30, 0x48, 0x60, 0x6c];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhoneOptions {
    /// The phone's station address.
    pub address: [u8; 6],
    /// The TCP connection the phone opens to the host once it has an
    /// address.
    #[serde(default)]
    pub tcp: Option<TcpOptions>,
    /// Loopback ports whose native clients the phone carries to host ports.
    #[serde(default)]
    pub bridge: Vec<BridgeOptions>,
}

impl PhoneOptions {
    pub fn validate(&self, host: [u8; 6]) -> Result<(), String> {
        if self.address == [0; 6] || self.address[0] & 1 != 0 || self.address == host {
            return Err(
                "MT5931 phone address must be a nonzero unicast address other than the host's"
                    .into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// No hosted network beacons yet.
    #[default]
    Idle,
    Authenticating,
    Associating,
    Associated {
        aid: u16,
    },
    /// The host refused or ended the link: the frame subtype and its status
    /// or reason code.
    Refused {
        subtype: u16,
        code: u16,
    },
}

/// The phone's DHCP client.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dhcp {
    #[default]
    Unconfigured,
    Discovering,
    Requesting {
        offered: [u8; 4],
        server: [u8; 4],
    },
    Bound {
        address: [u8; 4],
        server: [u8; 4],
        server_mac: [u8; 6],
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Phone {
    options: PhoneOptions,
    phase: Phase,
    bssid: Option<[u8; 6]>,
    ssid: Vec<u8>,
    sequence: u16,
    /// Frames the phone sends next, after `delay` board ticks from the poll
    /// that first sees them: a phone answers after the host's frame is on
    /// the air, never inside the host's transmission.
    outbox: Vec<(u8, Vec<u8>)>,
    delay: u64,
    /// The board time the outbox goes out, once a poll has seen it.
    due: Option<u64>,
    dhcp: Dhcp,
    /// The board time the phone repeats its unanswered DHCP message, and
    /// how many it has sent for the current exchange.
    #[serde(default)]
    retry: Option<u64>,
    #[serde(default)]
    attempts: u8,
    /// TCP connections: the run's, then one per bridged client.
    #[serde(default)]
    connections: Vec<Connection>,
    /// One listener per bridge, bound on first use.
    #[serde(skip)]
    listeners: Vec<Listener>,
    /// The board time the phone next looks at its bridges.
    #[serde(default)]
    bridge_due: u64,
}

impl Phone {
    pub fn new(options: PhoneOptions) -> Self {
        Self {
            options,
            phase: Phase::Idle,
            bssid: None,
            ssid: Vec::new(),
            sequence: 0,
            outbox: Vec::new(),
            delay: 0,
            due: None,
            dhcp: Dhcp::Unconfigured,
            retry: None,
            attempts: 0,
            connections: Vec::new(),
            listeners: Vec::new(),
            bridge_due: 0,
        }
    }

    /// Start the shared Ethernet client when an external radio has already
    /// completed association and any required link authentication.
    pub fn from_association(
        options: PhoneOptions,
        bssid: [u8; 6],
        aid: u16,
    ) -> Result<Self, String> {
        options.validate(bssid)?;
        if !(1..=2007).contains(&aid) || bssid == [0; 6] || bssid[0] & 1 != 0 {
            return Err("invalid Wi-Fi association".into());
        }
        let mut phone = Self::new(options);
        phone.bssid = Some(bssid);
        phone.start_dhcp(aid, 1);
        Ok(phone)
    }

    fn start_dhcp(&mut self, aid: u16, reply_delay: u64) {
        self.phase = Phase::Associated { aid };
        self.dhcp = Dhcp::Discovering;
        let discover = self.dhcp_message(DhcpMessageType::Discover, None, None);
        self.send(DATA, discover, reply_delay);
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn fingerprint(&self) -> serde_json::Value {
        serde_json::json!({
            "address": self.options.address,
            "phase": self.phase,
            "bssid": self.bssid,
            "ssid": String::from_utf8_lossy(&self.ssid),
            "dhcp": self.dhcp,
            "dhcp_attempts": self.attempts,
            "tcp": self.connections.iter().map(Connection::fingerprint).collect::<Vec<_>>(),
            "bridge_failed": self.listeners.iter().any(Listener::failed),
        })
    }

    /// A hosted network started beaconing: join it `join_delay` board ticks
    /// later, unless already joining.
    pub fn network_hosted(&mut self, bssid: [u8; 6], ssid: &[u8], join_delay: u64) {
        if matches!(self.phase, Phase::Idle | Phase::Refused { .. }) {
            self.bssid = Some(bssid);
            self.ssid = ssid.to_vec();
            self.phase = Phase::Authenticating;
            let mut body = Vec::with_capacity(6);
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            let request = self.frame(AUTHENTICATION, &body);
            self.send(MANAGEMENT, request, join_delay);
        }
    }

    /// The hosted network stopped.
    pub fn network_ended(&mut self, bssid: [u8; 6]) {
        if self.bssid == Some(bssid) {
            self.phase = Phase::Idle;
            self.dhcp = Dhcp::Unconfigured;
            self.outbox.clear();
            self.due = None;
            self.retry = None;
            self.connections.clear();
        }
    }

    fn send(&mut self, kind: u8, frame: Vec<u8>, delay: u64) {
        self.outbox.push((kind, frame));
        self.delay = delay;
        self.due = None;
    }

    /// The board time the phone next acts at, if it has frames to send or
    /// a DHCP message to repeat.
    pub fn deadline(&self, now: u64) -> Option<u64> {
        let send = (!self.outbox.is_empty()).then(|| self.due.unwrap_or(now).max(now));
        let bridge = (self.address().is_some() && !self.options.bridge.is_empty())
            .then(|| self.bridge_due.max(now));
        send.into_iter()
            .chain(self.retry.map(|retry| retry.max(now)))
            .chain(bridge)
            .min()
    }

    /// Advance to `now`: at most `capacity` frames from the outbox, with
    /// their kinds, once it is due. An unanswered DHCP message repeats every
    /// `retry_delay` ticks; bridges are looked at every `bridge_interval`.
    pub fn poll(
        &mut self,
        now: u64,
        retry_delay: u64,
        bridge_interval: u64,
        capacity: usize,
    ) -> Vec<(u8, Vec<u8>)> {
        if now >= self.bridge_due && self.address().is_some() && !self.options.bridge.is_empty() {
            self.bridge_due = now.saturating_add(bridge_interval);
            for frame in self.bridge() {
                self.send(DATA, frame, 0);
            }
        }
        if self.retry.is_some_and(|retry| now >= retry) {
            self.retry = None;
            if let Some(message) = self.dhcp_pending() {
                self.send(DATA, message, 0);
            }
        }
        if self.outbox.is_empty() {
            return Vec::new();
        }
        match self.due {
            None => {
                self.due = Some(now.saturating_add(self.delay));
                Vec::new()
            }
            Some(due) if now >= due => {
                if capacity < self.outbox.len() {
                    // The chip's receive queue is full: the rest goes out
                    // with a later poll, in order.
                    let rest = self.outbox.split_off(capacity);
                    let frames = std::mem::replace(&mut self.outbox, rest);
                    self.due = Some(now.saturating_add(bridge_interval.max(1)));
                    return frames;
                }
                self.due = None;
                let frames = std::mem::take(&mut self.outbox);
                if matches!(self.dhcp, Dhcp::Discovering | Dhcp::Requesting { .. }) {
                    self.attempts = self.attempts.saturating_add(1);
                    if self.attempts < DHCP_ATTEMPTS {
                        self.retry = Some(now.saturating_add(retry_delay));
                    }
                }
                frames
            }
            Some(_) => Vec::new(),
        }
    }

    /// A management frame the host transmitted: false when it is not
    /// addressed to the phone. Answers wait `reply_delay` board ticks.
    pub fn management(&mut self, frame: &[u8], reply_delay: u64) -> bool {
        let Some(bssid) = self.bssid else {
            return false;
        };
        if frame.len() < 24 || frame[4..10] != self.options.address || frame[10..16] != bssid {
            return false;
        }
        let subtype = u16::from_le_bytes([frame[0], frame[1]]) & 0xfc;
        let word = |at: usize| {
            frame
                .get(at..at + 2)
                .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        };
        match (subtype, &self.phase) {
            (AUTHENTICATION, Phase::Authenticating) if word(26) == Some(2) => {
                let status = word(28).unwrap_or(u16::MAX);
                if status == 0 {
                    self.phase = Phase::Associating;
                    let request = self.association_request();
                    self.send(MANAGEMENT, request, reply_delay);
                } else {
                    self.phase = Phase::Refused {
                        subtype,
                        code: status,
                    };
                }
            }
            (ASSOCIATION_RESPONSE, Phase::Associating) => {
                let status = word(26).unwrap_or(u16::MAX);
                if status == 0 {
                    self.start_dhcp(word(28).unwrap_or(0) & 0x3fff, reply_delay);
                } else {
                    self.phase = Phase::Refused {
                        subtype,
                        code: status,
                    };
                }
            }
            (DEAUTHENTICATION | DISASSOCIATION, _) => {
                self.phase = Phase::Refused {
                    subtype,
                    code: word(24).unwrap_or(0),
                };
                self.dhcp = Dhcp::Unconfigured;
            }
            _ => {}
        }
        true
    }

    /// An Ethernet-format data frame the host transmitted on the hosted
    /// network. Answers wait `reply_delay` board ticks.
    pub fn data(&mut self, frame: &[u8], reply_delay: u64) {
        if !matches!(self.phase, Phase::Associated { .. }) || frame.len() < 14 {
            return;
        }
        let destination: [u8; 6] = frame[..6].try_into().unwrap();
        if destination != self.options.address && destination != BROADCAST {
            return;
        }
        let source: [u8; 6] = frame[6..12].try_into().unwrap();
        let payload = &frame[14..];
        let replies = match u16::from_be_bytes([frame[12], frame[13]]) {
            ETHERTYPE_ARP => self.arp(payload).into_iter().collect(),
            ETHERTYPE_IPV4 => self.ipv4(source, payload),
            _ => Vec::new(),
        };
        for reply in replies {
            self.send(DATA, reply, reply_delay);
        }
    }

    /// The phone's bound address.
    pub fn address(&self) -> Option<[u8; 4]> {
        match self.dhcp {
            Dhcp::Bound { address, .. } => Some(address),
            _ => None,
        }
    }

    /// An ARP reply for a request that asks for the phone's address.
    fn arp(&self, payload: &[u8]) -> Option<Vec<u8>> {
        let address = self.address()?;
        if payload.len() < 28
            || payload[..8] != [0, 1, 8, 0, 6, 4, 0, 1]
            || payload[24..28] != address
        {
            return None;
        }
        let mut reply = vec![0u8; 28];
        reply[..8].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
        reply[8..14].copy_from_slice(&self.options.address);
        reply[14..18].copy_from_slice(&address);
        reply[18..28].copy_from_slice(&payload[8..18]);
        Some(ethernet_frame(
            &payload[8..14].try_into().unwrap(),
            &self.options.address,
            ETHERTYPE_ARP,
            &reply,
        ))
    }

    fn ipv4(&mut self, source_mac: [u8; 6], payload: &[u8]) -> Vec<Vec<u8>> {
        let Ok(ip) = Ipv4Packet::new_checked(payload) else {
            return Vec::new();
        };
        match ip.next_header() {
            IpProtocol::Udp => {
                let Ok(udp) = UdpPacket::new_checked(ip.payload()) else {
                    return Vec::new();
                };
                if udp.dst_port() != DHCP_CLIENT_PORT || udp.src_port() != DHCP_SERVER_PORT {
                    return Vec::new();
                }
                self.dhcp_reply(source_mac, udp.payload())
                    .into_iter()
                    .collect()
            }
            IpProtocol::Tcp if Some(ip.dst_addr().octets()) == self.address() => {
                let Ok(tcp) = TcpPacket::new_checked(ip.payload()) else {
                    return Vec::new();
                };
                self.connections
                    .iter_mut()
                    .find_map(|connection| connection.receive(tcp.src_port(), tcp.dst_port(), &tcp))
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// Append to the configured TCP byte stream and drain all bytes received
    /// since the last successful exchange. An empty write just reads. Once
    /// DHCP has opened the connection, bytes can queue behind the initial
    /// script during SYN or a closed window. Poll to deliver outgoing frames.
    /// Each pending buffer holds at most 64 KiB. Errors drain neither side.
    pub fn exchange(&mut self, outbound: &[u8]) -> Result<Vec<u8>, String> {
        let (Some(options), [connection]) = (&self.options.tcp, self.connections.as_mut_slice())
        else {
            return Err("expected one configured phone TCP connection".into());
        };
        if !self.options.bridge.is_empty() {
            return Err("phone TCP exchange cannot use a bridge".into());
        }
        let received = connection.exchange(options.port, outbound)?;
        for frame in connection.flush() {
            self.send(DATA, frame, 0);
        }
        Ok(received)
    }

    /// The phone's TCP connections.
    pub fn connections(&self) -> &[Connection] {
        &self.connections
    }

    /// New bridged clients' SYNs, then every connection's pending segments.
    fn bridge(&mut self) -> Vec<Vec<u8>> {
        let Some(endpoints) = self.endpoints() else {
            return Vec::new();
        };
        self.listeners
            .resize_with(self.options.bridge.len(), Listener::default);
        let mut frames = Vec::new();
        for (index, bridge) in self.options.bridge.iter().enumerate() {
            while let Some(stream) = self.listeners[index].accept(bridge.host_port) {
                let local_port = FIRST_LOCAL_PORT.wrapping_add(self.connections.len() as u16);
                let (connection, syn) = Connection::open(
                    endpoints,
                    bridge.camera_port,
                    local_port,
                    Vec::new(),
                    Some(stream),
                );
                self.connections.push(connection);
                frames.push(syn);
            }
        }
        for connection in &mut self.connections {
            frames.extend(connection.pump());
        }
        frames
    }

    /// The phone's and the host's addresses, once the phone is bound.
    fn endpoints(&self) -> Option<Endpoints> {
        match self.dhcp {
            Dhcp::Bound {
                address,
                server,
                server_mac,
            } => Some(Endpoints {
                phone_mac: self.options.address,
                phone: address,
                host_mac: server_mac,
                host: server,
            }),
            _ => None,
        }
    }

    /// The host's DHCP answer for this phone's transaction.
    fn dhcp_reply(&mut self, server_mac: [u8; 6], payload: &[u8]) -> Option<Vec<u8>> {
        let packet = DhcpPacket::new_checked(payload).ok()?;
        let repr = DhcpRepr::parse(&packet).ok()?;
        if repr.transaction_id != self.transaction()
            || repr.client_hardware_address.0 != self.options.address
        {
            return None;
        }
        let server = repr.server_identifier?.octets();
        let offered = repr.your_ip.octets();
        match (repr.message_type, &self.dhcp) {
            (DhcpMessageType::Offer, Dhcp::Discovering) => {
                self.dhcp = Dhcp::Requesting { offered, server };
                self.attempts = 0;
                self.retry = None;
                Some(self.dhcp_message(DhcpMessageType::Request, Some(offered), Some(server)))
            }
            (
                DhcpMessageType::Ack,
                Dhcp::Requesting {
                    offered: requested, ..
                },
            ) if *requested == offered => {
                self.dhcp = Dhcp::Bound {
                    address: offered,
                    server,
                    server_mac,
                };
                self.retry = None;
                // With an address, the phone opens the run's connection.
                let options = self.options.tcp.clone()?;
                let (connection, syn) = Connection::open(
                    self.endpoints()?,
                    options.port,
                    FIRST_LOCAL_PORT,
                    options.send,
                    None,
                );
                self.connections.push(connection);
                Some(syn)
            }
            (DhcpMessageType::Nak, Dhcp::Requesting { .. }) => {
                self.dhcp = Dhcp::Discovering;
                self.attempts = 0;
                self.retry = None;
                Some(self.dhcp_message(DhcpMessageType::Discover, None, None))
            }
            _ => None,
        }
    }

    /// The DHCP message the phone repeats while it waits for an answer.
    fn dhcp_pending(&self) -> Option<Vec<u8>> {
        match self.dhcp {
            Dhcp::Discovering => Some(self.dhcp_message(DhcpMessageType::Discover, None, None)),
            Dhcp::Requesting { offered, server } => {
                Some(self.dhcp_message(DhcpMessageType::Request, Some(offered), Some(server)))
            }
            _ => None,
        }
    }

    /// The phone's DHCP transaction id, from its address.
    fn transaction(&self) -> u32 {
        u32::from_be_bytes(self.options.address[2..6].try_into().unwrap())
    }

    /// A broadcast DHCP DISCOVER or REQUEST from the phone.
    fn dhcp_message(
        &self,
        message_type: DhcpMessageType,
        requested: Option<[u8; 4]>,
        server: Option<[u8; 4]>,
    ) -> Vec<u8> {
        let address =
            |octets: [u8; 4]| Ipv4Address::new(octets[0], octets[1], octets[2], octets[3]);
        let repr = DhcpRepr {
            message_type,
            transaction_id: self.transaction(),
            secs: 0,
            client_hardware_address: EthernetAddress(self.options.address),
            client_ip: Ipv4Address::UNSPECIFIED,
            your_ip: Ipv4Address::UNSPECIFIED,
            server_ip: Ipv4Address::UNSPECIFIED,
            router: None,
            subnet_mask: None,
            relay_agent_ip: Ipv4Address::UNSPECIFIED,
            broadcast: true,
            requested_ip: requested.map(address),
            client_identifier: Some(EthernetAddress(self.options.address)),
            server_identifier: server.map(address),
            parameter_request_list: Some(&[1, 3, 6]),
            dns_servers: None,
            max_size: None,
            lease_duration: None,
            renew_duration: None,
            rebind_duration: None,
            additional_options: &[],
        };
        let mut payload = vec![0u8; repr.buffer_len()];
        repr.emit(&mut DhcpPacket::new_unchecked(&mut payload[..]))
            .expect("a DHCP client message fits its own buffer");
        udp_frame(
            &BROADCAST,
            &self.options.address,
            [0; 4],
            [255; 4],
            DHCP_CLIENT_PORT,
            DHCP_SERVER_PORT,
            &payload,
        )
    }

    fn association_request(&mut self) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&CAPABILITY.to_le_bytes());
        body.extend_from_slice(&LISTEN_INTERVAL.to_le_bytes());
        body.extend_from_slice(&[0, self.ssid.len() as u8]);
        body.extend_from_slice(&self.ssid);
        body.extend_from_slice(&[1, SUPPORTED_RATES.len() as u8]);
        body.extend_from_slice(&SUPPORTED_RATES);
        body.extend_from_slice(&[50, EXTENDED_RATES.len() as u8]);
        body.extend_from_slice(&EXTENDED_RATES);
        self.frame(ASSOCIATION_REQUEST, &body)
    }

    /// A management frame from the phone to the BSS.
    fn frame(&mut self, subtype: u16, body: &[u8]) -> Vec<u8> {
        let bssid = self.bssid.unwrap_or([0xff; 6]);
        let mut frame = vec![0u8; 24];
        frame[..2].copy_from_slice(&subtype.to_le_bytes());
        frame[4..10].copy_from_slice(&bssid);
        frame[10..16].copy_from_slice(&self.options.address);
        frame[16..22].copy_from_slice(&bssid);
        frame[22..24].copy_from_slice(&(self.sequence << 4).to_le_bytes());
        self.sequence = (self.sequence + 1) & 0xfff;
        frame.extend_from_slice(body);
        frame
    }
}

#[cfg(test)]
mod exchange_tests {
    use super::*;
    use crate::phone_tcp::State;
    use smoltcp::wire::TcpSeqNumber;

    fn phone() -> Phone {
        let mut phone = Phone::new(PhoneOptions {
            address: [2, 0, 0, 0, 0, 1],
            tcp: Some(TcpOptions {
                port: 1234,
                send: b"init".to_vec(),
            }),
            bridge: vec![],
        });
        assert!(phone.exchange(&[]).is_err());
        let endpoints = Endpoints {
            phone_mac: phone.options.address,
            phone: [10, 0, 0, 1],
            host_mac: [2, 0, 0, 0, 0, 2],
            host: [10, 0, 0, 2],
        };
        let (connection, _) =
            Connection::open(endpoints, 1234, FIRST_LOCAL_PORT, b"init".to_vec(), None);
        phone.connections.push(connection);
        phone
    }

    fn reply(phone: &mut Phone, seq: i32, data: &[u8]) -> Vec<Vec<u8>> {
        let c = &mut phone.connections[0];
        let mut bytes = vec![0; 20 + data.len()];
        let mut tcp = TcpPacket::new_unchecked(&mut bytes[..]);
        tcp.set_header_len(20);
        tcp.set_syn(c.state() == &State::SynSent);
        tcp.set_ack(true);
        tcp.set_seq_number(TcpSeqNumber(seq));
        tcp.set_ack_number(TcpSeqNumber(
            c.fingerprint()["send_next"].as_u64().unwrap() as i32
        ));
        tcp.set_window_len(5);
        tcp.payload_mut().copy_from_slice(data);
        c.receive(
            1234,
            FIRST_LOCAL_PORT,
            &TcpPacket::new_checked(bytes.as_slice()).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn exchange_preserves_script_window_and_drain_order() {
        let mut p = phone();
        assert!(p.exchange(b"abc").unwrap().is_empty());
        assert!(p.outbox.is_empty());
        let syn_ack = reply(&mut p, 50, b"");
        assert_eq!(&syn_ack[1][54..], b"inita");
        let ack = reply(&mut p, 51, b"one");
        assert_eq!(&ack[1][54..], b"bc");
        reply(&mut p, 54, b"two");
        assert!(p.exchange(&vec![0; 65537]).is_err());
        assert_eq!(p.exchange(b"next").unwrap(), b"onetwo");
        assert!(p.exchange(&[]).unwrap().is_empty());
        assert!(p.poll(1, 1, 1, 1).is_empty());
        let frames = p.poll(1, 1, 1, 1);
        assert_eq!(&frames[0].1[54..], b"next");
    }

    #[test]
    fn exchange_rejects_ambiguous_or_unusable_connections() {
        let mut p = phone();
        p.options.bridge.push(BridgeOptions {
            host_port: 1,
            camera_port: 2,
        });
        assert!(p.exchange(b"data").is_err());
        p.options.bridge.clear();
        p.connections[0].half_close();
        assert!(p.exchange(&[]).is_err());
        for state in ["Reset", "Closed"] {
            let mut p = phone();
            let mut saved = serde_json::to_value(&p.connections[0]).unwrap();
            saved["state"] = state.into();
            p.connections[0] = serde_json::from_value(saved).unwrap();
            assert!(p.exchange(b"data").is_err());
        }
        let mut p = phone();
        reply(&mut p, 0, b"");
        for i in 0..65 {
            reply(&mut p, 1 + i * 1024, &[7; 1024]);
        }
        assert!(p.exchange(&[]).is_err());
        assert_eq!(p.connections[0].received().len(), 65536);
    }
}
