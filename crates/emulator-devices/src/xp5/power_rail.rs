//! The X-Processor 5 supply rail: the latch pin releases it, the power
//! controller's wake alarm restores it, and the controller's register bank is
//! what survives while it is off. Times are board ticks, which on this
//! processor are nanoseconds.
use crate::power_supply::{PowerSupply, SharedSupply, Supply};
use std::sync::{Arc, Mutex};

struct State {
    supply: Supply,
    alarm_due: Option<u64>,
    registers: Vec<u16>,
    /// Registers a cold-built controller loads when it attaches.
    restored: Option<Vec<u16>>,
    now: u64,
}

#[derive(Clone)]
pub struct PowerRail(Arc<Mutex<State>>);

fn encode(registers: &[u16]) -> Vec<u8> {
    registers
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect()
}

impl PowerSupply for State {
    fn supply(&self) -> Supply {
        self.supply
    }
    fn next_deadline(&self) -> Option<u64> {
        self.alarm_due
    }
    fn advance(&mut self, at: u64) -> Result<(), String> {
        if at < self.now {
            return Err("power time moved backward".into());
        }
        if self.alarm_due.is_some_and(|due| due <= at) {
            self.alarm_due = None;
            if self.supply == Supply::Off {
                self.supply = Supply::Wake;
            }
        }
        self.now = at;
        Ok(())
    }
    fn retained(&self) -> Option<Vec<u8>> {
        (!self.registers.is_empty()).then(|| encode(&self.registers))
    }
}

impl PowerRail {
    /// A rail whose controller starts from its declared registers.
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            supply: Supply::On,
            alarm_due: None,
            registers: Vec::new(),
            restored: None,
            now: 0,
        })))
    }
    /// A rail for a cold-built board: the controller loads `retained`, the
    /// bytes the previous epoch's rail reported.
    pub fn cold(retained: &[u8]) -> Result<Self, String> {
        if retained.is_empty() || !retained.len().is_multiple_of(2) {
            return Err("retained power-controller registers are not whole words".into());
        }
        let words: Vec<u16> = retained
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let rail = Self::new();
        rail.0.lock().unwrap().restored = Some(words);
        Ok(rail)
    }
    /// The session's view of this rail.
    pub fn supply(&self) -> SharedSupply {
        self.0.clone()
    }
    /// The latch pin is released at `at`: the supply goes off.
    pub fn release(&self, at: u64) -> Result<(), String> {
        let mut state = self.0.lock().map_err(|_| "power rail poisoned")?;
        state.advance(at)?;
        state.supply = Supply::Off;
        Ok(())
    }
    /// The controller's armed wake deadline, or `None` when disarmed.
    pub fn set_alarm_due(&self, due: Option<u64>) {
        self.0.lock().unwrap().alarm_due = due;
    }
    /// The controller's register bank after a change.
    pub fn publish_registers(&self, registers: &[u16]) {
        let mut state = self.0.lock().unwrap();
        if state.registers != registers {
            state.registers = registers.to_vec();
        }
    }
    /// The registers a cold-built controller starts from, taken once.
    pub fn take_restored(&self) -> Option<Vec<u16>> {
        self.0.lock().unwrap().restored.take()
    }
}
impl Default for PowerRail {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_then_alarm_wakes_at_the_due_tick_and_registers_survive() {
        let rail = PowerRail::new();
        rail.publish_registers(&[1, 2, 0x0102]);
        rail.set_alarm_due(Some(5_000));
        rail.release(1_000).unwrap();
        let supply = rail.supply();
        assert_eq!(supply.lock().unwrap().supply(), Supply::Off);
        assert_eq!(supply.lock().unwrap().next_deadline(), Some(5_000));
        supply.lock().unwrap().advance(4_999).unwrap();
        assert_eq!(supply.lock().unwrap().supply(), Supply::Off);
        supply.lock().unwrap().advance(5_000).unwrap();
        assert_eq!(supply.lock().unwrap().supply(), Supply::Wake);
        let kept = supply.lock().unwrap().retained().unwrap();
        let next = PowerRail::cold(&kept).unwrap();
        assert_eq!(next.take_restored(), Some(vec![1, 2, 0x0102]));
        assert_eq!(next.take_restored(), None);
        assert!(PowerRail::cold(&[1]).is_err());
    }
    #[test]
    fn an_alarm_that_passes_while_powered_is_discarded() {
        let rail = PowerRail::new();
        rail.set_alarm_due(Some(10));
        rail.supply().lock().unwrap().advance(20).unwrap();
        assert_eq!(rail.supply().lock().unwrap().supply(), Supply::On);
        assert_eq!(rail.supply().lock().unwrap().next_deadline(), None);
    }
}
