//! XP5 GPIO pin state that the controller, its drivers and its inputs share.
use crate::parts::pins::{DriveInput, LowHistory, OutputLowHistory, Pin};
use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};
use std::{
    ops::{Deref, DerefMut},
    sync::{Arc, LockResult, Mutex, MutexGuard, PoisonError},
};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Port {
    pub registers: [u32; 9],
    pub input: u16,
    pub output_rising_edges: [u64; 16],
    /// Time the output-data latch last fell, while the pin is still low.
    #[serde(default)]
    pub output_low_since: [Option<u64>; 16],
    /// Duration of the most recently completed low interval of the latch.
    #[serde(default)]
    pub output_last_low_ticks: [u64; 16],
}
/// How the pad-sampling word (+0x14) is formed from a port's registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PadModel {
    /// +8 is the output mask and +4 the data (the original model; the default).
    #[default]
    Legacy,
    /// +4 is the output enable and +0 the output-data latch. Inferred from the stock drive writer
    /// (data at +0) and from a setup program that sets +4 and clears +8 to make a pin an output.
    DataLatch,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Pins {
    #[serde(default)]
    pub pad_model: PadModel,
    pub ports: Vec<Port>,
    pub global: u16,
    pub special: u32,
    #[serde(default)]
    pub focus_pulses: u64,
}
/// The GPIO pin state that the controller, its drivers and its inputs share.
pub struct PinBank {
    state: Mutex<Pins>,
    registers: ArcSwap<PinRegisters>,
}
/// A GPIO access reads a single coherent publication, even if a pin driver
/// updates the latch or input levels concurrently.
pub struct PinRegisters {
    pub ports: [[u32; 9]; 20],
    samples: [u32; 20],
    pub global: u16,
    pub special: u32,
}
impl PinRegisters {
    fn from_pins(pins: &Pins) -> Self {
        Self {
            ports: std::array::from_fn(|port| pins.ports[port].registers),
            samples: std::array::from_fn(|port| pins.word(port)),
            global: pins.global,
            special: pins.special,
        }
    }
    pub fn word(&self, port: usize) -> u32 {
        self.samples[port]
    }
}
pub struct PinGuard<'a> {
    state: MutexGuard<'a, Pins>,
    registers: &'a ArcSwap<PinRegisters>,
    modified: bool,
}
impl Deref for PinGuard<'_> {
    type Target = Pins;
    fn deref(&self) -> &Pins {
        &self.state
    }
}
impl DerefMut for PinGuard<'_> {
    fn deref_mut(&mut self) -> &mut Pins {
        self.modified = true;
        &mut self.state
    }
}
impl Drop for PinGuard<'_> {
    fn drop(&mut self) {
        if self.modified {
            self.registers
                .store(Arc::new(PinRegisters::from_pins(&self.state)));
        }
    }
}
impl PinBank {
    pub fn lock(&self) -> LockResult<PinGuard<'_>> {
        let wrap = |state| PinGuard {
            state,
            registers: &self.registers,
            modified: false,
        };
        self.state
            .lock()
            .map(wrap)
            .map_err(|error| PoisonError::new(wrap(error.into_inner())))
    }
    pub fn read_registers<T>(&self, read: impl FnOnce(&PinRegisters) -> T) -> T {
        read(&self.registers.load())
    }
}
pub type SharedPins = Arc<PinBank>;
impl DriveInput for PinBank {
    fn set_input(&self, pin: Pin, high: bool) {
        self.lock()
            .unwrap()
            .set_input(usize::from(pin.port), usize::from(pin.pin), high);
    }
}
impl OutputLowHistory for PinBank {
    fn low_history(&self, pin: Pin) -> LowHistory {
        let pins = self.lock().unwrap();
        let port = &pins.ports[usize::from(pin.port)];
        let pin = usize::from(pin.pin);
        LowHistory {
            rising_edges: port.output_rising_edges[pin],
            last_low_ticks: port.output_last_low_ticks[pin],
        }
    }
}
impl Default for Pins {
    fn default() -> Self {
        Self {
            pad_model: PadModel::default(),
            ports: vec![
                Port {
                    input: 0xffff,
                    ..Port::default()
                };
                20
            ],
            global: 0,
            special: 0,
            focus_pulses: 0,
        }
    }
}
impl Pins {
    pub fn shared() -> SharedPins {
        let pins = Self::default();
        Arc::new(PinBank {
            registers: ArcSwap::from_pointee(PinRegisters::from_pins(&pins)),
            state: Mutex::new(pins),
        })
    }
    pub fn set_input(&mut self, port: usize, pin: usize, high: bool) {
        let bit = 1u16 << pin;
        if high {
            self.ports[port].input |= bit;
        } else {
            self.ports[port].input &= !bit;
        }
    }
    /// Output-data latch at +0, written by the masked drive operation
    /// (146c3d4). Attached GPIO chip selects consume this drive signal.
    pub fn output_level(&self, port: usize, pin: usize) -> u32 {
        (self.ports[port].registers[0] >> pin) & 1
    }
    /// Count output-data low-to-high transitions even if a peripheral did not
    /// access its bus between deselection and selection.
    pub fn output_rising_edges(&self, port: usize, pin: usize) -> u64 {
        self.ports[port].output_rising_edges[pin]
    }
    /// Whether the pin's output driver is on, where the pad model establishes the enable
    /// register (`DataLatch`: +4). `None` for `Legacy`, whose enable register is not established
    /// for chip selects.
    pub fn output_enabled(&self, port: usize, pin: usize) -> Option<bool> {
        match self.pad_model {
            PadModel::Legacy => None,
            PadModel::DataLatch => Some((self.ports[port].registers[1] >> pin) & 1 != 0),
        }
    }
    pub fn level(&self, port: usize, pin: usize) -> u32 {
        (self.word(port) >> pin) & 1
    }
    /// The pad-sampling word (+0x14): an output pin reads its output-data latch, any other pin
    /// its external level. Which registers hold the output enable and the data depends on
    /// `pad_model`.
    pub fn word(&self, port: usize) -> u32 {
        let p = &self.ports[port];
        let (output, data) = match self.pad_model {
            PadModel::Legacy => (p.registers[2] & 0xffff, p.registers[1]),
            PadModel::DataLatch => (p.registers[1] & 0xffff, p.registers[0]),
        };
        (p.input as u32 & !output) | (data & output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_pin_reads_its_data_latch_and_an_input_pin_its_pad() {
        let mut pins = Pins::default();
        pins.ports[0].registers[0] = 0x00f0; // +0: output data
        pins.ports[0].registers[1] = 0x0030; // +4
        pins.ports[0].registers[2] = 0xffff; // +8
        pins.set_input(0, 0, false);
        pins.set_input(0, 4, false);
        // Legacy (default): +8 selects every pin as an output, and +4 is the data.
        assert_eq!(pins.pad_model, PadModel::Legacy);
        assert_eq!(pins.word(0), 0x0030);
        // Data latch: +4 selects pins 4 and 5; the others follow their pads.
        pins.pad_model = PadModel::DataLatch;
        assert_eq!(pins.word(0), 0xfffe);
        assert_eq!(pins.level(0, 0), 0);
        assert_eq!(pins.level(0, 4), 1);
        // With no output enabled, every pin follows its pad whatever +8 holds.
        pins.ports[0].registers[1] = 0;
        assert_eq!(pins.word(0), 0xffee);
    }
}
