//! Arm PrimeCell PL011 UART (r1p5), optionally connected to a virtual peer.
//!
//! The X-T3 5.11 has three ports at `0xfff39000 + 0x1000·n` (n = 0..2). Its
//! serial driver opens a port by writing `+0x30` CR = 0, the integer and
//! fractional baud rate divisors `+0x24` / `+0x28`, then read-modify-writing
//! `+0x2c` LCR_H; it clears bits of `+0x38` IMSC and reads `+0x40` MIS. The
//! firmware update program opens port 0.
//!
//! Model: the transmitter drains at once (FR: transmit FIFO empty, never busy)
//! and each byte written to DR raises the transmit interrupt (RIS bit 5) until
//! ICR clears it. Transmitted bytes are kept (bounded) for inspection. The
//! receiver stays empty when no peer is attached. An opt-in Bluetooth HCI
//! controller or virtual RL78
//! peer supplies ordered response bytes, a FIFO-threshold receive interrupt,
//! and a virtual immediate receive timeout for a nonempty partial FIFO. Its
//! outbound bytes are buffered without baud timing. MIS = RIS & IMSC drives
//! the optional combined line or five independent level outputs.
use fujimod_emulator_devices::{Cx, Device};
pub use fujimod_emulator_parts_bluetooth::{
    Advertisement, AdvertisingPacket, Central, Config as BluetoothConfig, ConnectionParameters,
    Model as BluetoothModel, packet,
};
use fujimod_emulator_parts_bluetooth::{Controller as Bluetooth, LinkEvent};
pub use fujimod_emulator_parts_io::rl78_programmer::Config as Rl78Config;
use fujimod_emulator_parts_io::rl78_programmer::MAX_RESPONSE_BYTES;
use fujimod_emulator_parts_io::rl78_programmer::Peer as Rl78;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;

/// Register window size in bytes.
pub const WINDOW: u64 = 0x1000;
const DR: u64 = 0x000;
const RSR: u64 = 0x004;
const FR: u64 = 0x018;
const ILPR: u64 = 0x020;
const IBRD: u64 = 0x024;
const FBRD: u64 = 0x028;
const LCR_H: u64 = 0x02c;
const CR: u64 = 0x030;
const IFLS: u64 = 0x034;
const IMSC: u64 = 0x038;
const RIS: u64 = 0x03c;
const MIS: u64 = 0x040;
const ICR: u64 = 0x044;
const DMACR: u64 = 0x048;
const IDS: std::ops::RangeInclusive<u64> = 0xfe0..=0xffc;
/// FR: transmit FIFO empty, receive FIFO empty.
const TX_EMPTY: u32 = 1 << 7;
const RX_EMPTY: u32 = 1 << 4;
const RX_FULL: u32 = 1 << 6;
/// RIS/IMSC/MIS/ICR: transmit interrupt.
pub const TX_INTERRUPT: u32 = 1 << 5;
pub const RX_INTERRUPT: u32 = 1 << 4;
pub const RX_TIMEOUT_INTERRUPT: u32 = 1 << 6;
/// Interrupt bits 10..0 exist.
const INTERRUPTS: u32 = 0x7ff;
/// Bytes kept from what the port transmitted.
pub const KEPT_BYTES: usize = 4096;
const RX_CAPACITY: usize = 4096;
/// PeriphID0..3 and PCellID0..3 of an r1p5 PL011.
const ID_WORDS: [u32; 8] = [0x11, 0x10, 0x34, 0x00, 0x0d, 0xf0, 0x05, 0xb1];

fn serialize_queue<S: serde::Serializer>(
    queue: &VecDeque<u8>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let (first, second) = queue.as_slices();
    if second.is_empty() {
        serializer.serialize_bytes(first)
    } else {
        serializer.serialize_bytes(&[first, second].concat())
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
struct State {
    ilpr: u32,
    ibrd: u32,
    fbrd: u32,
    lcr_h: u32,
    cr: u32,
    ifls: u32,
    imsc: u32,
    ris: u32,
    dmacr: u32,
    /// The first bytes transmitted, at most `KEPT_BYTES`.
    sent: Vec<u8>,
    /// Every byte transmitted.
    sent_count: u64,
    #[serde(
        default,
        skip_serializing_if = "VecDeque::is_empty",
        serialize_with = "serialize_queue",
        deserialize_with = "fujimod_emulator_devices::checkpoint::bytes::deserialize"
    )]
    rx: VecDeque<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rl78: Option<Rl78>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bluetooth: Option<Bluetooth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scan_start: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    advertising_start: Option<u64>,
    /// Retain the advertising clock origin after accepting CONNECT_IND.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link_origin: Option<u64>,
}

impl State {
    /// The reset values: CR has TXE and RXE set, IFLS selects half-full.
    fn reset() -> Self {
        Self {
            cr: 0x300,
            ifls: 0x12,
            ..Self::default()
        }
    }
}

/// Individual PrimeCell outputs in place of the combined UART interrupt.
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SplitIrqs {
    pub modem: u32,
    pub rx: u32,
    pub tx: u32,
    pub timeout: u32,
    pub error: u32,
}

impl SplitIrqs {
    fn outputs(self) -> [(u32, u32); 5] {
        [
            (self.modem, 0xf),
            (self.rx, RX_INTERRUPT),
            (self.tx, TX_INTERRUPT),
            (self.timeout, RX_TIMEOUT_INTERRUPT),
            (self.error, 0x780),
        ]
    }
}

enum Interrupts {
    Combined(u32),
    Split(SplitIrqs),
}

/// A complete dewhitened ADV_IND and the request opportunity in board ticks.
pub struct RadioAdvertisement {
    pub bytes: Vec<u8>,
    pub channel: u8,
    pub request_tick: u64,
}

/// First preamble tick and complete dewhitened LE 1M packet on the request channel.
#[derive(Debug, PartialEq, Eq)]
pub struct RadioDataReply {
    pub start_tick: u64,
    pub bytes: Vec<u8>,
}

pub struct Pl011 {
    base: u64,
    irq: Option<Interrupts>,
    state: State,
}

fn radio_tick(start: u64, us: u64, rate: u64) -> Result<u64, String> {
    if rate == 0 {
        return Err("zero Bluetooth board clock rate".into());
    }
    let offset = (u128::from(us) * u128::from(rate)).div_ceil(1_000_000);
    u64::try_from(offset)
        .ok()
        .and_then(|delta| start.checked_add(delta))
        .ok_or_else(|| "Bluetooth radio deadline overflow".into())
}

fn radio_micros(start: u64, now: u64, rate: u64) -> Result<u64, String> {
    let elapsed = now
        .checked_sub(start)
        .ok_or("radio input precedes enable")?;
    let micros = (u128::from(elapsed) * 1_000_000)
        .checked_div(u128::from(rate))
        .ok_or("zero Bluetooth board clock rate")?;
    u64::try_from(micros).map_err(|_| "Bluetooth radio time overflow".into())
}

impl Pl011 {
    /// A port at the page-aligned `base`, raising `irq` (a shared peripheral
    /// line, 32..511) when declared.
    pub fn new(base: u64, irq: Option<u32>) -> Result<Self, String> {
        Self::with_rl78(base, irq, None)
    }
    /// Attach a virtual RL78 programming peer only when declared.
    pub fn with_rl78(
        base: u64,
        irq: Option<u32>,
        config: Option<Rl78Config>,
    ) -> Result<Self, String> {
        if base & 0xfff != 0
            || base.checked_add(WINDOW).is_none()
            || irq.is_some_and(|line| !(32..512).contains(&line))
        {
            return Err("Invalid PL011 UART".into());
        }
        let state = State {
            rl78: config.map(Rl78::new).transpose()?,
            ..State::reset()
        };
        Ok(Self {
            base,
            irq: irq.map(Interrupts::Combined),
            state,
        })
    }

    /// Wire the five level outputs before the first access.
    pub fn with_split_irqs(mut self, lines: SplitIrqs) -> Result<Self, String> {
        let outputs = lines.outputs();
        if self.irq.is_some()
            || outputs.iter().enumerate().any(|(i, (line, _))| {
                !(32..512).contains(line) || outputs[..i].iter().any(|(other, _)| other == line)
            })
        {
            return Err("invalid or conflicting PL011 interrupt wiring".into());
        }
        self.irq = Some(Interrupts::Split(lines));
        Ok(self)
    }
    /// Attach an explicitly configured Bluetooth HCI peer instead of RL78.
    pub fn with_bluetooth(
        base: u64,
        irq: Option<u32>,
        config: BluetoothConfig,
    ) -> Result<Self, String> {
        let mut port = Self::new(base, irq)?;
        port.attach_bluetooth(config)?;
        Ok(port)
    }
    /// Attach an explicit peer before any UART configuration or traffic.
    /// Refusal leaves the port unchanged, including partial packets and IRQ state.
    pub fn attach_bluetooth(&mut self, config: BluetoothConfig) -> Result<(), String> {
        if self.state != State::reset() {
            return Err("Bluetooth attachment requires a pristine PL011 without a peer".into());
        }
        let peer = Bluetooth::new(config)?;
        self.state.bluetooth = Some(peer);
        Ok(())
    }
    pub fn bluetooth_advertisement(&self) -> Option<Advertisement> {
        self.state.bluetooth.as_ref()?.advertisement()
    }
    /// Absolute board tick for the next enabled primary channel. Reading
    /// the schedule does not consume an advertisement or close a reply slot.
    pub fn bluetooth_advertising_tick(&self, rate: u64) -> Result<Option<u64>, String> {
        let Some(peer) = &self.state.bluetooth else {
            return Ok(None);
        };
        peer.peek_next_advertisement_time()?
            .map(|us| self.advertising_tick(rate, us))
            .transpose()
    }

    fn advertising_tick(&self, rate: u64, us: u64) -> Result<u64, String> {
        let start = self
            .state
            .advertising_start
            .ok_or("advertising is disabled")?;
        radio_tick(start, us, rate)
    }

    /// Take one due ADV_IND and return its request deadline in board ticks.
    /// A late listener can miss the reply opportunity even if it reads the packet.
    pub fn bluetooth_transmit(
        &mut self,
        cx: &mut Cx<'_>,
        rate: u64,
    ) -> Result<Option<(AdvertisingPacket, u64)>, String> {
        if self
            .bluetooth_advertising_tick(rate)?
            .is_none_or(|tick| tick > cx.now())
        {
            return Ok(None);
        }
        let mut peer = self
            .state
            .bluetooth
            .clone()
            .ok_or("missing Bluetooth peer")?;
        let packet = peer.next_advertisement()?.ok_or("missing advertisement")?;
        let deadline = self.advertising_tick(rate, packet.request_us)?;
        self.state.bluetooth = Some(peer);
        Ok(Some((packet, deadline)))
    }

    /// Transmit the next due ADV_IND with its LE 1M preamble, address and CRC.
    pub fn bluetooth_transmit_packet(
        &mut self,
        cx: &mut Cx<'_>,
        rate: u64,
    ) -> Result<Option<RadioAdvertisement>, String> {
        let Some((tx, request_tick)) = self.bluetooth_transmit(cx, rate)? else {
            return Ok(None);
        };
        Ok(Some(RadioAdvertisement {
            bytes: packet::advertising(&tx.pdu)?,
            channel: tx.channel,
            request_tick,
        }))
    }

    /// Receive a complete dewhitened SCAN_REQ and return a framed SCAN_RSP.
    pub fn bluetooth_scan_request_packet_at(
        &mut self,
        cx: &mut Cx<'_>,
        rate: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<Option<Vec<u8>>, String> {
        let Some(start) = self.state.advertising_start else {
            return Ok(None);
        };
        let us = radio_micros(start, cx.now(), rate)?;
        self.state
            .bluetooth
            .as_mut()
            .ok_or("missing Bluetooth peer")?
            .scan_request_packet_at(us, channel, bytes)
    }

    /// Receive a dewhitened LE 1M CONNECT_IND, including access address and CRC.
    pub fn bluetooth_connect_packet_at(
        &mut self,
        cx: &mut Cx<'_>,
        rate: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<bool, String> {
        let Some(start) = self.state.advertising_start else {
            return Ok(false);
        };
        let us = radio_micros(start, cx.now(), rate)?;
        self.bluetooth_exchange(cx, |peer| {
            let response = peer.connect_packet_at(us, channel, bytes)?;
            Ok((response, peer.connection_parameters().is_some()))
        })
    }

    /// Set the receiver's measured drift and maximum error in parts per million
    /// after CONNECT_IND, before polling or receiving data. Positive drift runs fast.
    pub fn bluetooth_set_link_clock_ppm(
        &mut self,
        drift_ppm: i16,
        accuracy_ppm: u16,
    ) -> Result<(), String> {
        self.state
            .bluetooth
            .as_mut()
            .ok_or("missing Bluetooth peer")?
            .set_link_clock_ppm(drift_ppm, accuracy_ppm)
    }

    /// Absolute board tick at which the timed link will expire in silence.
    pub fn bluetooth_link_deadline(&self, rate: u64) -> Result<Option<u64>, String> {
        let Some(start) = self.state.link_origin else {
            return Ok(None);
        };
        let us = self
            .state
            .bluetooth
            .as_ref()
            .and_then(Bluetooth::link_deadline_us)
            .ok_or("missing LE link deadline")?;
        radio_tick(start, us, rate).map(Some)
    }

    /// Advance a silent link without synthesizing any peer traffic.
    pub fn bluetooth_poll_link(&mut self, cx: &mut Cx<'_>, rate: u64) -> Result<(), String> {
        let Some(start) = self.state.link_origin else {
            return Ok(());
        };
        let us = radio_micros(start, cx.now(), rate)?;
        self.bluetooth_exchange(cx, |peer| {
            Ok((peer.link_event_at(us, LinkEvent::Poll)?, ()))
        })
    }

    /// Return true only when a newly received data packet refreshes supervision.
    /// The host-facing ACL transport remains separate.
    pub fn bluetooth_data_packet_at(
        &mut self,
        cx: &mut Cx<'_>,
        rate: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<bool, String> {
        let Some(start) = self.state.link_origin else {
            return Ok(false);
        };
        let us = radio_micros(start, cx.now(), rate)?;
        self.bluetooth_exchange(cx, |peer| {
            let before = peer.last_valid_packet_us();
            let response = peer.data_packet_at(us, channel, bytes)?;
            let received = before != Some(us) && peer.last_valid_packet_us() == Some(us);
            Ok((response, received))
        })
    }

    /// Run one unencrypted LE packet exchange on the UART board clock.
    /// Supply the first preamble bit at the current tick. Deliver a returned
    /// packet to the peer at its scheduled tick. Use this from the first
    /// connection event instead of a separate ACL and supervision path.
    pub fn bluetooth_exchange_data_at(
        &mut self,
        cx: &mut Cx<'_>,
        rate: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<Option<RadioDataReply>, String> {
        let Some(start) = self.state.link_origin else {
            return Ok(None);
        };
        let us = radio_micros(start, cx.now(), rate)?;
        self.bluetooth_exchange(cx, |peer| {
            let exchange = peer.exchange_data_packet_at(us, channel, bytes)?;
            let reply = match exchange.reply {
                Some(reply) => Some(RadioDataReply {
                    start_tick: radio_tick(start, reply.start_us, rate)?,
                    bytes: reply.bytes,
                }),
                None => None,
            };
            Ok((exchange.h4, reply))
        })
    }

    /// Negotiated LLData for the current raw legacy connection.
    pub fn bluetooth_connection_parameters(&self) -> Option<&ConnectionParameters> {
        self.state.bluetooth.as_ref()?.connection_parameters()
    }

    /// Receive a legacy advertisement or scan response at the current board
    /// tick. Use the session clock rate. Return any SCAN_REQ for the peer.
    pub fn bluetooth_scan_pdu(
        &mut self,
        cx: &mut Cx<'_>,
        ticks_per_second: u64,
        channel: u8,
        pdu: &[u8],
        rssi: i8,
    ) -> Result<Option<Vec<u8>>, String> {
        let now = cx.now();
        let micros = radio_micros(self.state.scan_start.unwrap_or(now), now, ticks_per_second)?;
        self.bluetooth_exchange(cx, |next| next.scan_pdu_at(micros, channel, pdu, rssi))
    }
    pub fn bluetooth_input(&mut self, cx: &mut Cx<'_>, input: Central) -> Result<(), String> {
        self.bluetooth_exchange(cx, |next| Ok((next.central(input)?, ())))
    }
    /// Commit the peer transition and UART response together, including IRQ state.
    fn bluetooth_exchange<T>(
        &mut self,
        cx: &mut Cx<'_>,
        exchange: impl FnOnce(&mut Bluetooth) -> Result<(Vec<u8>, T), String>,
    ) -> Result<T, String> {
        let mut next = self
            .state
            .bluetooth
            .as_ref()
            .ok_or("PL011 has no Bluetooth peer")?
            .clone();
        let (response, output) = exchange(&mut next)?;
        if response.len() > RX_CAPACITY - self.state.rx.len() {
            return Err("PL011 Bluetooth receive queue overflow".into());
        }
        if next.link_deadline_us().is_some() {
            self.state.link_origin = self.state.link_origin.or(self.state.advertising_start);
        } else {
            self.state.link_origin = None;
        }
        if !next.advertising() {
            self.state.advertising_start = None;
        }
        self.state.bluetooth = Some(next);
        self.state.rx.extend(response);
        self.update_rx();
        self.update(cx);
        Ok(output)
    }
    pub fn take_bluetooth_acl(&mut self) -> Option<Vec<u8>> {
        self.state.bluetooth.as_mut()?.take_acl()
    }
    pub fn base(&self) -> u64 {
        self.base
    }
    /// The first bytes the port transmitted (at most `KEPT_BYTES`).
    pub fn sent(&self) -> &[u8] {
        &self.state.sent
    }
    /// How many bytes the port transmitted.
    pub fn sent_count(&self) -> u64 {
        self.state.sent_count
    }
    fn offset(&self, address: u64, size: u8) -> Option<u64> {
        let offset = address.checked_sub(self.base)?;
        // All implemented fields fit in the low halfword. The PrimeCell
        // ID words are read separately with 32-bit accesses.
        let width = size == 4 || (size == 2 && offset <= DMACR) || (size == 1 && offset == DR);
        (width && offset & 3 == 0 && offset < WINDOW).then_some(offset)
    }
    fn update(&self, cx: &mut Cx<'_>) {
        let masked = self.state.ris & self.state.imsc;
        match self.irq {
            Some(Interrupts::Combined(line)) => cx.set_irq(line, masked != 0),
            Some(Interrupts::Split(lines)) => {
                for (line, mask) in lines.outputs() {
                    cx.set_irq(line, masked & mask != 0);
                }
            }
            None => {}
        }
    }
    fn rx_bits(s: &State) -> u32 {
        if s.rx.is_empty() {
            return 0;
        }
        let threshold = if s.lcr_h & 0x10 == 0 {
            1
        } else {
            [2, 4, 8, 12, 14]
                .get(((s.ifls >> 3) & 7) as usize)
                .copied()
                .unwrap_or(8)
        };
        if s.rx.len() >= threshold {
            RX_INTERRUPT
        } else {
            RX_TIMEOUT_INTERRUPT
        }
    }
    fn update_rx(&mut self) {
        self.state.ris =
            (self.state.ris & !(RX_INTERRUPT | RX_TIMEOUT_INTERRUPT)) | Self::rx_bits(&self.state);
    }
    fn check(&self, state: &State) -> Result<(), String> {
        if state.sent.len() > KEPT_BYTES
            || (state.sent.len() as u64) > state.sent_count
            || state.sent.len() < KEPT_BYTES && state.sent.len() as u64 != state.sent_count
            || state.ilpr > 0xff
            || state.ibrd > 0xffff
            || state.fbrd > 0x3f
            || state.lcr_h > 0xff
            || state.cr > 0xffff
            || state.ifls > 0x3f
            || state.imsc & !INTERRUPTS != 0
            || state.ris & !(TX_INTERRUPT | RX_INTERRUPT | RX_TIMEOUT_INTERRUPT) != 0
            || state.rx.len() > RX_CAPACITY
            || state.ris & (RX_INTERRUPT | RX_TIMEOUT_INTERRUPT) != Self::rx_bits(state)
            || !state.rx.is_empty() && state.rl78.is_none() && state.bluetooth.is_none()
            || state.rl78.is_some() && state.bluetooth.is_some()
            || state.bluetooth.as_ref().is_some_and(Bluetooth::scanning)
                != state.scan_start.is_some()
            || state.bluetooth.as_ref().is_some_and(Bluetooth::advertising)
                != state.advertising_start.is_some()
            || state.bluetooth.as_ref().is_some_and(|peer| !peer.valid())
            || state
                .bluetooth
                .as_ref()
                .and_then(Bluetooth::link_deadline_us)
                .is_some()
                != state.link_origin.is_some()
            || state.bluetooth.as_ref().map(Bluetooth::config)
                != self.state.bluetooth.as_ref().map(Bluetooth::config)
            || state.rl78.as_ref().is_some_and(|peer| !peer.valid())
            || state.rl78.as_ref().map(Rl78::config) != self.state.rl78.as_ref().map(Rl78::config)
            || state.dmacr > 7
        {
            return Err("Invalid PL011 UART checkpoint".into());
        }
        Ok(())
    }
}

impl Device for Pl011 {
    fn name(&self) -> &'static str {
        "pl011"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some(offset) = self.offset(address, size) else {
            cx.unmodeled();
            return 0;
        };
        if offset == DR {
            let byte = self.state.rx.pop_front().unwrap_or(0);
            self.update_rx();
            self.update(cx);
            return u64::from(byte);
        }
        let s = &self.state;
        u64::from(match offset {
            RSR => 0,
            FR => {
                TX_EMPTY
                    | if s.rx.is_empty() { RX_EMPTY } else { 0 }
                    | if s.rx.len() >= 16 { RX_FULL } else { 0 }
            }
            ILPR => s.ilpr,
            IBRD => s.ibrd,
            FBRD => s.fbrd,
            LCR_H => s.lcr_h,
            CR => s.cr,
            IFLS => s.ifls,
            IMSC => s.imsc,
            RIS => s.ris,
            MIS => s.ris & s.imsc,
            DMACR => s.dmacr,
            o if IDS.contains(&o) => ID_WORDS[((o - IDS.start()) / 4) as usize],
            _ => {
                cx.unmodeled();
                0
            }
        })
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(offset) = self.offset(address, size) else {
            return cx.unmodeled();
        };
        let value = value as u32;
        let s = &mut self.state;
        match offset {
            DR => {
                // Near capacity, stage the peer transition so an overflow is
                // refused without consuming the byte or losing its response.
                // The queue models virtual backpressure, not UART wire timing.
                let response = if let Some(peer) = &mut s.bluetooth {
                    let bytes = if s.rx.len() > RX_CAPACITY - Bluetooth::MAX_RESPONSE_BYTES {
                        let mut next = peer.clone();
                        let Ok(response) = next.receive(value as u8) else {
                            return cx.unmodeled();
                        };
                        if response.len() > RX_CAPACITY - s.rx.len() {
                            return cx.unmodeled();
                        }
                        *peer = next;
                        response
                    } else {
                        let Ok(response) = peer.receive(value as u8) else {
                            return cx.unmodeled();
                        };
                        debug_assert!(response.len() <= Bluetooth::MAX_RESPONSE_BYTES);
                        response
                    };
                    // Only committed HCI transitions move the radio clocks.
                    if peer.link_deadline_us().is_none() {
                        s.link_origin = None;
                    }
                    if peer.advertising() {
                        s.advertising_start.get_or_insert_with(|| cx.now());
                    } else {
                        s.advertising_start = None;
                    }
                    if peer.scanning() {
                        s.scan_start.get_or_insert_with(|| cx.now());
                    } else {
                        s.scan_start = None;
                    }
                    bytes
                } else if let Some(peer) = &mut s.rl78 {
                    if s.rx.len() == RX_CAPACITY {
                        return cx.unmodeled();
                    }
                    if s.rx.len() > RX_CAPACITY - MAX_RESPONSE_BYTES {
                        let mut next = peer.clone();
                        let response = next.receive(value as u8);
                        if s.rx.len() + response.len() > RX_CAPACITY {
                            return cx.unmodeled();
                        }
                        *peer = next;
                        response
                    } else {
                        peer.receive(value as u8)
                    }
                } else {
                    Vec::new()
                };
                if s.sent.len() < KEPT_BYTES {
                    s.sent.push(value as u8);
                }
                s.sent_count += 1;
                s.ris |= TX_INTERRUPT;
                s.rx.extend(response);
            }
            // Writing RSR/ECR clears the receive errors, of which there are none.
            RSR => {}
            ILPR => s.ilpr = value & 0xff,
            IBRD => s.ibrd = value & 0xffff,
            FBRD => s.fbrd = value & 0x3f,
            LCR_H => s.lcr_h = value & 0xff,
            CR => s.cr = value & 0xffff,
            IFLS => s.ifls = value & 0x3f,
            IMSC => s.imsc = value & INTERRUPTS,
            ICR => s.ris &= !value,
            DMACR => s.dmacr = value & 7,
            _ => return cx.unmodeled(),
        }
        self.update_rx();
        self.update(cx);
    }
    fn pollable(&self, address: u64, size: u8) -> bool {
        self.offset(address, size)
            .is_some_and(|o| matches!(o, FR | RIS | MIS))
    }
    fn save(&self) -> Value {
        let s = &self.state;
        let mut result = serde_json::json!({
            "ilpr": s.ilpr, "ibrd": s.ibrd, "fbrd": s.fbrd,
            "lcr_h": s.lcr_h, "cr": s.cr, "ifls": s.ifls,
            "imsc": s.imsc, "ris": s.ris, "dmacr": s.dmacr,
            "sent": if s.bluetooth.is_some() { &[][..] } else { s.sent.as_slice() }, "sent_count": s.sent_count,
        });
        if !s.rx.is_empty() {
            result["rx"] = serde_json::json!({"bytes": s.rx.len()});
        }
        if let Some(peer) = &s.rl78 {
            result["rl78"] = peer.diagnostic_state();
        }
        if let Some(peer) = &s.bluetooth {
            result["bluetooth"] = peer.diagnostic_state();
        }
        result
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        if value.get("rl78").is_some()
            || value.get("bluetooth").is_some()
            || value.get("rx").is_some()
        {
            return Err("PL011 binary buffers require a typed checkpoint".into());
        }
        let state: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.check(&state)?;
        self.state = state;
        Ok(())
    }
    fujimod_emulator_devices::checkpoint_state!(state: State, Self::check);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    const PORT: u64 = 0xfff3_9000;

    fn write(u: &mut Pl011, h: &mut RecordingHost, offset: u64, size: u8, value: u64) {
        u.write(&mut Cx::new(h, 0, 0, 0), PORT + offset, size, value);
    }
    fn read(u: &mut Pl011, h: &mut RecordingHost, offset: u64) -> u64 {
        u.read(&mut Cx::new(h, 0, 0, 0), PORT + offset, 4)
    }

    #[test]
    fn an_idle_port_takes_the_driver_setup_and_drains_what_it_sends() {
        let mut u = Pl011::new(PORT, Some(253)).unwrap();
        let mut h = RecordingHost::default();
        assert_eq!(read(&mut u, &mut h, CR), 0x300);
        assert_eq!(read(&mut u, &mut h, IFLS), 0x12);
        // Open as the X-T3 update program does in emulation: disable, the
        // divisors, then 8 data bits with the FIFOs off.
        write(&mut u, &mut h, CR, 4, 0);
        write(&mut u, &mut h, IBRD, 4, 11);
        write(&mut u, &mut h, FBRD, 4, 46);
        let lcr_h = read(&mut u, &mut h, LCR_H);
        write(&mut u, &mut h, LCR_H, 4, lcr_h | 0x60);
        assert_eq!(read(&mut u, &mut h, IBRD), 11);
        assert_eq!(read(&mut u, &mut h, FBRD), 46);
        assert_eq!(read(&mut u, &mut h, LCR_H), 0x60);
        assert_eq!(read(&mut u, &mut h, FR), 0x90);
        assert_eq!(read(&mut u, &mut h, DR), 0);
        // A transmitted byte raises TX; masked until IMSC enables it.
        write(&mut u, &mut h, CR, 4, 0x301);
        write(&mut u, &mut h, DR, 1, 0x41);
        assert_eq!(read(&mut u, &mut h, RIS), u64::from(TX_INTERRUPT));
        assert_eq!(read(&mut u, &mut h, MIS), 0);
        assert_eq!(h.irqs.last(), Some(&(253, false)));
        write(&mut u, &mut h, IMSC, 4, u64::from(TX_INTERRUPT));
        assert_eq!(read(&mut u, &mut h, MIS), u64::from(TX_INTERRUPT));
        assert_eq!(h.irqs.last(), Some(&(253, true)));
        write(&mut u, &mut h, ICR, 4, u64::from(TX_INTERRUPT));
        assert_eq!(read(&mut u, &mut h, MIS), 0);
        assert_eq!(h.irqs.last(), Some(&(253, false)));
        assert_eq!(u.sent(), &[0x41]);
        assert_eq!(u.sent_count(), 1);
        assert_eq!(read(&mut u, &mut h, 0xfe0), 0x11);
        assert_eq!(read(&mut u, &mut h, 0xfe8), 0x34);
        assert_eq!(read(&mut u, &mut h, 0xffc), 0xb1);
        assert!(u.pollable(PORT + FR, 4));
        assert!(!u.pollable(PORT + DR, 4));
    }

    #[test]
    fn linux_halfword_setup_masks_then_clears_pending_transmit() {
        let mut u = Pl011::new(PORT, Some(253)).unwrap();
        let mut h = RecordingHost::default();
        write(&mut u, &mut h, IMSC, 4, u64::from(TX_INTERRUPT));
        write(&mut u, &mut h, DR, 2, 0x41);
        assert!(h.irq);
        // X-E5 1.12 pl011_register_port uses STRH at 0xffff000008319b60
        // and 0xffff000008319b68 for IMSC and ICR.
        write(&mut u, &mut h, IMSC, 2, 0);
        assert!(!h.irq);
        assert_eq!(read(&mut u, &mut h, RIS), u64::from(TX_INTERRUPT));
        write(&mut u, &mut h, ICR, 2, 0xffff);
        assert_eq!(read(&mut u, &mut h, RIS), 0);
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        assert_eq!(u.read(&mut cx, PORT + FR, 2), 0x90);
        assert_eq!(cx.refusal(), None);
        u.write(&mut cx, PORT + IMSC + 2, 2, 1);
        assert!(cx.is_unmodeled());
    }

    #[test]
    fn unmodeled_accesses_and_bad_wiring_are_refused() {
        assert!(Pl011::new(PORT + 4, None).is_err());
        assert!(Pl011::new(PORT, Some(31)).is_err());
        assert!(Pl011::new(PORT, Some(512)).is_err());
        assert!(Pl011::new(!0xfff, None).is_err());
        let mut u = Pl011::new(PORT, None).unwrap();
        let mut h = RecordingHost::default();
        for (offset, size) in [(FR, 1), (IBRD + 2, 4), (0x04c, 4), (WINDOW, 4)] {
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            u.read(&mut cx, PORT + offset, size);
            assert!(cx.is_unmodeled(), "{offset:#x}/{size}");
        }
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        u.write(&mut cx, PORT + 0x004c, 4, 1);
        assert!(cx.is_unmodeled());
        // Without a declared line the port drives nothing.
        write(&mut u, &mut h, IMSC, 4, u64::from(TX_INTERRUPT));
        write(&mut u, &mut h, DR, 4, 0x55);
        assert!(h.irqs.is_empty());
    }

    #[test]
    fn split_outputs_move_from_receive_to_timeout_as_the_fifo_drains() {
        let mut uart = Pl011::with_rl78(
            PORT,
            None,
            Some(Rl78Config {
                flash_bytes: 48 * 1024,
            }),
        )
        .unwrap()
        .with_split_irqs(SplitIrqs {
            modem: 32,
            rx: 33,
            tx: 34,
            timeout: 35,
            error: 36,
        })
        .unwrap();
        let mut h = RecordingHost::default();
        write(&mut uart, &mut h, LCR_H, 4, 0x70);
        write(&mut uart, &mut h, IFLS, 4, 1 << 3); // RX threshold of four bytes.
        write(
            &mut uart,
            &mut h,
            IMSC,
            4,
            u64::from(RX_INTERRUPT | RX_TIMEOUT_INTERRUPT),
        );
        for byte in [1, 3, 0x9a, 0, 0x21, 0x42, 3] {
            write(&mut uart, &mut h, DR, 1, byte);
        }
        let asserted = |h: &RecordingHost| {
            h.irqs
                .iter()
                .rev()
                .take(5)
                .filter_map(|&(line, active)| active.then_some(line))
                .collect::<Vec<_>>()
        };
        assert_eq!(asserted(&h), [33]);
        for _ in 0..4 {
            read(&mut uart, &mut h, DR);
        }
        assert_eq!(asserted(&h), [35]);
        for _ in 0..3 {
            read(&mut uart, &mut h, DR);
        }
        assert!(asserted(&h).is_empty());
    }

    #[test]
    fn declared_peer_receives_short_fifo_reply_and_restores_state() {
        let config = Rl78Config {
            flash_bytes: 48 * 1024,
        };
        let mut uart = Pl011::with_rl78(PORT, Some(253), Some(config.clone())).unwrap();
        let mut h = RecordingHost::default();
        // FIFO enabled, half-full threshold, RX and RX-timeout interrupts.
        write(&mut uart, &mut h, LCR_H, 4, 0x70);
        write(
            &mut uart,
            &mut h,
            IMSC,
            4,
            u64::from(RX_INTERRUPT | RX_TIMEOUT_INTERRUPT),
        );
        for byte in [1, 3, 0x9a, 0, 0x21, 0x42, 3] {
            write(&mut uart, &mut h, DR, 1, byte);
        }
        assert_eq!(read(&mut uart, &mut h, FR) & u64::from(RX_EMPTY), 0);
        assert_eq!(
            read(&mut uart, &mut h, MIS),
            u64::from(RX_TIMEOUT_INTERRUPT)
        );
        assert_eq!(h.irqs.last(), Some(&(253, true)));
        let checkpoint = uart.checkpoint().unwrap();
        let mut restored = Pl011::with_rl78(PORT, Some(253), Some(config)).unwrap();
        restored.restore_checkpoint(&checkpoint).unwrap();
        let reply: Vec<_> = (0..7)
            .map(|_| read(&mut restored, &mut h, DR) as u8)
            .collect();
        assert_eq!(reply, [2, 3, 6, 32, 0, 0xd7, 3]);
        assert_eq!(
            read(&mut restored, &mut h, FR) & u64::from(RX_EMPTY),
            u64::from(RX_EMPTY)
        );
        assert_eq!(read(&mut restored, &mut h, MIS), 0);
        assert_eq!(h.irqs.last(), Some(&(253, false)));
        assert!(
            Pl011::new(PORT, Some(253))
                .unwrap()
                .restore_checkpoint(&checkpoint)
                .is_err()
        );

        // A signature reply spans more than the receive FIFO and is drained in order.
        for byte in [1, 1, 0, 0xff, 3] {
            write(&mut restored, &mut h, DR, 1, byte);
        }
        for _ in 0..5 {
            read(&mut restored, &mut h, DR);
        }
        for byte in [1, 1, 0xc0, 0x3f, 3] {
            write(&mut restored, &mut h, DR, 1, byte);
        }
        assert_eq!(
            read(&mut restored, &mut h, FR) & u64::from(RX_FULL),
            u64::from(RX_FULL)
        );
        assert_eq!(read(&mut restored, &mut h, MIS), u64::from(RX_INTERRUPT));
        let reply: Vec<_> = (0..31)
            .map(|_| read(&mut restored, &mut h, DR) as u8)
            .collect();
        assert_eq!(&reply[..5], &[2, 1, 6, 0xf9, 3]);
        assert_eq!(&reply[5..7], &[2, 22]);
        assert_eq!(
            read(&mut restored, &mut h, FR) & u64::from(RX_EMPTY),
            u64::from(RX_EMPTY)
        );
    }

    #[test]
    fn checkpoint_preserves_programmed_peer_and_binary_buffers() {
        fn frame(start: u8, payload: &[u8], end: u8) -> Vec<u8> {
            let mut frame = vec![start, payload.len() as u8];
            frame.extend_from_slice(payload);
            frame.push(frame[1..].iter().fold(0u8, |sum, b| sum.wrapping_sub(*b)));
            frame.push(end);
            frame
        }
        fn exchange(u: &mut Pl011, h: &mut RecordingHost, bytes: &[u8]) -> Vec<u8> {
            for &byte in bytes {
                write(u, h, DR, 1, u64::from(byte));
            }
            let mut reply = Vec::new();
            while !u.state.rx.is_empty() {
                reply.push(read(u, h, DR) as u8);
            }
            reply
        }
        let command = |bytes: &[u8]| frame(1, bytes, 3);
        let mut u = Pl011::with_rl78(
            PORT,
            None,
            Some(Rl78Config {
                flash_bytes: 16 * 1024,
            }),
        )
        .unwrap();
        let mut h = RecordingHost::default();
        exchange(&mut u, &mut h, &command(&[0x9a, 0, 0x21]));
        exchange(&mut u, &mut h, &command(&[0]));
        exchange(&mut u, &mut h, &command(&[0x40, 0, 0, 0, 0xff, 3, 0]));
        for i in 0..4 {
            let reply = exchange(
                &mut u,
                &mut h,
                &frame(2, &[0x5a; 256], if i == 3 { 3 } else { 0x17 }),
            );
            assert_eq!(&reply[..6], &[2, 2, 6, 6, 0xf2, 3]);
        }
        // Retain a large receive queue and a partial command as well as flash.
        for _ in 0..30 {
            for byte in command(&[0]) {
                write(&mut u, &mut h, DR, 1, u64::from(byte));
            }
        }
        for byte in [1, 1] {
            write(&mut u, &mut h, DR, 1, byte);
        }
        let diagnostic = u.save();
        assert!(u.sent().len() > 128);
        assert_eq!(diagnostic["sent"], serde_json::json!(u.sent()));
        assert_eq!(diagnostic["rx"], serde_json::json!({"bytes": 150}));
        assert_eq!(diagnostic["rl78"]["frame"], serde_json::json!({"bytes": 2}));
        assert_eq!(
            diagnostic["rl78"]["flash"],
            serde_json::json!({"bytes": 16384})
        );
        let saved = u.checkpoint().unwrap();
        assert!(
            saved.bytes() < 20_000,
            "RL78 flash must use a CBOR byte string"
        );

        let archive = saved.to_bytes().unwrap();
        let decoded =
            fujimod_emulator_devices::checkpoint::Checkpoint::from_bytes(&archive).unwrap();
        assert_eq!(decoded, saved);
        exchange(&mut u, &mut h, &[0, 0xff, 3]);
        exchange(&mut u, &mut h, &command(&[0x22, 0, 0, 0]));
        let mut restored = Pl011::with_rl78(
            PORT,
            None,
            Some(Rl78Config {
                flash_bytes: 16 * 1024,
            }),
        )
        .unwrap();
        restored.restore_checkpoint(&decoded).unwrap();
        assert_eq!(restored.checkpoint().unwrap(), saved);
        exchange(&mut restored, &mut h, &[0, 0xff, 3]);
        let blank = exchange(
            &mut restored,
            &mut h,
            &command(&[0x32, 0, 0, 0, 0xff, 3, 0, 0]),
        );
        assert_eq!(blank, [2, 1, 0x1b, 0xe4, 3]);

        let mut unpeered = Pl011::new(PORT, None).unwrap();
        for byte in 0..=255 {
            write(&mut unpeered, &mut h, DR, 1, byte);
        }
        let diagnostic = unpeered.save();
        assert_eq!(diagnostic["sent"], serde_json::json!(unpeered.sent()));
        let mut copy = Pl011::new(PORT, None).unwrap();
        copy.restore(&diagnostic).unwrap();
        assert_eq!(copy.sent(), unpeered.sent());
        assert_eq!(copy.sent_count(), unpeered.sent_count());
    }

    #[test]
    fn full_receive_queue_refuses_final_byte_without_consuming_peer_state() {
        let mut uart = Pl011::with_rl78(
            PORT,
            None,
            Some(Rl78Config {
                flash_bytes: 48 * 1024,
            }),
        )
        .unwrap();
        let mut h = RecordingHost::default();
        for byte in [1, 3, 0x9a, 0, 0x21, 0x42, 3, 1, 1, 0, 0xff, 3] {
            write(&mut uart, &mut h, DR, 1, byte);
        }
        uart.state.rx.clear();
        uart.update_rx();
        let cases: [([u8; 5], usize, usize); 2] =
            [([1, 1, 0, 0xff, 3], 5, 5), ([1, 1, 0xc0, 0x3f, 3], 31, 1)];
        for (command, reply_len, to_drain) in cases {
            for byte in &command[..4] {
                write(&mut uart, &mut h, DR, 1, u64::from(*byte));
            }
            uart.state.rx = vec![0xa5; RX_CAPACITY - reply_len + to_drain].into();
            uart.update_rx();
            let saved = uart.state.clone();
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            uart.write(&mut cx, PORT + DR, 1, u64::from(command[4]));
            assert!(cx.is_unmodeled());
            assert_eq!(uart.state, saved);
            for _ in 0..to_drain {
                assert_eq!(read(&mut uart, &mut h, DR), 0xa5);
            }
            write(&mut uart, &mut h, DR, 1, u64::from(command[4]));
            for _ in 0..RX_CAPACITY - reply_len {
                assert_eq!(read(&mut uart, &mut h, DR), 0xa5);
            }
            let reply: Vec<_> = (0..reply_len)
                .map(|_| read(&mut uart, &mut h, DR) as u8)
                .collect();
            assert_eq!(&reply[..5], &[2, 1, 6, 0xf9, 3]);
            if reply_len == 31 {
                assert_eq!(&reply[5..7], &[2, 22]);
            }
            assert!(uart.state.rx.is_empty());
        }
    }

    #[test]
    fn a_checkpoint_keeps_the_registers_and_refuses_impossible_states() {
        let mut u = Pl011::new(PORT, Some(253)).unwrap();
        let mut h = RecordingHost::default();
        write(&mut u, &mut h, IBRD, 4, 11);
        for byte in [0x01, 0x03, 0x9a] {
            write(&mut u, &mut h, DR, 1, byte);
        }
        let saved = u.checkpoint().unwrap();
        let mut resumed = Pl011::new(PORT, Some(253)).unwrap();
        resumed.restore_checkpoint(&saved).unwrap();
        assert_eq!(resumed.state, u.state);
        assert_eq!(resumed.fingerprint().unwrap(), u.fingerprint().unwrap());
        let mut other = Pl011::new(PORT, None).unwrap();
        other.restore(&u.save()).unwrap();
        assert_eq!(other.sent(), &[0x01, 0x03, 0x9a]);
        for bad in [
            serde_json::json!({"ibrd": 0x10000}),
            serde_json::json!({"ris": 1}),
            serde_json::json!({"sent_count": 2}),
        ] {
            let mut value = u.save();
            for (key, field) in bad.as_object().unwrap() {
                value[key] = field.clone();
            }
            assert!(other.restore(&value).is_err(), "{bad}");
        }
        let mut value = u.save();
        value["extra"] = 1.into();
        assert!(other.restore(&value).is_err());
    }
}

#[cfg(test)]
mod bluetooth_tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;
    const BASE: u64 = 0xff921000;
    const IRQ: u32 = 298;
    fn config() -> BluetoothConfig {
        BluetoothConfig {
            address: [1, 2, 3, 4, 5, 6],
            model: BluetoothModel::Standard,
        }
    }
    fn port() -> Pl011 {
        Pl011::with_bluetooth(BASE, Some(IRQ), config()).unwrap()
    }
    fn write(port: &mut Pl011, host: &mut RecordingHost, offset: u64, value: u64) {
        let mut cx = Cx::new(host, 0, 0, 0);
        port.write(
            &mut cx,
            BASE + offset,
            1 + u8::from(offset != DR) * 3,
            value,
        );
        assert!(!cx.is_unmodeled());
    }
    fn byte(port: &mut Pl011, host: &mut RecordingHost) -> u8 {
        let mut cx = Cx::new(host, 0, 0, 0);
        port.read(&mut cx, BASE, 1) as u8
    }
    #[test]
    fn advertising_opportunities_use_the_board_clock_across_restore() {
        let mut uart = port();
        let mut host = RecordingHost {
            now: 700,
            ..Default::default()
        };
        let rate = 9_660_000;
        // Request the LE Meta event so accepting a connection needs UART capacity.
        for b in [1, 1, 0x0c, 8, 0, 0, 0, 0, 0, 0, 0, 0x20] {
            write(&mut uart, &mut host, DR, b);
        }
        let reply: Vec<_> = (0..7).map(|_| byte(&mut uart, &mut host)).collect();
        assert_eq!(reply, [4, 14, 4, 1, 1, 0x0c, 0]);
        for b in [1, 0xa, 0x20, 1, 1] {
            write(&mut uart, &mut host, DR, b);
        }
        let reply: Vec<_> = (0..7).map(|_| byte(&mut uart, &mut host)).collect();
        assert_eq!(reply, [4, 14, 4, 1, 10, 0x20, 0]);
        assert_eq!(uart.bluetooth_advertising_tick(rate).unwrap(), Some(700));
        assert!(uart.bluetooth_advertising_tick(0).is_err());
        let (first, request) = uart
            .bluetooth_transmit(&mut Cx::new(&mut host, 0, 0, 0), rate)
            .unwrap()
            .unwrap();
        assert_eq!(first.channel, 37);
        assert_eq!(request, 700 + (278u64 * 966).div_ceil(100));
        assert!(
            uart.bluetooth_transmit(&mut Cx::new(&mut host, 0, 0, 0), rate)
                .unwrap()
                .is_none()
        );
        let mut restored = port();
        restored
            .restore_checkpoint(&uart.checkpoint().unwrap())
            .unwrap();
        let connect = packet::advertising(&CONNECT_IND).unwrap();
        let scan = packet::advertising(&[3, 12, 9, 9, 9, 9, 9, 9, 1, 2, 3, 4, 5, 6]).unwrap();
        host.now = request;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        assert_eq!(
            restored
                .bluetooth_scan_request_packet_at(&mut cx, rate, 38, &scan)
                .unwrap(),
            None
        );
        assert_eq!(
            restored
                .bluetooth_scan_request_packet_at(&mut cx, rate, 37, &scan)
                .unwrap(),
            Some(packet::advertising(&[4, 6, 1, 2, 3, 4, 5, 6]).unwrap())
        );
        assert!(
            !restored
                .bluetooth_connect_packet_at(&mut cx, rate, 37, &connect)
                .unwrap()
        );
        assert!(restored.state.rx.is_empty());
        host.now = restored.bluetooth_advertising_tick(rate).unwrap().unwrap();
        let (second, at) = restored
            .bluetooth_transmit(&mut Cx::new(&mut host, 0, 0, 0), rate)
            .unwrap()
            .unwrap();
        assert_eq!(second.channel, 38);
        host.now = at;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        restored.state.rx.resize(RX_CAPACITY, 0);
        restored.update_rx();
        let before = restored.state.clone();
        assert!(
            restored
                .bluetooth_connect_packet_at(&mut cx, rate, 38, &connect)
                .is_err()
        );
        assert_eq!(restored.state, before);
        restored.state.rx.clear();
        restored.update_rx();
        assert!(
            restored
                .bluetooth_connect_packet_at(&mut cx, rate, 38, &connect)
                .unwrap()
        );
        assert_eq!(restored.bluetooth_advertising_tick(rate).unwrap(), None);
        assert_eq!(restored.state.advertising_start, None);
        assert_eq!(restored.state.rx.len(), 22);
        port()
            .restore_checkpoint(&restored.checkpoint().unwrap())
            .unwrap();
    }
    const CONNECT_IND: [u8; 36] = [
        0x45, 34, 6, 5, 4, 3, 2, 0xc1, 1, 2, 3, 4, 5, 6, 0xd4, 0xc3, 0xb2, 0xa1, 0xab, 0xcd, 0xef,
        2, 1, 0, 32, 0, 2, 0, 44, 1, 1, 8, 0, 0, 0x10, 0xab,
    ];

    fn establish(uart: &mut Pl011, host: &mut RecordingHost) -> u64 {
        for b in [1, 10, 0x20, 1, 1] {
            write(uart, host, DR, b);
        }
        let reply: Vec<_> = (0..7).map(|_| byte(uart, host)).collect();
        assert_eq!(reply, [4, 14, 4, 1, 10, 0x20, 0]);
        let tx = uart
            .bluetooth_transmit_packet(&mut Cx::new(host, 0, 0, 0), 1_000_000)
            .unwrap()
            .unwrap();
        assert_eq!(packet::advertising_pdu(&tx.bytes).unwrap().unwrap()[0], 0);
        host.now = tx.request_tick;
        let request = packet::advertising(&CONNECT_IND).unwrap();
        assert!(
            uart.bluetooth_connect_packet_at(
                &mut Cx::new(host, 0, 0, 0),
                1_000_000,
                tx.channel,
                &request
            )
            .unwrap()
        );
        // 352 µs CONNECT_IND, 1.25 ms delay and 1.25 ms offset.
        tx.request_tick + 352 + 2500
    }

    #[test]
    fn exchange_att_over_radio_and_uart_with_retry_after_restore() {
        let mut uart = port();
        let mut host = RecordingHost {
            now: 54_321,
            ..Default::default()
        };
        let rate = 1_000_000;
        host.now = establish(&mut uart, &mut host);
        let link = *uart.bluetooth_connection_parameters().unwrap();
        for _ in 0..22 {
            byte(&mut uart, &mut host);
        }
        write(
            &mut uart,
            &mut host,
            IMSC,
            u64::from(RX_INTERRUPT | RX_TIMEOUT_INTERRUPT),
        );
        let request = packet::data(&link, &[2, 7, 3, 0, 4, 0, 2, 64, 0]).unwrap();
        let exchange = |uart: &mut Pl011, host: &mut RecordingHost, event, bytes: &[u8]| {
            uart.bluetooth_exchange_data_at(
                &mut Cx::new(host, 0, 0, 0),
                rate,
                link.data_channel(event).unwrap(),
                bytes,
            )
        };
        // A refused UART delivery cannot consume the first radio event.
        let initial = uart.checkpoint().unwrap();
        uart.state.rx.resize(RX_CAPACITY, 0);
        uart.update_rx();
        let full = uart.state.clone();
        assert!(exchange(&mut uart, &mut host, 0, &request).is_err());
        assert_eq!(uart.state, full);
        uart.restore_checkpoint(&initial).unwrap();

        let ack = exchange(&mut uart, &mut host, 0, &request)
            .unwrap()
            .unwrap();
        assert_eq!(ack.start_tick, host.now + 17 * 8 + 150);
        assert_eq!(ack.bytes, packet::data(&link, &[5, 0]).unwrap());
        assert_eq!(host.irqs.last(), Some(&(IRQ, true)));
        let received: Vec<_> = (0..12).map(|_| byte(&mut uart, &mut host)).collect();
        assert_eq!(received, [2, 1, 0x20, 7, 0, 3, 0, 4, 0, 2, 64, 0]);
        assert_eq!(host.irqs.last(), Some(&(IRQ, false)));

        // The host's ATT Exchange MTU Response becomes the next LL payload.
        for b in [2, 1, 0, 7, 0, 3, 0, 4, 0, 3, 23, 0] {
            write(&mut uart, &mut host, DR, b);
        }
        let completed: Vec<_> = (0..8).map(|_| byte(&mut uart, &mut host)).collect();
        assert_eq!(completed, [4, 19, 5, 1, 1, 0, 1, 0]);
        host.now += 40_000;
        let poll = packet::data(&link, &[13, 0]).unwrap();
        let response = exchange(&mut uart, &mut host, 1, &poll).unwrap().unwrap();
        assert_eq!(response.start_tick, host.now + 80 + 150);
        assert_eq!(
            response.bytes,
            packet::data(&link, &[10, 7, 3, 0, 4, 0, 3, 23, 0]).unwrap()
        );
        let mut restored = port();
        restored
            .restore_checkpoint(&uart.checkpoint().unwrap())
            .unwrap();
        host.now += 40_000;
        let retry = exchange(&mut restored, &mut host, 2, &poll)
            .unwrap()
            .unwrap();
        assert_eq!(retry.bytes, response.bytes);
        assert_eq!(retry.start_tick, response.start_tick + 40_000);
        assert!(restored.state.rx.is_empty());
    }

    #[test]
    fn peripheral_clock_changes_the_board_deadline_and_survives_restore() {
        let mut uart = port();
        let mut host = RecordingHost::default();
        let rate = 1_000_000;
        assert!(uart.bluetooth_set_link_clock_ppm(0, 0).is_err());
        establish(&mut uart, &mut host);
        uart.bluetooth_set_link_clock_ppm(-500, 500).unwrap();
        // Sixth window ends at 205,352 local µs plus 129 µs for the
        // combined 550 ppm accuracy and jitter. Convert to external ticks.
        let end = host.now + 205_481 * 1_000_000 / 999_500 + 1;
        assert_eq!(uart.bluetooth_link_deadline(rate).unwrap(), Some(end));
        let mut restored = port();
        restored
            .restore_checkpoint(&uart.checkpoint().unwrap())
            .unwrap();
        assert_eq!(restored.bluetooth_link_deadline(rate).unwrap(), Some(end));
        host.now = end - 1;
        restored
            .bluetooth_poll_link(&mut Cx::new(&mut host, 0, 0, 0), rate)
            .unwrap();
        assert!(restored.bluetooth_set_link_clock_ppm(0, 0).is_err());
        assert!(restored.bluetooth_connection_parameters().is_some());
        host.now = end;
        restored
            .bluetooth_poll_link(&mut Cx::new(&mut host, 0, 0, 0), rate)
            .unwrap();
        assert!(restored.bluetooth_connection_parameters().is_none());
    }

    #[test]
    fn framed_link_preserves_epoch_expires_and_restarts_on_reconnect() {
        let mut uart = port();
        let mut host = RecordingHost {
            now: 98765,
            ..Default::default()
        };
        let rate = 1_000_000;
        let first = establish(&mut uart, &mut host);
        // SCA 5 adds ceil(205352 µs × 50 ppm) + 16 µs to the last window.
        let deadline = first + 5 * 40_000 + 2500 + 27 + 1;
        assert_eq!(uart.bluetooth_link_deadline(rate).unwrap(), Some(deadline));
        let saved = uart.checkpoint().unwrap();
        let mut restored = port();
        restored.restore_checkpoint(&saved).unwrap();
        host.now = deadline;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        restored.state.rx.resize(RX_CAPACITY, 0);
        restored.update_rx();
        let before = restored.state.clone();
        assert!(restored.bluetooth_poll_link(&mut cx, rate).is_err());
        assert_eq!(restored.state, before);
        restored.restore_checkpoint(&saved).unwrap();
        restored.bluetooth_poll_link(&mut cx, rate).unwrap();
        assert_eq!(restored.bluetooth_link_deadline(rate).unwrap(), None);
        let loss: Vec<_> = (0..7).map(|_| byte(&mut restored, &mut host)).collect();
        assert_eq!(loss, [4, 5, 4, 0, 1, 0, 0x3e]);

        host.now += 2_000_000;
        host.now = establish(&mut restored, &mut host);
        let first = host.now;
        let bytes =
            packet::data(restored.bluetooth_connection_parameters().unwrap(), &[1, 0]).unwrap();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        assert!(
            restored
                .bluetooth_data_packet_at(&mut cx, rate, 11, &bytes)
                .unwrap()
        );
        assert!(
            !restored
                .bluetooth_data_packet_at(&mut cx, rate, 11, &bytes)
                .unwrap()
        );
        host.now += 40_000;
        let mut corrupt = bytes;
        corrupt[8] ^= 1;
        assert!(
            !restored
                .bluetooth_data_packet_at(&mut Cx::new(&mut host, 0, 0, 0), rate, 11, &corrupt)
                .unwrap()
        );
        assert_eq!(
            restored.bluetooth_link_deadline(rate).unwrap(),
            Some(first + 3_000_000)
        );
        host.now = first + 3_000_000;
        restored
            .bluetooth_poll_link(&mut Cx::new(&mut host, 0, 0, 0), rate)
            .unwrap();
        let loss: Vec<_> = (0..7).map(|_| byte(&mut restored, &mut host)).collect();
        assert_eq!(loss, [4, 5, 4, 0, 1, 0, 8]);
        assert_eq!(restored.state.link_origin, None);
    }

    #[test]
    fn host_reset_or_hci_disconnect_clears_the_link_clock() {
        for cmd in [&[1, 3, 0x0c, 0][..], &[1, 6, 4, 3, 1, 0, 0x13]] {
            let mut uart = port();
            let mut host = RecordingHost::default();
            establish(&mut uart, &mut host);
            let mut invalid = uart.state.clone();
            invalid.link_origin = None;
            assert!(uart.check(&invalid).is_err());
            for &b in cmd {
                write(&mut uart, &mut host, DR, b);
            }
            assert_eq!(uart.bluetooth_link_deadline(1_000_000).unwrap(), None);
            assert!(uart.bluetooth_connection_parameters().is_none());
            assert!(uart.check(&uart.state).is_ok());
        }
    }

    #[test]
    fn raw_connect_ind_uses_board_time_and_commits_with_the_uart_event() {
        let mut uart = port();
        let mut host = RecordingHost {
            now: 700,
            ..Default::default()
        };
        let rate = 9_660_000;
        for command in [
            &[1, 1, 0x0c, 8, 0, 0, 0, 0, 0, 0, 0, 0x20][..],
            &[1, 0xa, 0x20, 1, 1],
        ] {
            for &b in command {
                write(&mut uart, &mut host, DR, b);
            }
            let reply: Vec<_> = (0..7).map(|_| byte(&mut uart, &mut host)).collect();
            assert_eq!(reply[6], 0);
        }
        let (tx, at) = uart
            .bluetooth_transmit(&mut Cx::new(&mut host, 0, 0, 0), rate)
            .unwrap()
            .unwrap();
        let pdu = packet::advertising(&CONNECT_IND).unwrap();
        assert!(
            !uart
                .bluetooth_connect_packet_at(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    rate,
                    tx.channel,
                    &pdu
                )
                .unwrap()
        );
        host.now = at;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        assert!(
            !uart
                .bluetooth_connect_packet_at(&mut cx, rate, 38, &pdu)
                .unwrap()
        );
        let saved = uart.checkpoint().unwrap();
        assert!(
            uart.bluetooth_connect_packet_at(&mut cx, rate, tx.channel, &pdu[..35])
                .is_err()
        );
        assert_eq!(uart.checkpoint().unwrap(), saved);
        uart.state.rx.resize(RX_CAPACITY, 0);
        uart.update_rx();
        let full = uart.state.clone();
        assert!(
            uart.bluetooth_connect_packet_at(&mut cx, rate, tx.channel, &pdu)
                .is_err()
        );
        assert_eq!(uart.state, full);
        uart.restore_checkpoint(&saved).unwrap();
        assert!(
            uart.bluetooth_connect_packet_at(&mut cx, rate, tx.channel, &pdu)
                .unwrap()
        );
        assert!(uart.bluetooth_advertising_tick(rate).unwrap().is_none());
        let mut restored = port();
        restored
            .restore_checkpoint(&uart.checkpoint().unwrap())
            .unwrap();
        let params = restored.bluetooth_connection_parameters().unwrap();
        assert_eq!(params.access_address, 0xa1b2c3d4);
        let event: Vec<_> = (0..22).map(|_| byte(&mut restored, &mut host)).collect();
        assert_eq!(
            event,
            [
                4, 0x3e, 19, 1, 0, 1, 0, 1, 1, 6, 5, 4, 3, 2, 0xc1, 32, 0, 2, 0, 44, 1, 5
            ]
        );
    }

    #[test]
    fn reset_response_irq_and_mid_frame_checkpoint() {
        let mut port = port();
        let mut host = RecordingHost::default();
        write(
            &mut port,
            &mut host,
            IMSC,
            u64::from(RX_INTERRUPT | RX_TIMEOUT_INTERRUPT),
        );
        for b in [1, 3] {
            write(&mut port, &mut host, DR, b);
        }
        assert!(port.state.rx.is_empty());
        let checkpoint = port.checkpoint().unwrap();
        let mut restored = self::port();
        restored.restore_checkpoint(&checkpoint).unwrap();
        for b in [0x0c, 0] {
            write(&mut restored, &mut host, DR, b);
        }
        assert_eq!(host.irqs.last(), Some(&(IRQ, true)));
        let response: Vec<_> = (0..7).map(|_| byte(&mut restored, &mut host)).collect();
        assert_eq!(response, [4, 0x0e, 4, 1, 3, 0x0c, 0]);
        assert_eq!(host.irqs.last(), Some(&(IRQ, false)));
        assert!(restored.bluetooth_advertisement().is_none());
        assert!(restored.take_bluetooth_acl().is_none());
        let diagnostic = restored.save();
        assert_eq!(diagnostic["sent"], serde_json::json!([]));
        assert!(self::port().restore(&diagnostic).is_err());
    }
    #[test]
    fn restores_refuse_different_config_and_peer_kind() {
        let checkpoint = port().checkpoint().unwrap();
        let mut absent = Pl011::new(BASE, Some(IRQ)).unwrap();
        assert!(absent.restore_checkpoint(&checkpoint).is_err());
        let mut other = Pl011::with_bluetooth(
            BASE,
            Some(IRQ),
            BluetoothConfig {
                address: [6, 5, 4, 3, 2, 1],
                model: BluetoothModel::Standard,
            },
        )
        .unwrap();
        assert!(other.restore_checkpoint(&checkpoint).is_err());
        let mut rl78 = Pl011::with_rl78(
            BASE,
            Some(IRQ),
            Some(Rl78Config {
                flash_bytes: 48 * 1024,
            }),
        )
        .unwrap();
        assert!(rl78.restore_checkpoint(&checkpoint).is_err());
        let reverse = rl78.checkpoint().unwrap();
        assert!(port().restore_checkpoint(&reverse).is_err());
    }
    #[test]
    fn attachment_requires_pristine_state_and_never_replaces_a_peer() {
        let mut empty = Pl011::new(BASE, Some(IRQ)).unwrap();
        empty.attach_bluetooth(config()).unwrap();
        assert_eq!(empty.state, port().state);
        let before = empty.state.clone();
        assert!(empty.attach_bluetooth(config()).is_err());
        assert_eq!(empty.state, before);
        let mut rl78 = Pl011::with_rl78(
            BASE,
            Some(IRQ),
            Some(Rl78Config {
                flash_bytes: 48 * 1024,
            }),
        )
        .unwrap();
        let before = rl78.state.clone();
        assert!(rl78.attach_bluetooth(config()).is_err());
        assert_eq!(rl78.state, before);
        // Both guest configuration and a partial H4 packet prevent late attachment.
        for (offset, value) in [(CR, 0x301), (IBRD, 1), (IMSC, 0x10), (DR, 1)] {
            let mut used = Pl011::new(BASE, Some(IRQ)).unwrap();
            write(&mut used, &mut RecordingHost::default(), offset, value);
            let before = used.state.clone();
            assert!(used.attach_bluetooth(config()).is_err());
            assert_eq!(used.state, before);
        }
        let mut partial = port();
        write(&mut partial, &mut RecordingHost::default(), DR, 1);
        let before = partial.state.clone();
        assert!(partial.attach_bluetooth(config()).is_err());
        assert_eq!(partial.state, before);
    }

    #[test]
    fn typed_controller_model_is_part_of_checkpoint_identity() {
        let checkpoint = port().checkpoint().unwrap();
        let mut broadcom = Pl011::with_bluetooth(
            BASE,
            Some(IRQ),
            BluetoothConfig {
                model: BluetoothModel::Broadcom,
                ..config()
            },
        )
        .unwrap();
        let before = broadcom.state.clone();
        assert!(broadcom.restore_checkpoint(&checkpoint).is_err());
        assert_eq!(broadcom.state, before);
        let checkpoint = broadcom.checkpoint().unwrap();
        assert!(port().restore_checkpoint(&checkpoint).is_err());
    }

    #[test]
    fn unsupported_input_and_response_overflow_leave_state_unchanged() {
        let mut port = port();
        let mut host = RecordingHost::default();
        let previous = port.state.clone();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        port.write(&mut cx, BASE, 1, 0xff);
        assert!(cx.is_unmodeled());
        assert_eq!(port.state, previous);
        for b in [1, 3, 0x0c] {
            write(&mut port, &mut host, DR, b);
        }
        port.state.rx.resize(RX_CAPACITY - 6, 0);
        port.update_rx();
        let previous = port.state.clone();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        port.write(&mut cx, BASE, 1, 0);
        assert!(cx.is_unmodeled());
        assert_eq!(port.state, previous);
        // The rejected byte is retryable once the caller drains the UART queue.
        port.state.rx.clear();
        port.update_rx();
        write(&mut port, &mut host, DR, 0);
        assert_eq!(
            port.state.rx.iter().copied().collect::<Vec<_>>(),
            [4, 0x0e, 4, 1, 3, 0x0c, 0]
        );
    }
}
