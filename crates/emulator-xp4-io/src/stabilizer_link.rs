//! The in-body stabilizer controller behind one XP4 SPI controller, as the
//! camera sees it over its link. Observed protocol behavior of the link:
//!
//! - Wiring. The camera selects the controller with a GPIO output (chip
//!   select), powers it through GPIO outputs (powered while all are high) and
//!   holds it in reset with another output. The controller reports on a GPIO
//!   input pad ("ready"), which also drives interrupt inputs.
//! - Ready pad. Unpowered or held in reset, the pad reads its declared idle
//!   level. When the reset output falls while the controller is powered (tick
//!   r), the controller boots: the pad goes low at r + `boot_ticks`, a
//!   declared virtual delay. Once it is low, the first complete frame drives
//!   it high at that frame's last-word tick (declared: the controller reports
//!   ready once the camera starts the link). Removing power or raising reset
//!   returns the pad to idle and forgets the link.
//! - Frames. Words are eight bits; a frame is four of them, most significant
//!   first, counted from the chip-select assertion (a select edge drops a
//!   partial frame). In a frame word W, bit 0 is 0 and W[5:1] holds the
//!   checksum (W[31:27] + W[26:22] + W[21:17] + W[16:12] + W[11:7] + W[6])
//!   mod 32; W[14:6] is a nine-bit id.
//! - Camera frames: a command (W[15] = 0, id W[14:6]; all zero is a dummy
//!   command with id 0), a poll (W[31:27] = 1, W[26:24] a sequence number,
//!   W[15] = 1) or a resync (A5 5A 3C C3).
//! - Replies come from earlier frames only. During a command the controller
//!   returns the reply to the previous command: exactly 0 when that command's
//!   id is 0 (at link start or after a dummy), else data << 16 | id << 6 |
//!   checksum with W[15] = 0, where data is the declared reply of that id
//!   (0 when none is declared: the periodic status traffic at the shooting
//!   screen, ids 0x29, 0x2a and 0x11a, accepts data 0). During a poll it
//!   returns the acknowledgement (0x08 | dseq) << 24 | 0x8000 | id << 6 |
//!   checksum for the latest command's id, never busy (W[20] = 0) with
//!   W[19:16] = 0; dseq is the index, mod 8 from 0 at link start, of the
//!   latest nonzero command reply delivered (0 until the first one). The
//!   camera (X-T4 2.12, 0x011fa98c) passes a reply on only when this index
//!   is the one it expects next, counting from 0. During a resync it returns
//!   C3 3C A5 5A.
//! - The first byte of a camera frame already tells the three kinds apart
//!   (A5 resync, W[31:27] = 1 poll, otherwise command), so the reply kind is
//!   chosen with it; a frame whose later bytes contradict its first byte, or
//!   whose checksum is wrong, is refused.
//!
//! Inputs are the GPIO output levels and their change ticks, the SPI words
//! and virtual time only.
//!
//! Block transfers (`Config::loader`, declared per body; without it the link
//! has only the frames above). Static reading of the X-S10 3.11 camera side
//! (stabilizer link task, mailbox 0x84, `0x012250dc`; packet transfers
//! `0x01227288` and `0x01227388`; the stock updater's stabilizer programmer
//! `0x021a0190`). The controller behind the link is not measured; the peer is
//! virtual.
//!
//! - Sessions. A command frame opens a block session: the declared read
//!   command (X-S10: id 0xc0, data bits 3..0 a region selector; sent by
//!   `0x01223abc`) a read session; the three declared write commands in order
//!   (X-S10: id 0x18 with data = block count | log2(block bytes) << 11 |
//!   sum flag << 15, then 0xc8 and 0xc9 with the high and low halves of a
//!   32-bit flash address; sent together by `0x01224c04`) a write session.
//!   The camera collects the command's reply and polls for it as for any
//!   command; the transfers after the poll that names the opening command
//!   (the last write command) are packets, counted from the next word.
//! - Read packet (`0x01227388`, completed by `0x01226138` and checked by
//!   `0x01225440`): the camera sends a 16-bit block request, most significant
//!   first, `block bytes` zeros and 0x5a. The controller returns, in the same
//!   words, a 16-bit block number, that block's bytes and the low byte of the
//!   sum of the number's two bytes and the data. Requests are answered one
//!   packet late: the camera (`0x012190f8`) requests 1 .. n - 1, then 0xffff,
//!   then 0xff00 and files each returned block under the number it carries,
//!   ending at its 0xff00 request; so the first packet returns block 0 and
//!   each later one the block the previous packet requested. 0xffff returns
//!   block 0 (as the writer sends it, below). The 0xff00 request ends the
//!   session; frames follow.
//! - Write packet (`0x01227288`, completed by `0x01226098`): the camera sends
//!   a 16-bit block number, `block bytes` data bytes and, with the sum flag,
//!   the low byte of the sum of all of them. The controller returns the next
//!   block it wants in the first two words and, with the sum flag, 0x5a in the
//!   last (the camera takes any other byte as a failed packet). The camera
//!   (`0x021b44c4`, `0x021b7260`, reply handler `0x021b3484`) writes the block
//!   the previous reply named, starting at 0, sends a block numbered 0xffff
//!   with block 0's data, stops at a reply of 0xff00 and waits for the ready
//!   pad after every other packet. The peer asks for 0, 1 .. n - 1, then
//!   0xffff, then answers 0xff00, which ends the session; it keeps every
//!   block (0xffff as block 0) at the session address plus block times block
//!   bytes, and a later read of a selector declared at that address returns
//!   them. Never-written bytes read as the declared erased byte.
//! - Loader start. The X-S10 updater's programmer (`0x021b44c4`) raises the
//!   reset output (12.6), removes and reapplies power and then talks to the
//!   controller with the reset output still high, waiting for the ready pad
//!   before its first command; the application start (`0x0122a710`) applies
//!   power with that output high and lowers it 2 ms later. With a loader
//!   declared, power applied while the reset output is high starts the
//!   controller (its loader) `loader.boot_ticks` later, and a fall of the
//!   reset output before then starts it as before; a rise of the reset output
//!   while powered still stops it. Both starts speak the same frames and
//!   sessions.
//! - Command log (observation only; replies never depend on it). Every
//!   command frame with a nonzero id counts under its id: frames, the data
//!   and tick of the latest one, and frames per data value (the first
//!   `LOGGED_VALUES` distinct values; later ones count as `other`). Each id
//!   also keeps its latest `LOGGED_CHANGES` data changes (the first command
//!   with the id and every one whose data differs from the previous one with
//!   that id), oldest first, with their ticks: periodic status traffic with
//!   other ids does not push them out. The log spans link restarts: it is
//!   what the camera sent since the board started, so a walkthrough can read
//!   which commands followed a stock setting (device state `input.commands`
//!   of the SPI controller).
//! - Busy. After the write session opens and after each write packet that is
//!   not answered 0xff00, the ready pad goes low at the last word and high
//!   `busy_ticks` later: the camera waits for the pad, read high, through
//!   `0x01222548` after arming `0x0122233c`.
use crate::spi::Input;
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_ip::socionext::gpio::{OutputWatcher, Pins, SharedPins, SharedWatcher};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

const KIND: &str = "xp4-stabilizer-link";
/// Longest declared boot delay (about 1.4 hours at 54 MHz): keeps every
/// deadline far from overflow.
const MAX_BOOT_TICKS: u64 = 1 << 38;
const RESYNC: u32 = 0xa55a_3cc3;
/// Distinct data values counted per command id.
const LOGGED_VALUES: usize = 32;
/// Data changes kept per command id, latest last.
const LOGGED_CHANGES: usize = 16;
const RESYNC_REPLY: u32 = 0xc33c_a55a;

/// One GPIO pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    pub port: usize,
    pub pin: usize,
}
/// The chip-select output and its active level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Select {
    pub port: usize,
    pub pin: usize,
    pub active_high: bool,
}
/// Declared wiring, boot delay and command replies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// SPI controller base.
    pub base: u64,
    /// Data input level while the controller is not selected.
    pub idle: bool,
    pub select: Select,
    /// Outputs that power the controller while all are high.
    pub power: Vec<Pad>,
    /// Output that holds the controller in reset while high.
    pub reset: Pad,
    /// Input pad the controller reports on.
    pub ready: Pad,
    /// Virtual ticks from the reset release to the ready pad going low.
    pub boot_ticks: u64,
    /// Reply data by command id; an id not listed replies 0.
    #[serde(default)]
    pub replies: BTreeMap<u16, u16>,
    /// Declared block transfers; without them the link has frames only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<Loader>,
}
/// Declared block transfers of a virtual controller (module documentation).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loader {
    /// Data bytes of one block packet: a power of two.
    pub block_bytes: u32,
    /// Command id that opens a read session; data bits 3..0 select a region.
    pub read_command: u16,
    /// Command ids that open a write session, in order: block count, address
    /// high half, address low half.
    pub write_commands: [u16; 3],
    /// Virtual ticks the ready pad stays low after a programming step.
    pub busy_ticks: u64,
    /// Flash address each read selector reads from.
    #[serde(default)]
    pub read_regions: BTreeMap<u8, u32>,
    /// Value of never-written bytes.
    pub erased: u8,
    /// Virtual ticks from power applied with the reset output high to the
    /// ready pad going low (the loader start).
    pub boot_ticks: u64,
}
impl Loader {
    fn validate(&self) -> Result<(), String> {
        let ids = [self.read_command]
            .into_iter()
            .chain(self.write_commands)
            .collect::<BTreeSet<_>>();
        if !self.block_bytes.is_power_of_two()
            || !(16..=0x8000).contains(&self.block_bytes)
            || ids.len() != 4
            || ids.iter().any(|id| *id == 0 || *id >= 512)
            || !(1..=MAX_BOOT_TICKS).contains(&self.busy_ticks)
            || !(1..=MAX_BOOT_TICKS).contains(&self.boot_ticks)
            || self.read_regions.keys().any(|selector| *selector > 15)
        {
            return Err("Invalid stabilizer loader declaration".into());
        }
        Ok(())
    }
}
impl Config {
    fn validate(&self) -> Result<(), String> {
        let select = Pad {
            port: self.select.port,
            pin: self.select.pin,
        };
        let pads: Vec<Pad> = [select, self.reset, self.ready]
            .into_iter()
            .chain(self.power.iter().copied())
            .collect();
        let unique: BTreeSet<_> = pads.iter().map(|p| (p.port, p.pin)).collect();
        if self.power.is_empty()
            || self.power.len() > 8
            || pads.iter().any(|p| p.port >= 16 || p.pin >= 16)
            || unique.len() != pads.len()
            || !(1..=MAX_BOOT_TICKS).contains(&self.boot_ticks)
            || self.replies.keys().any(|id| *id >= 512)
        {
            return Err("Invalid stabilizer link wiring, boot delay or reply ids".into());
        }
        self.loader.as_ref().map_or(Ok(()), Loader::validate)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Frame {
    Command,
    Poll,
    Resync,
}
impl Frame {
    /// The kind a camera frame starting with `byte` is.
    fn of(byte: u8) -> Self {
        match byte {
            0xa5 => Self::Resync,
            byte if byte >> 3 == 1 => Self::Poll,
            _ => Self::Command,
        }
    }
}

/// W[5:1] of a frame word.
fn checksum(word: u32) -> u32 {
    ((word >> 27)
        + (word >> 22 & 31)
        + (word >> 17 & 31)
        + (word >> 12 & 31)
        + (word >> 7 & 31)
        + (word >> 6 & 1))
        & 31
}
fn seal(word: u32) -> u32 {
    let word = word & !63;
    word | checksum(word) << 1
}

/// A block session and where it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Session {
    Read {
        selector: u8,
        /// Block the next packet returns.
        next: u16,
    },
    Write {
        address: u32,
        count: u16,
        sum: bool,
        /// Block the camera sends next.
        expect: u16,
    },
}

/// The commands with one id the camera sent (module documentation).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandLog {
    /// Frames with this id.
    count: u64,
    /// Data and tick of the latest one.
    data: u16,
    tick: u64,
    /// Frames by data value, for the first `LOGGED_VALUES` distinct values.
    values: BTreeMap<u16, u64>,
    /// Frames whose data value is not among `values`.
    #[serde(default)]
    other: u64,
    /// The latest data changes, oldest first.
    #[serde(default)]
    changes: Vec<Change>,
}
/// A command whose data differs from the previous one with its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    data: u16,
    tick: u64,
}

/// Block transfer state (module documentation).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoaderState {
    /// Data of the first and second write commands received so far.
    #[serde(default)]
    pending: Vec<u16>,
    /// Session opened by a command, waiting for the poll that names it.
    #[serde(default)]
    armed: Option<(u16, Session)>,
    /// Session whose packets are in progress.
    #[serde(default)]
    session: Option<Session>,
    /// Words of the packet in progress, and its reply.
    #[serde(default)]
    packet: Vec<u8>,
    #[serde(default)]
    reply: Vec<u8>,
    /// Written blocks by flash address, as hex.
    #[serde(default)]
    blocks: BTreeMap<u32, String>,
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    kind: String,
    config: Config,
    /// Ready pad level while the controller does not drive it.
    pad_idle: bool,
    /// Tick the ready pad goes low after the reset release.
    ready_at: Option<u64>,
    /// The ready pad went high after the first complete frame.
    reported: bool,
    /// Chip-select change count at the last word.
    edge: u64,
    phase: u8,
    frame: [u8; 4],
    /// Kind and reply of the frame in progress.
    current: Frame,
    reply: [u8; 4],
    /// Id of the latest command since link start.
    last_id: u16,
    /// Index of the latest nonzero command reply delivered since link
    /// start, mod 8 (0 until the first one).
    dseq: u8,
    /// A nonzero command reply has been delivered since link start.
    #[serde(default)]
    delivered: bool,
    /// Block transfers; empty unless the loader is declared.
    #[serde(default)]
    loader: LoaderState,
    /// Commands received since the board started, by id.
    #[serde(default)]
    commands: BTreeMap<u16, CommandLog>,
}
impl State {
    fn start_link(&mut self) {
        self.reported = false;
        self.phase = 0;
        self.last_id = 0;
        self.dseq = 0;
        self.delivered = false;
        // Sessions end with the link; written blocks stay (flash).
        let blocks = std::mem::take(&mut self.loader.blocks);
        self.loader = LoaderState {
            blocks,
            ..LoaderState::default()
        };
    }
    /// Unpowered or held in reset: the pad returns to idle and the link is
    /// forgotten.
    fn stop(&mut self, pins: &mut Pins, now: u64) {
        let ready = self.config.ready;
        self.ready_at = None;
        self.start_link();
        pins.cancel_inputs(ready.port, ready.pin);
        if pins.input(ready.port, ready.pin) != self.pad_idle {
            // Validated wiring: the pad exists.
            let _ = pins.drive_input(now, ready.port, ready.pin, self.pad_idle);
        }
    }
    fn reply_for(&self, frame: Frame) -> u32 {
        match frame {
            Frame::Command if self.last_id == 0 => 0,
            Frame::Command => {
                let data = u32::from(*self.config.replies.get(&self.last_id).unwrap_or(&0));
                seal(data << 16 | u32::from(self.last_id) << 6)
            }
            Frame::Poll => {
                seal((0x08 | u32::from(self.dseq)) << 24 | 0x8000 | u32::from(self.last_id) << 6)
            }
            Frame::Resync => RESYNC_REPLY,
        }
    }
    /// The four bytes of the frame in progress have shifted. Returns the
    /// ticks the controller is busy for when the frame opened a write session.
    /// Logs one command frame (module documentation).
    fn log_command(&mut self, id: u16, data: u16, tick: u64) {
        if id == 0 {
            return;
        }
        let log = self.commands.entry(id).or_default();
        let changed = log.count == 0 || log.data != data;
        log.count += 1;
        log.data = data;
        log.tick = tick;
        if let Some(count) = log.values.get_mut(&data) {
            *count += 1;
        } else if log.values.len() < LOGGED_VALUES {
            log.values.insert(data, 1);
        } else {
            log.other += 1;
        }
        if changed {
            if log.changes.len() == LOGGED_CHANGES {
                log.changes.remove(0);
            }
            log.changes.push(Change { data, tick });
        }
    }
    fn complete(&mut self, tick: u64) -> Result<Option<u64>, String> {
        let word = u32::from_be_bytes(self.frame);
        let contradicts = || {
            format!(
                "Stabilizer link frame {word:08x} contradicts its first byte ({:?} frame)",
                self.current
            )
        };
        if self.current == Frame::Resync {
            return if word == RESYNC {
                Ok(None)
            } else {
                Err(contradicts())
            };
        }
        if word & 1 != 0 || word >> 1 & 31 != checksum(word) {
            return Err(format!(
                "Stabilizer link frame {word:08x} has a wrong checksum"
            ));
        }
        if (word & 0x8000 != 0) != (self.current == Frame::Poll) {
            return Err(contradicts());
        }
        if self.current == Frame::Command {
            if u32::from_be_bytes(self.reply) != 0 {
                if self.delivered {
                    self.dseq = (self.dseq + 1) & 7;
                }
                self.delivered = true;
            }
            self.last_id = (word >> 6 & 0x1ff) as u16;
            self.log_command(self.last_id, (word >> 16) as u16, tick);
            return self.loader_command(self.last_id, (word >> 16) as u16);
        }
        if let Some((id, _)) = &self.loader.armed {
            // The poll that names the opening command: packets follow.
            if (word >> 6 & 0x1ff) as u16 == *id {
                self.loader.session = self.loader.armed.take().map(|(_, s)| s);
            }
        }
        Ok(None)
    }
    /// A command frame with `id` and `data`: opens a declared block session.
    fn loader_command(&mut self, id: u16, data: u16) -> Result<Option<u64>, String> {
        let Some(loader) = &self.config.loader else {
            return Ok(None);
        };
        let state = &mut self.loader;
        if id == loader.read_command {
            state.pending.clear();
            state.armed = Some((
                id,
                Session::Read {
                    selector: (data & 15) as u8,
                    next: 0,
                },
            ));
            return Ok(None);
        }
        let Some(step) = loader.write_commands.iter().position(|c| *c == id) else {
            return Ok(None);
        };
        if step != state.pending.len() {
            return Err(format!(
                "Stabilizer loader write command {id:#x} out of order"
            ));
        }
        if step < 2 {
            state.pending.push(data);
            return Ok(None);
        }
        let (word, high) = (state.pending[0], state.pending[1]);
        state.pending.clear();
        let count = word & 0x7ff;
        if 1 << (word >> 11 & 15) != loader.block_bytes || count == 0 {
            return Err(format!(
                "Stabilizer loader write session {word:#06x} does not match the declared block size"
            ));
        }
        state.armed = Some((
            id,
            Session::Write {
                address: u32::from(high) << 16 | u32::from(data),
                count,
                sum: word & 0x8000 != 0,
                expect: 0,
            },
        ));
        Ok(Some(loader.busy_ticks))
    }
    /// Bytes of block `block` of the region at `address`.
    fn block(&self, address: u32, block: u16) -> Vec<u8> {
        let loader = self.config.loader.as_ref().expect("declared loader");
        let size = loader.block_bytes;
        let at = address.wrapping_add(u32::from(if block == 0xffff { 0 } else { block }) * size);
        self.loader
            .blocks
            .get(&at)
            .and_then(|text| unhex(text))
            .unwrap_or_else(|| vec![loader.erased; size as usize])
    }
    /// The reply words of the packet starting now.
    fn packet_reply(&self) -> Vec<u8> {
        let size = self
            .config
            .loader
            .as_ref()
            .expect("declared loader")
            .block_bytes as usize;
        match self.loader.session.as_ref().expect("packet session") {
            Session::Read { selector, next } => {
                let address = self
                    .config
                    .loader
                    .as_ref()
                    .unwrap()
                    .read_regions
                    .get(selector);
                let data = match address {
                    Some(address) => self.block(*address, *next),
                    None => vec![self.config.loader.as_ref().unwrap().erased; size],
                };
                let mut reply = next.to_be_bytes().to_vec();
                reply.extend(data);
                let sum = reply.iter().fold(0u8, |a, b| a.wrapping_add(*b));
                reply.push(sum);
                reply
            }
            Session::Write {
                count, sum, expect, ..
            } => {
                let wanted: u16 = match *expect {
                    0xffff => 0xff00,
                    block if block + 1 < *count => block + 1,
                    _ => 0xffff,
                };
                let mut reply = wanted.to_be_bytes().to_vec();
                reply.resize(2 + size, 0);
                if *sum {
                    reply.push(0x5a);
                }
                reply
            }
        }
    }
    /// One packet word; returns the reply word and, at a packet's last word
    /// that leaves the controller busy, the busy ticks.
    fn packet_word(&mut self, byte: u8) -> Result<(u8, Option<u64>), String> {
        if self.loader.packet.is_empty() {
            self.loader.reply = self.packet_reply();
        }
        let index = self.loader.packet.len();
        self.loader.packet.push(byte);
        let reply = self.loader.reply[index];
        if self.loader.packet.len() < self.loader.reply.len() {
            return Ok((reply, None));
        }
        let packet = std::mem::take(&mut self.loader.packet);
        let answer = std::mem::take(&mut self.loader.reply);
        let loader = self.config.loader.clone().expect("declared loader");
        let size = loader.block_bytes as usize;
        let block = u16::from_be_bytes([packet[0], packet[1]]);
        let session = self.loader.session.take().expect("packet session");
        let busy = match session {
            Session::Read { selector, next } => {
                if packet[2..2 + size].iter().any(|b| *b != 0) || packet[2 + size] != 0x5a {
                    return Err(format!(
                        "Stabilizer loader read packet {block:#06x} is not zeros and 0x5a"
                    ));
                }
                let _ = next;
                if block != 0xff00 {
                    self.loader.session = Some(Session::Read {
                        selector,
                        next: block,
                    });
                }
                None
            }
            Session::Write {
                address,
                count,
                sum,
                expect,
            } => {
                if block != expect {
                    return Err(format!(
                        "Stabilizer loader write packet {block:#06x} where block {expect:#06x} is due"
                    ));
                }
                let data = &packet[2..2 + size];
                if sum
                    && packet[..2 + size]
                        .iter()
                        .fold(0u8, |a, b| a.wrapping_add(*b))
                        != packet[2 + size]
                {
                    return Err(format!(
                        "Stabilizer loader write packet {block:#06x} has a wrong sum"
                    ));
                }
                let at = address.wrapping_add(
                    u32::from(if block == 0xffff { 0 } else { block }) * loader.block_bytes,
                );
                self.loader.blocks.insert(at, hex(data));
                let wanted = u16::from_be_bytes([answer[0], answer[1]]);
                if wanted == 0xff00 {
                    None
                } else {
                    self.loader.session = Some(Session::Write {
                        address,
                        count,
                        sum,
                        expect: wanted,
                    });
                    Some(loader.busy_ticks)
                }
            }
        };
        Ok((reply, busy))
    }
}
impl OutputWatcher for State {
    fn output_changed(&mut self, pins: &mut Pins, port: usize, pin: usize, high: bool, now: u64) {
        let reset = self.config.reset;
        let at = |pad: &Pad| (pad.port, pad.pin) == (port, pin);
        if !self.config.power.iter().any(at) && !at(&reset) {
            return;
        }
        let powered = self
            .config
            .power
            .iter()
            .all(|p| pins.output(p.port, p.pin).0);
        let held = pins.output(reset.port, reset.pin).0;
        if let Some(loader_boot) = self.config.loader.as_ref().map(|l| l.boot_ticks)
            && powered
            && held
            && high
            && !at(&reset)
            && self.ready_at.is_none()
        {
            // Power applied while the reset output is high: with a declared
            // loader the controller starts its loader `loader.boot_ticks`
            // later unless the reset output falls first (module
            // documentation).
            self.start_link();
            let ready = self.config.ready;
            let low = now + loader_boot;
            self.ready_at = Some(low);
            pins.cancel_inputs(ready.port, ready.pin);
            let _ = pins.drive_input(low, ready.port, ready.pin, false);
        } else if !powered || held && (self.config.loader.is_none() || at(&reset)) {
            self.stop(pins, now);
        } else if at(&reset) && !high {
            // The reset fell while powered: the controller boots.
            self.start_link();
            let ready = self.config.ready;
            let low = now + self.config.boot_ticks;
            self.ready_at = Some(low);
            pins.cancel_inputs(ready.port, ready.pin);
            let _ = pins.drive_input(low, ready.port, ready.pin, false);
        }
    }
}

/// The controller as the SPI controller's input; it also follows the GPIO
/// outputs it is wired to.
pub struct StabilizerLink {
    pins: SharedPins,
    state: Arc<Mutex<State>>,
}
impl StabilizerLink {
    /// Connects the controller to the GPIO bank; the ready pad's present
    /// input level is its idle level.
    pub fn new(pins: SharedPins, config: Config) -> Result<Self, String> {
        config.validate()?;
        let mut bank = pins.lock().map_err(|_| "GPIO pins poisoned")?;
        let state = Arc::new(Mutex::new(State {
            kind: KIND.into(),
            pad_idle: bank.input(config.ready.port, config.ready.pin),
            edge: bank.output(config.select.port, config.select.pin).1,
            config,
            ready_at: None,
            reported: false,
            phase: 0,
            frame: [0; 4],
            current: Frame::Command,
            reply: [0; 4],
            last_id: 0,
            dseq: 0,
            delivered: false,
            loader: LoaderState::default(),
            commands: BTreeMap::new(),
        }));
        let watcher: SharedWatcher = state.clone();
        bank.watch(0, watcher);
        drop(bank);
        Ok(Self { pins, state })
    }
    /// A programming step: the ready pad goes low at `tick` and high `ticks`
    /// later.
    fn busy(&self, tick: u64, ticks: u64) -> Result<(), String> {
        let ready = self.lock()?.config.ready;
        let mut pins = self.pins.lock().map_err(|_| "GPIO pins poisoned")?;
        pins.drive_input(tick, ready.port, ready.pin, false)?;
        pins.drive_input(tick + ticks, ready.port, ready.pin, true)
    }
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, State>, String> {
        self.state
            .lock()
            .map_err(|_| "Stabilizer link state poisoned".to_owned())
    }
    fn validate(&self, state: &State) -> Result<(), String> {
        let current = self.lock()?;
        if state.kind != KIND
            || state.config != current.config
            || state.pad_idle != current.pad_idle
            || state.phase > 3
            || state.last_id >= 512
            || state.dseq > 7
            || state.reported && state.ready_at.is_none()
            || (state.config.loader.is_none()
                && (state.loader.session.is_some()
                    || state.loader.armed.is_some()
                    || !state.loader.blocks.is_empty()))
            || state.loader.packet.len() > state.loader.reply.len()
            || state.loader.session.is_none() && !state.loader.packet.is_empty()
            || state.commands.keys().any(|id| *id == 0 || *id >= 512)
            || state.commands.values().any(|log| {
                log.count == 0
                    || log.values.len() > LOGGED_VALUES
                    || log.values.values().sum::<u64>() + log.other != log.count
                    || log.changes.is_empty()
                    || log.changes.len() > LOGGED_CHANGES
                    || log.changes.last().map(|c| c.data) != Some(log.data)
            })
        {
            return Err("Invalid stabilizer link checkpoint or wiring".into());
        }
        Ok(())
    }
}
impl Input for StabilizerLink {
    fn exchange(&mut self, bits: u32, tx: u16, tick: u64) -> Result<u16, String> {
        let (select, ready) = {
            let state = self.lock()?;
            (state.config.select, state.config.ready)
        };
        let (level, edge) = self
            .pins
            .lock()
            .map_err(|_| "GPIO pins poisoned")?
            .output(select.port, select.pin);
        let mut state = self.lock()?;
        if edge != state.edge {
            state.edge = edge;
            state.phase = 0;
            if !state.loader.packet.is_empty() {
                return Err("Stabilizer loader packet cut by a select edge".into());
            }
        }
        if level != select.active_high {
            return Ok(if state.config.idle {
                u16::MAX >> (16 - bits)
            } else {
                0
            });
        }
        if bits != 8 {
            return Err("The stabilizer link requires eight-bit serial words".into());
        }
        if !state.ready_at.is_some_and(|at| tick >= at) {
            return Err(
                "Stabilizer link word before the controller is ready (unpowered, held in reset or still booting)"
                    .into(),
            );
        }
        let byte = tx as u8;
        if state.loader.session.is_some() {
            if state.phase != 0 {
                return Err("Stabilizer loader packet inside a frame".into());
            }
            let (reply, busy) = state.packet_word(byte)?;
            drop(state);
            if let Some(ticks) = busy {
                self.busy(tick, ticks)?;
            }
            return Ok(u16::from(reply));
        }
        let phase = usize::from(state.phase);
        if phase == 0 {
            state.current = Frame::of(byte);
            state.reply = state.reply_for(state.current).to_be_bytes();
        }
        state.frame[phase] = byte;
        let reply = state.reply[phase];
        state.phase = (state.phase + 1) % 4;
        let mut report = false;
        let mut busy = None;
        if phase == 3 {
            busy = state.complete(tick)?;
            report = !state.reported;
            state.reported = true;
        }
        drop(state);
        if report {
            // The first complete frame: the controller reports ready.
            self.pins
                .lock()
                .map_err(|_| "GPIO pins poisoned")?
                .drive_input(tick, ready.port, ready.pin, true)?;
        }
        if let Some(ticks) = busy {
            self.busy(tick, ticks)?;
        }
        Ok(u16::from(reply))
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(KIND, &*self.lock()?)
    }
    fn validate_checkpoint(&self, data: &Checkpoint) -> Result<(), String> {
        self.validate(&data.decode(KIND)?)
    }
    fn restore_checkpoint(&mut self, data: &Checkpoint) -> Result<(), String> {
        let state: State = data.decode(KIND)?;
        self.validate(&state)?;
        *self.lock()? = state;
        Ok(())
    }
    fn save(&self) -> Value {
        self.lock()
            .map_or(Value::Null, |state| serde_json::to_value(&*state).unwrap())
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.validate(&state)?;
        *self.lock()? = state;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::parts::gpio::InputIrq;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;
    use fujimod_emulator_devices::{Cx, Device};
    use fujimod_emulator_ip::socionext::gpio::Gpio;
    const BANK: u64 = 0xfff41000;
    const BOOT: u64 = 1000;

    fn config() -> Config {
        Config {
            base: 0xfff34000,
            idle: false,
            select: Select {
                port: 12,
                pin: 3,
                active_high: false,
            },
            power: vec![Pad { port: 0, pin: 12 }, Pad { port: 1, pin: 14 }],
            reset: Pad { port: 12, pin: 6 },
            ready: Pad { port: 0, pin: 4 },
            boot_ticks: BOOT,
            replies: [(0x14, 0x1234)].into(),
            loader: None,
        }
    }
    struct Rig {
        pins: SharedPins,
        gpio: Gpio,
        link: StabilizerLink,
        host: RecordingHost,
    }
    fn rig() -> Rig {
        let mut levels = [0; 16];
        levels[0] = 0x7553;
        let pins = Pins::new(levels);
        let routes = vec![
            InputIrq {
                port: 0,
                pin: 4,
                line: 171,
                active_high: false,
            },
            InputIrq {
                port: 0,
                pin: 4,
                line: 155,
                active_high: true,
            },
        ];
        let gpio = Gpio::new(BANK, pins.clone())
            .unwrap()
            .with_interrupts(routes)
            .unwrap();
        let link = StabilizerLink::new(pins.clone(), config()).unwrap();
        Rig {
            pins,
            gpio,
            link,
            host: RecordingHost::default(),
        }
    }
    impl Rig {
        fn output(&mut self, now: u64, port: u64, pin: u32, high: bool) {
            self.host.now = now;
            let value = 1 << (pin + 16) | u64::from(high) << pin;
            self.gpio.write(
                &mut Cx::new(&mut self.host, 0, 0, 0),
                BANK + port * 64,
                4,
                value,
            );
        }
        fn pad(&mut self, now: u64) -> bool {
            self.host.now = now;
            self.gpio
                .read(&mut Cx::new(&mut self.host, 0, 0, 0), BANK + 0x14, 4)
                & 0x10
                != 0
        }
        fn settle(&mut self, now: u64) {
            self.host.now = now;
            self.gpio.advance(&mut Cx::new(&mut self.host, 0, 0, 0));
        }
        /// Powers the controller and pulses its reset; the reset falls at 40.
        fn open(&mut self) {
            self.output(5, 12, 3, true);
            self.output(10, 0, 12, true);
            self.output(20, 1, 14, true);
            self.output(30, 12, 6, true);
            self.output(40, 12, 6, false);
            self.settle(40 + BOOT);
            self.output(40 + BOOT, 12, 3, false);
        }
        /// One frame, its words shifting at `tick + 1..=tick + 4`.
        fn frame(&mut self, tick: u64, bytes: [u8; 4]) -> Result<[u8; 4], String> {
            let mut reply = [0; 4];
            for (index, byte) in bytes.into_iter().enumerate() {
                reply[index] = self
                    .link
                    .exchange(8, u16::from(byte), tick + 1 + index as u64)?
                    as u8;
            }
            Ok(reply)
        }
    }

    #[test]
    fn the_checksum_matches_the_observed_frames() {
        for word in [
            0x0000_0514,
            0x0810_8022,
            0x0800_8526,
            0x0910_802a,
            0x0900_801a,
            0x1234_051c,
            0,
        ] {
            assert_eq!(seal(word), word, "{word:08x}");
        }
    }
    #[test]
    fn the_ready_pad_follows_power_reset_boot_and_the_first_frame() {
        let mut r = rig();
        r.settle(0);
        assert_eq!(
            r.host.irqs,
            [(155, true)],
            "the idle-high pad holds the active-high input"
        );
        // Half powered, then powered with reset low: nothing yet.
        r.output(10, 0, 12, true);
        r.output(20, 1, 14, true);
        assert!(r.pins.lock().unwrap().pending_inputs().is_empty());
        // A reset pulse: held, then released at 40.
        r.output(30, 12, 6, true);
        assert!(r.pins.lock().unwrap().pending_inputs().is_empty());
        r.output(40, 12, 6, false);
        assert_eq!(r.gpio.next_deadline(40), Some(40 + BOOT));
        assert!(r.pad(40 + BOOT - 1));
        let early = r.frame(40 + BOOT - 5, [0; 4]).unwrap_err();
        assert!(early.contains("before the controller is ready"), "{early}");
        assert!(!r.pad(40 + BOOT));
        assert_eq!(r.host.irqs, [(155, true), (171, true), (155, false)]);
        // The first complete frame drives it high at its last word.
        assert_eq!(r.frame(2000, [0, 0, 5, 0x14]).unwrap(), [0; 4]);
        assert_eq!(r.gpio.next_deadline(2004), Some(2004));
        r.settle(2004);
        assert!(r.pad(2004));
        assert_eq!(&r.host.irqs[3..], [(171, false), (155, true)]);
        // Later frames leave it high.
        r.frame(3000, [0x08, 0x10, 0x80, 0x22]).unwrap();
        assert!(r.pins.lock().unwrap().pending_inputs().is_empty());
        // Removing power forgets the link: the pad is idle (high) already.
        r.output(4000, 1, 14, false);
        assert!(r.pins.lock().unwrap().pending_inputs().is_empty());
        assert!(r.frame(4100, [0; 4]).is_err());
        // Powered again, a new pulse boots a new link from the start.
        r.output(5000, 1, 14, true);
        r.output(5010, 12, 6, true);
        r.output(5020, 12, 6, false);
        r.settle(5020 + BOOT);
        assert!(!r.pad(5020 + BOOT));
        assert_eq!(
            r.frame(7000, [0, 0, 0, 0]).unwrap(),
            [0; 4],
            "link start replies 0"
        );
        // Reset while the pad is low returns it to idle at once.
        r.output(8000, 12, 6, true);
        assert!(r.pad(8000));
    }
    #[test]
    fn the_worked_example_after_link_open() {
        let poll_0 = seal(0x0800_8000).to_be_bytes();
        let mut r = rig();
        r.open();
        let frames: [([u8; 4], [u8; 4]); 6] = [
            // The first command: nothing was commanded before it.
            ([0x00, 0x00, 0x05, 0x14], [0, 0, 0, 0]),
            // The poll acknowledges id 0x14 with no reply delivered yet.
            ([0x08, 0x10, 0x80, 0x22], [0x08, 0x00, 0x85, 0x26]),
            // The dummy command collects the reply to 0x14.
            ([0, 0, 0, 0], [0x12, 0x34, 0x05, 0x1c]),
            // A poll for id 0: the reply delivered first has index 0.
            ([0x09, 0x10, 0x80, 0x2a], poll_0),
            // Resync, then the link carries on unchanged.
            ([0xa5, 0x5a, 0x3c, 0xc3], [0xc3, 0x3c, 0xa5, 0x5a]),
            ([0x09, 0x10, 0x80, 0x2a], poll_0),
        ];
        for (index, (camera, peer)) in frames.into_iter().enumerate() {
            assert_eq!(
                r.frame(2000 + index as u64 * 10, camera).unwrap(),
                peer,
                "frame {index}"
            );
        }
        // An id without declared data replies 0 data (the periodic status
        // traffic): status 0x29 then a dummy collects 0x29 << 6 | checksum.
        let status = seal(0x29 << 6).to_be_bytes();
        assert_eq!(r.frame(3000, status).unwrap(), [0; 4], "after the dummy");
        assert_eq!(
            r.frame(3010, [0; 4]).unwrap(),
            seal(0x29 << 6).to_be_bytes()
        );
    }
    #[test]
    fn the_command_log_counts_ids_data_and_changes() {
        let command =
            |id: u16, data: u16| seal(u32::from(data) << 16 | u32::from(id) << 6).to_be_bytes();
        let mut r = rig();
        r.open();
        // A mode command twice with data 1, a poll and a dummy between, then
        // data 2, and the periodic status 0x29 with data 0.
        for (tick, frame) in [
            (2000, command(0x51, 1)),
            (2010, seal(0x0810_8000 | 0x51 << 6).to_be_bytes()),
            (2020, [0; 4]),
            (2030, command(0x51, 1)),
            (2040, command(0x29, 0)),
            (2050, command(0x51, 2)),
        ] {
            r.frame(tick, frame).unwrap();
        }
        let saved = r.link.save();
        assert_eq!(
            saved["commands"],
            serde_json::json!({
                "41": {"count": 1, "data": 0, "tick": 2044, "values": {"0": 1}, "other": 0,
                       "changes": [{"data": 0, "tick": 2044}]},
                "81": {"count": 3, "data": 2, "tick": 2054, "values": {"1": 2, "2": 1}, "other": 0,
                       "changes": [{"data": 1, "tick": 2004}, {"data": 2, "tick": 2054}]},
            }),
            "polls and the dummy command are not logged"
        );
        // The log survives a power cycle and a checkpoint.
        r.output(3000, 1, 14, false);
        let checkpoint = r.link.checkpoint().unwrap();
        let mut other = rig();
        other.link.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(other.link.save()["commands"], saved["commands"]);
        // Values past the first LOGGED_VALUES count as other; changes keep the latest.
        r.output(3010, 1, 14, true);
        r.output(3020, 12, 6, true);
        r.output(3030, 12, 6, false);
        r.settle(3030 + BOOT);
        for value in 0..(LOGGED_VALUES as u16 + 40) {
            r.frame(5000 + u64::from(value) * 10, command(0x52, value))
                .unwrap();
        }
        let saved = r.link.save();
        let log = &saved["commands"]["82"];
        assert_eq!(log["other"], 40);
        assert_eq!(log["changes"].as_array().unwrap().len(), LOGGED_CHANGES);
        assert_eq!(
            log["changes"][LOGGED_CHANGES - 1]["data"],
            LOGGED_VALUES + 39
        );
        assert_eq!(
            saved["commands"]["81"]["count"], 3,
            "other ids keep their own changes"
        );
        // A checkpoint whose counts disagree is refused.
        let mut state: State = checkpoint.decode(KIND).unwrap();
        state.commands.get_mut(&0x51).unwrap().count += 1;
        assert!(r.link.validate(&state).is_err());
    }
    #[test]
    fn frames_outside_the_protocol_are_refused() {
        let cases: [(&[u8], &str); 4] = [
            (&[0, 0, 5, 0x15], "wrong checksum"),
            (&[0, 0, 5, 0x16], "wrong checksum"),
            (&[0x08, 0x10, 0x00, 0x12], "contradicts its first byte"),
            (&[0xa5, 0x5a, 0x3c, 0xc2], "contradicts its first byte"),
        ];
        for (bytes, text) in cases {
            let mut r = rig();
            r.open();
            let error = r.frame(2000, bytes.try_into().unwrap()).unwrap_err();
            assert!(error.contains(text), "{bytes:02x?}: {error}");
        }
        let mut r = rig();
        r.open();
        assert!(
            r.link
                .exchange(16, 0, 2000)
                .unwrap_err()
                .contains("eight-bit")
        );
        // Not selected, the data input idles; a select edge drops a partial frame.
        r.link.exchange(8, 0x08, 2001).unwrap();
        r.output(2002, 12, 3, true);
        assert_eq!(r.link.exchange(8, 0x55, 2003), Ok(0));
        r.output(2004, 12, 3, false);
        assert_eq!(r.frame(2010, [0, 0, 5, 0x14]).unwrap(), [0; 4]);
    }
    #[test]
    fn a_session_survives_a_checkpoint_mid_frame() {
        let mut r = rig();
        r.open();
        r.frame(2000, [0, 0, 5, 0x14]).unwrap();
        r.link.exchange(8, 0x08, 2100).unwrap();
        r.link.exchange(8, 0x10, 2101).unwrap();
        let link = r.link.checkpoint().unwrap();
        let bank = r.gpio.checkpoint().unwrap();
        let saved = r.link.save();
        let mut resumed = rig();
        resumed.gpio.restore_checkpoint(&bank).unwrap();
        resumed.link.restore_checkpoint(&link).unwrap();
        assert_eq!(resumed.link.save(), saved);
        let mut json = rig();
        json.link.restore(&saved).unwrap();
        for board in [&mut r, &mut resumed] {
            assert_eq!(board.link.exchange(8, 0x80, 2102), Ok(0x85));
            assert_eq!(board.link.exchange(8, 0x22, 2103), Ok(0x26));
        }
        assert_eq!(resumed.link.save(), r.link.save());
        // The restored link still follows the outputs it is wired to.
        resumed.output(3000, 0, 12, false);
        assert!(resumed.frame(3100, [0; 4]).is_err());
        // Other wiring or an impossible state is refused.
        let mut other = config();
        other.boot_ticks += 1;
        let pins = Pins::new([0; 16]);
        let mut different = StabilizerLink::new(pins, other).unwrap();
        assert!(different.restore_checkpoint(&link).is_err());
        let mut bad = saved.clone();
        bad["phase"] = serde_json::json!(4);
        assert!(json.link.restore(&bad).is_err());
    }
    #[test]
    fn invalid_wiring_is_refused() {
        let pins = Pins::new([0; 16]);
        let mut shared = config();
        shared.ready = shared.reset;
        let mut unpowered = config();
        unpowered.power.clear();
        let mut instant = config();
        instant.boot_ticks = 0;
        let mut wide = config();
        wide.replies.insert(512, 1);
        let mut far = config();
        far.select.port = 16;
        for bad in [shared, unpowered, instant, wide, far] {
            assert!(StabilizerLink::new(pins.clone(), bad).is_err());
        }
    }

    fn loader_config() -> Config {
        Config {
            loader: Some(Loader {
                block_bytes: 16,
                read_command: 0xc0,
                write_commands: [0x18, 0xc8, 0xc9],
                busy_ticks: 50,
                read_regions: [(4, 0x1000)].into(),
                erased: 0xff,
                boot_ticks: 500,
            }),
            ..config()
        }
    }
    fn loader_rig() -> Rig {
        let mut r = rig();
        r.link = StabilizerLink::new(r.pins.clone(), loader_config()).unwrap();
        r
    }
    fn command(id: u16, data: u16) -> [u8; 4] {
        seal(u32::from(data) << 16 | u32::from(id) << 6).to_be_bytes()
    }
    fn poll(id: u16) -> [u8; 4] {
        seal(0x0800_8000 | u32::from(id) << 6).to_be_bytes()
    }
    impl Rig {
        /// One packet, its words shifting from `tick + 1`.
        fn packet(&mut self, tick: u64, bytes: &[u8]) -> Result<Vec<u8>, String> {
            bytes
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    self.link
                        .exchange(8, u16::from(*b), tick + 1 + i as u64)
                        .map(|w| w as u8)
                })
                .collect()
        }
        /// A command, the poll, the dummy and the poll naming it (as the
        /// X-S10 camera sends a session command).
        fn session(&mut self, tick: u64, id: u16, data: u16) {
            self.frame(tick, command(id, data)).unwrap();
            self.frame(tick + 10, poll(0)).unwrap();
            self.frame(tick + 20, [0; 4]).unwrap();
            self.frame(tick + 30, poll(id)).unwrap();
        }
    }
    fn read_request(block: u16) -> Vec<u8> {
        let mut bytes = block.to_be_bytes().to_vec();
        bytes.resize(2 + 16, 0);
        bytes.push(0x5a);
        bytes
    }
    fn write_block(block: u16, fill: u8) -> Vec<u8> {
        let mut bytes = block.to_be_bytes().to_vec();
        bytes.resize(2 + 16, fill);
        bytes.push(bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b)));
        bytes
    }
    fn sum(bytes: &[u8]) -> u8 {
        bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b))
    }

    #[test]
    fn without_a_loader_declaration_session_commands_are_plain_commands() {
        let mut r = rig();
        r.open();
        r.session(2000, 0xc0, 4);
        // The next word is a frame again: a packet-looking word is refused.
        let error = r.frame(3000, [0, 1, 0, 0]).unwrap_err();
        assert!(error.contains("wrong checksum"), "{error}");
        assert!(r.link.save()["loader"]["session"].is_null());
    }
    #[test]
    fn a_read_session_returns_each_block_one_packet_late() {
        let mut r = loader_rig();
        r.open();
        r.session(2000, 0xc0, 4);
        // Erased region: block 0 first, with its number and sum.
        let mut expected = vec![0, 0];
        expected.extend([0xff; 16]);
        expected.push(sum(&expected));
        assert_eq!(r.packet(3000, &read_request(1)).unwrap(), expected);
        for (tick, request, returned) in [(3100, 0xffff, 1), (3200, 0xff00, 0xffff)] {
            let reply = r.packet(tick, &read_request(request)).unwrap();
            assert_eq!(u16::from_be_bytes([reply[0], reply[1]]), returned);
            assert_eq!(reply[18], sum(&reply[..18]));
        }
        // The 0xff00 request ended the session: frames again (the dummy of
        // the session collected the last reply, so this one returns 0).
        assert_eq!(r.frame(3300, [0; 4]).unwrap(), [0; 4]);
        // A packet that is not a request is refused.
        r.session(4000, 0xc0, 4);
        let mut bad = read_request(1);
        bad[5] = 1;
        assert!(r.packet(5000, &bad).unwrap_err().contains("zeros and 0x5a"));
    }
    #[test]
    fn a_write_session_programs_blocks_and_a_read_returns_them() {
        let mut r = loader_rig();
        r.open();
        // Three blocks of 16 bytes with sums, at the address read selector 4 reads.
        let word = 3 | 4 << 11 | 1 << 15;
        r.frame(2000, command(0x18, word)).unwrap();
        r.frame(2010, command(0xc8, 0)).unwrap();
        // The last write command leaves the controller busy for 50 ticks.
        r.frame(2020, command(0xc9, 0x1000)).unwrap();
        assert!(!r.pad(2024));
        assert!(r.pad(2074));
        r.frame(2100, poll(0xc9)).unwrap();
        for (tick, block, fill, wanted) in [
            (3000, 0, 0x10, 1),
            (3100, 1, 0x11, 2),
            (3200, 2, 0x12, 0xffff),
            (3300, 0xffff, 0x20, 0xff00),
        ] {
            let reply = r.packet(tick, &write_block(block, fill)).unwrap();
            assert_eq!(u16::from_be_bytes([reply[0], reply[1]]), wanted, "{block}");
            assert_eq!(reply[18], 0x5a);
            let end = tick + 19;
            // Busy after every packet but the one answered 0xff00.
            assert_eq!(!r.pad(end), wanted != 0xff00, "{block}");
            assert!(r.pad(end + 50));
        }
        // Frames again; a later read session returns what was written, 0xffff as block 0.
        r.session(4000, 0xc0, 4);
        let mut blocks = vec![];
        for (tick, request) in [(5000, 1), (5100, 2), (5200, 0xffff), (5300, 0xff00)] {
            let reply = r.packet(tick, &read_request(request)).unwrap();
            blocks.push((u16::from_be_bytes([reply[0], reply[1]]), reply[2]));
        }
        assert_eq!(blocks, [(0, 0x20), (1, 0x11), (2, 0x12), (0xffff, 0x20)]);
    }
    #[test]
    fn write_sessions_outside_the_protocol_are_refused() {
        let word = 2 | 4 << 11 | 1 << 15;
        // Out of order commands.
        let mut r = loader_rig();
        r.open();
        assert!(
            r.frame(2000, command(0xc8, 0))
                .unwrap_err()
                .contains("out of order")
        );
        // Another block size.
        let mut r = loader_rig();
        r.open();
        r.frame(2000, command(0x18, 2 | 5 << 11)).unwrap();
        r.frame(2010, command(0xc8, 0)).unwrap();
        assert!(
            r.frame(2020, command(0xc9, 0))
                .unwrap_err()
                .contains("block size")
        );
        // A block that is not due, then a wrong sum.
        for (packet, text) in [
            (write_block(1, 0), "is due"),
            (
                {
                    let mut p = write_block(0, 0);
                    p[18] ^= 1;
                    p
                },
                "wrong sum",
            ),
        ] {
            let mut r = loader_rig();
            r.open();
            r.frame(2000, command(0x18, word)).unwrap();
            r.frame(2010, command(0xc8, 0)).unwrap();
            r.frame(2020, command(0xc9, 0)).unwrap();
            r.frame(2100, poll(0xc9)).unwrap();
            assert!(
                r.packet(3000, &packet).unwrap_err().contains(text),
                "{text}"
            );
        }
    }
    #[test]
    fn a_loader_session_survives_a_checkpoint_mid_packet() {
        let mut r = loader_rig();
        r.open();
        r.session(2000, 0xc0, 4);
        let request = read_request(1);
        r.packet(3000, &request[..7]).unwrap();
        let saved = r.link.save();
        let bank = r.gpio.checkpoint().unwrap();
        let mut resumed = loader_rig();
        resumed.gpio.restore_checkpoint(&bank).unwrap();
        resumed.link.restore(&saved).unwrap();
        let rest: Vec<_> = [&mut r, &mut resumed]
            .into_iter()
            .map(|board| board.packet(3010, &request[7..]).unwrap())
            .collect();
        assert_eq!(rest[0], rest[1]);
        // A link without the declaration refuses loader state.
        let mut plain = rig();
        assert!(plain.link.restore(&saved).is_err());
    }
    #[test]
    fn invalid_loader_declarations_are_refused() {
        let pins = Pins::new([0; 16]);
        let mut cases = vec![];
        for edit in [
            |l: &mut Loader| l.block_bytes = 24,
            |l: &mut Loader| l.read_command = 0x18,
            |l: &mut Loader| l.busy_ticks = 0,
            |l: &mut Loader| {
                l.read_regions.insert(16, 0);
            },
        ] {
            let mut config = loader_config();
            edit(config.loader.as_mut().unwrap());
            cases.push(config);
        }
        for bad in cases {
            assert!(StabilizerLink::new(pins.clone(), bad).is_err());
        }
    }

    #[test]
    fn power_with_the_reset_output_high_starts_the_declared_loader() {
        // Without a loader declaration the controller stays held.
        let mut plain = rig();
        plain.output(10, 12, 6, true);
        plain.output(20, 0, 12, true);
        plain.output(30, 1, 14, true);
        plain.settle(5000);
        assert!(plain.pins.lock().unwrap().pending_inputs().is_empty());
        plain.output(5000, 12, 3, false);
        assert!(plain.frame(5010, [0; 4]).is_err());
        // With one, the loader starts 500 ticks after power and runs with the
        // reset output high; its first frame raises the pad.
        let mut r = loader_rig();
        r.output(5, 12, 3, true);
        r.output(10, 12, 6, true);
        r.output(20, 0, 12, true);
        r.output(30, 1, 14, true);
        r.settle(529);
        assert!(r.pad(529));
        r.settle(530);
        assert!(!r.pad(530));
        r.output(600, 12, 3, false);
        assert_eq!(r.frame(700, command(0xa0, 0x80)).unwrap(), [0; 4]);
        r.settle(704);
        assert!(r.pad(704));
        // Rewriting a power output high changes nothing.
        r.output(800, 1, 14, true);
        assert_eq!(r.frame(900, [0; 4]).unwrap(), seal(0xa0 << 6).to_be_bytes());
        // The application start: the reset output falls 100 ticks after power,
        // before the loader would start; the controller boots from the fall.
        let mut r = loader_rig();
        r.output(10, 12, 6, true);
        r.output(20, 0, 12, true);
        r.output(30, 1, 14, true);
        r.output(130, 12, 6, false);
        assert_eq!(r.gpio.next_deadline(130), Some(130 + BOOT));
        r.settle(531);
        assert!(r.pad(531), "the loader start was withdrawn");
        r.settle(130 + BOOT);
        assert!(!r.pad(130 + BOOT));
        // A rise of the reset output while powered stops it.
        r.output(2000, 12, 6, true);
        assert!(r.pad(2000));
        r.output(2001, 12, 3, false);
        assert!(r.frame(2010, [0; 4]).is_err());
    }
}
