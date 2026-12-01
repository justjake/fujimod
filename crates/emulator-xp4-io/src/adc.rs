//! XP4 12-channel ADC. Kernel 5ac48..5ae90 supplies the register contract.
//! Samples and the functional conversion clock are explicit board inputs.
//!
//! A board may wire command dials to pairs of channels: each quadrature phase
//! of such a dial is an analog level, and the firmware compares the two samples
//! with a threshold to recover the phase (X-T4 2.12: reader `0x01206a30`,
//! threshold `0x800`). A queued dial edge moves the two inputs to the declared
//! low or high level at its edge time.
use fujimod_emulator_devices::parts::encoder_input::{EncoderInput, EncoderQueue};
use fujimod_emulator_devices::{Cx, Device};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Arc;
pub const BASE: u64 = 0xfff40000;
#[derive(Clone, Serialize, Deserialize)]
struct State {
    control: u32,
    divider: u32,
    gate: u32,
    status: u32,
    trim: u32,
    samples: [u16; 12],
    deadline: Option<u64>,
    last_edge: Option<u64>,
    /// An input changed on an enabled continuous channel; the next advance
    /// re-arms the conversion clock.
    #[serde(default)]
    rearm: bool,
}
/// A command dial whose phases are the levels of two channels: phase bit 1 on
/// `channels[0]`, bit 0 on `channels[1]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialWiring {
    pub channels: [usize; 2],
    /// Sample of a phase line at its low level.
    pub low: u16,
    /// Sample of a phase line at its high level.
    pub high: u16,
    /// Ticks between successive edges of one turn.
    pub phase_ticks: u64,
    /// Gray-code phase at rest.
    pub rest_phase: u8,
}
struct Dial {
    wiring: DialWiring,
    /// Phase the two inputs hold now.
    phase: u8,
    input: EncoderInput,
}
pub struct Adc {
    inputs: [u16; 12],
    sample_ticks: u64,
    state: State,
    dials: Vec<Dial>,
}
impl Adc {
    pub fn new(inputs: [u16; 12], sample_ticks: u64) -> Result<Self, String> {
        if inputs.iter().any(|v| *v > 4095) || !(1..=1024).contains(&sample_ticks) {
            return Err(
                "XP4 ADC requires twelve 12-bit inputs and an explicit conversion clock".into(),
            );
        }
        Ok(Self {
            inputs,
            sample_ticks,
            state: State {
                control: 0,
                divider: 0,
                gate: 0,
                status: 0,
                trim: 0,
                samples: [0; 12],
                deadline: None,
                last_edge: None,
                rearm: false,
            },
            dials: Vec::new(),
        })
    }
    /// Wire command dials to channel pairs. The declared inputs of each pair
    /// must already sit on the rest phase's side of the two levels.
    pub fn with_dials(mut self, dials: &[DialWiring]) -> Result<Self, String> {
        let mut used = [false; 12];
        for d in dials {
            let middle = (u32::from(d.low) + u32::from(d.high)) / 2;
            if d.channels.iter().any(|c| *c >= 12)
                || d.channels[0] == d.channels[1]
                || d.channels
                    .iter()
                    .any(|c| std::mem::replace(&mut used[*c], true))
                || d.low >= d.high
                || d.high > 4095
                || d.phase_ticks == 0
                || d.rest_phase > 3
                || [2, 1].iter().zip(d.channels).any(|(bit, channel)| {
                    (u32::from(self.inputs[channel]) > middle) != (d.rest_phase & bit != 0)
                })
            {
                return Err("Invalid XP4 ADC dial".into());
            }
        }
        self.dials = dials
            .iter()
            .map(|d| Dial {
                wiring: *d,
                phase: d.rest_phase,
                input: EncoderInput {
                    events: Arc::new(Mutex::new(EncoderQueue {
                        events: VecDeque::with_capacity(64),
                        final_phase: d.rest_phase,
                    })),
                    phase_ticks: d.phase_ticks,
                    rest_phase: d.rest_phase,
                },
            })
            .collect();
        Ok(self)
    }
    /// The edge queue of the `index`th wired dial, filled by the session.
    pub fn dial_input(&self, index: usize) -> Option<EncoderInput> {
        self.dials.get(index).map(|d| d.input.clone())
    }
    /// Move the inputs of each dial through the edges due by `now`.
    fn turn_dials(&mut self, now: u64) {
        let continuous = self.state.control & 2 != 0;
        let mask = self.mask();
        for dial in &mut self.dials {
            let mut queue = dial.input.events.lock();
            while let Some(&(at, phase)) = queue.events.front() {
                if at > now {
                    break;
                }
                queue.events.pop_front();
                dial.phase = phase;
                for (bit, channel) in [2, 1].into_iter().zip(dial.wiring.channels) {
                    let sample = if phase & bit != 0 {
                        dial.wiring.high
                    } else {
                        dial.wiring.low
                    };
                    if self.inputs[channel] != sample {
                        self.inputs[channel] = sample;
                        if continuous && mask & (1 << channel) != 0 {
                            self.state.rearm = true;
                        }
                    }
                }
            }
        }
    }
    pub fn set_input(
        &mut self,
        cx: &mut Cx<'_>,
        channel: usize,
        sample: u16,
    ) -> Result<(), String> {
        if channel >= 12 || sample > 4095 {
            return Err("Invalid XP4 external ADC sample".into());
        }
        self.advance(cx);
        if self.inputs[channel] != sample {
            self.inputs[channel] = sample;
            if self.state.control & 2 != 0 && self.mask() & (1 << channel) != 0 {
                self.arm(cx, false);
            }
        }
        Ok(())
    }
    /// Sample the masked channels when the conversion deadline has passed.
    fn convert(&mut self, cx: &mut Cx<'_>) {
        let Some(at) = self.state.deadline.filter(|at| *at <= cx.now()) else {
            return;
        };
        for n in 0..12 {
            if self.mask() & (1 << n) != 0 {
                self.state.samples[n] = self.inputs[n];
            }
        }
        self.state.status = 1;
        self.state.deadline = None;
        self.state.last_edge = Some(at);
        if self.state.control & 2 == 0 {
            self.state.control &= !1;
        }
        // With fixed external inputs and the completion flag already set,
        // further continuous sweeps have no observable effect. A W1C schedules
        // the next actual clock edge, rather than a new polling interval.
    }
    fn mask(&self) -> u32 {
        self.state.control >> 16 & 0xfff
    }
    fn period(&self) -> u64 {
        self.sample_ticks
            * (u64::from(self.state.divider) + 1)
            * u64::from(self.mask().count_ones())
    }
    fn arm(&mut self, cx: &mut Cx<'_>, restart: bool) {
        if restart {
            self.state.deadline = None;
            self.state.last_edge = None;
        }
        if self.state.control & 1 == 0 || self.state.gate == 0 || self.mask() == 0 {
            return;
        }
        if self.state.deadline.is_some() {
            return;
        }
        let now = cx.now();
        let period = self.period();
        let delay = self
            .state
            .last_edge
            .map_or(period, |edge| period - (now - edge) % period);
        self.state.deadline = now.checked_add(delay);
        if self.state.deadline.is_none() {
            cx.fail("XP4 ADC deadline overflow");
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedAdc {
    inputs: [u16; 12],
    sample_ticks: u64,
    state: State,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dials: Vec<SavedDial>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedDial {
    phase: u8,
    final_phase: u8,
    events: VecDeque<(u64, u8)>,
}

impl Adc {
    fn validate_savedadc(&self, saved: &SavedAdc) -> Result<(), String> {
        let inputs = &saved.inputs;
        let state = &saved.state;
        if inputs.iter().any(|v| *v > 4095)
            || saved.sample_ticks != self.sample_ticks
            || state.control & !0x0fff0003 != 0
            || state.divider >= 0x100000
            || state.gate > 1
            || state.status > 1
            || state.trim > 255
            || state.samples.iter().any(|v| *v > 4095)
            || (state.deadline.is_some()
                && (state.control & 1 == 0 || state.gate == 0 || state.control & 0x0fff0000 == 0))
            || saved.dials.len() != self.dials.len()
            || saved.dials.iter().any(|dial| {
                dial.phase > 3
                    || dial.final_phase > 3
                    || dial.events.len() > 4096
                    || dial.events.iter().any(|(_, phase)| *phase > 3)
                    || dial
                        .events
                        .iter()
                        .zip(dial.events.iter().skip(1))
                        .any(|(a, b)| a.0 > b.0)
                    || dial.events.back().map_or(dial.phase, |(_, phase)| *phase)
                        != dial.final_phase
            })
        {
            return Err("Invalid XP4 ADC checkpoint or conversion clock".into());
        }
        Ok(())
    }
    fn saved_dials(&self) -> Vec<SavedDial> {
        self.dials
            .iter()
            .map(|dial| {
                let queue = dial.input.events.lock();
                SavedDial {
                    phase: dial.phase,
                    final_phase: queue.final_phase,
                    events: queue.events.clone(),
                }
            })
            .collect()
    }
    fn restore_dials(&mut self, saved: Vec<SavedDial>) {
        for (dial, saved) in self.dials.iter_mut().zip(saved) {
            dial.phase = saved.phase;
            *dial.input.events.lock() = EncoderQueue {
                events: saved.events,
                final_phase: saved.final_phase,
            };
        }
    }
}

impl Device for Adc {
    fn future_deadline_is_stable(&self) -> bool {
        // A pending rearm is due immediately; a conversion has an absolute tick.
        true
    }
    fn name(&self) -> &'static str {
        "xp4-adc"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.advance(cx);
        let offset = address.wrapping_sub(BASE);
        if size != 4 || offset & 3 != 0 {
            cx.unmodeled();
            return 0;
        }
        u64::from(match offset {
            0 => self.state.control,
            4 => self.state.divider,
            8 => self.state.gate,
            0xc => self.state.status,
            0x10..=0x3c => u32::from(self.state.samples[(offset as usize - 0x10) / 4]),
            0x40 => self.state.trim,
            _ => {
                cx.unmodeled();
                0
            }
        })
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.advance(cx);
        let offset = address.wrapping_sub(BASE);
        if size != 4 || offset & 3 != 0 || value > u64::from(u32::MAX) {
            cx.unmodeled();
            return;
        }
        let value = value as u32;
        match offset {
            0 if value & !0x0fff0003 == 0 => {
                if value == self.state.control {
                    return;
                }
                self.state.control = value;
                self.arm(cx, true);
            }
            4 if value < 0x100000 => {
                self.state.divider = value;
                self.arm(cx, true);
            }
            8 if value <= 1 => {
                self.state.gate = value;
                self.arm(cx, true);
            }
            0xc if value <= 1 => {
                self.state.status &= !value;
                if self.state.control & 2 != 0 {
                    self.arm(cx, false);
                }
            }
            0x40 if value <= 255 => self.state.trim = value,
            _ => cx.unmodeled(),
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        self.convert(cx);
        self.turn_dials(cx.now());
        if std::mem::take(&mut self.state.rearm) {
            self.arm(cx, false);
        }
    }
    fn analog_inputs(
        &self,
    ) -> Option<&(dyn fujimod_emulator_devices::capability::AnalogInputs + 'static)> {
        Some(self)
    }
    fn analog_inputs_mut(
        &mut self,
    ) -> Option<&mut (dyn fujimod_emulator_devices::capability::AnalogInputs + 'static)> {
        Some(self)
    }

    fn next_deadline(&self, now: u64) -> Option<u64> {
        if self.state.rearm {
            Some(now)
        } else {
            self.state
                .deadline
                .into_iter()
                .chain(
                    self.dials
                        .iter()
                        .filter_map(|d| d.input.events.lock().events.front().map(|e| e.0)),
                )
                .min()
        }
    }
    fn save(&self) -> Value {
        let mut value = serde_json::json!({"inputs":self.inputs,"sample_ticks":self.sample_ticks,"adc":self.state});
        if !self.dials.is_empty() {
            value["dials"] = serde_json::to_value(self.saved_dials()).unwrap();
        }
        value
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(
            self.name(),
            &SavedAdc {
                inputs: self.inputs,
                sample_ticks: self.sample_ticks,
                state: self.state.clone(),
                dials: self.saved_dials(),
            },
        )
    }
    fn validate_checkpoint(
        &self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_savedadc(&data.decode(self.name())?)
    }
    fn restore_checkpoint(
        &mut self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let saved: SavedAdc = data.decode(self.name())?;
        self.validate_savedadc(&saved)?;
        self.inputs = saved.inputs;
        self.state = saved.state;
        self.restore_dials(saved.dials);
        Ok(())
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State =
            serde_json::from_value(value["adc"].clone()).map_err(|e| e.to_string())?;
        let inputs: [u16; 12] =
            serde_json::from_value(value["inputs"].clone()).map_err(|e| e.to_string())?;
        let dials: Vec<SavedDial> = match value.get("dials") {
            Some(dials) => serde_json::from_value(dials.clone()).map_err(|e| e.to_string())?,
            None => Vec::new(),
        };
        self.validate_savedadc(&SavedAdc {
            inputs,
            sample_ticks: value["sample_ticks"].as_u64().unwrap_or_default(),
            state: state.clone(),
            dials: dials.clone(),
        })?;
        self.inputs = inputs;
        self.state = state;
        self.restore_dials(dials);
        Ok(())
    }
}
impl fujimod_emulator_devices::capability::AnalogInputs for Adc {
    fn samples(&self) -> Vec<u16> {
        self.inputs.to_vec()
    }
    fn set_sample(&mut self, channel: usize, value: u16) -> Result<(), String> {
        if channel >= 12 || value > 4095 {
            return Err("Invalid XP4 external ADC sample".into());
        }
        if self.inputs[channel] != value {
            self.inputs[channel] = value;
            if self.state.control & 2 != 0 && self.mask() & (1 << channel) != 0 {
                self.state.rearm = true;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Host, Record};
    #[derive(Default)]
    struct Clock {
        now: u64,
    }
    impl Host for Clock {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            unreachable!()
        }
        fn set_irq(&mut self, _: u32, _: bool) {
            unreachable!()
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            unreachable!()
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            unreachable!()
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            unreachable!()
        }
        fn record(&mut self, _: Record) {}
    }
    fn experiment(pc: u64, noisy: bool) -> Value {
        let mut m = Adc::new(std::array::from_fn(|n| (n as u16 + 1) * 100), 16).unwrap();
        let mut h = Clock::default();
        for (o, v) in [(8, 1), (0, 0x05550003)] {
            m.write(&mut Cx::new(&mut h, 3, pc, 0), BASE + o, 4, v);
        }
        assert_eq!(m.next_deadline(0), Some(96));
        for tick in 0..=96 {
            h.now = tick;
            let before = m.save();
            assert_eq!(m.save(), before);
            if noisy || tick == 96 {
                m.advance(&mut Cx::new(&mut h, 0, pc + 4, 0));
            }
            if tick < 96 {
                assert_eq!(m.save(), before);
            }
        }
        assert_eq!(
            m.state.samples,
            [100, 0, 300, 0, 500, 0, 700, 0, 900, 0, 1100, 0]
        );
        assert_eq!(m.state.status, 1);
        assert_eq!(m.next_deadline(96), None);
        h.now = 150;
        m.write(&mut Cx::new(&mut h, 0, pc, 0), BASE + 0xc, 4, 1);
        assert_eq!(m.next_deadline(150), Some(192));
        let saved = m.save();
        let mut restored = Adc::new(m.inputs, 16).unwrap();
        restored.restore(&saved).unwrap();
        h.now = 192;
        restored.advance(&mut Cx::new(&mut h, 1, pc, 0));
        assert_eq!(restored.state.status, 1);
        restored.save()
    }
    #[test]
    fn fixed_inputs_mask_deadlines_and_inspection_ignore_program_state() {
        assert_eq!(experiment(0x1000, false), experiment(0xdead0000, true));
    }
    #[test]
    fn invalid_input_refuses() {
        assert!(Adc::new([4096; 12], 16).is_err());
        assert!(Adc::new([0; 12], 0).is_err());
    }
    #[test]
    fn changed_physical_input_is_sampled_on_the_next_clock_edge() {
        let mut m = Adc::new([0; 12], 16).unwrap();
        let mut h = Clock::default();
        for (offset, value) in [(8, 1), (0, 0x00080003)] {
            m.write(&mut Cx::new(&mut h, 0, 0, 0), BASE + offset, 4, value);
        }
        h.now = 16;
        m.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(m.next_deadline(16), None);
        h.now = 23;
        m.set_input(&mut Cx::new(&mut h, 3, 0x1234, 0), 3, 1024)
            .unwrap();
        assert_eq!(m.next_deadline(23), Some(32));
        assert_eq!(m.state.samples[3], 0);
        let saved = m.save();
        let mut resumed = Adc::new([0; 12], 16).unwrap();
        resumed.restore(&saved).unwrap();
        assert_eq!(resumed.save(), saved);
        h.now = 31;
        m.advance(&mut Cx::new(&mut h, 1, 0, 0));
        resumed.advance(&mut Cx::new(&mut h, 1, 0, 0));
        assert_eq!(m.save(), saved);
        assert_eq!(resumed.save(), saved);
        h.now = 32;
        m.advance(&mut Cx::new(&mut h, 1, 0, 0));
        resumed.advance(&mut Cx::new(&mut h, 1, 0, 0));
        assert_eq!(resumed.save(), m.save());
        assert_eq!(m.state.samples[3], 1024);
        assert_eq!(m.next_deadline(32), None);
        m.set_input(&mut Cx::new(&mut h, 1, 0, 0), 2, 2048).unwrap();
        assert_eq!(m.next_deadline(32), None);
        let saved = m.save();
        assert!(m.set_input(&mut Cx::new(&mut h, 1, 0, 0), 12, 0).is_err());
        assert!(m.set_input(&mut Cx::new(&mut h, 1, 0, 0), 3, 4096).is_err());
        assert_eq!(m.save(), saved);
    }
    fn dial() -> DialWiring {
        DialWiring {
            channels: [8, 9],
            low: 330,
            high: 3620,
            phase_ticks: 1000,
            rest_phase: 0,
        }
    }
    #[test]
    fn queued_dial_edges_move_the_two_channels_at_their_edge_times() {
        let mut inputs = [0; 12];
        (inputs[8], inputs[9]) = (338, 317);
        let mut m = Adc::new(inputs, 16).unwrap().with_dials(&[dial()]).unwrap();
        let mut h = Clock::default();
        // Continuous conversion of channels 8 and 9.
        for (offset, value) in [(8, 1), (0, 0x03000003)] {
            m.write(&mut Cx::new(&mut h, 0, 0, 0), BASE + offset, 4, value);
        }
        h.now = 32;
        m.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!((m.state.samples[8], m.state.samples[9]), (338, 317));
        assert_eq!(m.next_deadline(32), None);
        // Three edges forward: phases 1, 3, 2.
        m.dial_input(0).unwrap().queue_edges(100, 3).unwrap();
        assert_eq!(m.next_deadline(100), Some(1100));
        let mut seen = Vec::new();
        for at in [1100, 2100, 3100] {
            h.now = at;
            m.advance(&mut Cx::new(&mut h, 0, 0, 0));
            seen.push((m.inputs[8], m.inputs[9]));
            // The changed input re-arms the conversion clock.
            let edge = m.next_deadline(at).unwrap();
            let saved = m.save();
            let mut resumed = Adc::new(inputs, 16).unwrap().with_dials(&[dial()]).unwrap();
            resumed.restore(&saved).unwrap();
            assert_eq!(resumed.save(), saved);
            let checkpoint = m.checkpoint().unwrap();
            resumed.validate_checkpoint(&checkpoint).unwrap();
            h.now = edge;
            m.advance(&mut Cx::new(&mut h, 0, 0, 0));
            h.now = m.next_deadline(edge).unwrap_or(edge);
            m.advance(&mut Cx::new(&mut h, 0, 0, 0));
            assert_eq!(
                (m.state.samples[8], m.state.samples[9]),
                *seen.last().unwrap()
            );
            m.write(&mut Cx::new(&mut h, 0, 0, 0), BASE + 0xc, 4, 1);
        }
        assert_eq!(seen, [(330, 3620), (3620, 3620), (3620, 330)]);
        // One edge back returns to phase 3.
        m.dial_input(0).unwrap().queue_edges(5000, -1).unwrap();
        h.now = 6000;
        m.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!((m.inputs[8], m.inputs[9]), (3620, 3620));
    }
    #[test]
    fn dial_wiring_refuses_shared_channels_levels_out_of_order_and_a_rest_mismatch() {
        let mut inputs = [0; 12];
        (inputs[8], inputs[9]) = (338, 317);
        let adc = || Adc::new(inputs, 16).unwrap();
        assert!(adc().with_dials(&[dial()]).is_ok());
        assert!(adc().with_dials(&[dial(), dial()]).is_err());
        for broken in [
            DialWiring {
                channels: [8, 8],
                ..dial()
            },
            DialWiring {
                channels: [8, 12],
                ..dial()
            },
            DialWiring {
                low: 3620,
                ..dial()
            },
            DialWiring {
                high: 4096,
                ..dial()
            },
            DialWiring {
                phase_ticks: 0,
                ..dial()
            },
            DialWiring {
                rest_phase: 4,
                ..dial()
            },
            DialWiring {
                rest_phase: 3,
                ..dial()
            },
        ] {
            assert!(adc().with_dials(&[broken]).is_err(), "{broken:?}");
        }
        // A checkpoint from a board without dials does not restore into one with them.
        let plain = adc().checkpoint().unwrap();
        assert!(
            adc()
                .with_dials(&[dial()])
                .unwrap()
                .validate_checkpoint(&plain)
                .is_err()
        );
    }
}
