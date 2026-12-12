//! XP5 polled SPI controller. GPIO selection routes wire frames to attached
//! parts; FIFO readiness follows serial clock edges on the guest timeline.
use fujimod_emulator_devices::bus::FastReadWord;
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::xp5::pins::SharedPins;
use fujimod_emulator_devices::xp5::power_rail::PowerRail;
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_parts_io::serial::{Endpoint, Frame};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Status while a word is shifting: busy, no FIFO flags.
const STATUS_BUSY: u32 = 0x10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Select {
    pub port: usize,
    pub pin: usize,
    pub active_high: bool,
}
impl Select {
    /// Whether the select line is at its active level. A driven pin gives its output latch; a pin
    /// whose driver is off (the port reset by a power-down) leaves the line at its external level,
    /// the pad input.
    pub fn active(self, pins: &fujimod_emulator_devices::xp5::pins::Pins) -> bool {
        let level = match pins.output_enabled(self.port, self.pin) {
            Some(false) => pins.level(self.port, self.pin),
            Some(true) | None => pins.output_level(self.port, self.pin),
        };
        (level != 0) == self.active_high
    }
}
pub struct Attachment {
    select: Select,
    endpoint: Box<dyn Endpoint>,
}
impl Attachment {
    pub fn new(select: Select, endpoint: Box<dyn Endpoint>) -> Self {
        Self { select, endpoint }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct WireState {
    generation: u64,
    last_endpoint: Option<usize>,
    last_epoch: u64,
    active: Option<WireFrame>,
    /// Frames shifted while no part was selected.
    #[serde(default)]
    unselected_frames: u64,
}
#[derive(Serialize, Deserialize)]
struct WireFrame {
    /// The selected part; none: the frame shifts with every select idle.
    endpoint: Option<usize>,
    epoch: u64,
    frame: Frame,
}
/// GPIO chip selection and attached part traffic for the common serial engine.
pub struct GpioWire {
    pins: SharedPins,
    attachments: Vec<Attachment>,
    state: WireState,
}
fn attachment_checkpoints(attachments: &[Attachment]) -> Result<Vec<Checkpoint>, String> {
    attachments
        .iter()
        .map(|part| part.endpoint.checkpoint())
        .collect()
}

fn validate_attachments(
    attachments: &[Attachment],
    selects: &[Select],
    saved: &[Checkpoint],
) -> Result<(), String> {
    if selects
        .iter()
        .copied()
        .ne(attachments.iter().map(|part| part.select))
        || saved.len() != attachments.len()
    {
        return Err("SPI checkpoint endpoint wiring differs".into());
    }
    for (part, state) in attachments.iter().zip(saved) {
        part.endpoint.validate_checkpoint(state)?;
    }
    Ok(())
}

impl GpioWire {
    pub fn new(pins: SharedPins, attachments: Vec<Attachment>) -> Result<Self, String> {
        if attachments.is_empty()
            || attachments.iter().enumerate().any(|(i, a)| {
                a.select.port >= 20
                    || a.select.pin >= 16
                    || attachments[..i]
                        .iter()
                        .any(|b| b.select.port == a.select.port && b.select.pin == a.select.pin)
            })
        {
            return Err("GPIO serial wire requires distinct valid chip selects".into());
        }
        Ok(Self {
            pins,
            attachments,
            state: WireState::default(),
        })
    }
}
/// Each attached part's select line and the port's output latch, for a refused frame.
fn select_report(
    attachments: &[Attachment],
    pins: &fujimod_emulator_devices::xp5::pins::Pins,
) -> String {
    attachments
        .iter()
        .map(|part| {
            let Select {
                port,
                pin,
                active_high,
            } = part.select;
            let latch = (0..16).fold(0u32, |word, bit| {
                word | (pins.output_level(port, bit) << bit)
            });
            format!(
                "{} on port {port} pin {pin} {}: {}, port latch {latch:#06x}",
                part.endpoint.name(),
                if active_high {
                    "active high"
                } else {
                    "active low"
                },
                if part.select.active(pins) {
                    "selected"
                } else {
                    "idle"
                },
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

impl GpioWire {
    /// Begin shifting `frame` to `endpoint` (none: to no part).
    fn start(&mut self, endpoint: Option<usize>, epoch: u64, frame: Frame) -> Result<u64, String> {
        self.state.generation = self
            .state
            .generation
            .checked_add(1)
            .ok_or("serial token overflow")?;
        if endpoint.is_some() {
            self.state.last_epoch = epoch;
        }
        self.state.active = Some(WireFrame {
            endpoint,
            epoch,
            frame,
        });
        Ok(self.state.generation)
    }
}

impl fujimod_emulator_parts_io::serial::Wire for GpioWire {
    fn begin(&mut self, frame: Frame) -> Result<u64, String> {
        if self.state.active.is_some() {
            return Err("serial wire already shifting".into());
        }
        let pins = self.pins.lock().map_err(|_| "GPIO pins poisoned")?;
        let selected: Vec<_> = self
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, a)| a.select.active(&pins))
            .map(|(i, _)| i)
            .collect();
        let endpoint = match selected.as_slice() {
            [endpoint] => *endpoint,
            [] => {
                // No part listens: the controller still clocks the frame out, and the
                // undriven receive line reads low.
                drop(pins);
                return self.start(None, 0, frame);
            }
            _ => {
                return Err(format!(
                    "serial wire allows at most one selected part ({})",
                    select_report(&self.attachments, &pins)
                ));
            }
        };
        let select = self.attachments[endpoint].select;
        let epoch = pins.output_rising_edges(select.port, select.pin);
        drop(pins);
        if self.state.last_endpoint != Some(endpoint) || self.state.last_epoch != epoch {
            self.attachments[endpoint].endpoint.reset_transaction();
        }
        self.attachments[endpoint].endpoint.validate(frame)?;
        self.state.last_endpoint = Some(endpoint);
        self.start(Some(endpoint), epoch, frame)
    }
    fn finish(&mut self, token: u64, frame: Frame, now: u64) -> Result<u16, String> {
        let active = self
            .state
            .active
            .as_ref()
            .ok_or("serial wire has no active frame")?;
        if token != self.state.generation || frame != active.frame {
            return Err("serial frame token differs".into());
        }
        let pins = self.pins.lock().map_err(|_| "GPIO pins poisoned")?;
        let changed = match active.endpoint {
            Some(endpoint) => {
                let select = self.attachments[endpoint].select;
                !select.active(&pins)
                    || pins.output_rising_edges(select.port, select.pin) != active.epoch
            }
            None => self
                .attachments
                .iter()
                .any(|part| part.select.active(&pins)),
        };
        drop(pins);
        let endpoint = self.state.active.take().and_then(|frame| frame.endpoint);
        if changed {
            return Err("serial chip select changed before the final edge".into());
        }
        match endpoint {
            Some(endpoint) => Ok(self.attachments[endpoint].endpoint.transfer(frame, now)),
            None => {
                self.state.unselected_frames += 1;
                Ok(0)
            }
        }
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        let selects: Vec<_> = self.attachments.iter().map(|part| part.select).collect();
        Ok(
            Checkpoint::encode("gpio-serial-wire", &(&self.state, selects))?
                .with_children(attachment_checkpoints(&self.attachments)?),
        )
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let (state, selects): (WireState, Vec<Select>) = saved.decode("gpio-serial-wire")?;
        validate_attachments(&self.attachments, &selects, saved.children())?;
        let count = self.attachments.len();
        if state.last_endpoint.is_some_and(|index| index >= count)
            || state.active.as_ref().is_some_and(|frame| {
                state.generation == 0
                    || frame.endpoint.is_some_and(|endpoint| {
                        endpoint >= count
                            || state.last_endpoint != Some(endpoint)
                            || state.last_epoch != frame.epoch
                    })
            })
        {
            return Err("invalid serial wire checkpoint".into());
        }
        Ok(())
    }
    fn validate_pending(&self, saved: &Checkpoint, token: u64, frame: Frame) -> Result<(), String> {
        let (state, _): (WireState, Vec<Select>) = saved.decode("gpio-serial-wire")?;
        if state.generation != token || !state.active.is_some_and(|active| active.frame == frame) {
            return Err("PL022 pending frame differs from its GPIO serial wire".into());
        }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let (state, _): (WireState, Vec<Select>) = saved.decode("gpio-serial-wire")?;
        for (part, checkpoint) in self.attachments.iter_mut().zip(saved.children()) {
            part.endpoint.restore_checkpoint(checkpoint)?;
        }
        self.state = state;
        Ok(())
    }
    fn save(&self) -> Value {
        json!({"state":self.state,"parts":self.attachments.iter().map(|a|json!({"select":a.select,"kind":a.endpoint.name(),"state":a.endpoint.save()})).collect::<Vec<_>>()})
    }
    fn restore(&mut self, v: &Value) -> Result<(), String> {
        let state: WireState =
            serde_json::from_value(v["state"].clone()).map_err(|e| e.to_string())?;
        let parts = v["parts"]
            .as_array()
            .filter(|p| p.len() == self.attachments.len())
            .ok_or("serial wire layout differs")?;
        if state.last_endpoint.is_some_and(|i| i >= parts.len())
            || state.active.as_ref().is_some_and(|p| {
                state.generation == 0
                    || p.endpoint.is_some_and(|endpoint| {
                        endpoint >= parts.len()
                            || state.last_endpoint != Some(endpoint)
                            || state.last_epoch != p.epoch
                    })
            })
        {
            return Err("invalid serial wire checkpoint".into());
        }
        for (a, p) in self.attachments.iter().zip(parts) {
            if p["select"] != json!(a.select) || p["kind"] != a.endpoint.name() {
                return Err("serial part wiring differs".into());
            }
        }
        let previous: Vec<_> = self.attachments.iter().map(|a| a.endpoint.save()).collect();
        let result = (|| {
            for (a, p) in self.attachments.iter_mut().zip(parts) {
                a.endpoint.restore(&p["state"])?;
            }
            if let Some(p) = &state.active
                && let Some(endpoint) = p.endpoint
            {
                self.attachments[endpoint].endpoint.validate(p.frame)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            for (a, p) in self.attachments.iter_mut().zip(previous) {
                a.endpoint.restore(&p)?;
            }
            return Err(error);
        }
        self.state = state;
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    at: u64,
    token: u64,
    endpoint: usize,
    cs_epoch: u64,
    word: u16,
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    control: u32,
    enable: u32,
    divider: u32,
    irq_enable: u32,
    causes: u32,
    rx: Option<u16>,
    pending: Option<Pending>,
    generation: u64,
    last_endpoint: Option<usize>,
    last_cs_epoch: u64,
}
pub struct Spi {
    base: u64,
    state: State,
    pins: SharedPins,
    source_hz: u64,
    attachments: Vec<Attachment>,
    power: Option<PowerRail>,
    /// Guest tick of the shifting word's last clock edge, 0 when idle. It
    /// publishes the status register's busy interval: until that edge the
    /// status reads busy whatever the guest does, so an interactive CPU may
    /// answer polls without the owner. It is derived from `state.pending`.
    shifting_until: Arc<AtomicU64>,
}
impl Spi {
    fn publish(&self) {
        let at = self.state.pending.as_ref().map_or(0, |p| p.at);
        self.shifting_until.store(at, Ordering::Release);
    }
    fn validate_state(&self, decoded: &State) -> Result<(), String> {
        if decoded
            .last_endpoint
            .is_some_and(|i| i >= self.attachments.len())
            || decoded.pending.as_ref().is_some_and(|p| {
                p.endpoint >= self.attachments.len() || p.token != decoded.generation
            })
            || decoded.rx.is_some() && decoded.pending.is_some()
            || decoded.control & !0xffcf != 0
            || decoded.control != 0 && decoded.control & 15 < 3
            || decoded.enable & !0xa != 0
            || decoded.divider != 0
                && (!(2..=254).contains(&decoded.divider) || decoded.divider & 1 != 0)
            || decoded.irq_enable & !3 != 0
            || decoded.causes != 0
        {
            return Err("invalid SPI checkpoint transfer state".into());
        }
        if decoded.pending.is_some() && (decoded.enable & 2 == 0 || decoded.divider == 0) {
            return Err("SPI checkpoint has a transfer without a serial clock".into());
        }
        Ok(())
    }

    pub fn new(
        base: u64,
        pins: SharedPins,
        source_hz: u64,
        attachments: Vec<Attachment>,
    ) -> Result<Self, String> {
        if source_hz == 0
            || attachments.iter().enumerate().any(|(i, a)| {
                a.select.port >= 20
                    || a.select.pin >= 16
                    || attachments[..i]
                        .iter()
                        .any(|b| b.select.port == a.select.port && b.select.pin == a.select.pin)
            })
        {
            return Err("SPI requires a source clock and distinct valid GPIO chip selects".into());
        }
        Ok(Self {
            base,
            state: State::default(),
            pins,
            source_hz,
            attachments,
            power: None,
            shifting_until: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn with_power_rail(mut self, power: PowerRail) -> Self {
        self.power = Some(power);
        self
    }
    /// Drive external input bits of the one attached part named `part` (an
    /// external line into that part, not a serial transfer).
    pub fn set_part_input(
        &mut self,
        part: &str,
        register: u8,
        mask: u16,
        value: u16,
    ) -> Result<(), String> {
        let mut parts = self
            .attachments
            .iter_mut()
            .filter(|a| a.endpoint.name() == part);
        match (parts.next(), parts.next()) {
            (Some(attachment), None) => attachment.endpoint.set_input_bits(register, mask, value),
            _ => Err(format!(
                "SPI controller {:#x} has no single {part} part",
                self.base
            )),
        }
    }
    fn route(&self, route: usize) -> Result<&dyn Endpoint, String> {
        self.attachments
            .get(route)
            .map(|a| a.endpoint.as_ref())
            .ok_or_else(|| format!("SPI controller {:#x} has no route {route}", self.base))
    }
    fn counter(&self) -> Result<usize, String> {
        let mut counters = (0..self.attachments.len())
            .filter(|&i| self.attachments[i].endpoint.admit_steps(0).is_ok());
        match (counters.next(), counters.next()) {
            (Some(index), None) => Ok(index),
            _ => Err(format!(
                "SPI controller {:#x} has no single dial counter",
                self.base
            )),
        }
    }
    /// The attachment index of the one part named `part`.
    pub fn part_route(&self, part: &str) -> Option<usize> {
        let mut found =
            (0..self.attachments.len()).filter(|&i| self.attachments[i].endpoint.name() == part);
        match (found.next(), found.next()) {
            (Some(index), None) => Some(index),
            _ => None,
        }
    }
    pub fn has_part(&self, part: &str) -> bool {
        self.attachments.iter().any(|a| a.endpoint.name() == part)
    }
    fn frame(&self, word: u16) -> Frame {
        Frame {
            bits: ((self.state.control & 15) + 1) as u8,
            mode: ((self.state.control >> 6) & 3) as u8,
            word,
        }
    }
    fn start(&mut self, cx: &mut Cx<'_>, value: u64) -> Result<(), String> {
        if self.state.enable & 2 == 0 || self.state.divider == 0 {
            return Err("SPI transfer requires an enabled master and divider".into());
        }
        if self.state.irq_enable != 0 {
            // The interrupt output is not wired: an enabled mask is retained, but no cause bit
            // or line is ever raised, so an interrupt-driven transfer must not silently proceed.
            return Err("interrupt-driven SPI transfer is not modeled".into());
        }
        if self.state.pending.is_some() || self.state.rx.is_some() {
            return Err("SPI streaming beyond one polled word is not modeled".into());
        }
        let frame = self.frame(value as u16);
        if value >= (1u64 << frame.bits) {
            return Err("SPI TX exceeds configured word length".into());
        }
        let pins = self.pins.lock().unwrap();
        let selected: Vec<_> = self
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, a)| a.select.active(&pins))
            .map(|(i, _)| i)
            .collect();
        if selected.len() != 1 {
            return Err(format!(
                "SPI requires exactly one selected endpoint, found {selected:?}"
            ));
        }
        let endpoint = selected[0];
        let select = self.attachments[endpoint].select;
        let epoch = pins.output_rising_edges(select.port, select.pin);
        drop(pins);
        // A new select period ends the endpoint's previous transaction before
        // the first word of the next one is checked against it.
        if self.state.last_endpoint != Some(endpoint) || self.state.last_cs_epoch != epoch {
            self.attachments[endpoint].endpoint.reset_transaction();
        }
        self.attachments[endpoint].endpoint.validate(frame)?;
        let cycles = u128::from(frame.bits)
            * u128::from(self.state.divider)
            * u128::from((self.state.control >> 8 & 255) + 1);
        let ns = (cycles * 1_000_000_000).div_ceil(u128::from(self.source_hz));
        let at = cx
            .now()
            .checked_add(u64::try_from(ns).map_err(|_| "SPI period overflow")?)
            .ok_or("SPI deadline overflow")?;
        self.state.last_endpoint = Some(endpoint);
        self.state.last_cs_epoch = epoch;
        self.state.generation += 1;
        self.state.pending = Some(Pending {
            at,
            token: self.state.generation,
            endpoint,
            cs_epoch: epoch,
            word: frame.word,
        });
        self.publish();
        cx.schedule(at, self.state.generation);
        Ok(())
    }
}
/// Register inputs of an attached part, by attachment index.
impl fujimod_emulator_devices::capability::SerialStatus for Spi {
    fn status_value(&self, route: usize, register: u8) -> Result<u16, String> {
        self.route(route)?.input_bits(register)
    }
    fn status_input(&mut self, route: usize, register: u8, value: u16) -> Result<(), String> {
        self.route(route)?;
        self.attachments[route]
            .endpoint
            .set_input_bits(register, 0xffff, value)
    }
    fn status_input_bits(
        &mut self,
        route: usize,
        register: u8,
        mask: u16,
        value: u16,
    ) -> Result<(), String> {
        self.route(route)?;
        self.attachments[route]
            .endpoint
            .set_input_bits(register, mask, value & mask)
    }
}
/// The one attached part that counts a command dial.
impl fujimod_emulator_devices::capability::RotaryInput for Spi {
    fn admit_edges(&self, _now: u64, edges: i32) -> Result<(), String> {
        self.attachments[self.counter()?]
            .endpoint
            .admit_steps(edges)
    }
    fn queue_edges(&mut self, _now: u64, edges: i32) -> Result<(), String> {
        let index = self.counter()?;
        self.attachments[index].endpoint.count_steps(edges)
    }
}
impl Device for Spi {
    fn name(&self) -> &'static str {
        "xp5-spi"
    }
    fn serial_status(
        &self,
    ) -> Option<&(dyn fujimod_emulator_devices::capability::SerialStatus + 'static)> {
        Some(self)
    }
    fn serial_status_mut(
        &mut self,
    ) -> Option<&mut (dyn fujimod_emulator_devices::capability::SerialStatus + 'static)> {
        Some(self)
    }
    fn rotary_input(
        &self,
    ) -> Option<&(dyn fujimod_emulator_devices::capability::RotaryInput + 'static)> {
        Some(self)
    }
    fn rotary_input_mut(
        &mut self,
    ) -> Option<&mut (dyn fujimod_emulator_devices::capability::RotaryInput + 'static)> {
        Some(self)
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if size != 4 {
            cx.unmodeled();
            return 0;
        }
        self.advance(cx);
        match address.wrapping_sub(self.base) {
            0 => self.state.control as u64,
            4 => self.state.enable as u64,
            8 => self.state.rx.take().unwrap_or(0) as u64,
            0xc => {
                if self.state.pending.is_some() {
                    STATUS_BUSY.into()
                } else {
                    3 | (u64::from(self.state.rx.is_some()) << 2)
                }
            }
            0x10 => self.state.divider as u64,
            0x14 => self.state.causes as u64,
            0x24 => self.state.irq_enable as u64,
            0x20 => 0,
            _ => {
                cx.unmodeled();
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if size != 4 {
            cx.unmodeled();
            return;
        }
        self.advance(cx);
        if cx.refusal().is_some() {
            return;
        }
        let offset = address.wrapping_sub(self.base);
        if self.state.pending.is_some() && offset != 0x14 {
            cx.fail("SPI register change while shifting is not modeled");
            return;
        }
        match offset {
            0 if value & !0xffcf == 0 && value & 15 >= 3 => self.state.control = value as u32,
            4 if value & !0xa == 0 => self.state.enable = value as u32,
            8 => {
                if let Err(reason) = self.start(cx, value) {
                    cx.fail(reason);
                }
            }
            0x10 if (2..=254).contains(&value) && value & 1 == 0 => {
                self.state.divider = value as u32
            }
            0x14 if value & !15 == 0 => self.state.causes &= !(value as u32),
            0x24 if value & !3 == 0 => self.state.irq_enable = value as u32,
            0x20 if value & !3 == 0 => {
                if value & 1 != 0 {
                    self.state.rx = None;
                }
            }
            0 | 4 | 0x10 | 0x14 | 0x20 | 0x24 => {
                cx.fail(format!("unsupported SPI register {offset:#x}={value:#x}"))
            }
            _ => cx.unmodeled(),
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let Some(p) = self
            .state
            .pending
            .as_ref()
            .filter(|p| p.at <= cx.now())
            .cloned()
        else {
            return;
        };
        let pins = self.pins.lock().unwrap();
        let select = self.attachments[p.endpoint].select;
        if !select.active(&pins)
            || pins.output_rising_edges(select.port, select.pin) != p.cs_epoch
            || self
                .attachments
                .iter()
                .enumerate()
                .any(|(i, a)| i != p.endpoint && a.select.active(&pins))
        {
            cx.fail("SPI chip select changed before the last clock edge");
            return;
        }
        drop(pins);
        let frame = self.frame(p.word);
        let reply = self.attachments[p.endpoint].endpoint.transfer(frame, p.at);
        self.state.pending = None;
        self.state.rx = Some(reply);
        self.publish();
        if let Some(power) = &self.power {
            match power.finish_serial_transfer(p.at) {
                Ok(false) => {}
                Ok(true) => {
                    if let Err(error) = cx.power_off() {
                        cx.fail(error);
                    }
                }
                Err(error) => cx.fail(error),
            }
        }
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.state.pending.as_ref().map(|p| p.at)
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        if self
            .state
            .pending
            .as_ref()
            .is_some_and(|p| p.token == token)
        {
            self.advance(cx);
        }
    }
    fn pollable(&self, address: u64, size: u8) -> bool {
        size == 4 && address == self.base + 0xc
    }
    /// The status register while a word shifts. A shift completes only at
    /// its scheduled clock edge, so before that tick the register reads
    /// busy with no other effect; at or after it the read declines and the
    /// ordinary read settles the word.
    fn fast_reads(&self, window_base: u64, window_size: u64) -> Vec<FastReadWord> {
        let address = self.base + 0xc;
        if address < window_base || address + 4 > window_base.saturating_add(window_size) {
            return Vec::new();
        }
        let shifting_until = self.shifting_until.clone();
        vec![FastReadWord::clocked_u32(
            address - window_base,
            Arc::new(move |tick| {
                let at = shifting_until.load(Ordering::Acquire);
                (tick < at).then_some((STATUS_BUSY, at))
            }),
        )]
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        let selects: Vec<_> = self.attachments.iter().map(|part| part.select).collect();
        Ok(Checkpoint::encode(
            self.name(),
            &(self.base, self.source_hz, &self.state, selects),
        )?
        .with_children(attachment_checkpoints(&self.attachments)?))
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let (base, clock, state, selects): (u64, u64, State, Vec<Select>) =
            saved.decode(self.name())?;
        if base != self.base || clock != self.source_hz {
            return Err("SPI checkpoint clock/address differs".into());
        }
        self.validate_state(&state)?;
        validate_attachments(&self.attachments, &selects, saved.children())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let (_, _, state, _): (u64, u64, State, Vec<Select>) = saved.decode(self.name())?;
        for (part, checkpoint) in self.attachments.iter_mut().zip(saved.children()) {
            part.endpoint.restore_checkpoint(checkpoint)?;
        }
        self.state = state;
        self.publish();
        Ok(())
    }
    fn save(&self) -> Value {
        json!({"base":self.base,"source_hz":self.source_hz,"controller":self.state,
            "endpoints":self.attachments.iter().map(|a|json!({"select":a.select,"kind":a.endpoint.name(),"state":a.endpoint.save()})).collect::<Vec<_>>()})
    }
    fn restore(&mut self, state: &Value) -> Result<(), String> {
        if state["base"].as_u64() != Some(self.base)
            || state["source_hz"].as_u64() != Some(self.source_hz)
        {
            return Err("SPI checkpoint clock/address differs".into());
        }
        let endpoints = state["endpoints"]
            .as_array()
            .filter(|a| a.len() == self.attachments.len())
            .ok_or("SPI checkpoint endpoint layout differs")?;
        for (a, s) in self.attachments.iter().zip(endpoints) {
            if s["select"] != json!(a.select) || s["kind"] != a.endpoint.name() {
                return Err("SPI checkpoint endpoint wiring differs".into());
            }
        }
        let decoded: State =
            serde_json::from_value(state["controller"].clone()).map_err(|e| e.to_string())?;
        self.validate_state(&decoded)?;
        if let Some(p) = &decoded.pending {
            if decoded.enable & 2 == 0 || decoded.divider == 0 {
                return Err("SPI checkpoint has a transfer without a serial clock".into());
            }
            self.attachments[p.endpoint].endpoint.validate(Frame {
                bits: ((decoded.control & 15) + 1) as u8,
                mode: ((decoded.control >> 6) & 3) as u8,
                word: p.word,
            })?;
        }
        for (a, s) in self.attachments.iter_mut().zip(endpoints) {
            a.endpoint.restore(&s["state"])?;
        }
        self.state = decoded;
        self.publish();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpio::Gpio;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;
    use fujimod_emulator_devices::xp5::pins::Pins;
    use fujimod_emulator_parts_io::{
        power_controller::PowerController, serial_calibration::CalibrationRegisters,
    };
    const BASE: u64 = 0xff910000;
    fn fixture(miso: bool) -> (Spi, Gpio, RecordingHost) {
        let pins = Pins::shared();
        let gpio = Gpio::new(0xff907000, pins.clone(), false, vec![]).unwrap();
        let spi = Spi::new(
            BASE,
            pins,
            48_000_000,
            vec![
                Attachment::new(
                    Select {
                        port: 12,
                        pin: 10,
                        active_high: true,
                    },
                    Box::new(PowerController::new()),
                ),
                Attachment::new(
                    Select {
                        port: 12,
                        pin: 8,
                        active_high: false,
                    },
                    Box::new(CalibrationRegisters::new(miso)),
                ),
            ],
        )
        .unwrap();
        (spi, gpio, RecordingHost::default())
    }
    fn pins(gpio: &mut Gpio, host: &mut RecordingHost, power: bool, calibration: bool) {
        let bits = (u64::from(power) << 10) | (u64::from(!calibration) << 8);
        let mut cx = Cx::new(host, 71, 0xdeadbeef, 6);
        gpio.write(&mut cx, 0xff907300, 4, (0x500 << 16) | bits);
        assert!(cx.refusal().is_none());
    }
    fn write(spi: &mut Spi, host: &mut RecordingHost, offset: u64, word: u64) {
        let mut cx = Cx::new(host, 37, 0xcafebabe, 6);
        spi.write(&mut cx, BASE + offset, 4, word);
        assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
    }
    fn setup(spi: &mut Spi, host: &mut RecordingHost, control: u64, divider: u64) {
        write(spi, host, 0, control);
        write(spi, host, 0x10, divider);
        write(spi, host, 4, 10);
    }
    fn transfer(spi: &mut Spi, host: &mut RecordingHost, word: u16) -> u64 {
        write(spi, host, 8, word.into());
        let at = spi.next_deadline(host.now).unwrap();
        let saved = spi.save();
        host.now = at - 1;
        spi.advance(&mut Cx::new(host, 0, 0, 6));
        assert_eq!(spi.save(), saved);
        assert_eq!(spi.read(&mut Cx::new(host, 0, 0, 6), BASE + 0xc, 4), 0x10);
        host.now = at;
        let token = spi.state.generation;
        spi.event(&mut Cx::new(host, 0, 0, 6), token);
        assert_eq!(spi.next_deadline(host.now), None);
        assert_eq!(spi.read(&mut Cx::new(host, 0, 0, 6), BASE + 0xc, 4), 7);
        let done = spi.save();
        spi.event(&mut Cx::new(host, 0, 0, 6), token);
        assert_eq!(spi.save(), done);
        spi.read(&mut Cx::new(host, 0, 0, 6), BASE + 8, 4)
    }
    #[test]
    fn physical_selects_route_calibration_writes_and_power_packets_without_caller_knowledge() {
        for miso in [false, true] {
            let (mut spi, mut gpio, mut host) = fixture(miso);
            pins(&mut gpio, &mut host, false, true);
            setup(&mut spi, &mut host, 15, 6);
            let channels = [0, 1, 0x155, 0x280, 0x3fe, 0x3ff];
            for (i, value) in channels.into_iter().enumerate() {
                let before = host.now;
                assert_eq!(
                    transfer(&mut spi, &mut host, ((i as u16 + 2) << 12) | (value << 2)),
                    if miso { 0xffff } else { 0 }
                );
                assert_eq!(host.now - before, 2_000); // 16 bits * divider6 /48MHz
            }
            transfer(&mut spi, &mut host, 0xb381);
            let saved = spi.save();
            assert_eq!(
                saved["endpoints"][1]["state"]["registers"]["channels"],
                json!(channels)
            );
            assert_eq!(
                saved["endpoints"][1]["state"]["registers"]["control"],
                0x381
            );
            assert_eq!(saved["endpoints"][1]["state"]["registers"]["transfers"], 7);
            // The same controller now addresses the independent power part.
            pins(&mut gpio, &mut host, true, false);
            setup(&mut spi, &mut host, 0xc7, 32);
            let reply = [3, 0, 0, !3u8].map(|n| transfer(&mut spi, &mut host, n.into()));
            assert_eq!(reply, [3, 2, 88, (!93u8).into()]);
            assert_eq!(spi.save()["endpoints"][1], saved["endpoints"][1]);
            assert!(host.irqs.is_empty());
        }
    }
    #[test]
    fn each_select_period_starts_a_new_endpoint_transaction() {
        let shared = Pins::shared();
        let mut gpio = Gpio::new(0xff907000, shared.clone(), false, vec![]).unwrap();
        let mut host = RecordingHost::default();
        use fujimod_emulator_parts_io::serial_command_registers::{CommandRegisters, Wiring};
        let part = CommandRegisters::new(Wiring {
            bits: 16,
            mode: 0,
            read_flag: Some(0x8000),
            data_words: Some(1),
            miso_high: false,
        })
        .unwrap();
        let select = Select {
            port: 12,
            pin: 8,
            active_high: false,
        };
        let mut spi = Spi::new(
            BASE,
            shared,
            48_000_000,
            vec![Attachment::new(select, Box::new(part))],
        )
        .unwrap();
        setup(&mut spi, &mut host, 15, 6);
        for (register, value) in [(0x0019, 0x1234), (0x001d, 0x8001)] {
            pins(&mut gpio, &mut host, false, true);
            transfer(&mut spi, &mut host, register);
            transfer(&mut spi, &mut host, value);
            pins(&mut gpio, &mut host, false, false);
        }
        let state = &spi.save()["endpoints"][0]["state"]["registers"];
        assert_eq!(state["registers"], json!({"25": [0x1234], "29": [0x8001]}));
        assert_eq!(state["writes"], 2);
    }
    /// A power-down resets the companion's GPIO ports (every latch and output enable clear) and
    /// then still clocks frames out: with no pin driven, the pulled-up active-low selects are idle,
    /// so the frames reach no part and read low; driving both selects low is refused.
    #[test]
    fn frames_after_a_port_reset_reach_no_part() {
        use fujimod_emulator_devices::xp5::pins::PadModel;
        use fujimod_emulator_parts_io::serial::{Frame, Wire};
        let pins = Pins::shared();
        {
            let mut guard = pins.lock().unwrap();
            guard.pad_model = PadModel::DataLatch;
            guard.set_input(11, 3, true);
            guard.set_input(11, 5, true);
        }
        let select = |pin| Select {
            port: 11,
            pin,
            active_high: false,
        };
        let mut wire = GpioWire::new(
            pins.clone(),
            vec![
                Attachment::new(select(5), Box::new(CalibrationRegisters::new(true))),
                Attachment::new(select(3), Box::new(CalibrationRegisters::new(true))),
            ],
        )
        .unwrap();
        let frame = Frame {
            word: 0xa8,
            bits: 16,
            mode: 0,
        };
        let token = wire.begin(frame).unwrap();
        assert_eq!(wire.finish(token, frame, 0).unwrap(), 0);
        assert_eq!(wire.state.unselected_frames, 1);
        // Driven: pin 5 low selects its part alone, which answers with its MISO level.
        pins.lock().unwrap().ports[11].registers[1] = 0b10_1000;
        pins.lock().unwrap().ports[11].registers[0] = 0b00_1000;
        let channel = Frame {
            word: 0x2000,
            ..frame
        };
        let token = wire.begin(channel).unwrap();
        assert_eq!(wire.finish(token, channel, 0).unwrap(), 0xffff);
        assert_eq!(wire.state.unselected_frames, 1);
        // Both driven low: two parts would drive the receive line.
        pins.lock().unwrap().ports[11].registers[0] = 0;
        let error = wire.begin(frame).unwrap_err();
        assert!(error.contains("at most one selected part"), "{error}");
    }
    #[test]
    fn controller_without_an_attached_peer_refuses_a_transfer() {
        let (_, _, mut host) = fixture(false);
        let mut spi = Spi::new(BASE, Pins::shared(), 48_000_000, vec![]).unwrap();
        setup(&mut spi, &mut host, 0xc7, 6);
        let mut cx = Cx::new(&mut host, 99, 0x14d3b70, 6);
        spi.write(&mut cx, BASE + 8, 4, 0x92);
        assert!(
            cx.refusal()
                .unwrap()
                .contains("exactly one selected endpoint")
        );
    }
    #[test]
    fn invalid_modes_words_and_selects_refuse_without_data_or_deadlines() {
        let (mut spi, mut gpio, mut host) = fixture(false);
        for (power, calibration, control, word) in [
            (false, false, 15, 0x2280),
            (true, true, 15, 0x2280),
            (true, false, 15, 0x2280),
            (false, true, 0xc7, 0x92),
            (false, true, 15, 0x2281),
            (false, true, 15, 0x8000),
        ] {
            pins(&mut gpio, &mut host, power, calibration);
            setup(&mut spi, &mut host, control, 6);
            let before = spi.save();
            let events = host.events.len();
            let mut cx = Cx::new(&mut host, 99, 0x14d3b70, 6);
            spi.write(&mut cx, BASE + 8, 4, word);
            assert!(cx.refusal().is_some());
            assert_eq!(spi.save(), before);
            assert_eq!(host.events.len(), events);
        }
    }
    #[test]
    fn chip_select_cycles_reset_power_packets_and_abort_incomplete_words() {
        let (mut spi, mut gpio, mut host) = fixture(false);
        pins(&mut gpio, &mut host, true, false);
        setup(&mut spi, &mut host, 0xc7, 32);
        transfer(&mut spi, &mut host, 0x92);
        pins(&mut gpio, &mut host, false, false);
        pins(&mut gpio, &mut host, true, false);
        assert_eq!(
            [3, 0, 0, !3u8].map(|n| transfer(&mut spi, &mut host, n.into())),
            [3, 2, 88, (!93u8).into()]
        );
        write(&mut spi, &mut host, 8, 0x92);
        let at = spi.next_deadline(host.now).unwrap();
        pins(&mut gpio, &mut host, false, false);
        pins(&mut gpio, &mut host, true, false);
        host.now = at;
        let before = spi.save();
        let mut cx = Cx::new(&mut host, 0, 0, 6);
        spi.advance(&mut cx);
        assert!(cx.refusal().unwrap().contains("chip select changed"));
        assert_eq!(spi.save(), before);
    }
    fn published_status(spi: &Spi) -> fujimod_emulator_devices::bus::ClockedRead {
        use fujimod_emulator_devices::bus::FastReadValue;
        match spi.fast_reads(BASE, 0x1000).as_slice() {
            [
                FastReadWord {
                    offset: 0xc,
                    value: FastReadValue::ClockedU32(read),
                },
            ] => read.clone(),
            _ => panic!("SPI publishes only its status register"),
        }
    }
    #[test]
    fn published_status_reads_busy_on_guest_time_until_the_last_clock_edge() {
        let (mut spi, mut gpio, mut host) = fixture(false);
        assert!(spi.fast_reads(BASE + 0x10, 0xff0).is_empty());
        let status = published_status(&spi);
        // Idle and finished words keep their FIFO flags on the ordinary read.
        assert_eq!(status(0), None);
        pins(&mut gpio, &mut host, false, true);
        setup(&mut spi, &mut host, 15 | (3 << 8), 6);
        write(&mut spi, &mut host, 8, 0x2280);
        let at = spi.next_deadline(0).unwrap();
        assert_eq!(at, 8_000);
        // Polling the published value has no effect and agrees with the
        // register at every tick before the edge, however often it is read;
        // it holds until the edge.
        let saved = spi.save();
        for tick in [0, 1, at / 2, at - 1] {
            for _ in 0..3 {
                assert_eq!(status(tick), Some((STATUS_BUSY, at)));
            }
            host.now = tick;
            assert_eq!(
                spi.read(&mut Cx::new(&mut host, 0, 0, 6), BASE + 0xc, 4),
                0x10
            );
        }
        assert_eq!(spi.save(), saved);
        // At the edge the published read declines; the ordinary read
        // settles the word and reports the received data.
        assert_eq!(status(at), None);
        let (mut restored, _, _) = fixture(false);
        let restored_status = published_status(&restored);
        restored.restore(&saved).unwrap();
        assert_eq!(restored_status(at - 1), Some((STATUS_BUSY, at)));
        host.now = at;
        assert_eq!(spi.read(&mut Cx::new(&mut host, 0, 0, 6), BASE + 0xc, 4), 7);
        assert_eq!(status(at - 1), None);
        assert_eq!(status(0), None);
    }
    #[test]
    fn pending_checkpoint_preserves_clock_phase_and_endpoint_state() {
        let (mut spi, mut gpio, mut host) = fixture(false);
        pins(&mut gpio, &mut host, false, true);
        setup(&mut spi, &mut host, 15 | (3 << 8), 6);
        write(&mut spi, &mut host, 8, 0x2280);
        assert_eq!(spi.next_deadline(0), Some(8_000));
        let saved = spi.save();
        spi.restore(&saved).unwrap();
        assert_eq!(spi.save(), saved);
        host.now = 8_001;
        spi.advance(&mut Cx::new(&mut host, 0, 0, 6));
        assert_eq!(
            spi.save()["endpoints"][1]["state"]["registers"]["channels"][0],
            0xa0
        );
        assert!(spi.restore(&json!({})).is_err());
        assert!(host.irqs.is_empty());
    }
    #[test]
    fn interrupt_enable_mask_is_retained_but_an_interrupt_driven_transfer_refuses() {
        let (mut spi, mut gpio, mut host) = fixture(false);
        pins(&mut gpio, &mut host, false, true);
        setup(&mut spi, &mut host, 15, 6);
        write(&mut spi, &mut host, 0x24, 3);
        assert_eq!(
            spi.read(&mut Cx::new(&mut host, 0, 0, 6), BASE + 0x24, 4),
            3
        );
        let saved = spi.save();
        spi.restore(&saved).unwrap();
        let mut cx = Cx::new(&mut host, 0, 0, 6);
        spi.write(&mut cx, BASE + 8, 4, 0x2280);
        assert!(cx.refusal().unwrap().contains("interrupt-driven"));
        let mut cx = Cx::new(&mut host, 0, 0, 6);
        spi.write(&mut cx, BASE + 0x24, 4, 4);
        assert!(cx.refusal().unwrap().contains("unsupported SPI register"));
        write(&mut spi, &mut host, 0x24, 0);
        assert!(host.irqs.is_empty());
    }
}
