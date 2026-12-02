//! A command dial emits physical Gray-code levels at declared edge times.
//! Host inspection never emits an edge. Firmware decodes GPIO or ADC levels;
//! optional counter wiring delivers the same phases to the pulse unit.
//! ADC channels and their low/high raw codes are explicit body configuration.
//! A wheel output drives one ADC channel instead: each phase change moves the
//! level by one detent, forward or back, and wraps inside the declared span.
use fujimod_emulator_devices::exr2::pulse::PulsePins;
use fujimod_emulator_devices::parts::analog::Samples;
use fujimod_emulator_devices::parts::encoder_input::{EncoderInput, EncoderQueue};
use fujimod_emulator_devices::parts::pins::{Pin, Pins};
use fujimod_emulator_devices::{Cx, Device};
use parking_lot::Mutex;
use serde::Deserialize;
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Levels {
    pub low: u16,
    pub high: u16,
}

#[derive(Default, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Outputs {
    #[default]
    Gpio,
    Adc {
        channels: [usize; 2],
        levels: [Levels; 2],
    },
    /// One ADC channel whose level steps by `detent` per phase change, from
    /// `low` up to (not including) `high`, wrapping at both ends.
    Wheel {
        channel: usize,
        low: u16,
        high: u16,
        detent: u16,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    #[serde(default)]
    pub pins: Option<[Pin; 2]>,
    #[serde(default)]
    pub outputs: Outputs,
    pub phase_ticks: u64,
    pub rest_phase: u8,
}
pub enum OutputWiring {
    Gpio(Box<dyn Pins>),
    Adc(Samples),
}

pub struct Wiring {
    pub outputs: OutputWiring,
    pub counter: Option<PulsePins>,
}
pub struct Encoder {
    options: Options,
    wiring: Wiring,
    input: EncoderInput,
    phase: u8,
    /// Detent index of a wheel output.
    position: u16,
}
impl Encoder {
    pub fn new(options: Options, wiring: Wiring) -> Result<Self, String> {
        if options.phase_ticks == 0 || options.rest_phase > 3 {
            return Err("encoder requires a positive edge period and a two-bit rest phase".into());
        }
        match (&options.outputs, &wiring.outputs) {
            (Outputs::Gpio, OutputWiring::Gpio(_)) => {
                let pins = options.pins.ok_or("GPIO encoder requires two pads")?;
                for pin in pins {
                    pin.validate()?;
                }
                if pins[0] == pins[1] {
                    return Err("encoder requires distinct pads".into());
                }
            }
            (Outputs::Adc { channels, levels }, OutputWiring::Adc(samples)) => {
                if options.pins.is_some() || channels[0] == channels[1] {
                    return Err("ADC encoder requires distinct channels and no GPIO pads".into());
                }
                for (&channel, level) in channels.iter().zip(levels) {
                    samples.get(channel)?;
                    if level.low >= level.high {
                        return Err("ADC encoder low code must be below its high code".into());
                    }
                }
            }
            (
                Outputs::Wheel {
                    channel,
                    low,
                    high,
                    detent,
                },
                OutputWiring::Adc(samples),
            ) => {
                if options.pins.is_some() || wiring.counter.is_some() {
                    return Err("wheel encoder has no GPIO pads or counter".into());
                }
                samples.get(*channel)?;
                if *detent == 0
                    || low >= high
                    || (high - low) % detent != 0
                    || (high - low) / detent < 2
                {
                    return Err("wheel encoder needs a span of at least two whole detents".into());
                }
            }
            _ => return Err("encoder output configuration differs from its wiring".into()),
        }
        if wiring.counter.as_ref().is_some_and(|p| {
            !p.quadrature_wired() || p.phase() != [2, 3, 1, 0][options.rest_phase as usize]
        }) {
            return Err("dial counter connection must start at the declared rest phase".into());
        }
        if let (Outputs::Adc { channels, levels }, OutputWiring::Adc(samples)) =
            (&options.outputs, &wiring.outputs)
        {
            Self::drive_adc(samples, channels, levels, options.rest_phase)?;
        }
        let input = EncoderInput {
            events: Arc::new(Mutex::new(EncoderQueue {
                events: VecDeque::with_capacity(4096),
                final_phase: options.rest_phase,
            })),
            phase_ticks: options.phase_ticks,
            rest_phase: options.rest_phase,
        };
        let phase = options.rest_phase;
        let position = match &options.outputs {
            Outputs::Wheel {
                low, high, detent, ..
            } => (high - low) / detent / 2,
            _ => 0,
        };
        let encoder = Self {
            options,
            wiring,
            input,
            phase,
            position,
        };
        encoder.drive_wheel()?;
        Ok(encoder)
    }
    /// Body initialization drives the declared external rest state explicitly.
    pub fn initialize(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        if matches!(self.options.outputs, Outputs::Wheel { .. }) {
            return self.drive_wheel();
        }
        Self::drive_phase(&self.options, &mut self.wiring.outputs, cx, self.phase)
    }
    fn drive_wheel(&self) -> Result<(), String> {
        if let (
            Outputs::Wheel {
                channel,
                low,
                detent,
                ..
            },
            OutputWiring::Adc(samples),
        ) = (&self.options.outputs, &self.wiring.outputs)
        {
            samples.set(*channel, low + detent * self.position)?;
        }
        Ok(())
    }
    /// Move the wheel by the direction of a Gray-code phase change.
    fn step_wheel(&mut self, phase: u8) -> Result<(), String> {
        let Outputs::Wheel {
            low, high, detent, ..
        } = self.options.outputs
        else {
            return Ok(());
        };
        let order = [0u8, 1, 3, 2];
        let index = |p: u8| order.iter().position(|q| *q == p).unwrap_or(0);
        let count = (high - low) / detent;
        match (index(phase) + 4 - index(self.phase)) % 4 {
            1 => self.position = (self.position + 1) % count,
            3 => self.position = (self.position + count - 1) % count,
            _ => {}
        }
        self.drive_wheel()
    }
    fn drive_adc(
        samples: &Samples,
        channels: &[usize; 2],
        levels: &[Levels; 2],
        phase: u8,
    ) -> Result<(), String> {
        for ((&channel, level), high) in channels
            .iter()
            .zip(levels)
            .zip([phase & 2 != 0, phase & 1 != 0])
        {
            samples.set(channel, if high { level.high } else { level.low })?;
        }
        Ok(())
    }
    fn drive_phase(
        options: &Options,
        outputs: &mut OutputWiring,
        cx: &mut Cx<'_>,
        phase: u8,
    ) -> Result<(), String> {
        let high = [phase & 2 != 0, phase & 1 != 0];
        match (&options.outputs, outputs) {
            (Outputs::Gpio, OutputWiring::Gpio(gpio)) => {
                for (pin, level) in options.pins.unwrap().into_iter().zip(high) {
                    gpio.input(cx, pin, level)?;
                }
            }
            (Outputs::Adc { channels, levels }, OutputWiring::Adc(samples)) => {
                Self::drive_adc(samples, channels, levels, phase)?;
            }
            // A wheel is driven by `step_wheel`, which knows the previous phase.
            (Outputs::Wheel { .. }, OutputWiring::Adc(_)) => {}
            _ => return Err("encoder output configuration differs from its wiring".into()),
        }
        Ok(())
    }
    pub fn queue_cycles(&mut self, now: u64, cycles: i32) -> Result<(), String> {
        self.input.queue_cycles(now, cycles)
    }
    pub fn queue_edges(&mut self, now: u64, edges: i32) -> Result<(), String> {
        self.input.queue_edges(now, edges)
    }
    pub fn input(&self) -> EncoderInput {
        self.input.clone()
    }
    pub fn phase(&self) -> u8 {
        self.phase
    }
}
impl fujimod_emulator_devices::capability::RotaryInput for Encoder {
    fn admit_edges(&self, now: u64, edges: i32) -> Result<(), String> {
        self.input.admit_edges(now, edges)
    }
    fn queue_edges(&mut self, now: u64, edges: i32) -> Result<(), String> {
        self.input.queue_edges(now, edges)
    }
}
impl Device for Encoder {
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
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(
            self.name(),
            &(self.phase, self.position, &self.input.events.lock().events),
        )
    }
    fn validate_checkpoint(
        &self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let _: (u8, u16, VecDeque<(u64, u8)>) = saved.decode(self.name())?;
        Ok(())
    }
    fn restore_checkpoint(
        &mut self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let (phase, position, events): (u8, u16, VecDeque<(u64, u8)>) =
            saved.decode(self.name())?;
        self.phase = phase;
        self.position = position;
        let mut queue = self.input.events.lock();
        queue.final_phase = events.back().map_or(phase, |event| event.1);
        queue.events = events;
        Ok(())
    }

    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(
            serde_json::json!({"phase":self.phase,"position":self.position,"rest_phase":self.input.rest_phase,"phase_ticks":self.input.phase_ticks,"events":self.input.events.lock().events}),
        )
    }
    fn name(&self) -> &'static str {
        "encoder"
    }
    fn read(&mut self, cx: &mut Cx<'_>, _: u64, _: u8) -> u64 {
        cx.unmodeled();
        0
    }
    fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, _: u64) {
        cx.unmodeled();
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.input.events.lock().events.front().map(|e| e.0)
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let events = self.input.events.clone();
        let mut queue = events.lock();
        while let Some(&(at, phase)) = queue.events.front() {
            if at > cx.now() {
                break;
            }
            if let Err(error) = self.step_wheel(phase).and_then(|()| {
                Self::drive_phase(&self.options, &mut self.wiring.outputs, cx, phase)
            }) {
                cx.fail(error);
                return;
            }
            if let Some(counter) = &self.wiring.counter {
                let ordinal = [2, 3, 1, 0][phase as usize];
                if let Err(error) = counter.quadrature_phase(cx, ordinal) {
                    cx.fail(error);
                    return;
                }
            }
            self.phase = phase;
            queue.events.pop_front();
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, _: u64) {
        self.advance(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(low: u16, high: u16, detent: u16, samples: &Samples) -> Result<Encoder, String> {
        Encoder::new(
            Options {
                pins: None,
                outputs: Outputs::Wheel {
                    channel: 3,
                    low,
                    high,
                    detent,
                },
                phase_ticks: 10,
                rest_phase: 3,
            },
            Wiring {
                outputs: OutputWiring::Adc(samples.clone()),
                counter: None,
            },
        )
    }

    #[test]
    fn a_wheel_rests_in_the_middle_of_its_span() {
        let samples = Samples::new(vec![4095; 8]).unwrap();
        wheel(240, 4080, 240, &samples).unwrap();
        // 16 detents: rest at the 8th, 240 + 8 * 240.
        assert_eq!(samples.get(3).unwrap(), 2160);
    }

    #[test]
    fn a_wheel_needs_whole_detents_and_two_of_them() {
        let samples = Samples::new(vec![4095; 8]).unwrap();
        assert!(wheel(240, 4080, 0, &samples).is_err());
        assert!(wheel(240, 3800, 240, &samples).is_err());
        assert!(wheel(240, 480, 240, &samples).is_err());
        assert!(wheel(4080, 240, 240, &samples).is_err());
    }
}
