//! Bounded XDMAC direct-transfer mechanism. Register facts: Linux's Milbeaut
//! M10V driver, Fujitsu MB86R12 chapter 8, and the matching request controls
//! in Module manual ЮФКВ.431268.008РЭ, table 5.99. This is a related contract;
//! exact XP5 controller identity is unproved. Board maps, request selectors
//! and interrupt destinations belong to the board graph.
//!
//! This models causal transfers, with no bus-arbitration timing claim: a ready
//! beat runs at `now`. No timer is invented while waiting for a peripheral.
use arc_swap::ArcSwap;
use fujimod_emulator_devices::bus::{FastReadWord, InterruptLine};
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::dma::{self, Direction, ReadWindow, SharedPort};
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const ENABLE: u32 = 1 << 28;
const SOFTWARE: u32 = 1 << 24;
const SERIAL_ACCESS: u32 = 1 << 15;
// XP5 companion-core DMA setup sets this from a request-descriptor flag; it does not change modeled data movement (session assumption).
const REQUEST_OPTION: u32 = 1 << 8;
const BLOCK: u32 = 1 << 12;
const ACK_WRITE: u32 = 1 << 4;
const NORMAL: u8 = 8;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Routing {
    requests: [u8; 2],
    high: [u32; 2],
    #[serde(skip)]
    enabled: [bool; 2],
}
pub type SharedRouting = Arc<Mutex<Routing>>;
impl Routing {
    pub fn request(&self, lane: usize) -> u8 {
        self.requests[lane]
    }
    pub fn high(&self, side: usize) -> u32 {
        self.high[side]
    }
    pub fn set_request(&mut self, lane: usize, request: u8) -> Result<(), String> {
        if lane >= 2 || request >= 64 {
            return Err("invalid XDMAC request selector".into());
        }
        if self.enabled[lane] && self.requests[lane] != request {
            return Err("XDMAC request change while enabled".into());
        }
        self.requests[lane] = request;
        Ok(())
    }
    pub fn set_high(&mut self, side: usize, value: u32) -> Result<(), String> {
        if side >= 2 || self.enabled.iter().any(|v| *v) && self.high[side] != value {
            return Err("XDMAC address-high change while enabled".into());
        }
        self.high[side] = value;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Connection {
    pub address: u64,
    pub direction: Direction,
    pub port: SharedPort,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Channel {
    count: u32,
    source: u32,
    destination: u32,
    source_shape: u32,
    destination_shape: u32,
    link: u32,
    control: u32,
    status: u8,
    remaining: u64,
    counter_exhausted: bool,
    /// Count, source and destination as programmed for the last enabled transfer.
    /// Re-enabling an exhausted channel without new values repeats that transfer:
    /// the X-T5 4.31 M-core restarts its per-tick capture-table stream (DMA handle
    /// `0x4000d`, routine `0x1fa90`) by setting only the enable bit.
    #[serde(default)]
    programmed: Option<[u32; 3]>,
    started: bool,
    irq_published: bool,
}
impl Channel {
    fn enabled(&self) -> bool {
        self.control & ENABLE != 0
    }
    fn width(&self) -> u8 {
        1 << ((self.source_shape >> 16) & 3)
    }
    fn irq(&self) -> bool {
        self.status != 0 && self.control & if self.status == NORMAL { 1 } else { 2 } != 0
    }
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    control: u32,
    channels: [Channel; 2],
}
const FAST_READ_OFFSETS: [u64; 17] = [
    0x00, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x30, 0x40, 0x44, 0x48, 0x4c, 0x50, 0x54, 0x58,
    0x60,
];

#[derive(Clone, Default)]
struct ChannelFastView {
    count: u32,
    source: u32,
    destination: u32,
    source_shape: u32,
    destination_shape: u32,
    link: u32,
    control: u32,
    status: u8,
    counter_exhausted: bool,
    started: bool,
}
impl ChannelFastView {
    fn from_channel(c: &Channel) -> Self {
        Self {
            count: c.count,
            source: c.source,
            destination: c.destination,
            source_shape: c.source_shape,
            destination_shape: c.destination_shape,
            link: c.link,
            control: c.control,
            status: c.status,
            counter_exhausted: c.counter_exhausted,
            started: c.started,
        }
    }
}
#[derive(Clone, Default)]
struct XdmacFastView {
    control: u32,
    channels: [ChannelFastView; 2],
}
impl XdmacFastView {
    fn from_state(state: &State) -> Self {
        Self {
            control: state.control,
            channels: state.channels.each_ref().map(ChannelFastView::from_channel),
        }
    }
    fn read_offset(&self, offset: u64) -> Option<u32> {
        if offset == 0 {
            return Some(self.control | (u32::from(self.channels.iter().any(|c| c.started)) << 16));
        }
        let lane = usize::from(offset >= 0x40);
        let c = &self.channels[lane];
        match offset - lane as u64 * 0x30 {
            0x10 if !c.counter_exhausted => Some(c.count),
            0x14 => Some(c.source),
            0x18 => Some(c.destination),
            0x1c => Some(c.source_shape),
            0x20 => Some(c.destination_shape),
            0x24 => Some(c.link),
            0x28 => Some(c.control),
            0x30 => Some(c.status as u32 | (u32::from(c.started) << 16)),
            _ => None,
        }
    }
}

pub struct Pair {
    base: u64,
    state: State,
    fast_view: Arc<ArcSwap<XdmacFastView>>,
    routing: SharedRouting,
    connections: BTreeMap<u8, Connection>,
    interrupts: [Vec<InterruptLine>; 2],
    /// Device-backed memory the channels may read where the bus has no RAM (board wiring).
    read_windows: Vec<ReadWindow>,
    /// Board option: a channel's interrupt rises this long after its transfer ends. Memory
    /// copies end in no guest time here, so several channels started together would otherwise
    /// raise their interrupts at one instant on different cores, which no hardware does.
    irq_skew_ns: [u64; 2],
    /// The rise of a lane's interrupt that is still held back (run state, not checkpointed:
    /// a restored pair publishes at once).
    irq_due: [Option<u64>; 2],
}
impl Pair {
    fn validate_state(&self, state: &State, routing: &Routing) -> Result<(), String> {
        if state.control & !ENABLE != 0 || routing.requests.iter().any(|&r| r >= 64) {
            return Err("XDMAC checkpoint global state differs".into());
        }
        let candidate = Self::new(
            self.base,
            Arc::new(Mutex::new(routing.clone())),
            self.connections.clone(),
            self.interrupts.clone(),
        )?;
        for (lane, c) in state.channels.iter().enumerate() {
            if !matches!(c.status, 0 | 2 | 8)
                || c.remaining > 1 << 32
                || c.started && (!c.enabled() || state.control & ENABLE == 0)
                || c.counter_exhausted && (c.remaining != 0 || c.enabled())
            {
                return Err("invalid XDMAC checkpoint state".into());
            }
            if c.enabled() {
                candidate.validate(lane, c)?;
                if c.remaining == 0 || c.remaining != c.count as u64 + 1 {
                    return Err("invalid XDMAC checkpoint progress".into());
                }
            }
        }
        Ok(())
    }

    pub fn new(
        base: u64,
        routing: SharedRouting,
        connections: BTreeMap<u8, Connection>,
        interrupts: [Vec<InterruptLine>; 2],
    ) -> Result<Self, String> {
        if base.checked_add(0x1000).is_none() || connections.keys().any(|&v| v >= 63) {
            return Err("invalid XDMAC pair wiring".into());
        }
        let state = State::default();
        let fast_view = Arc::new(ArcSwap::from_pointee(XdmacFastView::from_state(&state)));
        Ok(Self {
            base,
            state,
            fast_view,
            routing,
            connections,
            interrupts,
            read_windows: Vec::new(),
            irq_skew_ns: [0; 2],
            irq_due: [None; 2],
        })
    }
    fn publish_fast_view(&self) {
        self.fast_view
            .store(Arc::new(XdmacFastView::from_state(&self.state)));
    }
    /// See `irq_skew_ns`.
    pub fn with_irq_skew(mut self, skew_ns: [u64; 2]) -> Self {
        self.irq_skew_ns = skew_ns;
        self
    }
    /// Let the channels read these device-backed windows, such as the serial-flash aperture.
    /// Writes into them still refuse.
    pub fn with_read_windows(mut self, windows: Vec<ReadWindow>) -> Self {
        self.read_windows = windows;
        self
    }
    /// Global control reset state with the enable bit set (session assumption).
    pub fn with_global_enable_at_reset(mut self) -> Self {
        self.state.control = ENABLE;
        self.publish_fast_view();
        self
    }
    fn connection(&self, lane: usize, c: &Channel) -> Result<Option<&Connection>, String> {
        let routing = self.routing.lock().map_err(|_| "XDMAC routing poisoned")?;
        if routing.high != [0; 2] {
            return Err("XDMAC high addresses are unmodeled".into());
        }
        let factor = (c.control >> 20) & 15;
        if factor == 1 {
            if c.control & (BLOCK | ACK_WRITE) != 0 || routing.requests[lane] != 63 {
                return Err("XDMAC software request mode is unmodeled".into());
            }
            return Ok(None);
        }
        if factor != lane as u32 + 2 || c.control & (BLOCK | ACK_WRITE) != BLOCK | ACK_WRITE {
            return Err("XDMAC requires a per-block request and write acknowledgment".into());
        }
        self.connections
            .get(&routing.requests[lane])
            .map(Some)
            .ok_or_else(|| {
                format!(
                    "XDMAC request has no connected peripheral; request={} control={:#x} source={:#x} destination={:#x} source_shape={:#x} destination_shape={:#x}",
                    routing.requests[lane],
                    c.control,
                    c.source,
                    c.destination,
                    c.source_shape,
                    c.destination_shape,
                )
            })
    }
    fn validate(&self, lane: usize, c: &Channel) -> Result<(), String> {
        // SA serializes each source access before its destination access.
        // Every beat here already performs that ordered data movement.
        // The request-descriptor option sets bit 0 in both shape registers.
        // The burst-length field (bits 8-11) only groups beats on the bus, and
        // the modeled transfer moves every beat in order. Only the all-ones
        // value is accepted: X-T5 4.31 stage0 programs 0x30f00 in both shape
        // registers for its memory-to-memory copies. Other burst values stay
        // unproved and refuse.
        const BURST: u32 = 0xf00;
        let shape_mask = if c.control & REQUEST_OPTION != 0 {
            0x30005 | BURST
        } else {
            0x30004 | BURST
        };
        let burst_ok = |shape: u32| matches!(shape & BURST, 0 | BURST);
        if c.counter_exhausted
            || !burst_ok(c.source_shape)
            || !burst_ok(c.destination_shape)
            || c.control
                & !(ENABLE
                    | SOFTWARE
                    | 0xf00000
                    | SERIAL_ACCESS
                    | REQUEST_OPTION
                    | BLOCK
                    | ACK_WRITE
                    | 3)
                != 0
            || c.source_shape & !shape_mask != 0
            || c.destination_shape & !shape_mask != 0
            || (c.source_shape ^ c.destination_shape) & 0x30000 != 0
            || c.link != 0
        {
            return Err(format!(
                "XDMAC control, burst, shape or linked mode is unmodeled; control={:#x} source_shape={:#x} destination_shape={:#x} link={:#x} count={:#x} source={:#x} destination={:#x} exhausted={}",
                c.control,
                c.source_shape,
                c.destination_shape,
                c.link,
                c.count,
                c.source,
                c.destination,
                c.counter_exhausted,
            ));
        }
        let width = c.width() as u64;
        if !(c.count as u64 + 1).is_multiple_of(width)
            || !(c.source as u64).is_multiple_of(width)
            || !(c.destination as u64).is_multiple_of(width)
            || c.source_shape & 4 == 0 && c.source as u64 + c.count as u64 + 1 > 1 << 32
            || c.destination_shape & 4 == 0 && c.destination as u64 + c.count as u64 + 1 > 1 << 32
        {
            return Err("XDMAC sparse/unaligned/wrapping transfer is unmodeled".into());
        }
        if let Some(port) = self.connection(lane, c)? {
            let (address, fixed) = match port.direction {
                Direction::Receive => (c.source, c.source_shape & 4 != 0),
                Direction::Transmit => (c.destination, c.destination_shape & 4 != 0),
            };
            if address as u64 != port.address || !fixed {
                return Err("XDMAC peripheral address does not match its request".into());
            }
        }
        Ok(())
    }
    fn ready(&self, lane: usize, c: &Channel) -> Result<bool, String> {
        if !c.enabled() || self.state.control & ENABLE == 0 {
            return Ok(false);
        }
        Self::requested(c, self.connection(lane, c)?)
    }
    fn requested(c: &Channel, connection: Option<&Connection>) -> Result<bool, String> {
        match connection {
            None => Ok(c.control & SOFTWARE != 0),
            Some(p) => Ok(p
                .port
                .lock()
                .map_err(|_| "XDMAC peripheral port poisoned")?
                .request(p.direction, false)
                .is_some()),
        }
    }
    fn publish(&mut self, cx: &mut Cx<'_>, lane: usize) {
        let c = &mut self.state.channels[lane];
        let high = c.irq();
        if high == c.irq_published {
            self.irq_due[lane] = None;
            return;
        }
        if high && self.irq_skew_ns[lane] != 0 {
            let due = *self.irq_due[lane].get_or_insert(cx.now() + self.irq_skew_ns[lane]);
            if cx.now() < due {
                return;
            }
        }
        self.irq_due[lane] = None;
        c.irq_published = high;
        if self.interrupts[lane].is_empty() && high {
            cx.unmodeled();
        }
        for &line in &self.interrupts[lane] {
            if let Err(e) = line.drive(cx, high) {
                cx.fail(e);
            }
        }
    }
    fn beat(
        &mut self,
        cx: &mut Cx<'_>,
        lane: usize,
        connection: Option<&Connection>,
    ) -> Result<(), String> {
        let c = &self.state.channels[lane];
        let width = c.width();
        let mut bytes = [0; 8];
        match connection {
            Some(p) if p.direction == Direction::Receive => {
                // Check destination before consuming an irreversible FIFO word.
                dma::bus_read(
                    &self.read_windows,
                    cx,
                    c.destination as u64,
                    &mut bytes[..width as usize],
                )?;
                let word = p
                    .port
                    .lock()
                    .map_err(|_| "XDMAC port poisoned")?
                    .receive(cx.now(), width)?;
                bytes = word.to_le_bytes();
                dma::bus_write(
                    &self.read_windows,
                    cx,
                    c.destination as u64,
                    &bytes[..width as usize],
                )?;
            }
            Some(p) => {
                dma::bus_read(
                    &self.read_windows,
                    cx,
                    c.source as u64,
                    &mut bytes[..width as usize],
                )?;
                p.port.lock().map_err(|_| "XDMAC port poisoned")?.transmit(
                    cx.now(),
                    width,
                    u64::from_le_bytes(bytes),
                )?;
            }
            None => {
                dma::bus_read(
                    &self.read_windows,
                    cx,
                    c.source as u64,
                    &mut bytes[..width as usize],
                )?;
                dma::bus_write(
                    &self.read_windows,
                    cx,
                    c.destination as u64,
                    &bytes[..width as usize],
                )?;
            }
        }
        let c = &mut self.state.channels[lane];
        c.remaining -= width as u64;
        c.started = true;
        if c.source_shape & 4 == 0 {
            c.source = c.source.wrapping_add(width as u32);
        }
        if c.destination_shape & 4 == 0 {
            c.destination = c.destination.wrapping_add(width as u32);
        }
        c.count = c.remaining.saturating_sub(1) as u32;
        if c.remaining == 0 {
            c.control &= !(ENABLE | SOFTWARE);
            c.status = NORMAL;
            c.started = false;
            c.counter_exhausted = true;
            self.routing.lock().unwrap().enabled[lane] = false;
        }
        Ok(())
    }
    fn advance_lane(&mut self, cx: &mut Cx<'_>, lane: usize) {
        let c = &self.state.channels[lane];
        if !c.enabled() || self.state.control & ENABLE == 0 {
            return;
        }
        // Routing rejects selector and address-high changes while this
        // channel is enabled, so every beat in this pass uses the same port.
        let connection = match self.connection(lane, c) {
            Ok(connection) => connection.cloned(),
            Err(error) => {
                cx.unsupported(error);
                return;
            }
        };
        // A paced port changes its request on each transfer. Re-evaluate
        // that request at every beat, in order, at the same guest tick.
        while self.state.channels[lane].enabled() {
            match Self::requested(&self.state.channels[lane], connection.as_ref()) {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    cx.unsupported(error);
                    break;
                }
            }
            if let Err(e) = self.beat(cx, lane, connection.as_ref()) {
                // Retire the failed channel without a normal completion.
                self.state.channels[lane].control &= !(ENABLE | SOFTWARE);
                self.state.channels[lane].started = false;
                self.routing.lock().unwrap().enabled[lane] = false;
                // Name the failed transfer: a bare bus error does not say which copy it was.
                let c = &self.state.channels[lane];
                let request = self.routing.lock().unwrap().requests[lane];
                let e = format!(
                    "{e}; lane={lane} request={request} control={:#x} source={:#x} destination={:#x} remaining={:#x}",
                    c.control, c.source, c.destination, c.remaining
                );
                cx.unsupported(e);
                break;
            }
            if connection.is_none() {
                break;
            }
        }
    }
    fn offset(&self, address: u64, size: u8) -> Option<u64> {
        let offset = address.checked_sub(self.base)?;
        (size == 4 && offset <= 0x60 && offset & 3 == 0).then_some(offset)
    }
    fn write_register(&mut self, offset: u64, value: u32) -> Result<(), String> {
        if offset == 0 {
            if value & !ENABLE != 0 {
                return Err("XDMAC global control is unmodeled".into());
            }
            if value & ENABLE == 0 {
                for (lane, c) in self.state.channels.iter_mut().enumerate() {
                    if c.enabled() {
                        c.control &= !(ENABLE | SOFTWARE);
                        c.status = 2;
                        c.started = false;
                        self.routing.lock().unwrap().enabled[lane] = false;
                    }
                }
            }
            self.state.control = value;
            return Ok(());
        }
        let lane = usize::from(offset >= 0x40);
        let register = offset - lane as u64 * 0x30;
        let c = &self.state.channels[lane];
        if register == 0x30 {
            // IS is clear-by-zero, not W1C. Read-only status bits are ignored.
            if value & 15 != 0 {
                return Err("XDMAC interrupt status must be cleared with zero".into());
            }
            self.state.channels[lane].status = 0;
            return Ok(());
        }
        if c.enabled() {
            if register != 0x28 || (value ^ c.control) & !ENABLE != 0 {
                return Err("XDMAC configuration change while enabled".into());
            }
            if value & ENABLE == 0 {
                let c = &mut self.state.channels[lane];
                c.control = value & !SOFTWARE;
                c.status = 2;
                c.started = false;
                self.routing.lock().unwrap().enabled[lane] = false;
            }
            return Ok(());
        }
        if register == 0x28 && value & ENABLE != 0 {
            let mut candidate = c.clone();
            if candidate.counter_exhausted
                && let Some([count, source, destination]) = candidate.programmed
            {
                candidate.count = count;
                candidate.source = source;
                candidate.destination = destination;
                candidate.counter_exhausted = false;
            }
            candidate.control = value;
            self.validate(lane, &candidate)?;
            candidate.remaining = candidate.count as u64 + 1;
            candidate.counter_exhausted = false;
            candidate.programmed = Some([candidate.count, candidate.source, candidate.destination]);
            candidate.started = false;
            self.state.channels[lane] = candidate;
            self.routing.lock().unwrap().enabled[lane] = true;
            return Ok(());
        }
        let c = &mut self.state.channels[lane];
        match register {
            0x10 => {
                c.count = value;
                c.counter_exhausted = false;
            }
            0x14 => c.source = value,
            0x18 => c.destination = value,
            0x1c => c.source_shape = value,
            0x20 => c.destination_shape = value,
            0x24 => c.link = value,
            0x28 => c.control = value,
            _ => return Err("XDMAC register is unmodeled".into()),
        }
        Ok(())
    }
}
impl Device for Pair {
    fn name(&self) -> &'static str {
        "xdmac-pair"
    }
    fn fast_reads(&self, window_base: u64, window_size: u64) -> Vec<FastReadWord> {
        let Some(window_end) = window_base.checked_add(window_size) else {
            return Vec::new();
        };
        let mut words = Vec::with_capacity(FAST_READ_OFFSETS.len());
        for reg_offset in FAST_READ_OFFSETS {
            let Some(address) = self.base.checked_add(reg_offset) else {
                continue;
            };
            let Some(end) = address.checked_add(4) else {
                continue;
            };
            if address < window_base || end > window_end {
                continue;
            }
            let view = self.fast_view.clone();
            words.push(FastReadWord::clocked_u32(
                address - window_base,
                Arc::new(move |now| {
                    Some((view.load().read_offset(reg_offset)?, now.saturating_add(1)))
                }),
            ));
        }
        words
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some(offset) = self.offset(address, size) else {
            cx.unmodeled();
            return 0;
        };
        if offset == 0 {
            return (self.state.control
                | (u32::from(self.state.channels.iter().any(|c| c.started)) << 16))
                as u64;
        }
        let lane = usize::from(offset >= 0x40);
        let c = &self.state.channels[lane];
        let value = match offset - lane as u64 * 0x30 {
            // The final visible counter encoding is not established by the
            // current references; do not invent saturation or wraparound.
            0x10 if !c.counter_exhausted => c.count,
            0x14 => c.source,
            0x18 => c.destination,
            0x1c => c.source_shape,
            0x20 => c.destination_shape,
            0x24 => c.link,
            0x28 => c.control,
            0x30 => c.status as u32 | (u32::from(c.started) << 16),
            _ => {
                cx.unmodeled();
                return 0;
            }
        };
        value as u64
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(offset) = self.offset(address, size) else {
            cx.unmodeled();
            return;
        };
        if value > u32::MAX as u64 {
            cx.unmodeled();
        } else if let Err(e) = self.write_register(offset, value as u32) {
            cx.unsupported(e);
        }
        for lane in 0..2 {
            self.publish(cx, lane);
        }
        self.publish_fast_view();
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        for lane in 0..2 {
            self.advance_lane(cx, lane);
            self.publish(cx, lane);
        }
        self.publish_fast_view();
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        self.state
            .channels
            .iter()
            .enumerate()
            .filter_map(|(lane, c)| {
                if self.ready(lane, c).unwrap_or(true) {
                    Some(now)
                } else if c.irq() != c.irq_published {
                    // A held-back rise waits for its time; anything else is published now.
                    Some(
                        self.irq_due[lane]
                            .filter(|_| c.irq())
                            .unwrap_or(now)
                            .max(now),
                    )
                } else {
                    None
                }
            })
            .min()
    }
    fn pollable(&self, address: u64, size: u8) -> bool {
        self.offset(address, size).is_some()
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &(&self.state, &*self.routing.lock().unwrap()))
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let (state, routing): (State, Routing) = saved.decode(self.name())?;
        self.validate_state(&state, &routing)
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        let (state, mut routing): (State, Routing) = saved.decode(self.name())?;
        self.validate_state(&state, &routing)?;
        routing.enabled = state.channels.each_ref().map(|channel| channel.enabled());
        *self.routing.lock().unwrap() = routing;
        self.state = state;
        self.publish_fast_view();
        Ok(())
    }
    fn save(&self) -> Value {
        let ports: Vec<_> = self
            .connections
            .iter()
            .map(|(&request, p)| (request, p.address, p.direction))
            .collect();
        json!({"base":self.base,"interrupts":self.interrupts,"state":self.state,
            "routing":*self.routing.lock().unwrap(),"ports":ports})
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let interrupts: [Vec<InterruptLine>; 2] =
            serde_json::from_value(value["interrupts"].clone()).map_err(|e| e.to_string())?;
        let state: State =
            serde_json::from_value(value["state"].clone()).map_err(|e| e.to_string())?;
        let mut routing: Routing =
            serde_json::from_value(value["routing"].clone()).map_err(|e| e.to_string())?;
        let ports: Vec<_> = self
            .connections
            .iter()
            .map(|(&request, p)| (request, p.address, p.direction))
            .collect();
        if value["base"].as_u64() != Some(self.base)
            || interrupts != self.interrupts
            || state.control & !ENABLE != 0
            || value["ports"] != json!(ports)
            || routing.requests.iter().any(|&r| r >= 64)
        {
            return Err("XDMAC checkpoint wiring or global state differs".into());
        }
        self.validate_state(&state, &routing)?;
        routing.enabled = state.channels.each_ref().map(|c| c.enabled());
        *self.routing.lock().unwrap() = routing;
        self.state = state;
        self.publish_fast_view();
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fast_read_tests {
    use super::*;
    use fujimod_emulator_devices::bus::FastReadValue;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    #[test]
    fn fast_reads_match_device_read_and_decline_exhausted_counter() {
        let base = 0x10_0000;
        let routing = Arc::new(Mutex::new(Routing::default()));
        routing.lock().unwrap().set_request(0, 63).unwrap();
        routing.lock().unwrap().set_request(1, 63).unwrap();
        let mut pair = Pair::new(
            base,
            routing,
            BTreeMap::new(),
            [
                vec![InterruptLine::Shared(42)],
                vec![InterruptLine::Shared(43)],
            ],
        )
        .unwrap()
        .with_global_enable_at_reset();

        let fast: BTreeMap<u64, Arc<dyn Fn(u64) -> Option<u32> + Send + Sync>> = pair
            .fast_reads(base, 0x100)
            .into_iter()
            .map(|word| {
                let FastReadValue::ClockedU32(read) = word.value else {
                    panic!("expected ClockedU32 at {:#x}", word.offset);
                };
                (
                    word.offset,
                    fujimod_emulator_devices::test_host::clocked_values(read),
                )
            })
            .collect();
        assert_eq!(
            fast.keys().copied().collect::<Vec<_>>(),
            FAST_READ_OFFSETS.to_vec()
        );

        let mut host = RecordingHost {
            ram: (0..128).collect(),
            ..Default::default()
        };
        let assert_parity = |pair: &mut Pair, host: &mut RecordingHost| {
            for offset in (0u64..=0x64).step_by(4) {
                let mut cx = Cx::new(host, 0, 0, 0);
                let expected = pair.read(&mut cx, base + offset, 4);
                if cx.is_unmodeled() {
                    if let Some(read) = fast.get(&offset) {
                        assert_eq!(read(0), None, "expected decline at {offset:#x}");
                    }
                } else {
                    assert_eq!(
                        fast[&offset](0),
                        Some(expected as u32),
                        "offset {offset:#x}"
                    );
                }
            }
        };
        assert_parity(&mut pair, &mut host);

        let initial_checkpoint = pair.checkpoint().unwrap();
        let initial_json = pair.save();

        // Program a 2-beat software transfer on lane 0 and a 1-beat transfer on lane 1.
        for (offset, value) in [
            (0x10u64, 15u64),
            (0x14, 8),
            (0x18, 64),
            (0x1c, 0x30000),
            (0x20, 0x30000),
            (0x24, 0),
            (0x28, u64::from(ENABLE | SOFTWARE | 0x100000 | 3)),
            (0x40, 7),
            (0x44, 24),
            (0x48, 96),
            (0x4c, 0x30000),
            (0x50, 0x30000),
            (0x54, 0),
            (0x58, u64::from(ENABLE | SOFTWARE | 0x100000 | 3)),
        ] {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            pair.write(&mut cx, base + offset, 4, value);
            assert!(cx.refusal().is_none(), "write {offset:#x}");
        }
        assert_parity(&mut pair, &mut host);

        // First beat: lane 0 is started (mid-transfer), lane 1 finishes and becomes exhausted.
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        pair.advance(&mut cx);
        assert!(cx.refusal().is_none());
        drop(cx);
        assert_eq!(fast[&0x00](0), Some(ENABLE | (1 << 16)));
        assert_eq!(fast[&0x10](0), Some(7));
        assert_eq!(fast[&0x40](0), None);
        assert_parity(&mut pair, &mut host);

        // Second beat: lane 0 finishes and becomes exhausted too.
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        pair.advance(&mut cx);
        assert!(cx.refusal().is_none());
        drop(cx);
        assert_eq!(fast[&0x10](0), None);
        assert_eq!(fast[&0x40](0), None);
        assert_parity(&mut pair, &mut host);

        let exhausted_checkpoint = pair.checkpoint().unwrap();

        // JSON restore returns to non-exhausted initial state.
        pair.restore(&initial_json).unwrap();
        assert_eq!(fast[&0x10](0), Some(0));
        assert_parity(&mut pair, &mut host);

        // Binary checkpoint restore returns to exhausted state.
        pair.restore_checkpoint(&exhausted_checkpoint).unwrap();
        assert_eq!(fast[&0x10](0), None);
        assert_eq!(fast[&0x40](0), None);
        assert_parity(&mut pair, &mut host);

        pair.restore_checkpoint(&initial_checkpoint).unwrap();
        assert_parity(&mut pair, &mut host);
    }
}
