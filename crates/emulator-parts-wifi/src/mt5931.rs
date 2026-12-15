//! MT5931 HIF command/event ABI and one virtual access point, open or WPA2-PSK.
//! Protocol references are in README.md. The endpoint has no RF peers unless
//! an access point is configured, and it consumes only register and FIFO
//! transactions.
use fujimod_emulator_parts_wifi_network::phone::{Phone, PhoneOptions};
use fujimod_emulator_parts_wifi_network::virtual_network::{AccessPoint, Network};
use fujimod_emulator_parts_wifi_network::wpa2::{self, Authenticator, Phase};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const EVENT_COMMAND_RESULT: u8 = 0x01;
const EVENT_CAPABILITY: u8 = 0x02;
const EVENT_LINK_QUALITY: u8 = 0x05;
const EVENT_BASIC_CONFIG: u8 = 0x09;
const EVENT_ACTIVATE_STA_REC: u8 = 0x0b;
const EVENT_SCAN_DONE: u8 = 0x0f;
const EVENT_SCAN_CHANGE: u8 = 0x15;
const EVENT_TX_DONE: u8 = 0x17;
const EVENT_CHANNEL_PRIVILEGE: u8 = 0x18;
/// WHISR bits 0-2 (TX, RX0 and RX1 done) clear when read in the default
/// register mode.
const READ_CLEAR_MASK: u32 = 0x7;

/// X70 board ticks per millisecond (the run configuration's 12 MHz clock).
const TICKS_PER_MILLISECOND: u64 = 12_000;
/// How often an open host TCP stream is polled for new data: 10 ms.
const HOST_POLL_TICKS: u64 = 120_000;
/// Board time between a hosted network's first beacon content and the
/// phone's authentication request: the host finishes its AP setup first.
const PHONE_JOIN_TICKS: u64 = 500 * TICKS_PER_MILLISECOND;
/// Station-record index of a received frame from a station the host has no
/// record for.
const NO_STATION_RECORD: u8 = 0xff;
/// Packets the receive FIFO the phone's frames arrive through holds.
const RX_QUEUE_PACKETS: usize = 16;
/// Board time a phone takes to answer a frame the host transmitted to it.
const PHONE_REPLY_TICKS: u64 = TICKS_PER_MILLISECOND;
/// Board time a phone waits before it repeats an unanswered DHCP message.
const PHONE_DHCP_RETRY_TICKS: u64 = 2_000 * TICKS_PER_MILLISECOND;
/// Bit position of the network index in a received packet's flags (byte 5):
/// stock classifies a received data packet by that network and drops one
/// for a network that is not active.
const RX_NETWORK_SHIFT: u8 = 4;
/// Bit position of the network index in a transmitted packet's byte 5: the
/// host sends its hosted network's data with 0x10 (network 1), its station
/// data with 0.
const TX_NETWORK_SHIFT: u8 = 4;
/// Function-1 block size stock configures before any HIF transfer.
const SDIO_BLOCK_BYTES: usize = 512;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub mac_address: [u8; 6],
    #[serde(default)]
    pub access_point: Option<AccessPoint>,
    /// Explicit boot capability body. Absence refuses command 0x80.
    #[serde(default)]
    pub capability_reply: Option<[u8; 20]>,
    /// A phone that joins the access point the host serves.
    #[serde(default)]
    pub phone: Option<PhoneOptions>,
}

impl Options {
    pub fn validate(&self) -> Result<(), String> {
        if self.mac_address == [0; 6] || self.mac_address[0] & 1 != 0 {
            return Err("MT5931 permanent MAC must be a nonzero unicast address".into());
        }
        if let Some(access_point) = &self.access_point {
            access_point.validate()?;
        }
        if let Some(phone) = &self.phone {
            phone.validate(self.mac_address)?;
        }
        Ok(())
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Station {
    bssid: Option<[u8; 6]>,
    address: Option<[u8; 6]>,
    selector: u8,
    associated: bool,
}

/// Op mode in SET_BSS_INFO for a network the host serves as access point.
const OP_MODE_ACCESS_POINT: u8 = 2;
/// Networks the chip keeps BSS state for (AIS, P2P, BOW).
const NETWORKS: usize = 3;

/// One host network's BSS, as BSS_ACTIVATE_CTRL (0x15), SET_BSS_INFO (0x16)
/// and UPDATE_BEACON_CONTENT (0x1c) describe it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Bss {
    active: bool,
    op_mode: u8,
    ssid: Vec<u8>,
    bssid: Option<[u8; 6]>,
    /// The beacon's information elements, once the host supplies them.
    beacon: Option<Vec<u8>>,
}

impl Bss {
    /// The network the host serves as an access point and beacons for.
    pub fn hosting(&self) -> bool {
        self.active && self.op_mode == OP_MODE_ACCESS_POINT && self.beacon.is_some()
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Endpoint {
    mac_address: [u8; 6],
    #[serde(default)]
    access_point: Option<AccessPoint>,
    #[serde(default)]
    capability_reply: Option<[u8; 20]>,
    control: u32,
    interrupt_enable: u32,
    interrupt_status: u32,
    interrupt_output: bool,
    tx_released: [u8; 8],
    rx0: VecDeque<Vec<u8>>,
    rx1: VecDeque<Vec<u8>>,
    station: Station,
    #[serde(default)]
    networks: [Bss; NETWORKS],
    #[serde(default)]
    phone: Option<Phone>,
    /// Station records the host created (UPDATE_STA_RECORD): index and
    /// peer address. The chip names a received frame's record from them.
    #[serde(default)]
    station_records: Vec<(u8, [u8; 6])>,

    #[serde(default)]
    wpa2: Option<Authenticator>,
    /// A keyed exchange has failed; refuse further station traffic until the
    /// next authentication attempt resets it.
    #[serde(default)]
    wpa2_rejected: bool,
    network: Network,
    wlan_ready: bool,
    ownership: u32,
    commands: u64,
    ticks: u64,
    #[serde(default)]
    next_poll: u64,
    last_command: (u8, u8),
    /// The most recent accepted host commands, oldest first, bounded to
    /// COMMAND_HISTORY entries. A refused command fails the run with its
    /// identity and leaves no state behind.
    #[serde(default)]
    history: VecDeque<CommandRecord>,
}

/// Entries kept in the command history.
const COMMAND_HISTORY: usize = 32;
/// Body bytes kept per command history entry.
const COMMAND_HISTORY_BODY: usize = 16;

/// One host command as the chip received it, or a power-off.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommandRecord {
    cid: u8,
    set: bool,
    sequence: u8,
    length: usize,
    /// The first COMMAND_HISTORY_BODY bytes of the body.
    body: Vec<u8>,
    #[serde(default)]
    power_off: bool,
}

impl CommandRecord {
    fn power_off() -> Self {
        Self {
            cid: 0,
            set: false,
            sequence: 0,
            length: 0,
            body: Vec::new(),
            power_off: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Change {
    Control(u32),
    InterruptEnable(u32),
    LowPower(u32),
    ClearInterrupt(u32),
    ClearTx(usize),
    /// The 0x58-byte request-flag window: WHISR bits clear when read unless
    /// WHCR bit 1 selects write-one-to-clear, and both TX credit counters are
    /// drained by the read.
    RequestFlags {
        interrupt_mask: u32,
        drain_tx: bool,
    },
    /// A FIFO read that removed this many queued packets from the named
    /// receive FIFO (0 is RX0, 1 is RX1).
    Receive {
        fifo: u8,
        count: usize,
    },
    /// Frames carry their RX packet kind: 0 data (Ethernet-format, such as
    /// EAPOL and IP), 3 management.
    Response {
        class: u8,
        events: Vec<Vec<u8>>,
        frames: Vec<(u8, Vec<u8>)>,
    },
    TransmitBatch(Vec<Change>),
}

impl Endpoint {
    pub fn new(options: Option<&Options>) -> Self {
        Self {
            mac_address: options.map_or([0; 6], |options| options.mac_address),
            access_point: options.and_then(|options| options.access_point.clone()),
            capability_reply: options.and_then(|options| options.capability_reply),
            phone: options
                .and_then(|options| options.phone.clone())
                .map(Phone::new),
            ..Self::default()
        }
    }

    pub fn fingerprint(&self) -> serde_json::Value {
        serde_json::json!({
            "mac_address": self.mac_address,
            "access_point": self.access_point,
            "capability_reply": self.capability_reply,
            "control": self.control,
            "interrupt_enable": self.interrupt_enable,
            "interrupt_status": self.interrupt_status,
            "interrupt_output": self.interrupt_output,
            "tx_released": self.tx_released,
            "rx0": self.rx0.iter().map(|packet| fujimod_emulator_devices::state::bytes(packet)).collect::<Vec<_>>(),
            "rx1": self.rx1.iter().map(|packet| fujimod_emulator_devices::state::bytes(packet)).collect::<Vec<_>>(),
            "networks": self.networks,
            "station_records": self.station_records,

            "phone": self.phone.as_ref().map(Phone::fingerprint),
            "station": {"bssid": self.station.bssid,
                "address": self.station.address, "selector": self.station.selector,
                "associated": self.station.associated},
            "wpa2": self.wpa2.as_ref().map(|state| serde_json::json!({
                "phase": state.phase, "sequence": state.sequence(),
            })),
            "wpa2_rejected": self.wpa2_rejected,
            "network": self.network.fingerprint(),
            "wlan_ready": self.wlan_ready,
            "ownership": self.ownership,
            "commands": self.commands,
            "ticks": self.ticks,
            "last_command": self.last_command,
            "history": self.history,
        })
    }

    /// The chip lost power: a fresh endpoint that keeps the access point's
    /// network (leases, servers and their counters), which is not part of
    /// the camera.
    pub fn power_off(&mut self, options: Option<&Options>) {
        let network = std::mem::take(&mut self.network);
        // The history is the host's view across power cycles; a power-off
        // entry marks where the chip restarted.
        let history = std::mem::take(&mut self.history);
        *self = Self::new(options);
        self.network = network;
        self.history = history;
        self.push_history(CommandRecord::power_off());
    }

    /// Append an accepted command packet to the history.
    fn record(&mut self, packet: &[u8]) {
        let body = &packet[8..];
        self.push_history(CommandRecord {
            cid: packet[4],
            set: packet[5] == 1,
            sequence: packet[6],
            length: body.len(),
            body: body[..body.len().min(COMMAND_HISTORY_BODY)].to_vec(),
            power_off: false,
        });
    }

    fn push_history(&mut self, record: CommandRecord) {
        if self.history.len() == COMMAND_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(record);
    }

    pub fn interrupt(&self) -> bool {
        self.interrupt_output && self.interrupt_status & self.interrupt_enable != 0
    }

    pub fn low_power(&self, value: u32) -> Result<Change, String> {
        if value & !0x303 != 0 {
            return Err(format!("MT5931 unsupported WHLPCR bits {value:#x}"));
        }
        Ok(Change::LowPower(value))
    }

    pub fn transfer(
        &mut self,
        address: u32,
        write: bool,
        payload: &[u8],
        quantity: usize,
    ) -> Result<(Vec<u8>, Option<Change>), String> {
        // WTDR0 and WTDR1 both carry HIF packets; stock sends data frames
        // through WTDR0 and commands and management frames through WTDR1.
        if (address == 0x28 || address == 0x2c) && write {
            return self.transmit(payload, quantity);
        }
        if address == 0x34 && !write {
            if self.rx1.is_empty() {
                self.poll_network();
            }
            let (data, count) = receive_batch(&self.rx1, quantity, "RX1")?;
            return Ok((data, Some(Change::Receive { fifo: 1, count })));
        }
        if address == 0x30 && !write {
            let (data, count) = receive_batch(&self.rx0, quantity, "RX0")?;
            return Ok((data, Some(Change::Receive { fifo: 0, count })));
        }
        // The stock request-flag reader samples the 0x58-byte window at 0x10.
        // The first word is WHISR; the two TX status words follow it. WHISR
        // bits 0-2 are read-clear unless WHCR bit 1 selects write-one-to-clear,
        // and this bulk read is the access that clears them. Stock dispatches
        // on the sampled value, so the window must still report it.
        if address == 0x10 && !write && quantity == 0x58 {
            let mut block = vec![0u8; 0x58];
            block[..4].copy_from_slice(&self.interrupt_status.to_le_bytes());
            block[4..8].copy_from_slice(&self.tx_released[..4]);
            block[8..12].copy_from_slice(&self.tx_released[4..]);
            // The block also carries the receive batch stock's action table
            // consumes: a count per FIFO at 0x0c/0x0e, then 16 little-endian
            // packet lengths for RX0 at 0x10 and RX1 at 0x30.
            block[0x0c..0x0e].copy_from_slice(&(self.rx0.len() as u16).to_le_bytes());
            block[0x0e..0x10].copy_from_slice(&(self.rx1.len() as u16).to_le_bytes());
            let length_of = |packet: &Vec<u8>| u16::from_le_bytes([packet[0], packet[1]]);
            for (index, packet) in self.rx0.iter().take(16).enumerate() {
                let at = 0x10 + index * 2;
                block[at..at + 2].copy_from_slice(&length_of(packet).to_le_bytes());
            }
            for (index, packet) in self.rx1.iter().take(16).enumerate() {
                let at = 0x30 + index * 2;
                block[at..at + 2].copy_from_slice(&length_of(packet).to_le_bytes());
            }
            let interrupt_mask = if self.control & 2 == 0 {
                self.interrupt_status & READ_CLEAR_MASK
            } else {
                0
            };
            let change = Some(Change::RequestFlags {
                interrupt_mask,
                drain_tx: true,
            });
            return Ok((block, change));
        }
        if quantity != 4 || write && payload.len() != 4 {
            return Err(format!(
                "MT5931 unsupported register/FIFO extent address={address:#x} write={write} bytes={quantity}"
            ));
        }
        if write {
            let value = u32::from_le_bytes(payload.try_into().unwrap());
            let change = match address {
                4 => self.low_power(value)?,
                0xc if value & !6 == 0 => Change::Control(value),
                0x14 => Change::InterruptEnable(value),
                0x10 if self.control & 2 != 0 => Change::ClearInterrupt(value),
                _ => {
                    return Err(format!(
                        "MT5931 unsupported register write {address:#x}={value:#x}"
                    ));
                }
            };
            return Ok((Vec::new(), Some(change)));
        }
        let (value, change) = match address {
            0 => (
                (0x205931 & !0x200000) | if self.wlan_ready { 0x200000 } else { 0 },
                None,
            ),
            4 => (
                0x100 | u32::from(self.interrupt_output) | self.ownership,
                None,
            ),
            0xc => (self.control, None),
            0x14 => (self.interrupt_enable, None),
            0x10 => (
                self.interrupt_status,
                (self.control & 2 == 0).then_some(Change::ClearInterrupt(
                    self.interrupt_status & READ_CLEAR_MASK,
                )),
            ),
            0x20 | 0x24 => {
                let index = (address - 0x20) as usize;
                (
                    u32::from_le_bytes(self.tx_released[index..index + 4].try_into().unwrap()),
                    Some(Change::ClearTx(index)),
                )
            }
            0x50 => {
                let length_of =
                    |packet: &Vec<u8>| u32::from(u16::from_le_bytes([packet[0], packet[1]]));
                let rx0 = self.rx0.front().map_or(0, length_of);
                let rx1 = self.rx1.front().map_or(0, length_of);
                (rx0 | rx1 << 16, None)
            }
            _ => return Err(format!("MT5931 unsupported register read {address:#x}")),
        };
        Ok((value.to_le_bytes().to_vec(), change))
    }

    fn poll_network(&mut self) {
        let Some(access_point) = self.access_point.clone() else {
            return;
        };
        let frames = self.network.poll(&access_point, self.ticks);
        for frame in frames {
            self.push_frame(0, &frame);
        }
    }

    /// Poll the host-side TCP streams when the poll interval has elapsed.
    /// Host replies arrive while the guest is blocked in a receive, so the
    /// device needs its own deadline instead of waiting for an RX read.
    pub fn poll_host(&mut self, now: u64) -> bool {
        let phoned = self.poll_phone(now);
        if now < self.next_poll || !self.network.has_connections() {
            return phoned;
        }
        self.next_poll = now.saturating_add(HOST_POLL_TICKS);
        // Stock lists the receive batch through the request-flag window and
        // then reads exactly those packet lengths. Leave new frames on the
        // host stream until the FIFO drains so that listing stays exact.
        if !self.rx1.is_empty() {
            return false;
        }
        self.ticks = now / TICKS_PER_MILLISECOND;
        self.poll_network();
        true
    }

    /// The board time at which the next host poll is due.
    pub fn next_host_poll(&self, now: u64) -> Option<u64> {
        let phone = self.phone.as_ref().and_then(|phone| phone.deadline(now));
        let network = self
            .network
            .has_connections()
            .then(|| self.next_poll.max(now));
        phone.into_iter().chain(network).min()
    }

    /// Advance the phone to `now`; true when it sent a frame.
    fn poll_phone(&mut self, now: u64) -> bool {
        let capacity = RX_QUEUE_PACKETS.saturating_sub(self.rx1.len());
        let frames = self.phone.as_mut().map_or_else(Vec::new, |phone| {
            phone.poll(now, PHONE_DHCP_RETRY_TICKS, HOST_POLL_TICKS, capacity)
        });
        for (kind, frame) in &frames {
            self.push_hosted_frame(*kind, frame);
        }
        !frames.is_empty()
    }

    /// The station record of a received frame's sender, or none: the
    /// transmitter address of a management frame, the Ethernet source of a
    /// data frame.
    fn sender_record(&self, kind: u8, frame: &[u8]) -> u8 {
        let sender = if kind == fujimod_emulator_parts_wifi_network::phone::DATA {
            6..12
        } else {
            10..16
        };
        frame
            .get(sender)
            .and_then(|sender| {
                self.station_records
                    .iter()
                    .find(|(_, address)| address[..] == *sender)
            })
            .map_or(NO_STATION_RECORD, |(index, _)| *index)
    }

    fn push_frame(&mut self, kind: u8, frame: &[u8]) {
        self.push_frame_from(kind, frame, self.station.selector);
    }

    /// Queue a frame from a peer of the hosted network: the chip names the
    /// sender's station record and the network in the RX packet type.
    fn push_hosted_frame(&mut self, kind: u8, frame: &[u8]) {
        let record = self.sender_record(kind, frame);
        let network = self.networks.iter().position(Bss::hosting).unwrap_or(0) as u8;
        self.push_frame_on(kind, frame, record, network);
    }

    /// Queue a received frame whose sender has station record `record`.
    fn push_frame_from(&mut self, kind: u8, frame: &[u8], record: u8) {
        self.push_frame_on(kind, frame, record, 0);
    }

    /// Queue a received frame for `network` from a sender with station
    /// record `record`.
    fn push_frame_on(&mut self, kind: u8, frame: &[u8], record: u8, network: u8) {
        if self.rx1.len() >= 16 {
            return;
        }
        let length = (12 + frame.len()) as u16;
        let mut packet = vec![0u8; 12 + frame.len()];
        packet[..2].copy_from_slice(&length.to_le_bytes());
        packet[2] = kind;
        packet[5] = network << RX_NETWORK_SHIFT;
        packet[8] = record;
        packet[9] = self.access_point.as_ref().map_or(0, |ap| ap.rcpi);
        packet[12..].copy_from_slice(frame);
        let padded = packet.len().div_ceil(4) * 4;
        packet.resize(padded + 4, 0);
        self.rx1.push_back(packet);
        self.interrupt_status |= 4;
    }

    fn push_event(&mut self, event: Vec<u8>) {
        if self.rx1.len() < 16 {
            let mut packet = event;
            let padded = packet.len().div_ceil(4) * 4;
            packet.resize(padded + 4, 0);
            self.rx1.push_back(packet);
            self.interrupt_status |= 4;
        }
    }

    fn event(id: u8, sequence: u8, body: &[u8]) -> Vec<u8> {
        let mut result = Vec::with_capacity(8 + body.len());
        result.extend_from_slice(&((8 + body.len()) as u16).to_le_bytes());
        result.extend_from_slice(&[1, 0, id, sequence, 0, 0]);
        result.extend_from_slice(body);
        result
    }

    fn command_result(cid: u8, sequence: u8) -> Vec<u8> {
        Self::event(EVENT_COMMAND_RESULT, sequence, &[cid, 0, 0, 0])
    }

    fn transmit(
        &mut self,
        packet: &[u8],
        quantity: usize,
    ) -> Result<(Vec<u8>, Option<Change>), String> {
        if packet.len() != quantity || quantity < 8 {
            return Err("MT5931 truncated HIF header".into());
        }
        let length = tx_packet_length(packet);
        if length < 8 || length > quantity {
            return Err(format!(
                "MT5931 unsupported HIF packet length {length}/{quantity}"
            ));
        }
        // Management frames reach the chip unpadded (a 30-byte authentication
        // frame is a 46-byte transfer), while commands and data frames are
        // padded to a word. A multi-block CMD53 carries whole 512-byte blocks,
        // so the stock driver's TCP segments arrive as the HIF packet plus
        // whatever the block extent holds beyond it; those tail bytes are not
        // part of the packet.
        let block_padded = block_extent(quantity) && quantity - length < SDIO_BLOCK_BYTES;
        if quantity > length + 3 && !block_padded {
            // Stock can put several word-aligned Ethernet packets in one
            // byte-mode transfer. Validate the whole batch before delivering
            // any frames to the network or completing any TX credits.
            let mut frames = Vec::new();
            let mut rest = packet;
            while rest.len() >= 16 {
                let length = tx_packet_length(rest);
                let padded = length.next_multiple_of(4);
                if length < 16 || padded > rest.len() || rest[3] >> 6 != 0 {
                    break;
                }
                frames.push(&rest[..length]);
                rest = &rest[padded..];
            }
            // A multi-block CMD53 ends on a block: what follows the last
            // packet inside that block is block extent, not a packet.
            // X100T 1.11 sends five 1530-byte packets in 15 blocks once a
            // smartphone client selects remote mode.
            let extent = block_extent(quantity) && rest.len() < SDIO_BLOCK_BYTES;
            if (!rest.is_empty() && !extent) || frames.len() < 2 {
                return Err(format!(
                    "MT5931 unsupported HIF packet length {length}/{quantity}"
                ));
            }
            let responses = frames
                .into_iter()
                .map(|frame| self.transmit_frame(frame))
                .collect();
            return Ok((Vec::new(), Some(Change::TransmitBatch(responses))));
        }
        let packet_type = packet[3] >> 6;
        if packet_type == 1 {
            if packet[3] != 0x50 || packet[5] > 1 {
                return Err(format!(
                    "MT5931 unsupported command framing {:02x?}",
                    &packet[..8]
                ));
            }
            let reply = self.command(&packet[..length], length)?;
            self.record(&packet[..length]);
            return Ok(reply);
        }
        if packet_type != 0 && packet_type != 3 {
            return Err(format!("MT5931 unsupported HIF packet type {packet_type}"));
        }
        if length < 16 {
            return Err("MT5931 transmit header truncated".into());
        }
        Ok((Vec::new(), Some(self.transmit_frame(&packet[..length]))))
    }

    fn transmit_frame(&mut self, packet: &[u8]) -> Change {
        let frame = &packet[16..];
        let class = (packet[3] >> 2) & 0xf;
        // TX_DONE names the frame by the packet sequence number at 12, which
        // stock matches against its pending frames; 10 is the station record.
        let selector = packet[12];
        let network = usize::from(packet[5] >> TX_NETWORK_SHIFT & 3);
        let hosted = self.networks.get(network).is_some_and(Bss::hosting);
        let frames = if packet[3] >> 6 == 0 && hosted {
            // Data on the network the host serves is for its peers: the phone.
            if let Some(phone) = self.phone.as_mut() {
                phone.data(frame, PHONE_REPLY_TICKS);
            }
            Vec::new()
        } else if packet[3] >> 6 == 0 {
            if let Some(access_point) = self.access_point.clone() {
                if frame.get(12..14) == Some(&[0x88, 0x8e]) {
                    self.eapol(&access_point, frame)
                } else if self.wpa2_ready() {
                    self.network
                        .receive(&access_point, frame, self.ticks)
                        .into_iter()
                        .map(|frame| (0, frame))
                        .collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        } else {
            self.management(frame)
        };
        let mut body = [0u8; 16];
        body[0] = selector;
        body[1] = 0;
        let event = Self::event(EVENT_TX_DONE, 0, &body);
        Change::Response {
            class,
            events: vec![event],
            frames,
        }
    }

    fn wpa2_ready(&self) -> bool {
        self.access_point
            .as_ref()
            .and_then(|access_point| access_point.wpa2_passphrase.as_ref())
            .is_none()
            || self
                .wpa2
                .as_ref()
                .is_some_and(|state| state.phase == Phase::Complete)
    }

    /// The access point's answer to an EAPOL frame: the next key message as
    /// data, or, for a key whose MIC fails, a deauthentication as a
    /// management frame, which the host's MLME reports as the link lost.
    fn eapol(&mut self, access_point: &AccessPoint, frame: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let Some(station) = self.station.address else {
            return Vec::new();
        };
        let Some(state) = self.wpa2.as_mut() else {
            return Vec::new();
        };
        match state.phase {
            Phase::WaitingForMessage2 => {
                let Some(message3) = state.message2(frame, station, access_point.bssid) else {
                    if state.phase == Phase::Failed {
                        self.wpa2_rejected = true;
                        return self.deauthenticate(access_point, station);
                    }
                    return Vec::new();
                };
                vec![(0, message3)]
            }
            Phase::WaitingForMessage4 => {
                let complete = state.message4(frame);
                if complete {
                    Vec::new()
                } else if state.phase == Phase::Failed {
                    self.wpa2_rejected = true;
                    self.deauthenticate(access_point, station)
                } else {
                    Vec::new()
                }
            }
            Phase::Complete => Vec::new(),
            Phase::Failed => {
                self.wpa2_rejected = true;
                Vec::new()
            }
        }
    }

    fn deauthenticate(
        &mut self,
        access_point: &AccessPoint,
        station: [u8; 6],
    ) -> Vec<(u8, Vec<u8>)> {
        self.station.associated = false;
        let mut frame = vec![0u8; 26];
        frame[..2].copy_from_slice(&0x00c0u16.to_le_bytes());
        frame[4..10].copy_from_slice(&station);
        frame[10..16].copy_from_slice(&access_point.bssid);
        frame[16..22].copy_from_slice(&access_point.bssid);
        frame[24..26].copy_from_slice(&2u16.to_le_bytes());
        vec![(3, frame)]
    }

    fn management(&mut self, frame: &[u8]) -> Vec<(u8, Vec<u8>)> {
        if self
            .phone
            .as_mut()
            .is_some_and(|phone| phone.management(frame, PHONE_REPLY_TICKS))
        {
            return Vec::new();
        }
        let Some(access_point) = self.access_point.clone() else {
            return Vec::new();
        };
        if frame.len() < 24 {
            return Vec::new();
        }
        let control = u16::from_le_bytes([frame[0], frame[1]]);
        let management =
            |frames: Vec<Vec<u8>>| frames.into_iter().map(|frame| (3, frame)).collect();
        match control & 0xfc {
            0xb0 => management(self.authentication(&access_point, frame)),
            0x00 => self.association(&access_point, frame),
            0x40 => management(self.probe_response(&access_point, frame)),
            0xc0 => {
                self.station.associated = false;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn authentication(&mut self, access_point: &AccessPoint, frame: &[u8]) -> Vec<Vec<u8>> {
        if frame.len() < 30 {
            return Vec::new();
        }
        let destination: [u8; 6] = frame[10..16].try_into().unwrap();
        let bssid: [u8; 6] = frame[16..22].try_into().unwrap();
        if bssid != access_point.bssid {
            return Vec::new();
        }
        let algorithm = u16::from_le_bytes([frame[24], frame[25]]);
        let status = if algorithm == 0 { 0u16 } else { 13 };
        let mut reply = vec![0u8; 30];
        reply[..2].copy_from_slice(&0x00b0u16.to_le_bytes());
        reply[4..10].copy_from_slice(&destination);
        reply[10..16].copy_from_slice(&access_point.bssid);
        reply[16..22].copy_from_slice(&access_point.bssid);
        reply[24..26].copy_from_slice(&algorithm.to_le_bytes());
        reply[26..28].copy_from_slice(&2u16.to_le_bytes());
        reply[28..30].copy_from_slice(&status.to_le_bytes());
        self.station.address = Some(destination);
        self.station.bssid = Some(access_point.bssid);
        self.wpa2_rejected = false;
        self.wpa2 = access_point
            .wpa2_passphrase
            .as_ref()
            .and_then(|passphrase| Authenticator::new(passphrase, &access_point.ssid).ok());
        vec![reply]
    }

    /// The association response, then for WPA2 the EAPOL message 1 as a
    /// data frame.
    fn association(&mut self, access_point: &AccessPoint, frame: &[u8]) -> Vec<(u8, Vec<u8>)> {
        if frame.len() < 28 {
            return Vec::new();
        }
        let destination: [u8; 6] = frame[10..16].try_into().unwrap();
        let bssid: [u8; 6] = frame[16..22].try_into().unwrap();
        let status = if bssid == access_point.bssid { 0u16 } else { 1 };
        let mut reply = vec![0u8; 30];
        reply[..2].copy_from_slice(&0x0010u16.to_le_bytes());
        reply[4..10].copy_from_slice(&destination);
        reply[10..16].copy_from_slice(&access_point.bssid);
        reply[16..22].copy_from_slice(&access_point.bssid);
        reply[24..26].copy_from_slice(&0x0001u16.to_le_bytes());
        reply[26..28].copy_from_slice(&status.to_le_bytes());
        reply[28..30].copy_from_slice(&1u16.to_le_bytes());
        reply.extend_from_slice(&[1, 8, 0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24]);
        self.station.address = Some(destination);
        self.station.bssid = Some(access_point.bssid);
        self.station.associated = status == 0;
        if status != 0 {
            return vec![(3, reply)];
        }
        if let Some(state) = self.wpa2.as_mut() {
            reply.extend_from_slice(&wpa2::RSN_ELEMENT);
            vec![
                (3, reply),
                (0, state.message1(destination, access_point.bssid)),
            ]
        } else {
            vec![(3, reply)]
        }
    }

    fn probe_response(&mut self, access_point: &AccessPoint, frame: &[u8]) -> Vec<Vec<u8>> {
        let destination: [u8; 6] = frame[10..16].try_into().unwrap_or([255; 6]);
        vec![beacon(access_point, destination, 0x0050)]
    }

    fn command(
        &mut self,
        packet: &[u8],
        quantity: usize,
    ) -> Result<(Vec<u8>, Option<Change>), String> {
        let cid = packet[4];
        let set = packet[5] == 1;
        let sequence = packet[6];
        let body = &packet[8..];
        if self.rx1.len() >= 16 || self.tx_released[4] == u8::MAX {
            return Err("MT5931 command/RX queue capacity exceeded".into());
        }
        let mut events = Vec::new();
        match cid {
            0x01 if body.len() == 12 => events.push(Self::command_result(cid, sequence)),
            0x04 if body.len() >= 0xdc => {
                let (scan_events, frames) = self.scan(body, sequence, true);
                events = scan_events;
                return Ok((
                    Vec::new(),
                    Some(Change::Response {
                        class: 4,
                        events,
                        frames: frames.into_iter().map(|frame| (3, frame)).collect(),
                    }),
                ));
            }
            0x05 if body.len() == 4 => {
                self.wlan_ready = false;
            }
            0x06 if body.len() == 4 => {
                if !set {
                    events.push(Self::command_result(cid, sequence))
                }
            }
            0x08 if body.len() == 64 => events.push(Self::command_result(cid, sequence)),
            0x0a if body.is_empty() => events.push(Self::command_result(cid, sequence)),
            0x0b if body.len() == 4 => events.push(Self::command_result(cid, sequence)),
            0x13 if body.len() == 56 => {
                if !set {
                    events.push(Self::command_result(cid, sequence))
                }
            }
            // BSS_ACTIVATE_CTRL: network index, active flag.
            0x15 if body.len() >= 2 && usize::from(body[0]) < NETWORKS => {
                let network = &mut self.networks[usize::from(body[0])];
                network.active = body[1] != 0;
                if !network.active {
                    if let (Some(phone), Some(bssid)) = (self.phone.as_mut(), network.bssid) {
                        phone.network_ended(bssid);
                    }
                    *network = Bss::default();
                }
                events.push(Self::command_result(cid, sequence));
            }
            // SET_BSS_INFO: network index, connection state, op mode, SSID
            // length and 32 SSID bytes, then the BSSID.
            0x16 if body.len() == 80 && usize::from(body[0]) < NETWORKS && body[3] <= 32 => {
                let bssid: [u8; 6] = body[36..42].try_into().unwrap();
                let network = &mut self.networks[usize::from(body[0])];
                network.op_mode = body[2];
                network.ssid = body[4..4 + usize::from(body[3])].to_vec();
                network.bssid = Some(bssid);
                if network.op_mode != OP_MODE_ACCESS_POINT {
                    self.station.bssid = Some(bssid);
                }
                events.push(Self::command_result(cid, sequence));
            }
            // UPDATE_BEACON_CONTENT: network index, then at 6 the length of
            // the information elements that start at 8.
            0x1c if body.len() >= 8 && usize::from(body[0]) < NETWORKS => {
                let length = usize::from(u16::from_le_bytes([body[6], body[7]]));
                if 8 + length > body.len() {
                    return Err(format!(
                        "MT5931 beacon content overruns its command: {length} IE bytes in {}",
                        body.len()
                    ));
                }
                let network = &mut self.networks[usize::from(body[0])];
                network.beacon = Some(body[8..8 + length].to_vec());
                if let (true, Some(phone), Some(bssid)) =
                    (network.hosting(), self.phone.as_mut(), network.bssid)
                {
                    phone.network_hosted(bssid, &network.ssid, PHONE_JOIN_TICKS);
                }
                events.push(Self::command_result(cid, sequence));
            }
            0x17 if body.len() == 40 => {
                self.station.selector = body[0];
                let address: [u8; 6] = body[2..8].try_into().unwrap();
                self.station_records
                    .retain(|(index, peer)| *index != body[0] && *peer != address);
                self.station_records.push((body[0], address));
                // UPDATE_STA_RECORD with its activate byte set is answered
                // with ACTIVATE_STA_REC: the record's address and index.
                // Stock marks the peer ready from it, and holds frames sent
                // through the control path (EAPOL) until then.
                if body[34] != 0 {
                    let mut activated = [0u8; 8];
                    activated[..6].copy_from_slice(&body[2..8]);
                    activated[6] = body[0];
                    events.push(Self::event(EVENT_ACTIVATE_STA_REC, sequence, &activated));
                } else {
                    events.push(Self::command_result(cid, sequence));
                }
            }
            0x18 if body.len() == 8 => {
                self.station.associated = false;
                events.push(Self::command_result(cid, sequence));
            }
            0x19 | 0x1a | 0x1b | 0x1d | 0x1f | 0x21 | 0x2b | 0x3a | 0xc3
                if matches!(
                    (cid, body.len()),
                    (0x19, 8)
                        | (0x1a, 12)
                        | (0x1b, 4)
                        | (0x1d, 16)
                        | (0x1f, 4)
                        | (0x21, 44)
                        | (0x2b, 4)
                        | (0x3a, 12)
                        | (0xc3, 200)
                ) =>
            {
                events.push(Self::command_result(cid, sequence));
            }
            0x20 if body.len() == 20 => {
                // Channel-privilege request: stock matches event 0x18 and
                // reads selector, operation, flags and timing back from it.
                let mut privilege = body.to_vec();
                if privilege[0] > 2 {
                    privilege[0] = 0;
                }
                privilege[2] = 0;
                events.push(Self::event(EVENT_CHANNEL_PRIVILEGE, sequence, &privilege));
            }
            0x28 if body.len() == 40 => {
                if !set {
                    events.push(Self::command_result(cid, sequence))
                }
            }
            0x1e if body.len() >= 0x6e => {
                let (scan_events, frames) = self.scan(body, sequence, false);
                events = scan_events;
                return Ok((
                    Vec::new(),
                    Some(Change::Response {
                        class: 4,
                        events,
                        frames: frames.into_iter().map(|frame| (3, frame)).collect(),
                    }),
                ));
            }
            0x30 if body.len() == 4 => {}
            0x31 if body.len() == 144 => {}
            0x36 if body.len() == 4 => {}
            0x80 if !set => {
                let Some(capability) = self.capability_reply.filter(|_| body.len() == 20) else {
                    return Err(format!(
                        "MT5931 NIC capability reply unqualified: CID=0x80 sequence={sequence} query_body_bytes={};",
                        body.len()
                    ));
                };
                events.push(Self::event(EVENT_CAPABILITY, sequence, &capability));
            }
            0x81 => {
                let rcpi = self.access_point.as_ref().map_or(0, |ap| ap.rcpi);
                events.push(Self::event(
                    EVENT_LINK_QUALITY,
                    sequence,
                    &u32::from(rcpi).to_le_bytes(),
                ));
            }
            0xc1 if body.len() == 12 => {
                if set {
                    // Stock reuses BASIC_CONFIG with the broadcast address to
                    // program a packet filter; that is not a station address.
                    if body[0] & 1 == 0 {
                        self.station.address = Some(body[..6].try_into().unwrap());
                    }
                } else {
                    let mut config = [0u8; 12];
                    config[..6].copy_from_slice(&self.station.address.unwrap_or(self.mac_address));
                    events.push(Self::event(EVENT_BASIC_CONFIG, sequence, &config));
                }
            }
            0xc6 if body.len() == 264 => {}
            0xf1 if body.len() == 24 => {}
            0xf2 if body.len() == 8 => {}
            _ => {
                return Err(format!(
                    "MT5931 command not modeled CID={cid:#04x} set={set} sequence={sequence} body={:02x?}",
                    body
                ));
            }
        }
        let _ = quantity;
        self.last_command = (cid, sequence);
        Ok((
            Vec::new(),
            Some(Change::Response {
                class: 4,
                events,
                frames: Vec::new(),
            }),
        ))
    }

    fn scan(&mut self, body: &[u8], sequence: u8, v2: bool) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        // The scan request body starts with its own sequence byte. Stock keys
        // the scan-change event by that byte, not by the command header's
        // sequence.
        let scan_sequence = body.first().copied().unwrap_or(sequence);
        let Some(access_point) = self.access_point.clone() else {
            return (
                {
                    let mut info = [0u8; 96];
                    info[0] = scan_sequence;
                    vec![Self::event(EVENT_SCAN_DONE, sequence, &info)]
                },
                Vec::new(),
            );
        };
        let mut matches = true;
        if v2 {
            matches = body
                .windows(access_point.ssid.len())
                .any(|window| window == access_point.ssid.as_bytes());
        } else {
            let length = body.get(4).copied().unwrap_or(0) as usize;
            let ssid = body.get(8..40).unwrap_or(&[]);
            if length != 0 && length <= 32 {
                matches = access_point.ssid.as_bytes().starts_with(&ssid[..length]);
            }
            let channel_count = body.get(43).copied().unwrap_or(0) as usize;
            if channel_count != 0 {
                let channels = body
                    .get(44..44 + channel_count.saturating_mul(2))
                    .unwrap_or(&[]);
                let (pairs, _) = channels.as_chunks::<2>();
                matches &= pairs.iter().any(|entry| entry[0] == access_point.channel);
            }
        }
        let frames = if matches {
            let beacon_frame = beacon(&access_point, [255; 6], 0x0080);
            let probe_frame = beacon(&access_point, [255; 6], 0x0050);
            vec![beacon_frame, probe_frame]
        } else {
            Vec::new()
        };
        let mut info = [0u8; 96];
        info[0] = scan_sequence;
        let mut events = vec![
            Self::event(EVENT_SCAN_DONE, sequence, &info),
            Self::event(
                EVENT_SCAN_CHANGE,
                sequence,
                &[scan_sequence, 1, 0, access_point.channel],
            ),
        ];
        if !matches {
            events.truncate(1);
        }
        (events, frames)
    }

    pub fn commit(&mut self, change: Change) {
        match change {
            Change::Control(value) => self.control = value,
            Change::InterruptEnable(value) => {
                self.interrupt_enable = value;
                self.wlan_ready = true;
            }
            Change::LowPower(value) => {
                self.ownership = value & 0x300;
                // WHLPCR bit 1 resets the transport. The chip's TX credit
                // counters start over, so credits reported before the reset
                // must not be added to the host's fresh balance.
                if value & 2 != 0 {
                    self.tx_released.fill(0);
                }
                if value & 1 != 0 {
                    self.interrupt_output = true;
                }
                if value & 2 != 0 {
                    self.interrupt_output = false;
                }
            }
            Change::ClearInterrupt(mask) => self.interrupt_status &= !mask,
            Change::ClearTx(index) => self.tx_released[index..index + 4].fill(0),
            Change::RequestFlags {
                interrupt_mask,
                drain_tx,
            } => {
                self.interrupt_status &= !interrupt_mask;
                if drain_tx {
                    self.tx_released.fill(0);
                }
            }
            Change::Receive { fifo, count } => {
                let queue = if fifo == 0 {
                    &mut self.rx0
                } else {
                    &mut self.rx1
                };
                for _ in 0..count {
                    queue.pop_front();
                }
            }
            Change::Response {
                class,
                events,
                frames,
            } => {
                self.commands += 1;
                let credit = self.tx_released.get_mut(class as usize);
                if let Some(credit) = credit {
                    *credit = credit.saturating_add(1);
                }
                self.interrupt_status |= 1;
                for (kind, frame) in frames {
                    self.push_frame(kind, &frame);
                }
                for event in events {
                    self.push_event(event);
                }
            }
            Change::TransmitBatch(responses) => {
                for response in responses {
                    self.commit(response);
                }
            }
        }
    }
}

/// Whether a transfer of `quantity` bytes is whole SDIO blocks.
fn block_extent(quantity: usize) -> bool {
    quantity >= SDIO_BLOCK_BYTES && quantity.is_multiple_of(SDIO_BLOCK_BYTES)
}

fn tx_packet_length(packet: &[u8]) -> usize {
    usize::from(u16::from_le_bytes([packet[0], packet[1]]) & 0xfff)
}

/// Drains the longest prefix of one receive FIFO whose padded lengths add up
/// to the transfer extent stock requested. Stock reads a whole receive batch
/// in one transfer and parses the concatenated packets afterwards.
fn receive_batch(
    queue: &VecDeque<Vec<u8>>,
    quantity: usize,
    name: &str,
) -> Result<(Vec<u8>, usize), String> {
    if queue.is_empty() {
        return Err(format!("MT5931 {name} FIFO underflow"));
    }
    if let Some(first) = queue.front() {
        let payload = u16::from_le_bytes([first[0], first[1]]) as usize;
        if quantity == payload || quantity == first.len() {
            let mut data = first[..first.len().min(quantity)].to_vec();
            data.resize(quantity, 0);
            return Ok((data, 1));
        }
    }
    let mut total = 0;
    let mut count = 0;
    for packet in queue.iter() {
        if total + packet.len() > quantity {
            break;
        }
        total += packet.len();
        count += 1;
    }
    // Stock asks for the padded lengths of the listed batch and the SDIO
    // transport rounds that extent up to whole 512-byte blocks.
    let block_padded = quantity.is_multiple_of(SDIO_BLOCK_BYTES)
        && quantity > total
        && quantity - total < SDIO_BLOCK_BYTES;
    if count == 0 || (total != quantity && !block_padded) {
        return Err(format!(
            "MT5931 {name} extent {quantity} does not match the queued packets"
        ));
    }
    let mut data = Vec::with_capacity(quantity);
    for packet in queue.iter().take(count) {
        data.extend(packet);
    }
    data.resize(quantity, 0);
    Ok((data, count))
}

fn beacon(access_point: &AccessPoint, destination: [u8; 6], control: u16) -> Vec<u8> {
    let mut frame = vec![0u8; 36];
    frame[..2].copy_from_slice(&control.to_le_bytes());
    frame[4..10].copy_from_slice(&destination);
    frame[10..16].copy_from_slice(&access_point.bssid);
    frame[16..22].copy_from_slice(&access_point.bssid);
    frame[32..34].copy_from_slice(&100u16.to_le_bytes());
    frame[34..36].copy_from_slice(&0x0001u16.to_le_bytes());
    let mut elements = Vec::new();
    elements.push(0);
    elements.push(access_point.ssid.len() as u8);
    elements.extend_from_slice(access_point.ssid.as_bytes());
    elements.extend_from_slice(&[1, 8, 0x82, 0x84, 0x8b, 0x96, 0x0c, 0x12, 0x18, 0x24]);
    elements.extend_from_slice(&[3, 1, access_point.channel]);
    elements.extend_from_slice(&[50, 4, 0x30, 0x48, 0x60, 0x6c]);
    if access_point.wpa2_passphrase.is_some() {
        frame[34..36].copy_from_slice(&0x0011u16.to_le_bytes());
        elements.extend_from_slice(&wpa2::RSN_ELEMENT);
    }
    frame.extend_from_slice(&elements);
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_parts_wifi_network::{phone_tcp, virtual_network};
    use smoltcp::wire::{
        DhcpMessageType, DhcpPacket, DhcpRepr, EthernetAddress, IpProtocol, Ipv4Address,
        Ipv4Packet, TcpPacket, TcpSeqNumber, UdpPacket,
    };

    /// The DHCP discover a station with this address broadcasts.
    fn dhcp_discover(mac: [u8; 6]) -> Vec<u8> {
        let repr = DhcpRepr {
            message_type: DhcpMessageType::Discover,
            transaction_id: 0x12345678,
            secs: 0,
            client_hardware_address: EthernetAddress(mac),
            client_ip: Ipv4Address::UNSPECIFIED,
            your_ip: Ipv4Address::UNSPECIFIED,
            server_ip: Ipv4Address::UNSPECIFIED,
            router: None,
            subnet_mask: None,
            relay_agent_ip: Ipv4Address::UNSPECIFIED,
            broadcast: true,
            requested_ip: None,
            client_identifier: None,
            server_identifier: None,
            parameter_request_list: None,
            dns_servers: None,
            max_size: None,
            lease_duration: None,
            renew_duration: None,
            rebind_duration: None,
            additional_options: &[],
        };
        let mut payload = vec![0u8; repr.buffer_len()];
        let mut packet = DhcpPacket::new_unchecked(&mut payload[..]);
        repr.emit(&mut packet).unwrap();
        virtual_network::udp_frame(
            &[255; 6],
            &mac,
            [0; 4],
            [255, 255, 255, 255],
            68,
            67,
            &payload,
        )
    }

    fn access_point() -> AccessPoint {
        AccessPoint {
            ssid: "Camera OTA".into(),
            bssid: [2, 0, 0, 0, 0, 1],
            channel: 6,
            rcpi: 180,
            gateway: [192, 168, 4, 1],
            dns_servers: [[192, 168, 4, 1], [192, 168, 4, 2]],
            hostname: "ota.test".into(),
            host: [203, 0, 113, 10],
            host_port: 443,
            local_port: 8080,
            wpa2_passphrase: None,
            ntp: None,
            pc: None,
        }
    }

    fn options() -> Options {
        Options {
            mac_address: [2, 3, 4, 5, 6, 7],
            access_point: Some(access_point()),
            capability_reply: None,
            phone: None,
        }
    }

    fn wpa2_options() -> Options {
        let mut options = options();
        options.access_point.as_mut().unwrap().wpa2_passphrase = Some("password123".into());
        options
    }

    fn endpoint() -> Endpoint {
        let mut endpoint = Endpoint::new(Some(&options()));
        endpoint.commit(Change::InterruptEnable(0xffffff0f));
        endpoint
    }

    fn command(id: u8, set: bool, sequence: u8, body: &[u8]) -> Vec<u8> {
        let mut packet = ((8 + body.len()) as u16).to_le_bytes().to_vec();
        packet.extend_from_slice(&[0, 0x50, id, u8::from(set), sequence, 0xa5]);
        packet.extend_from_slice(body);
        packet.resize(packet.len().div_ceil(4) * 4, 0xa5);
        packet
    }

    fn transfer(
        e: &mut Endpoint,
        address: u32,
        write: bool,
        payload: &[u8],
        quantity: usize,
    ) -> Vec<u8> {
        let (data, change) = e.transfer(address, write, payload, quantity).unwrap();
        if let Some(change) = change {
            e.commit(change);
        }
        data
    }

    fn read(e: &mut Endpoint, address: u32) -> u32 {
        u32::from_le_bytes(transfer(e, address, false, &[], 4).try_into().unwrap())
    }

    /// SET_BSS_INFO for network 1 as an EXR II host sends it for its own
    /// access point: connection state 1, op mode 2, the SSID and BSSID.
    fn hosted_bss_info(ssid: &[u8], bssid: [u8; 6]) -> Vec<u8> {
        let mut body = vec![0u8; 80];
        body[..3].copy_from_slice(&[1, 1, OP_MODE_ACCESS_POINT]);
        body[3] = ssid.len() as u8;
        body[4..4 + ssid.len()].copy_from_slice(ssid);
        body[36..42].copy_from_slice(&bssid);
        body
    }

    fn accept(e: &mut Endpoint, cid: u8, sequence: u8, body: &[u8]) {
        let packet = command(cid, true, sequence, body);
        transfer(e, 0x2c, true, &packet, packet.len());
        read_rx1(e);
    }

    #[test]
    fn hosted_network_is_activated_described_and_beaconed() {
        let mut e = endpoint();
        let bssid = [0x00, 0x08, 0x22, 0x52, 0xf3, 0x00];
        let ssid = b"FUJIFILM-X100T-    ";
        accept(&mut e, 0x15, 1, &[1, 1, 0xe0, 0]);
        accept(&mut e, 0x16, 2, &hosted_bss_info(ssid, bssid));
        assert!(!e.networks[1].hosting(), "no beacon content yet");
        // UPDATE_BEACON_CONTENT: network, a word, beacon interval 100,
        // capability, IE length, then the SSID element.
        let mut beacon = vec![1, 1, 100, 0, 0x01, 0x04];
        let elements = [&[0u8, ssid.len() as u8][..], ssid].concat();
        beacon.extend_from_slice(&(elements.len() as u16).to_le_bytes());
        beacon.extend_from_slice(&elements);
        accept(&mut e, 0x1c, 3, &beacon);
        let network = &e.networks[1];
        assert!(network.hosting());
        assert_eq!(network.ssid, ssid);
        assert_eq!(network.bssid, Some(bssid));
        assert_eq!(network.beacon.as_deref(), Some(&elements[..]));
        assert_eq!(e.station.bssid, None, "a hosted BSS is not the station's");
        assert_eq!(e.fingerprint()["networks"][1]["op_mode"], 2);
        accept(&mut e, 0x15, 4, &[1, 0, 0xe1, 0]);
        assert!(!e.networks[1].hosting());
        assert!(e.networks[1].ssid.is_empty());
    }

    const PHONE: [u8; 6] = [0x02, 0x50, 0x48, 0x4f, 0x4e, 0x45];
    const HOSTED: [u8; 6] = [0x00, 0x08, 0x22, 0x52, 0xf3, 0x00];

    /// An endpoint with a phone whose host serves FUJIFILM-X100T-0000.
    fn hosting_with_phone() -> Endpoint {
        let mut options = options();
        options.phone = Some(PhoneOptions {
            address: PHONE,
            tcp: None,
            bridge: Vec::new(),
        });
        let mut e = Endpoint::new(Some(&options));
        e.commit(Change::InterruptEnable(0xffffff0f));
        let ssid = b"FUJIFILM-X100T-0000";
        accept(&mut e, 0x15, 1, &[1, 1, 0xe0, 0]);
        accept(&mut e, 0x16, 2, &hosted_bss_info(ssid, HOSTED));
        let mut beacon = vec![1, 1, 100, 0, 0x01, 0x04];
        let elements = [&[0u8, ssid.len() as u8][..], ssid].concat();
        beacon.extend_from_slice(&(elements.len() as u16).to_le_bytes());
        beacon.extend_from_slice(&elements);
        accept(&mut e, 0x1c, 3, &beacon);
        e
    }

    /// The host's management frame to the phone.
    fn to_phone(subtype: u16, body: &[u8]) -> Vec<u8> {
        let mut frame = vec![0u8; 24];
        frame[..2].copy_from_slice(&subtype.to_le_bytes());
        frame[4..10].copy_from_slice(&PHONE);
        frame[10..16].copy_from_slice(&HOSTED);
        frame[16..22].copy_from_slice(&HOSTED);
        frame.extend_from_slice(body);
        frame
    }

    /// A received frame: its station-record index and the 802.11 frame.
    fn received_frame(e: &mut Endpoint) -> (u8, Vec<u8>) {
        let packet = read_rx1(e);
        let length = usize::from(u16::from_le_bytes([packet[0], packet[1]]));
        assert_eq!(packet[2], 3, "a management frame");
        assert_eq!(packet[5] >> RX_NETWORK_SHIFT, 1, "for the hosted network");
        (packet[8], packet[12..length].to_vec())
    }

    #[test]
    fn phone_joins_the_hosted_network() {
        let mut e = hosting_with_phone();
        let start = e.next_host_poll(1_000).unwrap();
        assert_eq!(start, 1_000, "the phone times its join from its first poll");
        assert!(!e.poll_host(start));
        let due = e.next_host_poll(start).unwrap();
        assert_eq!(due, start + PHONE_JOIN_TICKS);
        assert!(e.poll_host(due));
        let (record, request) = received_frame(&mut e);
        assert_eq!(record, NO_STATION_RECORD);
        assert_eq!(u16::from_le_bytes([request[0], request[1]]), 0x00b0);
        assert_eq!(
            (&request[4..10], &request[10..16]),
            (&HOSTED[..], &PHONE[..])
        );
        assert_eq!(
            &request[24..30],
            &[0, 0, 1, 0, 0, 0],
            "open system, transaction 1"
        );

        // The host records the authenticated phone as station 0 before it
        // answers; the chip names that record on the phone's next frame.
        let mut record = vec![0u8; 40];
        record[1] = 0x22;
        record[2..8].copy_from_slice(&PHONE);
        accept(&mut e, 0x17, 4, &record);
        transmit(&mut e, 3, &to_phone(0x00b0, &[0, 0, 2, 0, 0, 0]));
        read_rx1(&mut e); // TX done: the phone answers after the frame is sent
        assert_eq!(e.rx1.len(), 0);
        let seen = due + 1;
        assert!(!e.poll_host(seen));
        let answer = e.next_host_poll(seen).unwrap();
        assert_eq!(answer, seen + PHONE_REPLY_TICKS);
        assert!(e.poll_host(answer));
        let (record, request) = received_frame(&mut e);
        assert_eq!(record, 0);
        assert_eq!(u16::from_le_bytes([request[0], request[1]]), 0x0000);
        let ssid = b"FUJIFILM-X100T-0000";
        assert_eq!(
            &request[28..30 + ssid.len()],
            &[&[0u8, ssid.len() as u8][..], ssid].concat()[..]
        );

        transmit(
            &mut e,
            3,
            &to_phone(0x0010, &[0x21, 0x04, 0, 0, 0x01, 0xc0]),
        );
        assert_eq!(
            e.fingerprint()["phone"]["phase"],
            serde_json::json!({"Associated": {"aid": 1}})
        );

        transmit(&mut e, 3, &to_phone(0x00c0, &[3, 0]));
        assert_eq!(
            e.fingerprint()["phone"]["phase"],
            serde_json::json!({"Refused": {"subtype": 0xc0, "code": 3}})
        );
    }

    /// The host's data frame on its hosted network (TX byte 5, network 1).
    fn transmit_hosted(e: &mut Endpoint, frame: &[u8]) {
        let length = 16 + frame.len();
        let mut packet = vec![0u8; length];
        packet[..2].copy_from_slice(&((length as u16) & 0xfff).to_le_bytes());
        packet[4] = 14;
        packet[5] = 1 << TX_NETWORK_SHIFT;
        packet[16..].copy_from_slice(frame);
        packet.resize(packet.len().div_ceil(4) * 4, 0);
        let (_, change) = e.transfer(0x2c, true, &packet, packet.len()).unwrap();
        e.commit(change.unwrap());
        read_rx1(e); // TX done
    }

    /// The phone's next frame, once its reply delay has passed.
    fn phone_frame(e: &mut Endpoint, now: &mut u64) -> (u8, u8, Vec<u8>) {
        assert!(!e.poll_host(*now));
        *now = e.next_host_poll(*now).unwrap();
        assert!(e.poll_host(*now));
        let packet = read_rx1(e);
        let length = usize::from(u16::from_le_bytes([packet[0], packet[1]]));
        (packet[2], packet[5], packet[12..length].to_vec())
    }

    /// The host's DHCP answer to the phone, as its server at 192.168.0.1.
    fn dhcp_answer(kind: DhcpMessageType, transaction: u32) -> Vec<u8> {
        let server = Ipv4Address::new(192, 168, 0, 1);
        let repr = DhcpRepr {
            message_type: kind,
            transaction_id: transaction,
            secs: 0,
            client_hardware_address: EthernetAddress(PHONE),
            client_ip: Ipv4Address::UNSPECIFIED,
            your_ip: Ipv4Address::new(192, 168, 106, 2),
            server_ip: server,
            router: Some(server),
            subnet_mask: Some(Ipv4Address::new(255, 255, 0, 0)),
            relay_agent_ip: Ipv4Address::UNSPECIFIED,
            broadcast: true,
            requested_ip: None,
            client_identifier: None,
            server_identifier: Some(server),
            parameter_request_list: None,
            dns_servers: None,
            max_size: None,
            lease_duration: Some(86_400),
            renew_duration: None,
            rebind_duration: None,
            additional_options: &[],
        };
        let mut payload = vec![0u8; repr.buffer_len()];
        repr.emit(&mut DhcpPacket::new_unchecked(&mut payload[..]))
            .unwrap();
        virtual_network::udp_frame(
            &[0xff; 6],
            &HOSTED,
            [192, 168, 0, 1],
            [255; 4],
            67,
            68,
            &payload,
        )
    }

    fn dhcp_message_type(frame: &[u8]) -> DhcpMessageType {
        let ip = Ipv4Packet::new_checked(&frame[14..]).unwrap();
        let udp = UdpPacket::new_checked(ip.payload()).unwrap();
        assert_eq!((udp.src_port(), udp.dst_port()), (68, 67));
        DhcpRepr::parse(&DhcpPacket::new_checked(udp.payload()).unwrap())
            .unwrap()
            .message_type
    }

    #[test]
    fn phone_takes_a_dhcp_lease_from_the_host_and_answers_arp() {
        let mut e = hosting_with_phone();
        let mut now = 1_000;
        let (_, _, _) = phone_frame(&mut e, &mut now); // authentication request
        transmit(&mut e, 3, &to_phone(0x00b0, &[0, 0, 2, 0, 0, 0]));
        read_rx1(&mut e);
        let (_, _, _) = phone_frame(&mut e, &mut now); // association request
        transmit(
            &mut e,
            3,
            &to_phone(0x0010, &[0x21, 0x04, 0, 0, 0x01, 0xc0]),
        );
        read_rx1(&mut e);

        let (kind, flags, discover) = phone_frame(&mut e, &mut now);
        assert_eq!(
            (kind, flags >> RX_NETWORK_SHIFT),
            (0, 1),
            "data for the hosted network"
        );
        assert_eq!(&discover[..6], &[0xff; 6]);
        assert_eq!(dhcp_message_type(&discover), DhcpMessageType::Discover);
        let transaction = u32::from_be_bytes(PHONE[2..6].try_into().unwrap());

        transmit_hosted(&mut e, &dhcp_answer(DhcpMessageType::Offer, transaction));
        let (_, _, request) = phone_frame(&mut e, &mut now);
        assert_eq!(dhcp_message_type(&request), DhcpMessageType::Request);

        transmit_hosted(&mut e, &dhcp_answer(DhcpMessageType::Ack, transaction));
        assert_eq!(
            e.fingerprint()["phone"]["dhcp"]["Bound"]["address"],
            serde_json::json!([192, 168, 106, 2])
        );

        // The host asks who has the phone's address.
        let mut arp = vec![0, 1, 8, 0, 6, 4, 0, 1];
        arp.extend_from_slice(&HOSTED);
        arp.extend_from_slice(&[192, 168, 0, 1]);
        arp.extend_from_slice(&[0; 6]);
        arp.extend_from_slice(&[192, 168, 106, 2]);
        transmit_hosted(
            &mut e,
            &virtual_network::ethernet_frame(&[0xff; 6], &HOSTED, 0x0806, &arp),
        );
        let (_, _, reply) = phone_frame(&mut e, &mut now);
        assert_eq!(&reply[..6], &HOSTED);
        assert_eq!(&reply[12..14], &[8, 6]);
        assert_eq!(&reply[14 + 6..14 + 8], &[0, 2], "an ARP reply");
        assert_eq!(&reply[14 + 8..14 + 14], &PHONE);
        assert_eq!(&reply[14 + 14..14 + 18], &[192, 168, 106, 2]);
    }

    /// A TCP segment from the host (192.168.0.1:55740) to the phone.
    fn host_segment(
        syn: bool,
        fin: bool,
        rst: bool,
        sequence: u32,
        ack: u32,
        data: &[u8],
    ) -> Vec<u8> {
        let (host, phone) = ([192, 168, 0, 1], [192, 168, 106, 2]);
        let mut payload = vec![0u8; 20 + data.len()];
        {
            let mut tcp = TcpPacket::new_unchecked(&mut payload[..]);
            tcp.set_src_port(55740);
            tcp.set_dst_port(49152);
            tcp.set_seq_number(TcpSeqNumber(sequence as i32));
            tcp.set_ack_number(TcpSeqNumber(ack as i32));
            tcp.set_header_len(20);
            tcp.set_syn(syn);
            tcp.set_ack(true);
            tcp.set_fin(fin);
            tcp.set_rst(rst);
            tcp.set_window_len(8192);
            tcp.payload_mut().copy_from_slice(data);
            tcp.fill_checksum(&virtual_network::ipv4(host), &virtual_network::ipv4(phone));
        }
        virtual_network::ipv4_frame(&HOSTED, PHONE, host, phone, IpProtocol::Tcp, &payload)
    }

    /// The TCP segment in a frame from the phone: flags, sequence, ack, data.
    fn phone_segment(frame: &[u8]) -> (bool, bool, u32, u32, Vec<u8>) {
        let ip = Ipv4Packet::new_checked(&frame[14..]).unwrap();
        assert_eq!(ip.next_header(), IpProtocol::Tcp);
        let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
        assert_eq!((tcp.src_port(), tcp.dst_port()), (49152, 55740));
        (
            tcp.syn(),
            tcp.ack(),
            tcp.seq_number().0 as u32,
            tcp.ack_number().0 as u32,
            tcp.payload().to_vec(),
        )
    }

    /// A phone with a lease whose next frame is its SYN to the host.
    fn phone_connecting(send: &[u8]) -> (Endpoint, u64) {
        let mut options = options();
        options.phone = Some(PhoneOptions {
            address: PHONE,
            tcp: Some(phone_tcp::TcpOptions {
                port: 55740,
                send: send.to_vec(),
            }),
            bridge: Vec::new(),
        });
        phone_connecting_with(options)
    }

    /// A phone with `options` that has taken its lease.
    fn phone_connecting_with(options: Options) -> (Endpoint, u64) {
        let mut e = Endpoint::new(Some(&options));
        e.commit(Change::InterruptEnable(0xffffff0f));
        let ssid = b"FUJIFILM-X100T-0000";
        accept(&mut e, 0x15, 1, &[1, 1, 0xe0, 0]);
        accept(&mut e, 0x16, 2, &hosted_bss_info(ssid, HOSTED));
        let mut beacon = vec![1, 1, 100, 0, 0x01, 0x04];
        let elements = [&[0u8, ssid.len() as u8][..], ssid].concat();
        beacon.extend_from_slice(&(elements.len() as u16).to_le_bytes());
        beacon.extend_from_slice(&elements);
        accept(&mut e, 0x1c, 3, &beacon);
        let mut now = 1_000;
        phone_frame(&mut e, &mut now);
        transmit(&mut e, 3, &to_phone(0x00b0, &[0, 0, 2, 0, 0, 0]));
        read_rx1(&mut e);
        phone_frame(&mut e, &mut now);
        transmit(
            &mut e,
            3,
            &to_phone(0x0010, &[0x21, 0x04, 0, 0, 0x01, 0xc0]),
        );
        read_rx1(&mut e);
        phone_frame(&mut e, &mut now); // DISCOVER
        let transaction = u32::from_be_bytes(PHONE[2..6].try_into().unwrap());
        transmit_hosted(&mut e, &dhcp_answer(DhcpMessageType::Offer, transaction));
        phone_frame(&mut e, &mut now); // REQUEST
        transmit_hosted(&mut e, &dhcp_answer(DhcpMessageType::Ack, transaction));
        (e, now)
    }

    #[test]
    fn phone_connects_sends_and_keeps_what_the_host_answers() {
        let request = b"init request";
        let (mut e, mut now) = phone_connecting(request);
        let (_, _, syn) = phone_frame(&mut e, &mut now);
        let (is_syn, _, sequence, _, data) = phone_segment(&syn);
        assert!(is_syn && data.is_empty());

        transmit_hosted(
            &mut e,
            &host_segment(true, false, false, 7_000, sequence.wrapping_add(1), &[]),
        );
        assert!(!e.poll_host(now));
        now = e.next_host_poll(now).unwrap();
        assert!(e.poll_host(now));
        let (_, _, ack) = (0, 0, read_rx1(&mut e));
        let ack = phone_segment(&ack[12..usize::from(u16::from_le_bytes([ack[0], ack[1]]))]);
        assert_eq!((ack.0, ack.1, ack.3), (false, true, 7_001));
        let sent = read_rx1(&mut e);
        let sent = phone_segment(&sent[12..usize::from(u16::from_le_bytes([sent[0], sent[1]]))]);
        assert_eq!(sent.4, request);

        transmit_hosted(
            &mut e,
            &host_segment(
                false,
                true,
                false,
                7_001,
                sent.2.wrapping_add(request.len() as u32),
                b"ack",
            ),
        );
        let (_, _, fin_ack) = phone_frame(&mut e, &mut now);
        assert_eq!(
            phone_segment(&fin_ack).3,
            7_001 + 3 + 1,
            "data and FIN acknowledged"
        );
        let tcp = &e.fingerprint()["phone"]["tcp"][0];
        assert_eq!(tcp["state"], "Closed");
        assert_eq!(tcp["received_head"], "61636b");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn phone_bridges_a_native_client_to_the_host() {
        use std::io::{Read, Write};
        // A free loopback port for the bridge.
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut options = options();
        options.phone = Some(PhoneOptions {
            address: PHONE,
            tcp: None,
            bridge: vec![phone_tcp::BridgeOptions {
                host_port: port,
                camera_port: 55740,
            }],
        });
        let (mut e, mut now) = phone_connecting_with(options);
        // The first bridge poll binds the listener.
        e.poll_host(now);
        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let syn = (0..200)
            .find_map(|_| {
                now += HOST_POLL_TICKS;
                e.poll_host(now);
                if e.rx1.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    return None;
                }
                let packet = read_rx1(&mut e);
                Some(packet[12..usize::from(u16::from_le_bytes([packet[0], packet[1]]))].to_vec())
            })
            .expect("the phone opens a connection for the client");
        let ip = Ipv4Packet::new_checked(&syn[14..]).unwrap();
        let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
        assert!(tcp.syn());
        assert_eq!(tcp.dst_port(), 55740);
        let (local, sequence) = (tcp.src_port(), tcp.seq_number().0 as u32);

        let segment = |syn: bool, fin: bool, sequence: u32, ack: u32, data: &[u8]| {
            let mut frame = host_segment(syn, fin, false, sequence, ack, data);
            // host_segment addresses port 49152; this connection's port may differ.
            let start = 14 + 20;
            frame[start + 2..start + 4].copy_from_slice(&local.to_be_bytes());
            let mut ip = Ipv4Packet::new_unchecked(&mut frame[14..]);
            let (src, dst) = (ip.src_addr(), ip.dst_addr());
            let mut tcp = TcpPacket::new_unchecked(ip.payload_mut());
            tcp.fill_checksum(&src.into(), &dst.into());
            frame
        };
        transmit_hosted(
            &mut e,
            &segment(true, false, 9_000, sequence.wrapping_add(1), &[]),
        );
        client.write_all(b"hello camera").unwrap();
        let mut sent = Vec::new();
        for _ in 0..200 {
            now += HOST_POLL_TICKS;
            e.poll_host(now);
            while !e.rx1.is_empty() {
                let packet = read_rx1(&mut e);
                let frame = &packet[12..usize::from(u16::from_le_bytes([packet[0], packet[1]]))];
                let ip = Ipv4Packet::new_checked(&frame[14..]).unwrap();
                sent.extend_from_slice(TcpPacket::new_checked(ip.payload()).unwrap().payload());
            }
            if sent.len() >= 12 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(sent, b"hello camera");

        transmit_hosted(
            &mut e,
            &segment(
                false,
                false,
                9_001,
                sequence.wrapping_add(1 + 12),
                b"hello phone",
            ),
        );
        let mut answer = [0u8; 11];
        client.read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"hello phone");
        assert_eq!(e.fingerprint()["phone"]["tcp"][0]["bridged"], true);
    }

    #[test]
    fn phone_records_a_refused_connection() {
        let (mut e, mut now) = phone_connecting(b"");
        let (_, _, syn) = phone_frame(&mut e, &mut now);
        let sequence = phone_segment(&syn).2;
        transmit_hosted(
            &mut e,
            &host_segment(false, false, true, 0, sequence.wrapping_add(1), &[]),
        );
        assert_eq!(e.fingerprint()["phone"]["tcp"][0]["state"], "Reset");
    }

    #[test]
    fn phone_leaves_other_management_frames_to_the_station() {
        let mut e = hosting_with_phone();
        let mut frame = to_phone(0x00b0, &[0, 0, 2, 0, 0, 0]);
        frame[4..10].copy_from_slice(&[0x02, 0, 0, 0, 0, 9]);
        transmit(&mut e, 3, &frame);
        assert_eq!(e.fingerprint()["phone"]["phase"], "Authenticating");
        assert_eq!(
            e.station.address, None,
            "not this station's access point either"
        );
    }

    #[test]
    fn phone_address_must_differ_from_the_host() {
        let mut options = options();
        options.phone = Some(PhoneOptions {
            address: options.mac_address,
            tcp: None,
            bridge: Vec::new(),
        });
        assert!(options.validate().is_err());
    }

    #[test]
    fn beacon_content_overrunning_its_command_is_refused_without_effects() {
        let mut e = endpoint();
        let packet = command(0x1c, true, 1, &[1, 1, 100, 0, 0x01, 0x04, 9, 0, 0, 1]);
        assert!(e.transfer(0x2c, true, &packet, packet.len()).is_err());
        assert!(e.networks[1].beacon.is_none());
    }

    #[test]
    fn command_history_keeps_recent_commands_and_power_offs() {
        let mut e = endpoint();
        for sequence in 0..COMMAND_HISTORY as u8 + 2 {
            let packet = command(0x15, true, sequence, &[1, 1, 0, 0]);
            transfer(&mut e, 0x2c, true, &packet, packet.len());
            read_rx1(&mut e);
        }
        let packet = command(0x13, false, 0x50, &[0xaa; 56]);
        transfer(&mut e, 0x2c, true, &packet, packet.len());
        read_rx1(&mut e);
        // A refused command leaves no entry.
        let packet = command(0x7f, false, 0x51, &[0xaa; 20]);
        assert!(e.transfer(0x2c, true, &packet, packet.len()).is_err());
        e.power_off(None);
        let history = &e.fingerprint()["history"];
        let entries = history.as_array().unwrap();
        assert_eq!(entries.len(), COMMAND_HISTORY);
        assert_eq!(entries[0]["sequence"], 4);
        let query = &entries[COMMAND_HISTORY - 2];
        assert_eq!(
            (query["cid"].as_u64(), query["set"].as_bool()),
            (Some(0x13), Some(false))
        );
        assert_eq!(query["length"], 56);
        assert_eq!(
            query["body"].as_array().unwrap().len(),
            COMMAND_HISTORY_BODY
        );
        assert_eq!(entries[COMMAND_HISTORY - 1]["power_off"], true);
    }

    #[test]
    fn stock_v2_scan_body_selects_the_configured_beacon() {
        // First 18 bytes are the exact stock channel_submit_scan_start
        // (0x1D9F464) body for one name and SSID "Camera OTA"; the captured
        // request leaves the remaining channel and IE fields empty.
        let mut body = vec![0u8; 0xdc];
        body[..4].copy_from_slice(&[1, 0, 0, 0]);
        body[4..8].copy_from_slice(&10u32.to_le_bytes());
        body[8..18].copy_from_slice(b"Camera OTA");
        let mut e = endpoint();
        let packet = command(0x04, true, 0x41, &body);
        transfer(&mut e, 0x2c, true, &packet, packet.len());
        let beacon = read_rx1(&mut e);
        let frame = &beacon[12..12 + (u16::from_le_bytes([beacon[0], beacon[1]]) as usize - 12)];
        assert_eq!(u16::from_le_bytes([frame[0], frame[1]]) & 0xfc, 0x80);
        assert_eq!(&frame[36..38], &[0, 10]);
        assert_eq!(&frame[38..48], b"Camera OTA");
    }

    fn read_rx1(e: &mut Endpoint) -> Vec<u8> {
        let length = read(e, 0x50) >> 16;
        assert_ne!(length, 0);
        transfer(e, 0x34, false, &[], length as usize)
    }

    fn transmit(e: &mut Endpoint, kind: u8, frame: &[u8]) {
        let mut packet = vec![0u8; 16 + frame.len()];
        let length = (packet.len() as u16) & 0xfff;
        packet[..2].copy_from_slice(&length.to_le_bytes());
        packet[3] = kind << 6;
        packet[4] = if kind == 3 { 0x18 } else { 14 };
        packet[8] = 0;
        packet[10] = 0;
        packet[16..].copy_from_slice(frame);
        packet.resize(packet.len().div_ceil(4) * 4, 0);
        let (_, change) = e.transfer(0x2c, true, &packet, packet.len()).unwrap();
        e.commit(change.unwrap());
    }

    #[test]
    fn stock_frames_scan_authenticate_associate_and_get_a_lease() {
        let mut e = endpoint();
        let mut body = vec![0u8; 0x6e];
        body[4] = 10;
        body[8..18].copy_from_slice(b"Camera OTA");
        body[43] = 1;
        body[44] = 6;
        let packet = command(0x1e, true, 0x31, &body);
        transfer(&mut e, 0x2c, true, &packet, packet.len());
        let beacon = read_rx1(&mut e);
        assert_eq!(beacon[2], 3);
        let beacon_frame =
            &beacon[12..12 + (u16::from_le_bytes([beacon[0], beacon[1]]) as usize - 12)];
        assert_eq!(
            u16::from_le_bytes([beacon_frame[0], beacon_frame[1]]) & 0xfc,
            0x80
        );
        assert_eq!(&beacon_frame[10..16], &access_point().bssid);
        assert_eq!(&beacon_frame[36..38], &[0, 10]);
        assert_eq!(&beacon_frame[38..48], b"Camera OTA");
        let _probe = read_rx1(&mut e);
        let done = read_rx1(&mut e);
        assert_eq!(done[4], EVENT_SCAN_DONE);
        let change = read_rx1(&mut e);
        assert_eq!(change[4], EVENT_SCAN_CHANGE);

        let station = [2, 0, 0, 0, 0, 9];
        let mut auth = vec![0u8; 30];
        auth[..2].copy_from_slice(&0x00b0u16.to_le_bytes());
        auth[4..10].copy_from_slice(&access_point().bssid);
        auth[10..16].copy_from_slice(&station);
        auth[16..22].copy_from_slice(&access_point().bssid);
        auth[26..28].copy_from_slice(&1u16.to_le_bytes());
        transmit(&mut e, 3, &auth);
        let reply = read_rx1(&mut e);
        let reply_frame = &reply[12..12 + (u16::from_le_bytes([reply[0], reply[1]]) as usize - 12)];
        assert_eq!(u16::from_le_bytes([reply_frame[0], reply_frame[1]]), 0x00b0);
        assert_eq!(&reply_frame[4..10], &station);
        assert_eq!(u16::from_le_bytes([reply_frame[26], reply_frame[27]]), 2);
        assert_eq!(u16::from_le_bytes([reply_frame[28], reply_frame[29]]), 0);
        assert_eq!(read_rx1(&mut e)[4], EVENT_TX_DONE);

        let mut assoc = vec![0u8; 24];
        assoc[4..10].copy_from_slice(&access_point().bssid);
        assoc[10..16].copy_from_slice(&station);
        assoc[16..22].copy_from_slice(&access_point().bssid);
        assoc.extend_from_slice(&[1, 0]);
        assoc.extend_from_slice(&[10, 0]);
        assoc.extend_from_slice(&[0, 10]);
        assoc.extend_from_slice(b"Camera OTA");
        assoc.extend_from_slice(&[1, 4, 0x82, 0x84, 0x8b, 0x96]);
        transmit(&mut e, 3, &assoc);
        let reply = read_rx1(&mut e);
        let reply_frame = &reply[12..12 + (u16::from_le_bytes([reply[0], reply[1]]) as usize - 12)];
        assert_eq!(u16::from_le_bytes([reply_frame[0], reply_frame[1]]), 0x0010);
        assert_eq!(u16::from_le_bytes([reply_frame[26], reply_frame[27]]), 0);
        assert!(e.station.associated);
        assert_eq!(read_rx1(&mut e)[4], EVENT_TX_DONE);

        let dhcp = dhcp_discover(station);
        transmit(&mut e, 0, &dhcp);
        let reply = read_rx1(&mut e);
        assert_eq!(reply[2], 0);
        let frame = &reply[12..12 + (u16::from_le_bytes([reply[0], reply[1]]) as usize - 12)];
        let ethernet = smoltcp::wire::EthernetFrame::new_checked(frame).unwrap();
        assert_eq!(ethernet.ethertype(), smoltcp::wire::EthernetProtocol::Ipv4);
        let ip = smoltcp::wire::Ipv4Packet::new_checked(ethernet.payload()).unwrap();
        let udp = smoltcp::wire::UdpPacket::new_checked(ip.payload()).unwrap();
        assert_eq!(udp.src_port(), 67);
        let dhcp_packet = smoltcp::wire::DhcpPacket::new_checked(udp.payload()).unwrap();
        let dhcp_reply = smoltcp::wire::DhcpRepr::parse(&dhcp_packet).unwrap();
        assert_eq!(
            dhcp_reply.message_type,
            smoltcp::wire::DhcpMessageType::Offer
        );
        assert_eq!(dhcp_reply.your_ip.octets(), [192, 168, 4, 100]);
        assert_eq!(read_rx1(&mut e)[4], EVENT_TX_DONE);
    }

    #[test]
    fn secured_join_waits_for_four_way_keys_and_rejects_bad_mic() {
        let station = [2, 0, 0, 0, 0, 9];
        let mut e = Endpoint::new(Some(&wpa2_options()));
        e.commit(Change::InterruptEnable(0xffffff0f));
        let association_frame = |frame: &[u8]| {
            let mut packet = vec![0u8; 16 + frame.len()];
            let length = (packet.len() as u16) & 0xfff;
            packet[..2].copy_from_slice(&length.to_le_bytes());
            packet[3] = 3 << 6;
            packet[4] = 0x18;
            packet[16..].copy_from_slice(frame);
            packet.resize(packet.len().div_ceil(4) * 4, 0);
            packet
        };
        let mut auth = vec![0u8; 30];
        auth[..2].copy_from_slice(&0x00b0u16.to_le_bytes());
        auth[4..10].copy_from_slice(&e.access_point.as_ref().unwrap().bssid);
        auth[10..16].copy_from_slice(&station);
        auth[16..22].copy_from_slice(&e.access_point.as_ref().unwrap().bssid);
        let packet = association_frame(&auth);
        let (_, change) = e.transfer(0x2c, true, &packet, packet.len()).unwrap();
        e.commit(change.unwrap());
        while !e.rx1.is_empty() {
            read_rx1(&mut e);
        }
        let mut assoc = vec![0u8; 24];
        assoc[4..10].copy_from_slice(&e.access_point.as_ref().unwrap().bssid);
        assoc[10..16].copy_from_slice(&station);
        assoc[16..22].copy_from_slice(&e.access_point.as_ref().unwrap().bssid);
        assoc.extend_from_slice(&[1, 0, 10, 0, 0, 10]);
        assoc.extend_from_slice(b"Camera OTA");
        let packet = association_frame(&assoc);
        let (_, change) = e.transfer(0x2c, true, &packet, packet.len()).unwrap();
        e.commit(change.unwrap());
        let reply = read_rx1(&mut e);
        let reply_frame = &reply[12..12 + (u16::from_le_bytes([reply[0], reply[1]]) as usize - 12)];
        assert!(reply_frame.ends_with(&wpa2::RSN_ELEMENT));
        let message1 = e.rx1.pop_front().expect("message 1/4 was not queued");
        assert!(
            message1[2] == 0 || message1[2] == 3,
            "message1={:02x?}",
            message1
        );
        while !e.rx1.is_empty() {
            read_rx1(&mut e);
        }
        let dhcp = dhcp_discover(station);
        transmit(&mut e, 0, &dhcp);
        assert!(e.rx1.iter().all(|packet| packet[4] == EVENT_TX_DONE));
        assert!(e.network.lease().is_none());
        while !e.rx1.is_empty() {
            read_rx1(&mut e);
        }

        // Message 2/4 whose MIC the key does not produce: the access point
        // deauthenticates, as a management frame the host's MLME reads.
        let bssid = e.access_point.as_ref().unwrap().bssid;
        let mut message2 = Vec::new();
        message2.extend_from_slice(&bssid);
        message2.extend_from_slice(&station);
        message2.extend_from_slice(&[0x88, 0x8e]);
        let mut eapol = vec![0u8; 4 + 95];
        eapol[..4].copy_from_slice(&[2, 3, 0, 95]);
        eapol[4] = 2;
        eapol[5..7].copy_from_slice(&0x010au16.to_be_bytes());
        eapol[3] += wpa2::RSN_ELEMENT.len() as u8;
        eapol[16] = 1; // Echo the first replay counter.
        eapol[98] = wpa2::RSN_ELEMENT.len() as u8;
        eapol.extend(wpa2::RSN_ELEMENT);
        message2.extend_from_slice(&eapol);
        transmit(&mut e, 0, &message2);
        assert!(e.wpa2_rejected);
        assert!(!e.station.associated);
        let deauth = e
            .rx1
            .iter()
            .find(|packet| packet[2] == 3)
            .expect("no deauthentication was queued");
        assert_eq!(u16::from_le_bytes([deauth[12], deauth[13]]), 0x00c0);
        assert_eq!(deauth[16..22], station);
        assert!(e.rx1.iter().all(|packet| packet[2] != 0));
    }

    #[test]
    fn oscillator_and_basic_config_use_wire_sequence_and_opaque_reserved_bytes() {
        let mut e = endpoint();
        let packet = command(0xf2, true, 0xff, &[0xa5; 8]);
        let (_, effect) = e.transfer(0x2c, true, &packet, packet.len()).unwrap();
        assert_eq!(e.commands, 0);
        assert_eq!(read(&mut e, 0x50), 0);
        e.commit(effect.unwrap());
        assert_eq!(read(&mut e, 0x50), 0);
        let packet = command(0xc1, false, 0x72, &[0; 12]);
        transfer(&mut e, 0x2c, true, &packet, 20);
        assert_eq!(read(&mut e, 0x50), 20 << 16);
        let response = transfer(&mut e, 0x34, false, &[], 20);
        assert_eq!(&response[..8], &[20, 0, 1, 0, 9, 0x72, 0, 0]);
        assert_eq!(&response[8..14], &options().mac_address);
        assert!(
            e.transfer(0x34, false, &[], 20)
                .unwrap_err()
                .contains("underflow")
        );
        assert_eq!(read(&mut e, 0x24), 2);
        assert_eq!(read(&mut e, 0x24), 0);
    }

    #[test]
    fn fifo_order_masks_read_clear_and_write_one_clear() {
        let mut e = endpoint();
        for seq in [9, 2] {
            let packet = command(0xc1, false, seq, &[0; 12]);
            transfer(&mut e, 0x2c, true, &packet, packet.len());
        }
        assert!(!e.interrupt());
        transfer(&mut e, 0x14, true, &5u32.to_le_bytes(), 4);
        transfer(&mut e, 4, true, &1u32.to_le_bytes(), 4);
        assert!(e.interrupt());
        transfer(&mut e, 0xc, true, &2u32.to_le_bytes(), 4);
        assert_eq!(read(&mut e, 0x10), 5);
        assert_eq!(read(&mut e, 0x10), 5);
        transfer(&mut e, 0x10, true, &1u32.to_le_bytes(), 4);
        assert_eq!(read(&mut e, 0x10), 4);
        transfer(&mut e, 0xc, true, &0u32.to_le_bytes(), 4);
        assert_eq!(read(&mut e, 0x10), 4);
        assert!(!e.interrupt());
        assert_eq!(read(&mut e, 0x10), 0);
        assert_eq!(transfer(&mut e, 0x34, false, &[], 20)[5], 9);
        assert_eq!(transfer(&mut e, 0x34, false, &[], 20)[5], 2);
        assert_eq!(read(&mut e, 0x50), 0);
    }

    #[test]
    fn capability_and_unknown_commands_refuse_without_effects() {
        let mut e = endpoint();
        for (id, set, body_length, expected) in [
            (0x80, false, 20, "capability reply unqualified"),
            (0xee, true, 4, "CID=0xee"),
        ] {
            let before = serde_json::to_vec(&e).unwrap();
            let packet = command(id, set, 3, &vec![0; body_length]);
            assert!(
                e.transfer(0x2c, true, &packet, packet.len())
                    .unwrap_err()
                    .contains(expected)
            );
            assert_eq!(serde_json::to_vec(&e).unwrap(), before);
        }
        let packet = command(0xc1, false, 5, &[0; 12]);
        for (index, value) in [(0, 0), (3, 0x80), (5, 2)] {
            let mut bad = packet.clone();
            bad[index] = value;
            assert!(e.transfer(0x2c, true, &bad, bad.len()).is_err());
        }
        transfer(&mut e, 0x2c, true, &packet, 20);
        let before = serde_json::to_vec(&e).unwrap();
        assert!(e.transfer(0x34, false, &[], 16).is_err());
        assert_eq!(serde_json::to_vec(&e).unwrap(), before);
    }

    #[test]
    fn scan_returns_the_configured_beacon_and_done_events() {
        let mut e = endpoint();
        let mut body = vec![0u8; 0x6e];
        body[4] = 10;
        body[8..18].copy_from_slice(b"Camera OTA");
        body[43] = 1;
        body[44] = 6;
        let packet = command(0x1e, true, 0x31, &body);
        let (_, effect) = e.transfer(0x2c, true, &packet, packet.len()).unwrap();
        e.commit(effect.unwrap());
        let mut kinds = Vec::new();
        let mut kinds_events = Vec::new();
        for _ in 0..4 {
            let length = read(&mut e, 0x50) >> 16;
            assert_ne!(length, 0);
            let packet = transfer(&mut e, 0x34, false, &[], length as usize);
            kinds.push(packet[2]);
            if packet[2] == 1 {
                kinds_events.push(packet[4]);
            }
        }
        assert_eq!(kinds, vec![3, 3, 1, 1]);
        assert_eq!(kinds_events, vec![EVENT_SCAN_DONE, EVENT_SCAN_CHANGE]);
    }

    #[test]
    fn host_poll_waits_for_an_open_connection() {
        let mut endpoint = endpoint();
        assert_eq!(endpoint.next_host_poll(0), None);
        assert!(!endpoint.poll_host(0));
        assert_eq!(endpoint.ticks, 0);
    }

    #[test]
    fn transmit_accepts_the_block_padded_extent_stock_sends() {
        let mut e = endpoint();
        // One 1530-byte TCP segment lists 1530 bytes and stock sends it in
        // three 512-byte SDIO blocks, zero filled to 1536.
        let mut packet = vec![7u8; 1514];
        packet.resize(1536, 0);
        packet[..2].copy_from_slice(&1530u16.to_le_bytes());
        packet[3] = 0;
        packet[4] = 14;
        let (_, change) = e.transfer(0x2c, true, &packet, 1536).unwrap();
        assert!(change.is_some());
        // The tail beyond the packet belongs to the block extent, not the
        // HIF packet, so its contents are not inspected.
        let mut dirty = packet.clone();
        dirty[1533] = 1;
        assert!(e.transfer(0x2c, true, &dirty, 1536).is_ok());
        // More than one block of tail means the length field is wrong.
        assert!(e.transfer(0x2c, true, &packet, 2048).is_err());
    }

    #[test]
    fn block_mode_batch_may_end_inside_its_last_block() {
        let mut e = endpoint();
        // Five 1530-byte data packets (1532 with word padding) in 15 blocks.
        let mut batch = vec![0u8; 15 * SDIO_BLOCK_BYTES];
        for index in 0..5 {
            let start = index * 1532;
            batch[start..start + 2].copy_from_slice(&1530u16.to_le_bytes());
            batch[start + 3] = 1 << 2;
            batch[start + 4] = 14;
            batch[start + 12] = index as u8 + 1;
        }
        let (_, change) = e.transfer(0x28, true, &batch, batch.len()).unwrap();
        e.commit(change.unwrap());
        assert_eq!(e.commands, 5, "each packet completes");
        // A batch that leaves a whole block unused is not block extent.
        let mut short = vec![0u8; 16 * SDIO_BLOCK_BYTES];
        short[..15 * SDIO_BLOCK_BYTES].copy_from_slice(&batch);
        assert!(e.transfer(0x28, true, &short, short.len()).is_err());
    }

    #[test]
    fn transmit_batch_completes_each_packet_in_fifo_order() {
        let mut e = endpoint();
        let mut batch = [0u8; 152];
        // Each packet names a station record at 10 and its packet sequence
        // number at 12; TX_DONE echoes the sequence number.
        for (frame, class, record, sequence) in [(0, 1, 5, 11), (76, 3, 5, 22)] {
            batch[frame..frame + 2].copy_from_slice(&76u16.to_le_bytes());
            batch[frame + 3] = class << 2;
            batch[frame + 10] = record;
            batch[frame + 12] = sequence;
        }
        assert!(e.transfer(0x2c, true, &batch[..151], 151).is_err());
        assert_eq!(e.interrupt_status, 0);
        assert!(e.rx1.is_empty());

        let (_, change) = e.transfer(0x2c, true, &batch, batch.len()).unwrap();
        assert_eq!(e.interrupt_status, 0);
        e.commit(change.unwrap());
        assert_eq!(e.tx_released, [0, 1, 0, 1, 0, 0, 0, 0]);
        assert_eq!(e.commands, 2);
        assert_eq!(
            e.rx1.iter().map(|event| event[8]).collect::<Vec<_>>(),
            [11, 22]
        );
        assert!(e.rx1.iter().all(|event| event[4] == EVENT_TX_DONE));
    }

    #[test]
    fn receive_batch_accepts_the_block_padded_extent_stock_requests() {
        let mut e = endpoint();
        // One 1296-byte frame lists 1308 bytes and pads to 1312.
        e.push_frame(0, &[0u8; 1296]);
        assert_eq!(e.rx1.front().unwrap().len(), 1312);
        // Stock reads the padded batch in three 512-byte SDIO blocks.
        let (data, change) = e.transfer(0x34, false, &[], 1536).unwrap();
        assert_eq!(data.len(), 1536);
        assert!(data[1312..].iter().all(|&byte| byte == 0));
        assert!(matches!(
            change,
            Some(Change::Receive { fifo: 1, count: 1 })
        ));
        assert!(e.transfer(0x34, false, &[], 1400).is_err());
        assert_eq!(e.rx1.len(), 1);
        e.commit(change.unwrap());
        assert!(e.rx1.is_empty());
    }

    #[test]
    fn binary_checkpoint_preserves_pending_fifo_and_inspection_is_observational() {
        let mut e = endpoint();
        let packet = command(0xc1, false, 11, &[0; 12]);
        transfer(&mut e, 0x2c, true, &packet, 20);
        let before = serde_json::to_vec(&e).unwrap();
        assert_eq!(e.fingerprint(), e.fingerprint());
        assert_eq!(before, serde_json::to_vec(&e).unwrap());
        let mut encoded = Vec::new();
        ciborium::into_writer(&e, &mut encoded).unwrap();
        let mut restored: Endpoint = ciborium::from_reader(encoded.as_slice()).unwrap();
        assert_eq!(e.fingerprint(), restored.fingerprint());
        assert_eq!(
            transfer(&mut e, 0x34, false, &[], 20),
            transfer(&mut restored, 0x34, false, &[], 20)
        );
    }
}
