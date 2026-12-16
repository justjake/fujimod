//! The mounted lens: power gate, ready line, link state machine, motion and
//! aperture ring.
use super::{CATALOG_BLOCK_BYTES, DescriptionTiming, IDENTIFICATION_BYTES, ReadCatalog, Spec};
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_parts_io::serial::{Frame, Wire};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

pub mod family {
    pub const SYNC: u16 = 0xff;
    pub const IDENTIFICATION: u16 = 0x14;
    /// Body identification write: its reply starts a bulk write of one
    /// 128-byte page. Not in `driven` because descriptions declare its
    /// reply payload; a description that does not declare it refuses as
    /// before, and a declared payload is answered unchanged.
    pub const BODY_IDENTIFICATION: u16 = 0x15;
    pub const PARAMETERS: u16 = 0x18;
    pub const STATUS: u16 = 0x20;
    /// Focus position.
    pub const FEEDBACK: u16 = 0x21;
    /// Aperture state: the code in the high byte, no fraction, flag clear.
    pub const APERTURE_STATE: u16 = 0x22;
    /// Focus state; answered with the focus position.
    pub const FOCUS_STATE: u16 = 0x23;
    /// Zoom state; the mount has no zoom-ring model, so step 0.
    pub const ZOOM_STATE: u16 = 0x24;
    pub const DETAIL_STATUS: u16 = 0x26;
    pub const APERTURE_RING: u16 = 0x30;
    pub const FOCUS_RING: u16 = 0x32;
    pub const STATE_REQUEST: u16 = 0x40;
    pub const FOCUS_SPEED: u16 = 0x54;
    pub const FOCUS_FLAGS: u16 = 0x55;
    pub const FOCUS_TARGET: u16 = 0x56;
    pub const FOCUS_DRIVE: u16 = 0x58;
    pub const APERTURE_TARGET: u16 = 0x60;
    pub const APERTURE_STEP: u16 = 0x61;
    pub const APERTURE_DRIVE: u16 = 0x62;
    /// Image stabilization mode of the body: 0 off, 1 continuous, 2 shooting only.
    pub const CONTROL20: u16 = 0x80;
    /// Second (extended) identification record, also a 128-byte bulk read.
    pub const EXTENDED_IDENTIFICATION: u16 = 0x96;
    pub const READ_CATALOG: u16 = 0xc0;
}
use family::*;

/// The byte a frame receives when the lens does not drive its output (off,
/// starting, or power lost during the frame): the receive line idles high.
pub const UNDRIVEN_BYTE: u16 = 0xff;

/// The lens power/reset inputs a connector drives.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pins {
    pub supplies: [Option<bool>; 2],
    pub reset_released: Option<bool>,
}
impl Pins {
    pub fn active(self) -> bool {
        self.supplies == [Some(true); 2] && self.reset_released == Some(true)
    }
    /// A connector that models one supply input and no separate reset.
    pub fn supplied(supplied: bool) -> Self {
        Self {
            supplies: [Some(supplied); 2],
            reset_released: Some(true),
        }
    }
}

/// Declared durations in board ticks, converted from the description's
/// microseconds once for the body's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timing {
    pub startup_ticks: u64,
    pub busy_ticks: u64,
    pub operation_ticks: u64,
}
impl Timing {
    pub fn ticks(us: u64, ticks_per_second: u64) -> Result<u64, String> {
        if ticks_per_second == 0 {
            return Err("X-mount lens needs a positive tick rate".into());
        }
        let ticks = (us as u128 * ticks_per_second as u128).div_ceil(1_000_000);
        let ticks = u64::try_from(ticks).map_err(|_| "X-mount lens timing overflow")?;
        if ticks == 0 {
            return Err("X-mount lens timing is shorter than one board tick".into());
        }
        Ok(ticks)
    }
    pub fn from_description(
        timing: DescriptionTiming,
        ticks_per_second: u64,
    ) -> Result<Self, String> {
        timing.validate()?;
        Ok(Self {
            startup_ticks: Self::ticks(timing.startup_us, ticks_per_second)?,
            busy_ticks: Self::ticks(timing.busy_us, ticks_per_second)?,
            operation_ticks: Self::ticks(timing.operation_us, ticks_per_second)?,
        })
    }
}

/// The lens power and ready levels observed together by a connector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinLevels {
    pub powered: bool,
    pub ready_high: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Packet(pub(crate) u32);
impl Packet {
    pub(crate) fn encode(payload: u16, family: u16, ack: bool) -> Self {
        let mut word = ((payload as u32) << 16) | ((family as u32) << 6);
        word |= u32::from(ack) << 15;
        let check = ([27, 22, 17, 12, 7]
            .iter()
            .map(|s| (word >> s) & 31)
            .sum::<u32>()
            + ((word >> 6) & 1))
            & 31;
        Self(word | (check << 1))
    }
    pub(crate) fn payload(self) -> u16 {
        (self.0 >> 16) as u16
    }
    pub(crate) fn family(self) -> u16 {
        ((self.0 & 0x7fc0) >> 6) as u16
    }
    pub(crate) fn ack(self) -> bool {
        self.0 & 0x8000 != 0
    }
    pub(crate) fn bytes(self) -> [u8; 4] {
        self.0.to_be_bytes()
    }
}

pub(crate) fn valid_word(word: u32) -> bool {
    let packet = Packet(word);
    word == 0
        || (word & 1 == 0
            && Packet::encode(packet.payload(), packet.family(), packet.ack()) == packet)
}

/// Families whose answers come from lens state, never from a declared payload.
pub(crate) fn driven(family: u16) -> bool {
    matches!(
        family,
        SYNC | PARAMETERS
            | IDENTIFICATION
            | EXTENDED_IDENTIFICATION
            | FEEDBACK
            | APERTURE_STATE
            | FOCUS_STATE
            | ZOOM_STATE
            | STATUS
            | DETAIL_STATUS
            | APERTURE_RING
            | FOCUS_RING
            | READ_CATALOG
            | STATE_REQUEST
            | FOCUS_SPEED
            | FOCUS_FLAGS
            | FOCUS_TARGET
            | FOCUS_DRIVE
            | APERTURE_TARGET
            | APERTURE_STEP
            | APERTURE_DRIVE
            | CONTROL20
    ) || echo_write(family)
}

/// Setting writes the model echoes and stores.
fn echo_write(family: u16) -> bool {
    matches!(family, 0x81..=0x82) || matches!(family, 0xa0..=0xaa)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Axis {
    min: i16,
    max: i16,
    initial: i16,
    units_per_ms: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Motion {
    from: i16,
    target: i16,
    start: u64,
    units_per_ms: u16,
}
impl Motion {
    fn at_rest(position: i16) -> Self {
        Self {
            from: position,
            target: position,
            start: 0,
            units_per_ms: 0,
        }
    }
    fn distance(self) -> u64 {
        self.from.abs_diff(self.target) as u64
    }
    fn end(self, ticks_per_second: u64) -> u64 {
        if self.units_per_ms == 0 {
            return self.start;
        }
        let ticks = (self.distance() as u128 * ticks_per_second as u128)
            .div_ceil(self.units_per_ms as u128 * 1000);
        self.start
            .saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX))
    }
    fn position(self, now: u64, ticks_per_second: u64) -> i16 {
        if self.units_per_ms == 0 || now >= self.end(ticks_per_second) {
            return self.target;
        }
        let moved = (now.saturating_sub(self.start) as u128 * self.units_per_ms as u128 * 1000
            / ticks_per_second as u128) as u64;
        let step = moved.min(self.distance()) as i16;
        if self.target >= self.from {
            self.from + step
        } else {
            self.from - step
        }
    }
    fn retarget(&mut self, now: u64, ticks_per_second: u64, target: i16, units_per_ms: u16) {
        let from = self.position(now, ticks_per_second);
        *self = Self {
            from,
            target,
            start: now,
            units_per_ms,
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Power {
    Off,
    Starting {
        at: u64,
    },
    Busy {
        until: u64,
    },
    /// Serving with the ready output held low for the whole power cycle.
    Ready,
    /// Serving with ready released high. `until` is the busy deadline that
    /// produced the rising edge, kept so a late tick still records it.
    Released {
        until: u64,
    },
}
impl Power {
    fn serving(self) -> bool {
        matches!(
            self,
            Self::Busy { .. } | Self::Ready | Self::Released { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    packet: u32,
    sequence: u8,
    #[serde(default)]
    catalog: Option<u16>,
}
const IDLE: Message = Message {
    packet: 0,
    sequence: 0,
    catalog: None,
};
const BULK_END: u16 = 0xffff;
const BULK_FINISH: u16 = 0xff00;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Source {
    Identification,
    Extended,
    Catalog { selector: u16 },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Phase {
    #[default]
    Header,
    Acknowledgment {
        received: u32,
        sent: Message,
    },
    Bulk {
        source: Source,
        next: u16,
    },
    /// Receiving a body identification page; `next` is the header the
    /// lens sends for the current transfer (`BULK_END` for the page,
    /// `BULK_FINISH` for the closing transfer) and `stored` records a
    /// page accepted in this session.
    BulkWrite {
        next: u16,
        stored: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    input: Vec<u8>,
    outgoing: Option<Message>,
    phase: Phase,
    replies: VecDeque<Message>,
    transmit_counter: u8,
    receive_counter: u8,
    frames: u64,
    identification_reads: u64,
    extended_reads: u64,
    catalog_reads: u64,
    #[serde(default)]
    body_identification: Vec<u8>,
    #[serde(default)]
    body_identification_writes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    pins: Pins,
    power: Power,
    epoch: u32,
    link: Link,
    focus: Motion,
    focus_speed: u16,
    aperture: Motion,
    operation_until: Option<u64>,
    settings: BTreeMap<u16, u16>,
    control20: Option<u16>,
    staged_control20: Option<u16>,
    /// The ring stop: 0 is A, 1 and above one third stop from the widest.
    aperture_ring: u16,
    aperture_ring_changed: bool,
    reported_focus: Option<i16>,
    logged: BTreeSet<u32>,
    /// Off the mount: the body's clocks reach no lens and read the idle line.
    #[serde(default)]
    detached: bool,
}

struct Unit {
    spec: Spec,
    timing: Timing,
    aperture_state: ApertureStateLayout,
    ticks_per_second: u64,
    discovery: bool,
    state: State,
    logs: Vec<String>,
}

impl Unit {
    fn new(
        spec: Spec,
        timing: Timing,
        aperture_state: ApertureStateLayout,
        ticks_per_second: u64,
        discovery: bool,
    ) -> Result<Self, String> {
        if ticks_per_second == 0 || timing.startup_ticks == 0 {
            return Err("X-mount lens startup time must be positive".into());
        }
        let state = Self::reset_state(
            &spec,
            0,
            Power::Off,
            BTreeSet::new(),
            0,
            false,
            Pins::default(),
        );
        Ok(Self {
            spec,
            timing,
            aperture_state,
            ticks_per_second,
            discovery,
            state,
            logs: vec![],
        })
    }
    fn reset_state(
        spec: &Spec,
        epoch: u32,
        power: Power,
        logged: BTreeSet<u32>,
        ring: u16,
        changed: bool,
        pins: Pins,
    ) -> State {
        State {
            pins,
            power,
            epoch,
            link: Link::default(),
            focus: Motion::at_rest(spec.motion.focus.initial),
            focus_speed: spec.motion.focus.units_per_ms,
            aperture: Motion::at_rest(spec.motion.aperture.initial),
            operation_until: None,
            settings: BTreeMap::new(),
            control20: None,
            staged_control20: None,
            aperture_ring: ring,
            aperture_ring_changed: changed,
            reported_focus: None,
            logged,
            detached: false,
        }
    }
    fn axis(&self, focus: bool) -> Axis {
        let axis = if focus {
            self.spec.motion.focus
        } else {
            self.spec.motion.aperture
        };
        Axis {
            min: axis.min,
            max: axis.max,
            initial: axis.initial,
            units_per_ms: axis.units_per_ms,
        }
    }
    fn ready_high(&self) -> bool {
        match self.state.power {
            Power::Off | Power::Starting { .. } => true,
            Power::Busy { .. } | Power::Ready => false,
            Power::Released { .. } => self.state.operation_until.is_none(),
        }
    }
    fn pin_levels(&self) -> PinLevels {
        PinLevels {
            powered: !matches!(self.state.power, Power::Off),
            ready_high: self.ready_high(),
        }
    }
    fn next(&self, now: u64, pins: Pins) -> Option<u64> {
        if pins != self.state.pins {
            return Some(now);
        }
        match self.state.power {
            Power::Starting { at } => Some(at),
            Power::Busy { until } => Some(until),
            Power::Ready => None,
            Power::Released { .. } => self.state.operation_until,
            Power::Off => None,
        }
        .map(|at| at.max(now))
    }
    fn tick(&mut self, now: u64, pins: Pins) {
        if pins != self.state.pins {
            let active = pins.active();
            let ring = (self.state.aperture_ring, self.state.aperture_ring_changed);
            if active != self.state.pins.active() {
                let epoch = self.state.epoch.wrapping_add(1);
                let logged = std::mem::take(&mut self.state.logged);
                let power = if active {
                    Power::Starting {
                        at: now.saturating_add(self.timing.startup_ticks),
                    }
                } else {
                    Power::Off
                };
                self.state =
                    Self::reset_state(&self.spec, epoch, power, logged, ring.0, ring.1, pins);
                self.logs.push(format!(
                    "x-mount lens ({}): supplies {}",
                    self.spec.name,
                    if active { "on" } else { "off" }
                ));
            } else {
                self.state.pins = pins;
            }
        }
        self.settle(now);
    }
    fn settle(&mut self, now: u64) {
        if let Power::Starting { at } = self.state.power
            && at <= now
        {
            self.state.power = if self.timing.busy_ticks == 0 {
                Power::Ready
            } else {
                Power::Busy {
                    until: at.saturating_add(self.timing.busy_ticks),
                }
            };
        }
        if let Power::Busy { until } = self.state.power
            && until <= now
        {
            self.state.power = Power::Released { until };
        }
        if self.state.operation_until.is_some_and(|until| until <= now) {
            self.state.operation_until = None;
        }
    }
    fn operation(&mut self, now: u64) {
        let tps = self.ticks_per_second;
        let end = self
            .state
            .focus
            .end(tps)
            .max(self.state.aperture.end(tps))
            .max(now.saturating_add(self.timing.operation_ticks));
        self.state.operation_until = Some(end);
    }
    fn move_focus(&mut self, now: u64, target: i32) {
        let axis = self.axis(true);
        let target = target.clamp(axis.min as i32, axis.max as i32) as i16;
        let speed = self.state.focus_speed;
        let from = self.focus_position(now);
        self.state
            .focus
            .retarget(now, self.ticks_per_second, target, speed);
        self.operation(now);
        self.log_once(EVENT_FIRST_FOCUS, || {
            format!("first focus move {from} -> {target}")
        });
    }
    fn move_aperture(&mut self, now: u64, target: i32) {
        let axis = self.axis(false);
        let target = target.clamp(axis.min as i32, axis.max as i32) as i16;
        let speed = axis.units_per_ms;
        self.state
            .aperture
            .retarget(now, self.ticks_per_second, target, speed);
        self.operation(now);
        self.log_once(EVENT_FIRST_APERTURE, || {
            format!("first aperture move -> {target}")
        });
    }
    fn focus_position(&self, now: u64) -> i16 {
        self.state.focus.position(now, self.ticks_per_second)
    }
    fn aperture_position(&self, now: u64) -> i16 {
        self.state.aperture.position(now, self.ticks_per_second)
    }
    fn log_once(&mut self, event: u32, line: impl FnOnce() -> String) {
        if self.state.logged.insert(event) {
            self.logs
                .push(format!("x-mount lens ({}): {}", self.spec.name, line()));
        }
    }
    fn catalog(&self, selector: u16) -> Option<&ReadCatalog> {
        self.spec
            .catalogs
            .iter()
            .find(|catalog| u16::from(catalog.selector) == selector)
    }
    fn declared(&self, family: u16) -> Option<u16> {
        self.spec
            .link
            .replies
            .iter()
            .find(|reply| reply.family == family)
            .map(|reply| reply.payload)
    }
    fn respond(&mut self, family: u16, payload: u16, now: u64) -> Result<Option<u16>, String> {
        if family == 0 {
            return Ok(None);
        }
        Ok(Some(match family {
            SYNC | IDENTIFICATION => 0,
            EXTENDED_IDENTIFICATION if self.spec.extended.is_some() => 0,
            EXTENDED_IDENTIFICATION => {
                return Err(format!(
                    "X-mount lens {} has no extended record for request {family:#04x}",
                    self.spec.name
                ));
            }
            PARAMETERS => self.spec.link.parameters,
            FEEDBACK | FOCUS_STATE => {
                let position = self.focus_position(now);
                self.state.reported_focus = Some(position);
                position as u16
            }
            APERTURE_STATE => {
                let index = self.aperture_position(now) as u16 & 0x3f;
                match self.aperture_state {
                    ApertureStateLayout::DriveField => index << 6,
                    ApertureStateLayout::StopByte => index << 8,
                }
            }
            ZOOM_STATE => 0,
            STATUS => {
                self.spec.link.status
                    | if self.state.aperture_ring_changed {
                        0x10
                    } else {
                        0
                    }
            }
            DETAIL_STATUS => self.spec.link.detail_status,
            APERTURE_RING => {
                self.state.aperture_ring_changed = false;
                self.state.aperture_ring
            }
            FOCUS_RING => self.spec.link.focus_ring,
            READ_CATALOG => self
                .catalog(payload)
                .map(ReadCatalog::word)
                .ok_or_else(|| {
                    format!(
                        "X-mount lens {} does not supply read catalog {payload}",
                        self.spec.name
                    )
                })?,
            CONTROL20 => {
                if payload > 2 {
                    return Err(format!(
                        "X-mount lens {} does not model control20 value {payload}",
                        self.spec.name
                    ));
                }
                self.state.staged_control20 = Some(payload);
                payload
            }
            STATE_REQUEST => {
                self.state.settings.insert(family, payload);
                self.operation(now);
                payload
            }
            FOCUS_SPEED => {
                self.state.focus_speed = if payload == 0 || payload == 0x7fff {
                    self.spec.motion.focus.units_per_ms
                } else {
                    (payload / 1000)
                        .max(1)
                        .min(self.spec.motion.focus.units_per_ms)
                };
                payload
            }
            FOCUS_FLAGS => {
                self.state.settings.insert(family, payload);
                payload
            }
            FOCUS_TARGET => {
                self.move_focus(now, payload as i16 as i32);
                payload
            }
            FOCUS_DRIVE => {
                let here = self.focus_position(now);
                self.move_focus(now, here as i32);
                payload
            }
            APERTURE_DRIVE => {
                self.move_aperture(now, ((payload & 0xfff) >> 6) as i32);
                payload
            }
            APERTURE_TARGET => {
                self.move_aperture(now, payload as i16 as i32);
                payload
            }
            APERTURE_STEP => {
                let target = self.state.aperture.target as i32 + payload as i16 as i32;
                self.move_aperture(now, target);
                payload
            }
            f if echo_write(f) => {
                self.state.settings.insert(f, payload);
                payload
            }
            f if self.declared(f).is_some() => {
                if self.spec.link.operation_families.contains(&f) {
                    self.operation(now);
                }
                self.declared(f).unwrap()
            }
            _ => {
                if self.discovery {
                    self.log_once(family as u32, || {
                        format!(
                            "discovery: request family {family:#05x} payload {payload:#06x} answered 0"
                        )
                    });
                    0
                } else {
                    return Err(format!(
                        "X-mount lens {} does not model request family {family:#05x} payload {payload:#06x}",
                        self.spec.name
                    ));
                }
            }
        }))
    }
    fn deliver(&mut self, received: u32, ack: u32, now: u64) -> Result<(), String> {
        if received == 0 {
            return Ok(());
        }
        let packet = Packet(received);
        // A tag belongs to the peer's queued normal header. It must match the
        // ordinal of this received message, not a count of SPI clocks.
        let tag = (Packet(ack).payload() >> 8) & 7;
        // The XP4/XP5 body models drive zero tags; a nonzero tag must still
        // name the received message.
        if tag != 0 && tag != u16::from(self.state.link.receive_counter) {
            return Err("X-mount acknowledgment has an unexpected message counter".into());
        }
        if let Some(payload) = self.respond(packet.family(), packet.payload(), now)? {
            let link = &mut self.state.link;
            link.replies.push_back(Message {
                packet: Packet::encode(payload, packet.family(), false).0,
                sequence: link.transmit_counter,
                catalog: (packet.family() == READ_CATALOG).then_some(packet.payload()),
            });
            link.transmit_counter = (link.transmit_counter + 1) & 7;
            if link.replies.len() > REPLY_LIMIT {
                link.replies.pop_front();
                self.log_once(EVENT_REPLY_OVERFLOW, || {
                    "body did not collect queued replies; oldest dropped".into()
                });
            }
        }
        self.state.link.receive_counter = (self.state.link.receive_counter + 1) & 7;
        if packet.family() == SYNC
            && let Some(value) = self.state.staged_control20.take()
        {
            self.state.control20 = Some(value);
        }
        Ok(())
    }
    fn bulk_geometry(&self, source: Source) -> (usize, u16) {
        match source {
            Source::Identification | Source::Extended => (IDENTIFICATION_BYTES, 1),
            Source::Catalog { selector } => (
                CATALOG_BLOCK_BYTES,
                self.catalog(selector).map_or(1, |catalog| {
                    (catalog.data.len() / CATALOG_BLOCK_BYTES) as u16
                }),
            ),
        }
    }
    fn bulk_data(&self, source: Source, block: u16, offset: usize) -> u8 {
        let (_, count) = self.bulk_geometry(source);
        let block = block.min(count.saturating_sub(1));
        match source {
            Source::Identification => self.spec.identification[offset],
            Source::Extended => self
                .spec
                .extended
                .as_ref()
                .map_or(0, |record| record[offset]),
            Source::Catalog { selector } => self.catalog(selector).map_or(0, |catalog| {
                let at = block as usize * CATALOG_BLOCK_BYTES + offset;
                catalog.data.get(at).copied().unwrap_or(0)
            }),
        }
    }
    fn bulk_byte(&self, source: Source, next: u16, index: usize) -> u8 {
        let (width, _) = self.bulk_geometry(source);
        let header = next.to_be_bytes();
        match index {
            0..=1 => header[index],
            i if i < width + 2 => self.bulk_data(source, next, i - 2),
            _ => (0..width).fold(header[0].wrapping_add(header[1]), |sum, i| {
                sum.wrapping_add(self.bulk_data(source, next, i))
            }),
        }
    }
    /// What the lens sends in a write transfer (the body's receive
    /// side), inferred from the read side's framing: the current
    /// header, then zeroes for the page and the same `0x5a` dummy a
    /// read transfer carries in place of a checksum. The transmit
    /// side is observed instead: the body sends block 0 plus the page
    /// and its wrapping sum, then `BULK_END` plus the same page and
    /// its sum. Whether the body checks these lens bytes is not
    /// known; it may ignore them.
    fn bulk_write_byte(next: u16, index: usize) -> u8 {
        let header = next.to_be_bytes();
        match index {
            0..=1 => header[index],
            i if i < IDENTIFICATION_BYTES + 2 => 0,
            _ => 0x5a,
        }
    }
    fn accept(&mut self, byte: u8, now: u64) -> Result<u8, String> {
        self.settle(now);
        self.state.link.frames = self.state.link.frames.wrapping_add(1);
        Ok(match self.state.link.phase.clone() {
            Phase::Header => self.header_byte(byte, now),
            Phase::Acknowledgment { received, sent } => {
                let index = self.state.link.input.len();
                let reply = Packet::encode(
                    0x0800 | ((sent.sequence as u16) << 8),
                    Packet(received).family(),
                    true,
                )
                .bytes()[index];
                self.state.link.input.push(byte);
                if self.state.link.input.len() == 4 {
                    let word =
                        u32::from_be_bytes(self.state.link.input.as_slice().try_into().unwrap());
                    self.state.link.input.clear();
                    if !valid_word(word) {
                        self.log_once(EVENT_BAD_FRAME, || {
                            format!("invalid acknowledgment {word:08x}; resynchronized")
                        });
                    } else if word != 0 && !Packet(word).ack() {
                        self.log_once(EVENT_OUT_OF_PHASE, || {
                            format!("header {word:08x} in the acknowledgment phase")
                        });
                    }
                    self.deliver(received, word, now)?;
                    let source = if word != 0 && valid_word(word) && !Packet(word).ack() {
                        None
                    } else if sent.packet != 0 {
                        match Packet(sent.packet).family() {
                            IDENTIFICATION => Some(Source::Identification),
                            EXTENDED_IDENTIFICATION => Some(Source::Extended),
                            READ_CATALOG => {
                                sent.catalog.map(|selector| Source::Catalog { selector })
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let bulk_write = !(word != 0 && valid_word(word) && !Packet(word).ack())
                        && sent.packet != 0
                        && Packet(sent.packet).family() == BODY_IDENTIFICATION;
                    self.state.link.phase = if word != 0 && valid_word(word) && !Packet(word).ack()
                    {
                        Phase::Acknowledgment {
                            received: word,
                            sent: IDLE,
                        }
                    } else if bulk_write {
                        Phase::BulkWrite {
                            next: BULK_END,
                            stored: false,
                        }
                    } else if let Some(source) = source {
                        Phase::Bulk { source, next: 0 }
                    } else {
                        Phase::Header
                    };
                    let _ = word;
                }
                reply
            }
            Phase::Bulk { source, next } => {
                let index = self.state.link.input.len();
                let (width, count) = self.bulk_geometry(source);
                let out = self.bulk_byte(source, next, index);
                self.state.link.input.push(byte);
                if self.state.link.input.len() == width + 3 {
                    let request =
                        u16::from_be_bytes([self.state.link.input[0], self.state.link.input[1]]);
                    self.state.link.input.clear();
                    match request {
                        BULK_FINISH => {
                            self.state.link.phase = Phase::Header;
                            match source {
                                Source::Identification => self.state.link.identification_reads += 1,
                                Source::Extended => self.state.link.extended_reads += 1,
                                Source::Catalog { .. } => self.state.link.catalog_reads += 1,
                            }
                        }
                        block if block < count => {
                            self.state.link.phase = Phase::Bulk {
                                source,
                                next: block,
                            };
                        }
                        other => {
                            if other != BULK_END {
                                self.log_once(EVENT_BULK_ABORT, || {
                                    format!(
                                        "bulk request for block {other:#06x} beyond {count} blocks"
                                    )
                                });
                            }
                            self.state.link.phase = Phase::Bulk {
                                source,
                                next: BULK_END,
                            };
                        }
                    }
                }
                out
            }
            Phase::BulkWrite { next, stored } => {
                let index = self.state.link.input.len();
                let out = Self::bulk_write_byte(next, index);
                self.state.link.input.push(byte);
                if self.state.link.input.len() == IDENTIFICATION_BYTES + 3 {
                    let chunk: Vec<u8> = self.state.link.input.drain(..).collect();
                    if next == BULK_END {
                        // The page transfer, as observed on the body
                        // transmit side: block 0, the page, and the
                        // wrapping sum over header and page. A page
                        // that fails either check is not stored, but
                        // the session still closes so the body is not
                        // stranded mid-transfer.
                        let block = u16::from_be_bytes([chunk[0], chunk[1]]);
                        let expected = chunk[..IDENTIFICATION_BYTES + 2]
                            .iter()
                            .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
                        let accepted = block == 0 && chunk[IDENTIFICATION_BYTES + 2] == expected;
                        if accepted {
                            self.state.link.body_identification =
                                chunk[2..IDENTIFICATION_BYTES + 2].to_vec();
                        } else {
                            self.log_once(EVENT_BULK_WRITE, || {
                                "body identification page refused; not stored".into()
                            });
                        }
                        self.state.link.phase = Phase::BulkWrite {
                            next: BULK_FINISH,
                            stored: accepted,
                        };
                    } else {
                        // The closing transfer: observed on the body
                        // transmit side as the same page resent under
                        // `BULK_END` with its wrapping sum, while the
                        // lens receive-side reply above sends the
                        // `BULK_FINISH` header with dummy bytes. Its
                        // contents are not checked and carry no page
                        // to store; the session just closes.
                        if stored {
                            self.state.link.body_identification_writes += 1;
                        }
                        self.state.link.phase = Phase::Header;
                    }
                }
                out
            }
        })
    }
    fn header_byte(&mut self, byte: u8, _now: u64) -> u8 {
        let index = self.state.link.input.len();
        if index == 0 {
            let next = self.state.link.replies.pop_front().unwrap_or(IDLE);
            self.state.link.outgoing = Some(next);
        }
        let sent = self.state.link.outgoing.unwrap_or(IDLE);
        let out = sent.packet.to_be_bytes()[index];
        self.state.link.input.push(byte);
        if self.state.link.input.len() == 4 {
            let word = u32::from_be_bytes(self.state.link.input.as_slice().try_into().unwrap());
            self.state.link.input.clear();
            self.state.link.outgoing = None;
            if !valid_word(word) || Packet(word).ack() {
                if valid_word(word) {
                    self.log_once(EVENT_OUT_OF_PHASE, || {
                        format!("acknowledgment {word:08x} in the header phase")
                    });
                } else {
                    self.log_once(EVENT_BAD_FRAME, || {
                        format!("invalid header {word:08x}; resynchronized")
                    });
                }
                if sent.packet != 0 {
                    self.state.link.replies.push_front(sent);
                }
            } else {
                self.state.link.phase = Phase::Acknowledgment {
                    received: word,
                    sent,
                };
            }
        }
        out
    }
}

const REPLY_LIMIT: usize = 8;
const EVENT_BAD_FRAME: u32 = 0x1_0000;
const EVENT_OUT_OF_PHASE: u32 = 0x1_0001;
const EVENT_BULK_ABORT: u32 = 0x1_0002;
const EVENT_NOT_SERVING: u32 = 0x1_0003;
const EVENT_REPLY_OVERFLOW: u32 = 0x1_0004;
const EVENT_BULK_WRITE: u32 = 0x1_0005;
const EVENT_FIRST_FOCUS: u32 = 0x1_0006;
const EVENT_FIRST_APERTURE: u32 = 0x1_0007;

/// Where an APERTURE_STATE reply carries the iris stop index. The lens answers
/// the same request on every body; which layout a body's firmware decodes is
/// the host's declaration, because the body-side setting that selects it on a
/// real lens is not located.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApertureStateLayout {
    /// The index in APERTURE_DRIVE's six-bit field (bit 6). The X-E2 4.11
    /// compares the state it reads with the drive target it set.
    DriveField,
    /// The index in the high byte, a fraction in the low byte. X-M5 1.30
    /// 0x01685c48 and X-T5 4.31 take the stop from the reply's high byte.
    StopByte,
}

/// The serial token of a frame begun with no lens on the mount.
const DETACHED_TOKEN: u64 = u64::MAX;

#[derive(Clone)]
pub struct Port(Arc<Mutex<Unit>>);

impl Port {
    /// Build a lens with body-side timing, answering APERTURE_STATE in the
    /// layout the body decodes.
    pub fn with_timing(
        spec: Spec,
        timing: Timing,
        aperture_state: ApertureStateLayout,
        ticks_per_second: u64,
    ) -> Result<Self, String> {
        spec.validate()?;
        Ok(Self(Arc::new(Mutex::new(Unit::new(
            spec,
            timing,
            aperture_state,
            ticks_per_second,
            false,
        )?))))
    }
    /// Put another lens in this port's place, unpowered, keeping the body-side
    /// layout, rate and discovery setting. Every clone of the port, such as the
    /// serial wire, then talks to the new lens.
    pub fn replace(&self, spec: Spec) -> Result<(), String> {
        spec.validate()?;
        let mut unit = self.0.lock().unwrap();
        let timing = Timing::from_description(spec.timing, unit.ticks_per_second)?;
        *unit = Unit::new(
            spec,
            timing,
            unit.aperture_state,
            unit.ticks_per_second,
            unit.discovery,
        )?;
        Ok(())
    }
    /// Take the lens off the mount: it loses power, and until a lens is fitted
    /// with `replace` the body's clocks read the idle line.
    pub fn detach(&self) -> Result<(), String> {
        let spec = self.0.lock().unwrap().spec.clone();
        self.replace(spec)?;
        self.0.lock().unwrap().state.detached = true;
        Ok(())
    }
    /// Answer every undeclared request with zero and log it, as discovery mode
    /// treats other unmodeled hardware.
    pub fn set_discovery(&self, discovery: bool) {
        self.0.lock().unwrap().discovery = discovery;
    }
    pub fn name(&self) -> String {
        self.0.lock().unwrap().spec.name.clone()
    }
    pub fn next_event_tick(&self, now: u64, pins: Pins) -> Option<u64> {
        self.0.lock().unwrap().next(now, pins)
    }
    pub fn tick(&self, now: u64, pins: Pins) {
        self.0.lock().unwrap().tick(now, pins)
    }
    pub fn pin_levels_and_deadline(&self, now: u64, supplied: bool) -> (PinLevels, Option<u64>) {
        let unit = self.0.lock().unwrap();
        let pins = Pins::supplied(supplied);
        (unit.pin_levels(), unit.next(now, pins))
    }
    pub fn advance_pin_levels(&self, now: u64, supplied: bool) -> PinLevels {
        let mut unit = self.0.lock().unwrap();
        unit.tick(now, Pins::supplied(supplied));
        unit.pin_levels()
    }
    pub fn powered(&self) -> bool {
        !matches!(self.0.lock().unwrap().state.power, Power::Off)
    }
    pub fn serving(&self) -> bool {
        self.0.lock().unwrap().state.power.serving()
    }
    pub fn ready_high(&self) -> bool {
        self.0.lock().unwrap().ready_high()
    }
    /// When the ready pad can rise once its current busy period ends.
    pub fn ready_release_tick(&self) -> Option<u64> {
        let unit = self.0.lock().unwrap();
        match unit.state.power {
            Power::Off | Power::Starting { .. } | Power::Ready => None,
            Power::Busy { until } => Some(until.max(unit.state.operation_until.unwrap_or(0))),
            Power::Released { .. } => unit.state.operation_until,
        }
    }
    /// Focus position and target at `now`.
    pub fn focus(&self, now: u64) -> (i16, i16) {
        let unit = self.0.lock().unwrap();
        (
            unit.state.focus.position(now, unit.ticks_per_second),
            unit.state.focus.target,
        )
    }
    pub fn reported_focus(&self) -> Option<i16> {
        self.0.lock().unwrap().state.reported_focus
    }
    pub fn focus_range(&self) -> (i16, i16) {
        let unit = self.0.lock().unwrap();
        (unit.spec.motion.focus.min, unit.spec.motion.focus.max)
    }
    pub fn defocus_circle_um(&self) -> Option<u32> {
        self.0.lock().unwrap().spec.defocus_circle_um()
    }
    /// Aperture stop code and target at `now`.
    pub fn aperture(&self, now: u64) -> (i16, i16) {
        let unit = self.0.lock().unwrap();
        (
            unit.state.aperture.position(now, unit.ticks_per_second),
            unit.state.aperture.target,
        )
    }
    /// Move the physical ring to the stop for an F-number in tenths (0 is A).
    /// The lens refuses a stop it does not have.
    pub fn set_aperture_ring(&self, f_tenths: u16) -> Result<(), String> {
        let mut unit = self.0.lock().unwrap();
        let stop = unit.spec.ring_stop(f_tenths)?;
        if unit.state.aperture_ring != stop {
            unit.state.aperture_ring = stop;
            unit.state.aperture_ring_changed = true;
        }
        Ok(())
    }
    /// The ring stop: 0 is A, 1 and above one third stop from the widest.
    pub fn aperture_ring(&self) -> u16 {
        self.0.lock().unwrap().state.aperture_ring
    }
    /// The F-numbers of the ring's manual stops, from the widest.
    pub fn aperture_ring_stops(&self) -> Vec<u16> {
        self.0.lock().unwrap().spec.ring_stops()
    }
    pub fn identification_reads(&self) -> u64 {
        self.0.lock().unwrap().state.link.identification_reads
    }
    pub fn extended_reads(&self) -> u64 {
        self.0.lock().unwrap().state.link.extended_reads
    }
    pub fn catalog_reads(&self) -> u64 {
        self.0.lock().unwrap().state.link.catalog_reads
    }
    /// Completed body identification writes.
    pub fn body_identification_writes(&self) -> u64 {
        self.0.lock().unwrap().state.link.body_identification_writes
    }
    /// The last accepted body identification page, when one was stored.
    pub fn body_identification(&self) -> Option<Vec<u8>> {
        let record = self
            .0
            .lock()
            .unwrap()
            .state
            .link
            .body_identification
            .clone();
        (!record.is_empty()).then_some(record)
    }
    pub fn take_logs(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().logs)
    }
}

fn validate_state(unit: &Unit, state: &State) -> Result<(), String> {
    let link = &state.link;
    let bad_motion = |m: Motion, axis: Axis| {
        !(axis.min..=axis.max).contains(&m.from) || !(axis.min..=axis.max).contains(&m.target)
    };
    if link.transmit_counter > 7
        || link.receive_counter > 7
        || state.control20.is_some_and(|value| value > 2)
        || state.staged_control20.is_some_and(|value| value > 2)
        || link.replies.len() > REPLY_LIMIT
        || link
            .replies
            .iter()
            .any(|m| m.sequence > 7 || !valid_word(m.packet))
        || bad_motion(state.focus, unit.axis(true))
        || bad_motion(state.aperture, unit.axis(false))
        || matches!(state.power, Power::Off)
            && (link.frames != 0 || state.operation_until.is_some())
        || (matches!(state.power, Power::Off) != !state.pins.active())
        || state.aperture_ring > unit.spec.ring_stops().len() as u16
        || !(link.body_identification.is_empty()
            || link.body_identification.len() == IDENTIFICATION_BYTES)
    {
        return Err("invalid X-mount lens checkpoint".into());
    }
    match &link.phase {
        Phase::Header
            if link.input.len() <= 3 && link.outgoing.is_some() == !link.input.is_empty() => {}
        Phase::Acknowledgment { received, sent }
            if link.input.len() <= 3
                && link.outgoing.is_none()
                && valid_word(*received)
                && valid_word(sent.packet) => {}
        Phase::Bulk { source, next }
            if (*next < unit.bulk_geometry(*source).1 || *next == BULK_END)
                && link.input.len() < unit.bulk_geometry(*source).0 + 3
                && link.outgoing.is_none() => {}
        Phase::BulkWrite { next, stored }
            if ((*next == BULK_END && !*stored)
                || (*next == BULK_FINISH
                    && (!*stored || link.body_identification.len() == IDENTIFICATION_BYTES)))
                && link.input.len() < IDENTIFICATION_BYTES + 3
                && link.outgoing.is_none() => {}
        _ => return Err("invalid X-mount lens link phase checkpoint".into()),
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    spec: Spec,
    timing: Timing,
    ticks_per_second: u64,
    discovery: bool,
    state: State,
}
const KIND: &str = "x-mount-lens";

impl Wire for Port {
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        let unit = self.0.lock().unwrap();
        Checkpoint::encode(
            KIND,
            &Saved {
                spec: unit.spec.clone(),
                timing: unit.timing,
                ticks_per_second: unit.ticks_per_second,
                discovery: unit.discovery,
                state: unit.state.clone(),
            },
        )
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let candidate: Saved = saved.decode(KIND)?;
        let unit = self.0.lock().unwrap();
        if candidate.spec != unit.spec
            || candidate.timing != unit.timing
            || candidate.ticks_per_second != unit.ticks_per_second
            || candidate.discovery != unit.discovery
            || !saved.children().is_empty()
            || !saved.blobs().is_empty()
        {
            return Err("X-mount lens checkpoint differs from its declared lens".into());
        }
        validate_state(&unit, &candidate.state)
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let candidate: Saved = saved.decode(KIND)?;
        let mut unit = self.0.lock().unwrap();
        unit.state = candidate.state;
        unit.logs.clear();
        Ok(())
    }
    fn validate_pending(&self, saved: &Checkpoint, token: u64, frame: Frame) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let candidate: Saved = saved.decode(KIND)?;
        if frame.bits != 8 || frame.mode != 3 {
            return Err("X-mount lens pending frame must be 8-bit SPI mode 3".into());
        }
        if candidate.state.power.serving()
            && token >> 32 == candidate.state.epoch as u64
            && token & u32::MAX as u64 != candidate.state.link.frames & u32::MAX as u64
        {
            return Err("X-mount lens pending serial token differs".into());
        }
        Ok(())
    }
    fn begin(&mut self, frame: Frame) -> Result<u64, String> {
        if frame.bits != 8 || frame.mode != 3 {
            return Err("X-mount lens requires byte-wide SPI mode 3".into());
        }
        let unit = self.0.lock().unwrap();
        if unit.state.detached {
            return Ok(DETACHED_TOKEN);
        }
        if !unit.state.power.serving() {
            return Err("X-mount lens is not powered and ready".into());
        }
        Ok(((unit.state.epoch as u64) << 32) | (unit.state.link.frames & u32::MAX as u64))
    }
    fn finish(&mut self, token: u64, frame: Frame, now: u64) -> Result<u16, String> {
        let mut unit = self.0.lock().unwrap();
        if unit.state.detached || token == DETACHED_TOKEN {
            // No lens on the mount, or it was taken off while the byte shifted.
            return Ok(UNDRIVEN_BYTE);
        }
        unit.settle(now);
        if token >> 32 != unit.state.epoch as u64 {
            // The camera cut power or held reset while the byte shifted: the
            // controller still clocks it and receives the undriven line.
            return Ok(UNDRIVEN_BYTE);
        }
        if token & u32::MAX as u64 != unit.state.link.frames & u32::MAX as u64 {
            return Err("X-mount lens pending serial token differs".into());
        }
        if !unit.state.power.serving() {
            unit.log_once(EVENT_NOT_SERVING, || {
                "body clocked a frame before the lens was ready; answered 0xff".into()
            });
            return Ok(UNDRIVEN_BYTE);
        }
        if frame.bits != 8 || frame.mode != 3 || frame.word > 255 {
            return Err("X-mount lens requires byte-wide SPI mode 3".into());
        }
        let before = unit.state.clone();
        match unit.accept(frame.word as u8, now) {
            Ok(value) => Ok(value as u16),
            Err(error) => {
                unit.state = before;
                Err(error)
            }
        }
    }
    fn save(&self) -> Value {
        let unit = self.0.lock().unwrap();
        json!({
            "kind": KIND,
            "spec": unit.spec,
            "timing": unit.timing,
            "ticks_per_second": unit.ticks_per_second,
            "discovery": unit.discovery,
            "state": unit.state,
        })
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let unit = self.0.lock().unwrap();
        if value["kind"] != KIND
            || value["spec"] != json!(unit.spec)
            || value["timing"] != json!(unit.timing)
            || value["ticks_per_second"] != json!(unit.ticks_per_second)
            || value["discovery"] != json!(unit.discovery)
        {
            return Err("X-mount lens checkpoint differs from its declared lens".into());
        }
        let state: State =
            serde_json::from_value(value["state"].clone()).map_err(|e| e.to_string())?;
        validate_state(&unit, &state)?;
        drop(unit);
        let mut unit = self.0.lock().unwrap();
        unit.state = state;
        unit.logs.clear();
        Ok(())
    }
}

impl fujimod_emulator_devices::capability::LensApertureRing for Port {
    fn aperture_ring(&self) -> Result<u16, String> {
        Ok(Port::aperture_ring(self))
    }
    fn set_aperture_ring(&mut self, f_tenths: u16) -> Result<(), String> {
        Port::set_aperture_ring(self, f_tenths)
    }
}
