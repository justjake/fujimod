//! Serial register endpoint connected to the power wake countdown.
use fujimod_emulator_devices::{Cx, checkpoint::Checkpoint, exr2::wake_alarm::WakeAlarm};
use fujimod_emulator_parts_io::spi::{Endpoint, RegisterFile, RegisterOptions, Shift};
use std::sync::{Arc, Mutex};

/// Shared by the serial controller and the SoC's power-hold output.
pub type Power = Arc<Mutex<WakeAlarm>>;

pub struct PowerEndpoint {
    registers: RegisterFile,
    power: Power,
}
impl PowerEndpoint {
    pub fn new(options: RegisterOptions, power: Power) -> Result<Self, String> {
        for register in [0x68, 0x69, 0x6a] {
            if !options
                .registers
                .iter()
                .any(|(address, _)| *address == register)
                || options.status_registers.contains(&register)
                || options
                    .clock
                    .as_ref()
                    .is_some_and(|clock| clock.registers.contains(&register))
            {
                return Err("wake registers must be writable command registers".into());
            }
        }
        let packet_count = options
            .registers
            .iter()
            .filter(|(address, _)| (0x50..=0x5f).contains(address))
            .count();
        if packet_count != 0
            && (packet_count != 16
                || options
                    .status_registers
                    .iter()
                    .any(|address| (0x50..=0x5f).contains(address))
                || options.clock.as_ref().is_some_and(|clock| {
                    clock
                        .registers
                        .iter()
                        .any(|address| (0x50..=0x5f).contains(address))
                }))
        {
            return Err("power packet requires sixteen writable registers".into());
        }
        let packet = (0x50..=0x5f)
            .map(|address| {
                options
                    .registers
                    .iter()
                    .find(|(key, _)| *key == address)
                    .map(|(_, value)| *value)
            })
            .collect::<Option<Vec<_>>>();
        let registers = RegisterFile::new(options)?;
        if let Some(packet) = packet {
            let bytes: [u8; 16] = packet.try_into().map_err(|_| "invalid power packet")?;
            power
                .lock()
                .map_err(|_| "power alarm poisoned")?
                .initialize_packet(bytes)?;
        }
        Ok(Self { registers, power })
    }
}
impl Endpoint for PowerEndpoint {
    fn name(&self) -> &'static str {
        "exr2-power-endpoint"
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        let state = self.power.lock().map_err(|_| "power alarm poisoned")?;
        Ok(Checkpoint::encode(self.name(), &*state)?
            .with_children(vec![self.registers.checkpoint()?]))
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let _: WakeAlarm = saved.decode(self.name())?;
        if saved.children().len() != 1 {
            return Err("power endpoint register state missing".into());
        }
        self.registers.validate_checkpoint(&saved.children()[0])
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let state: WakeAlarm = saved.decode(self.name())?;
        self.registers.restore_checkpoint(&saved.children()[0])?;
        *self.power.lock().map_err(|_| "power alarm poisoned")? = state;
        Ok(())
    }
    fn status_value(&self, register: u8) -> Result<u8, String> {
        self.registers.status_value(register)
    }
    fn status_input(&mut self, register: u8, value: u8) -> Result<(), String> {
        self.registers.status_input(register, value)
    }
    fn backup_power_lost(
        &mut self,
        registers: std::ops::Range<usize>,
        at: u64,
    ) -> Result<(), String> {
        if registers != (0x50..0x60) {
            return Err("backup power input does not name the MCU packet".into());
        }
        let mut power = self.power.lock().map_err(|_| "power alarm poisoned")?;
        let mut next = power.clone();
        for index in 0..16 {
            next.write_packet(at, index, 0)?;
        }
        self.registers.backup_power_lost(registers, at)?;
        *power = next;
        Ok(())
    }
    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(
            serde_json::json!({"registers":self.registers.fingerprint()?,
            "power":*self.power.lock().map_err(|_| "power alarm poisoned")?}),
        )
    }
    fn state(&self) -> serde_json::Value {
        self.registers.state()
    }
    fn validate(&self, shift: Shift) -> Result<(), String> {
        self.registers.validate(shift)
    }
    fn transfer(&mut self, cx: &mut Cx<'_>, shift: Shift, at: u64) -> Result<u16, String> {
        self.registers.validate(shift)?;
        let register = (shift.word >> 8 & 0x7f) as u8;
        if shift.word & 0x8000 != 0 && matches!(register, 0x50..=0x5f | 0x68..=0x6a) {
            let mut power = self.power.lock().map_err(|_| "power alarm poisoned")?;
            // Validate the whole effect before changing either owner.
            let mut next = power.clone();
            if (0x50..=0x5f).contains(&register) {
                next.write_packet(at, usize::from(register - 0x50), shift.word as u8)?;
            } else {
                next.write(at, register, shift.word as u8)?;
            }
            let reply = self.registers.transfer(cx, shift, at)?;
            *power = next;
            Ok(reply)
        } else {
            self.registers.transfer(cx, shift, at)
        }
    }
    fn advance(&mut self, _: &mut Cx<'_>, at: u64) -> Result<(), String> {
        self.power
            .lock()
            .map_err(|_| "power alarm poisoned")?
            .advance(at)
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.power.lock().ok()?.next_deadline()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{exr2::wake_alarm::Supply, test_host::TestHost};
    #[test]
    fn backup_power_loss_clears_packet_and_restarts_clock() {
        use fujimod_emulator_parts_io::spi::ClockOptions;

        let power = Arc::new(Mutex::new(WakeAlarm::new(100, 10).unwrap()));
        let registers = (0x50..=0x5f)
            .map(|register| (register, 0x55))
            .chain((0x41..=0x44).map(|register| (register, 0x77)))
            .chain([(0x60, 0x42), (0x68, 0), (0x69, 0), (0x6a, 0)])
            .collect();
        let mut endpoint = PowerEndpoint::new(
            RegisterOptions {
                registers,
                readable: true,
                status_registers: vec![0x60],
                clock: Some(ClockOptions {
                    registers: [0x41, 0x42, 0x43, 0x44],
                    initial_seconds: 845_000_000,
                    ticks_per_second: 100,
                    maximum_seconds: 900_000_000,
                    started: 0,
                }),
            },
            power.clone(),
        )
        .unwrap();

        endpoint.backup_power_lost(0x50..0x60, 20).unwrap();
        assert_eq!(power.lock().unwrap().packet(), Some([0; 16]));
        let mut host = TestHost::new();
        let mut read = |register: u8, tick| {
            endpoint
                .transfer(
                    &mut host.cx(),
                    Shift {
                        word: u16::from(register) << 8,
                        bits: 16,
                        receive: true,
                    },
                    tick,
                )
                .unwrap()
        };
        for register in (0x41..=0x44).chain(0x50..=0x5f) {
            assert_eq!(read(register, 20), 0);
        }
        assert_eq!(read(0x60, 20), 0x42);
        assert_eq!(read(0x41, 119), 0);
        assert_eq!(read(0x41, 120), 1);
    }

    #[test]
    fn serial_writes_arm_the_same_power_state_used_by_supply_hold() {
        let power = Arc::new(Mutex::new(WakeAlarm::new(100, 10).unwrap()));
        let mut part = PowerEndpoint::new(
            RegisterOptions {
                registers: (0x50..=0x5f)
                    .map(|register| (register, register))
                    .chain([(0x68, 0), (0x69, 0), (0x6a, 0)])
                    .collect(),
                readable: true,
                status_registers: vec![],
                clock: None,
            },
            power.clone(),
        )
        .unwrap();
        let mut host = TestHost::new();
        let mut clock = fujimod_emulator_devices::exr2::clock::Clocks::new(
            fujimod_emulator_devices::exr2::clock::Options {
                output_settle_ticks: 2,
                reset_ready: true,
            },
            (),
        )
        .unwrap();
        clock.output().attach_power(power.clone()).unwrap();
        for (at, word) in [(0, 0xd5ab), (1, 0xe901), (2, 0xea00), (3, 0xe801)] {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            part.transfer(
                &mut cx,
                Shift {
                    word,
                    bits: 16,
                    receive: true,
                },
                at,
            )
            .unwrap();
        }
        host.now = 4;
        fujimod_emulator_devices::test_host::write(
            &mut clock,
            &mut host,
            fujimod_emulator_devices::exr2::clock::BASE + 0x84,
            0,
        );
        {
            let mut state = power.lock().unwrap();
            let packet = state.packet().unwrap();
            assert_eq!(packet[5], 0xab);
            assert_eq!(packet[4], 0x54);
            state.advance(14).unwrap();
            assert_eq!(state.supply(), Supply::Off);
            state.advance(103).unwrap();
            assert_eq!(state.supply(), Supply::Wake);
            state.acknowledge_wake().unwrap();
            assert_eq!(state.packet().unwrap(), packet);
        }
    }
}
