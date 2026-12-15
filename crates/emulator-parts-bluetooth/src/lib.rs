//! A single-link virtual LE controller on an H4 UART. The external central
//! exchanges L2CAP frames. ATT and GATT belong to the two hosts.
//! See README.md for the supported HCI commands and limits.
mod accept_list;
mod advertising;
mod broadcom;
mod connection;
pub mod packet;
mod scan;
mod supervision;
pub use advertising::AdvertisingPacket;
use aes::{
    Aes128,
    cipher::{BlockEncrypt, KeyInit},
};
use broadcom::Broadcom;
pub use connection::ConnectionParameters;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
pub use supervision::LinkEvent;

const ACL_BYTES: usize = 251;
const MAX_FRAME: usize = 521; // L2CAP header and a maximum-size ATT PDU
const QUEUE: usize = 16;
const HANDLE: u16 = 1;
// BR/EDR Not Supported, LE Supported (Controller), Extended Features.
const LMP_FEATURES: [u8; 8] = [0, 0, 0, 0, 0x60, 0, 0, 0x80];
const LE_META: u64 = 1 << 61;
const DISCONNECTION_COMPLETE: u64 = 1 << 4;

/// Vendor commands are opt-in. The standard model refuses them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Model {
    Standard,
    Broadcom,
}

/// An explicitly assigned public device address in HCI byte order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub model: Model,
    pub address: [u8; 6],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advertisement {
    /// HCI address type: 0 public, 1 random.
    pub address_type: u8,
    pub address: [u8; 6],
    pub data: Vec<u8>,
    pub scan_response: Vec<u8>,
}

/// H4 UART events and the optional outbound legacy SCAN_REQ PDU.
pub type ScanOutput = (Vec<u8>, Option<Vec<u8>>);

/// The external central supplies complete basic-mode L2CAP frames, including
/// the little-endian length and channel ID. The controller owns ACL framing.
#[derive(Clone, PartialEq, Eq)]
pub enum Central {
    /// A connectable undirected advertisement and its response to an active scan.
    Report {
        advertisement: Advertisement,
        rssi: i8,
    },
    Connect {
        address: [u8; 6],
    },
    /// Begin virtual legacy LE encryption; key bytes use HCI little-endian order.
    /// This compares host keys; it does not encrypt the virtual L2CAP transport.
    StartEncryption {
        random: [u8; 8],
        diversifier: u16,
        key: [u8; 16],
    },
    Acl(Vec<u8>),
    Disconnect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Frame(#[serde(with = "fujimod_emulator_devices::checkpoint::bytes")] Vec<u8>);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controller {
    config: Config,
    broadcom: Option<Broadcom>,
    #[serde(with = "fujimod_emulator_devices::checkpoint::bytes")]
    packet: Vec<u8>,
    /// Most recently received complete HCI command, including refused commands.
    #[serde(default)]
    last_command: Option<u16>,
    event_mask: u64,
    le_mask: u64,
    #[serde(default)]
    le_host: bool,
    #[serde(default)]
    simple_pairing_host: bool,
    #[serde(default)]
    random_address: Option<[u8; 6]>,
    #[serde(default)]
    own_address_type: u8,
    #[serde(default)]
    rand_counter: u64,
    #[serde(
        default = "empty_local_name",
        with = "fujimod_emulator_devices::checkpoint::bytes"
    )]
    local_name: Vec<u8>,
    #[serde(default)]
    class_of_device: [u8; 3],
    #[serde(default)]
    voice_setting: u16,
    #[serde(default = "default_page_timeout")]
    page_timeout: u16,
    #[serde(default = "default_accept_timeout")]
    accept_timeout: u16,
    #[serde(default)]
    inquiry_mode: u8,
    #[serde(
        default = "empty_inquiry",
        with = "fujimod_emulator_devices::checkpoint::bytes"
    )]
    inquiry_response: Vec<u8>,
    intervals: [u16; 2],
    channels: u8,
    #[serde(default)]
    accept_list: accept_list::AcceptList,
    #[serde(default)]
    filter_connections: bool,
    #[serde(default)]
    filter_scan_requests: bool,
    #[serde(default)]
    scan: scan::Scan,
    advertising: bool,
    #[serde(default)]
    transmission: Option<advertising::Transmission>,
    data: Vec<u8>,
    scan_response: Vec<u8>,
    connected: Option<[u8; 6]>,
    #[serde(default)]
    parameters: Option<ConnectionParameters>,
    #[serde(default)]
    supervision: Option<supervision::Supervision>,
    #[serde(default)]
    exchange: Option<packet::ExchangeState>,
    #[serde(default)]
    pending_key: Option<[u8; 16]>,
    #[serde(default)]
    encrypted: bool,
    fragment: Frame,
    outgoing: VecDeque<Frame>,
}

// Core Vol 4 Part E §§6.6–6.7. Baseband slots of 625 microseconds.
fn default_page_timeout() -> u16 {
    0x2000
}

fn default_accept_timeout() -> u16 {
    0x1fa0
}

fn empty_inquiry() -> Vec<u8> {
    // FEC required byte followed by 240 octets of extended inquiry data.
    vec![0; 241]
}

fn empty_local_name() -> Vec<u8> {
    vec![0; 248]
}

fn local_name_valid(bytes: &[u8]) -> bool {
    bytes.len() == 248
        && std::str::from_utf8(&bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())])
            .is_ok()
}

fn address_valid(address: [u8; 6]) -> bool {
    address != [0; 6] && address != [0xff; 6]
}

// Core Vol 6 Part B §1.3.2: static/nonresolvable random portions are 46 bits;
// resolvable addresses have a 22-bit prand. The random portion cannot be all 0/1.
fn random_address_valid(address: [u8; 6]) -> bool {
    let kind = address[5] >> 6;
    if kind == 2 {
        return false;
    }
    let start = if kind == 1 { 3 } else { 0 };
    let random = &address[start..5];
    let high = address[5] & 0x3f;
    !(high == 0 && random.iter().all(|b| *b == 0)
        || high == 0x3f && random.iter().all(|b| *b == 255))
}

fn word(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn frame_size(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 4 || word(&bytes[2..]) == 0 {
        return None;
    }
    let size = 4 + usize::from(word(bytes));
    (size <= MAX_FRAME).then_some(size)
}

fn h4_acl(frame: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    for (index, chunk) in frame.chunks(ACL_BYTES).enumerate() {
        let boundary = if index == 0 { 0x20 } else { 0x10 };
        result.extend([2, 1, boundary]);
        result.extend((chunk.len() as u16).to_le_bytes());
        result.extend(chunk);
    }
    result
}

fn packet_size(bytes: &[u8]) -> Result<Option<usize>, String> {
    match bytes.first() {
        None => Ok(None),
        Some(1) if bytes.len() >= 4 => Ok(Some(4 + usize::from(bytes[3]))),
        Some(2) if bytes.len() >= 5 => {
            let len = usize::from(word(&bytes[3..]));
            if !(1..=ACL_BYTES).contains(&len) {
                return Err("unsupported HCI ACL length".into());
            }
            Ok(Some(5 + len))
        }
        Some(1 | 2) => Ok(None),
        _ => Err("unsupported H4 packet type".into()),
    }
}

fn valid_parameters([low, high]: [u16; 2], channels: u8) -> bool {
    low >= 0x20 && low <= high && high <= 0x4000 && (1..=7).contains(&channels)
}

impl Controller {
    /// H4 Command Complete with status and the 248-octet local name.
    pub const MAX_RESPONSE_BYTES: usize = 7 + 248;

    pub fn new(config: Config) -> Result<Self, String> {
        if !address_valid(config.address) {
            return Err("invalid virtual Bluetooth address".into());
        }
        Ok(Self {
            broadcom: (config.model == Model::Broadcom).then(Broadcom::default),
            config,
            packet: Vec::new(),
            last_command: None,
            event_mask: 0x0000_1fff_ffff_ffff,
            le_mask: 0x1f,
            le_host: false,
            simple_pairing_host: false,
            random_address: None,
            own_address_type: 0,
            rand_counter: 0,
            local_name: empty_local_name(),
            class_of_device: [0; 3],
            voice_setting: 0,
            page_timeout: default_page_timeout(),
            accept_timeout: default_accept_timeout(),
            inquiry_mode: 0,
            inquiry_response: empty_inquiry(),
            intervals: [0x0800; 2],
            channels: 7,
            accept_list: accept_list::AcceptList::default(),
            filter_connections: false,
            filter_scan_requests: false,
            scan: scan::Scan::default(),
            advertising: false,
            transmission: None,
            data: Vec::new(),
            scan_response: Vec::new(),
            connected: None,
            parameters: None,
            supervision: None,
            exchange: None,
            pending_key: None,
            encrypted: false,
            fragment: Frame(Vec::new()),
            outgoing: VecDeque::new(),
        })
    }
    pub fn config(&self) -> &Config {
        &self.config
    }
    pub fn valid(&self) -> bool {
        let fragment = &self.fragment.0;
        (self.connected.is_some() || (!self.encrypted && self.pending_key.is_none()))
            && !(self.encrypted && self.pending_key.is_some())
            && self.accept_list.valid()
            && self
                .scan
                .valid(self.random_address.is_some(), &self.accept_list)
            && self.inquiry_mode <= 2
            && self.inquiry_response.len() == 241
            && self.inquiry_response[0] <= 1
            && self.page_timeout != 0
            && (1..=0xb540).contains(&self.accept_timeout)
            && self.voice_setting < 0x300
            && local_name_valid(&self.local_name)
            && address_valid(self.config.address)
            && (self.config.model == Model::Broadcom) == self.broadcom.is_some()
            && self.broadcom.as_ref().is_none_or(Broadcom::valid)
            && self.own_address_type <= 1
            && self.random_address.is_none_or(random_address_valid)
            && (!self.advertising || self.own_address_type == 0 || self.random_address.is_some())
            && valid_parameters(self.intervals, self.channels)
            && self
                .transmission
                .is_none_or(|tx| self.advertising && tx.valid(self.channels, self.intervals[0]))
            && self.data.len() <= 31
            && self.scan_response.len() <= 31
            && packet_size(&self.packet)
                .is_ok_and(|len| len.is_none_or(|len| self.packet.len() < len))
            && self.valid_connection()
            && self.exchange.as_ref().is_none_or(|state| state.valid(self))
            && self
                .supervision
                .is_none_or(|timer| self.parameters.is_some_and(|params| timer.valid(&params)))
            && (self.connected.is_some() || (fragment.is_empty() && self.outgoing.is_empty()))
            && (fragment.is_empty() || frame_size(fragment).is_some_and(|len| fragment.len() < len))
            && self.outgoing.len() <= QUEUE
            && self
                .outgoing
                .iter()
                .all(|f| frame_size(&f.0) == Some(f.0.len()))
    }
    fn reports_connection(&self) -> bool {
        self.event_mask & LE_META != 0 && self.le_mask & 1 != 0
    }

    pub fn diagnostic_state(&self) -> serde_json::Value {
        serde_json::json!({
            "encrypted": self.encrypted,
            "last_command": self.last_command.map(|opcode| format!("{opcode:#06x}")),
            "broadcom":self.broadcom.as_ref().map(Broadcom::diagnostic_state),
            "connection_event_enabled": self.reports_connection(),
            "scanning":self.scan.enabled, "advertising":self.advertising, "connected":self.connected.is_some(),
            "acl_header": match self.packet.as_slice() {
                [2, lo, hi, len_lo, len_hi, ..] => Some(serde_json::json!({
                    "handle": u16::from_le_bytes([*lo, *hi]) & 0xfff,
                    "flags": hi >> 4,
                    "length": u16::from_le_bytes([*len_lo, *len_hi]),
                    "channel": if hi >> 4 != 1 && self.packet.len() >= 9 {
                        Some(word(&self.packet[7..]))
                    } else { None },
                })),
                _ => None,
            },
            "opcode": match self.packet.as_slice() {
                [1, lo, hi, ..] => Some(format!("{:#06x}",u16::from_le_bytes([*lo,*hi]))),
                _ => None,
            },
            "h4_bytes":self.packet.len(), "fragment_bytes":self.fragment.0.len(),
            "outgoing":self.outgoing.len(),
        })
    }
    fn advertising_address(&self) -> Option<[u8; 6]> {
        if !self.advertising {
            None
        } else if self.own_address_type == 1 {
            self.random_address
        } else {
            Some(self.config.address)
        }
    }

    /// Filtered scan data is available only through [Self::scan_request].
    pub fn advertisement(&self) -> Option<Advertisement> {
        Some(Advertisement {
            address: self.advertising_address()?,
            address_type: self.own_address_type,
            data: self.data.clone(),
            scan_response: if self.filter_scan_requests {
                Vec::new()
            } else {
                self.scan_response.clone()
            },
        })
    }
    /// Retrieve a virtual frame. On a packet-level link the radio owns the
    /// queue until disconnection, including any unacknowledged fragment.
    pub fn take_acl(&mut self) -> Option<Vec<u8>> {
        if self.exchange.is_some() {
            return None;
        }
        self.outgoing.pop_front().map(|f| f.0)
    }

    /// Consume a UART byte. Unsupported commands leave the final byte
    /// unconsumed so the bus can report the unsupported transfer precisely.
    pub fn receive(&mut self, byte: u8) -> Result<Vec<u8>, String> {
        self.packet.push(byte);
        let len = match packet_size(&self.packet) {
            Ok(Some(len)) => len,
            Ok(None) => return Ok(Vec::new()),
            Err(e) => {
                self.packet.pop();
                return Err(e);
            }
        };
        if self.packet.len() < len {
            return Ok(Vec::new());
        }
        let mut packet = std::mem::take(&mut self.packet);
        let header = word(&packet[1..]);
        let result = match packet[0] {
            1 => self.command(header, &packet[4..]),
            _ => self.host_acl(header, &packet[5..]),
        };
        // Record only complete commands, after dispatch so Reset records itself.
        // No parameters or ACL payload are retained in this diagnostic field.
        if packet[0] == 1 {
            self.last_command = Some(header);
        }
        if result.is_err() {
            packet.pop();
            self.packet = packet;
        }
        result
    }

    fn command(&mut self, opcode: u16, args: &[u8]) -> Result<Vec<u8>, String> {
        let [lo, hi] = opcode.to_le_bytes();
        let mut response = vec![4, 0x0e, 4, 1, lo, hi, 0];
        match opcode {
            0x0c03 if args.is_empty() => {
                // HCI reset leaves the transport baud and controller RAM intact.
                let mut next = Self::new(self.config.clone())?;
                next.broadcom = self.broadcom.take();
                next.rand_counter = self.rand_counter;
                // Core 5.4 Vol 4 Part E §§6.23,7.3.2 defines no Local_Name
                // reset default. This virtual controller retains the assigned name.
                next.local_name = std::mem::take(&mut self.local_name);
                *self = next;
            }
            0xfc00..=0xffff if self.broadcom.is_some() => {
                if self.advertising || self.connected.is_some() {
                    return Err(
                        "Bluetooth startup command during active link or advertising".into(),
                    );
                }
                self.broadcom
                    .as_mut()
                    .expect("selected above")
                    .command(opcode, args)?;
            }
            0x0c01 | 0x2001 if args.len() == 8 => {
                let mask = u64::from_le_bytes(args.try_into().expect("eight bytes"));
                if opcode == 0x0c01 {
                    self.event_mask = mask;
                } else {
                    self.le_mask = mask;
                }
            }
            // Virtual LE-only controller, HCI and LL version 4.0. No physical
            // manufacturer or firmware revision is inferred from the UART.
            0x1001 if args.is_empty() => response.extend([6, 0, 0, 6, 0xff, 0xff, 0, 0]),
            0x1002 if args.is_empty() => {
                // Core Vol 4 Part E §6.27. Octet 14 bit 4 is reserved.
                let mut mask = [0u8; 64];
                mask[0] = 1 << 5; // Disconnect
                mask[5] = 0xc0; // Set Event Mask, Reset
                mask[7] = 0xff; // Local name, accept and page timeouts, scan enable
                mask[8] = 0x30; // Read/Write Authentication Enable (disabled only)
                mask[9] = 0x0f; // Class of device and voice setting
                mask[12] = 0xc0; // Inquiry mode
                mask[14] = 0xe8; // Version, features, buffer size
                mask[15] = (1 << 1) | (1 << 5); // BD_ADDR and Read RSSI
                mask[17] = 0x63; // Extended inquiry response and simple pairing mode
                mask[24] = 0x60; // Read and Write LE Host Support
                mask[25] = 0xb7; // LE mask, buffers, features, advertising parameters and data
                mask[26] = 0xcf; // Scan response, advertising, scanning, list size and clear
                mask[27] = 0xc3; // Add/remove Filter Accept List entries, LE Encrypt, LE Rand
                mask[28] = 0x0e; // LE LTK replies and Read Supported States
                response.extend(mask);
            }
            0x0c13 if args.len() == 248 => {
                // String octets retain their order, including the nonsignificant tail.
                if !local_name_valid(args) {
                    response[6] = 0x12;
                } else {
                    self.local_name.copy_from_slice(args);
                }
            }
            0x0c14 if args.is_empty() => response.extend_from_slice(&self.local_name),
            0x0c15 if args.is_empty() => response.extend(self.accept_timeout.to_le_bytes()),
            0x0c16 if args.len() == 2 && (1..=0xb540).contains(&word(args)) => {
                self.accept_timeout = word(args)
            }
            0x0c17 if args.is_empty() => response.extend(self.page_timeout.to_le_bytes()),
            0x0c18 if args.len() == 2 && word(args) != 0 => self.page_timeout = word(args),
            0x0c19 if args.is_empty() => response.push(0), // Neither inquiry nor page scan.
            0x0c1a if args.len() == 1 => match args[0] {
                0 => {}
                1..=3 => return Err("Classic inquiry/page scanning is not modeled".into()),
                _ => response[6] = 0x12,
            },
            // Core 5.4 Vol 4 Part E §§6.16,7.3.23–24: default is disabled.
            // https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host-controller-interface/host-controller-interface-functional-specification.html
            // Accept only that setting; this provides no Classic authentication.
            0x0c1f if args.is_empty() => response.push(0),
            0x0c20 if args.len() == 1 => match args[0] {
                0 => {}
                1 => return Err("Classic authentication is not modeled".into()),
                _ => response[6] = 0x12,
            },
            // Baseband configuration also requested by hosts using only LE.
            // Store the settings without providing an audio or Classic link.
            0x0c23 if args.is_empty() => response.extend(self.class_of_device),
            0x0c24 if args.len() == 3 => self.class_of_device.copy_from_slice(args),
            0x0c25 if args.is_empty() => response.extend(self.voice_setting.to_le_bytes()),
            // Core Vol 4 Part E §6.12 reserves bits 10..15 and input format 3.
            0x0c26 if args.len() == 2 && word(args) < 0x300 => self.voice_setting = word(args),
            0x0c44 if args.is_empty() => response.push(self.inquiry_mode),
            0x0c45 if args.len() == 1 && args[0] <= 2 => self.inquiry_mode = args[0],
            0x0c51 if args.is_empty() => response.extend_from_slice(&self.inquiry_response),
            0x0c52 if args.len() == 241 && args[0] <= 1 => {
                self.inquiry_response.copy_from_slice(args)
            }
            // Core Vol 4 Part E §7.3.59. This declares host support only.
            0x0c55 if args.is_empty() => response.push(u8::from(self.simple_pairing_host)),
            0x0c56 if args.len() == 1 && args[0] <= 1 => self.simple_pairing_host = args[0] == 1,
            0x0c6c if args.is_empty() => response.extend([u8::from(self.le_host), 0]),
            0x0c6d if args.len() == 2 && args[0] <= 1 => self.le_host = args[0] == 1,
            0x1003 if args.is_empty() => response.extend(LMP_FEATURES),
            0x1004 if args.len() == 1 => {
                let host = u64::from(self.simple_pairing_host) | (u64::from(self.le_host) << 1);
                response.extend([args[0], u8::from(host != 0)]);
                response.extend(match args[0] {
                    0 => LMP_FEATURES,
                    1 => host.to_le_bytes(),
                    _ => [0; 8],
                });
            }
            // BCM43455 reports eight 1,021-byte ACL and one 64-byte SCO
            // buffer at initialization. This describes the controller's pools,
            // not support for opening BR/EDR or SCO links.
            // https://github.com/raspberrypi/linux/issues/2633
            0x1005 if args.is_empty() && self.broadcom.is_some() => {
                response.extend([0xfd, 3, 64, 8, 0, 1, 0]);
            }
            0x1005 if args.is_empty() => response.extend([0; 7]), // Only dedicated LE buffers.
            // Core 5.4 Vol 4 Part E §7.5.4: LE RSSI is 127 when unreadable.
            // This virtual link has no RF measurement; scan-report RSSI belongs
            // to the received advertisement, not the current connection.
            // https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host-controller-interface/host-controller-interface-functional-specification.html
            0x1405 if args.len() == 2 => {
                let handle = word(args);
                response[6] = if handle > 0x0eff {
                    0x12
                } else if self.connected.is_none() || handle != HANDLE {
                    0x02
                } else {
                    0
                };
                response.extend_from_slice(args);
                response.push(127);
            }
            0x1405 => {
                // Core 5.4 Vol 4 Part E §4.5 requires the supplied Handle
                // after Status even on error. Never invent a truncated handle.
                response[6] = 0x12;
                if let Some(handle) = args.get(..2) {
                    response.extend_from_slice(handle);
                }
            }
            0x2003 if args.is_empty() => response.extend(1u64.to_le_bytes()), // LE Encryption.
            // Core §7.8.27 bits 10, 14, 26 and 27 allow scanning while advertising or connected as peripheral.
            0x201c if args.is_empty() => response.extend(0x0c00_44b4u64.to_le_bytes()),
            0x1009 if args.is_empty() => response.extend(self.config.address),
            0x2002 if args.is_empty() => {
                response.extend((ACL_BYTES as u16).to_le_bytes());
                response.push(1);
            }
            0x2017 if args.len() == 32 => {
                let mut key: [u8; 16] = args[..16].try_into().expect("length checked");
                let mut input: [u8; 16] = args[16..].try_into().expect("length checked");
                key.reverse();
                input.reverse();
                let mut block = input.into();
                Aes128::new(&key.into()).encrypt_block(&mut block);
                response.extend(block.iter().rev().copied());
            }
            0x2018 if args.is_empty() => {
                // Virtual-only deterministic random stream, not cryptographic entropy.
                // Address-keyed AES counter allows replay; Reset must not reuse its stream.
                let next = self
                    .rand_counter
                    .checked_add(1)
                    .ok_or("virtual LE random stream exhausted")?;
                let mut key = [0; 16];
                key[..6].copy_from_slice(&self.config.address);
                key[6..].copy_from_slice(b"VirtualRNG");
                let mut input = [0; 16];
                input[..8].copy_from_slice(&self.rand_counter.to_le_bytes());
                let mut block = input.into();
                Aes128::new(&key.into()).encrypt_block(&mut block);
                response.extend_from_slice(&block[..8]);
                self.rand_counter = next;
            }
            // Core 5.4 Vol 4 Part E §§7.8.25–26, 7.7.8 and 7.7.65.5.
            // https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/host-controller-interface/host-controller-interface-functional-specification.html
            0x201a | 0x201b if args.len() == if opcode == 0x201a { 18 } else { 2 } => {
                response.extend_from_slice(&args[..2]);
                if self.connected.is_none() || word(args) != HANDLE {
                    response[6] = 2;
                } else if let Some(expected) = self.pending_key.take() {
                    self.encrypted = opcode == 0x201a && args[2..] == expected;
                    response[2] = (response.len() - 3) as u8;
                    if opcode == 0x201a && !self.encrypted {
                        // A different session key cannot authenticate the peer's
                        // encrypted packets: model the resulting MIC failure.
                        response.extend(self.disconnect(0x3d));
                    } else if self.encrypted && self.event_mask & (1 << 7) != 0 {
                        response.extend([4, 8, 4, 0, 1, 0, 1]);
                    }
                    return Ok(response);
                } else {
                    response[6] = 0x0c;
                }
            }
            0x2005 if args.len() == 6 => {
                let address = args.try_into().expect("length checked");
                if self.advertising || self.scan.enabled {
                    response[6] = 0x0c;
                } else if !random_address_valid(address) {
                    response[6] = 0x12;
                } else {
                    self.random_address = Some(address);
                }
            }
            0x2006 if args.len() == 15 => {
                let intervals = [word(args), word(&args[2..])];
                if self.advertising {
                    response[6] = 0x0c;
                } else if !valid_parameters(intervals, args[13]) || args[14] > 3 {
                    response[6] = 0x12;
                } else if args[4] != 0 || args[5] > 1 {
                    return Err(
                        "only undirected public/random connectable advertising is modeled".into(),
                    );
                } else {
                    // Core §7.8.5 uses independent scan and connection filter bits.
                    self.filter_connections = args[14] & 2 != 0;
                    self.filter_scan_requests = args[14] & 1 != 0;
                    self.own_address_type = args[5];
                    self.intervals = intervals;
                    self.channels = args[13];
                }
            }
            0x2008 | 0x2009 if args.len() == 32 => {
                let len = usize::from(args[0]);
                if len > 31 {
                    response[6] = 0x12;
                } else {
                    let field = if opcode == 0x2008 {
                        &mut self.data
                    } else {
                        &mut self.scan_response
                    };
                    *field = args[1..1 + len].to_vec();
                }
            }
            0x200a if args.len() == 1 => match args[0] {
                0 => self.stop_advertising(),
                1 if self.own_address_type == 1 && self.random_address.is_none() => {
                    response[6] = 0x12
                }
                1 if self.connected.is_none() => self.advertising = true,
                1 => response[6] = 0x0c,
                _ => response[6] = 0x12,
            },
            0x200b if args.len() == 7 => response[6] = self.scan.parameters(args)?,
            0x200c if args.len() == 2 => {
                response[6] = self.scan.enable(args, self.random_address.is_some())
            }
            0x200f if args.is_empty() => response.push(accept_list::CAPACITY),
            0x2010..=0x2012 => {
                let in_use = self.advertising
                    && (self.filter_connections || self.filter_scan_requests)
                    || self.scan.uses_list();
                response[6] = self.accept_list.update(opcode, args, in_use);
            }
            0x0406 if args.len() == 3 => {
                let status = if self.connected.is_none() || word(args) != HANDLE {
                    2
                } else if !matches!(args[2], 0x05 | 0x13..=0x15 | 0x1a | 0x29 | 0x3b) {
                    0x12
                } else {
                    0
                };
                let mut result = vec![4, 0x0f, 4, status, 1, lo, hi];
                if status == 0 {
                    result.extend(self.disconnect(0x16));
                }
                return Ok(result);
            }
            0x0406
            | 0x0c01
            | 0x0c03
            | 0x0c13..=0x0c1a
            | 0x0c1f..=0x0c20
            | 0x0c23..=0x0c26
            | 0x0c44..=0x0c45
            | 0x0c51..=0x0c52
            | 0x0c55..=0x0c56
            | 0x0c6c..=0x0c6d
            | 0x1001..=0x1005
            | 0x1009
            | 0x2001..=0x2003
            | 0x2005..=0x2006
            | 0x2008..=0x200c
            | 0x200f
            | 0x2017..=0x2018
            | 0x201a..=0x201b
            | 0x201c => response[6] = 0x12,
            _ => return Err(format!("unsupported Bluetooth HCI command {opcode:#06x}")),
        }
        response[2] = (response.len() - 3) as u8;
        Ok(response)
    }

    fn disconnect(&mut self, reason: u8) -> Vec<u8> {
        self.connected = None;
        self.parameters = None;
        self.supervision = None;
        self.exchange = None;
        self.pending_key = None;
        self.encrypted = false;
        self.fragment.0.clear();
        self.outgoing.clear();
        if self.event_mask & DISCONNECTION_COMPLETE == 0 {
            Vec::new()
        } else {
            vec![4, 5, 4, 0, 1, 0, reason]
        }
    }

    fn host_acl(&mut self, header: u16, data: &[u8]) -> Result<Vec<u8>, String> {
        if self.connected.is_none() || (header & 0xcfff) != HANDLE {
            return Err("unknown Bluetooth ACL link".into());
        }
        let mut frame = match header >> 12 {
            0 if self.fragment.0.is_empty() => Vec::new(),
            // X-E5 1.12 starts the LE signaling packet with PB=2 on
            // the Broadcom UART. Accept that first-packet convention only
            // on this endpoint. A pending continuation still takes priority.
            2 if self.broadcom.is_some() && self.fragment.0.is_empty() => Vec::new(),
            1 if !self.fragment.0.is_empty() => self.fragment.0.clone(),
            _ => return Err("invalid LE packet boundary".into()),
        };
        frame.extend(data);
        let total = frame_size(&frame).ok_or("invalid L2CAP header")?;
        if frame.len() > total {
            return Err("L2CAP length exceeded".into());
        }
        if frame.len() == total {
            if self.outgoing.len() == QUEUE {
                return Err("Bluetooth central queue full".into());
            }
            self.outgoing.push_back(Frame(frame));
            self.fragment.0.clear();
        } else {
            self.fragment = Frame(frame);
        }
        Ok(vec![4, 0x13, 5, 1, 1, 0, 1, 0])
    }

    /// Return the H4 bytes sent to the UART for this external input.
    pub fn central(&mut self, input: Central) -> Result<Vec<u8>, String> {
        if self.exchange.is_some()
            && matches!(input, Central::Acl(_) | Central::StartEncryption { .. })
        {
            return Err("packet-level LE link owns ACL traffic".into());
        }
        match input {
            Central::Report {
                advertisement,
                rssi,
            } => self.scan_pair(advertisement, rssi),
            Central::Connect { address } => {
                if !self.advertising || !address_valid(address) || address == self.config.address {
                    return Err("invalid Bluetooth connection attempt".into());
                }
                Ok(self.accept_connection(address, None))
            }
            Central::StartEncryption {
                random,
                diversifier,
                key,
            } => {
                if self.connected.is_none() || self.pending_key.is_some() || self.encrypted {
                    return Err("LE encryption requires an idle unencrypted connection".into());
                }
                self.pending_key = Some(key);
                if self.event_mask & LE_META == 0 || self.le_mask & (1 << 4) == 0 {
                    return Ok(Vec::new());
                }
                let mut event = vec![4, 0x3e, 13, 5, 1, 0];
                event.extend(random);
                event.extend(diversifier.to_le_bytes());
                Ok(event)
            }
            Central::Disconnect if self.connected.is_some() => Ok(self.disconnect(0x13)),
            Central::Acl(frame) if self.connected.is_some() => {
                if frame_size(&frame) != Some(frame.len()) {
                    return Err("invalid L2CAP frame".into());
                }
                Ok(h4_acl(&frame))
            }
            _ => Err("Bluetooth central is disconnected".into()),
        }
    }
}

#[cfg(test)]
mod tests;

// Keys and partial host command payloads must never appear in Debug output.
impl std::fmt::Debug for Controller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Controller")
            .field(&self.diagnostic_state())
            .finish()
    }
}
impl std::fmt::Debug for Central {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::StartEncryption { .. } => "StartEncryption { .. }",
            Self::Report { .. } => "Report { .. }",
            Self::Connect { .. } => "Connect { .. }",
            Self::Acl(_) => "Acl { .. }",
            Self::Disconnect => "Disconnect",
        })
    }
}
