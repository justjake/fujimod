//! Main power-hold output word on XP4 (0xfff4a400 on X-T3 5.11).
//!
//! Writing 1 keeps the main supply latched; writing 0 releases the hold and
//! cuts power (`cx.power_off()`).
use fujimod_emulator_devices::{Cx, Device, Record, Value, checkpoint::Checkpoint};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    address: u64,
    held: bool,
}

/// Single aligned 32-bit power-hold register.
pub struct PowerHold {
    state: State,
}

impl PowerHold {
    pub fn new(address: u64) -> Result<Self, String> {
        if !address.is_multiple_of(4) || address.checked_add(4).is_none_or(|end| end > 1u64 << 32) {
            return Err("power hold address must be an aligned 32-bit word".into());
        }
        Ok(Self {
            state: State {
                address,
                held: true,
            },
        })
    }

    fn decode(&self, saved: &Checkpoint) -> Result<State, String> {
        if !saved.children().is_empty() || !saved.blobs().is_empty() {
            return Err("power hold checkpoint has unexpected attachments".into());
        }
        let state: State = saved.decode(self.name())?;
        if state.address != self.state.address {
            return Err("power hold checkpoint address differs".into());
        }
        Ok(state)
    }
}

impl Device for PowerHold {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "xp4-power-hold"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if address != self.state.address || size != 4 {
            cx.unsupported("power hold requires a 32-bit word access at its address");
            return 0;
        }
        u64::from(self.state.held)
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if address != self.state.address || size != 4 {
            cx.unsupported("power hold requires a 32-bit word access at its address");
            return;
        }
        match value {
            1 => self.state.held = true,
            0 => {
                self.state.held = false;
                if let Err(error) = cx.power_off() {
                    cx.fail(error);
                    return;
                }
            }
            _ => {
                cx.unsupported("power hold accepts only 0 (release) or 1 (hold)");
                return;
            }
        }
        cx.record(Record::new(
            "XP4 power hold write",
            [
                ("address", Value::int(address)),
                ("value", Value::int(value)),
                ("core", Value::int(cx.cpu as u64)),
                ("pc", Value::int(cx.pc)),
                ("tick", Value::int(cx.now())),
            ],
        ));
    }

    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &self.state)
    }

    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.decode(saved).map(|_| ())
    }

    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.state = self.decode(saved)?;
        Ok(())
    }

    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        serde_json::to_value(&self.state).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::Host;

    #[derive(Default)]
    struct Capture {
        powered_off: bool,
        records: Vec<Record>,
    }

    impl Host for Capture {
        fn now(&self) -> u64 {
            42
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            panic!("unexpected deadline")
        }
        fn set_irq(&mut self, _: u32, _: bool) {
            panic!("unexpected IRQ")
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            panic!("unexpected IRQ")
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            panic!("unexpected DMA")
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!("unexpected DMA")
        }
        fn record(&mut self, record: Record) {
            self.records.push(record);
        }
        fn power_off(&mut self) -> Result<(), String> {
            self.powered_off = true;
            Ok(())
        }
    }

    #[test]
    fn writing_zero_releases_power_hold_and_cuts_power() {
        let mut dev = PowerHold::new(0xfff4_a400).unwrap();
        let mut host = Capture::default();
        {
            let mut cx = Cx::new(&mut host, 0, 0x10702f4, 0);
            assert_eq!(dev.read(&mut cx, 0xfff4_a400, 4), 1);
            dev.write(&mut cx, 0xfff4_a400, 4, 1);
            assert!(cx.refusal().is_none());
        }
        assert!(!host.powered_off);
        {
            let mut cx = Cx::new(&mut host, 0, 0x10702f4, 0);
            dev.write(&mut cx, 0xfff4_a400, 4, 0);
            assert!(cx.refusal().is_none());
            assert_eq!(dev.read(&mut cx, 0xfff4_a400, 4), 0);
        }
        assert!(host.powered_off);
    }

    #[test]
    fn checkpoint_round_trips_state() {
        let mut dev = PowerHold::new(0xfff4_a400).unwrap();
        let mut host = Capture::default();
        {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            dev.write(&mut cx, 0xfff4_a400, 4, 0);
        }
        let saved = dev.checkpoint().unwrap();
        let mut restored = PowerHold::new(0xfff4_a400).unwrap();
        restored.validate_checkpoint(&saved).unwrap();
        restored.restore_checkpoint(&saved).unwrap();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        assert_eq!(restored.read(&mut cx, 0xfff4_a400, 4), 0);
    }
}
