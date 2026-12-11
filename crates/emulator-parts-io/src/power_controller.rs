//! Four-byte, MSB-first power-controller protocol with explicit checksum and
//! register effects.
//! This is an emulated register file, not an identified external PMIC.
use fujimod_emulator_devices::xp5::power_rail::PowerRail;
use fujimod_emulator_devices::{checkpoint::Checkpoint, power_supply::SerialHold};
use serde::{Deserialize, Serialize};

impl super::serial::Endpoint for PowerController {
    fn name(&self) -> &'static str {
        "power-controller"
    }
    fn validate(&self, frame: super::serial::Frame) -> Result<(), String> {
        if frame.bits != 8 || frame.mode != 3 {
            Err("power controller requires an 8-bit mode3 frame".into())
        } else {
            Ok(())
        }
    }
    fn reset_transaction(&mut self) {
        self.reset_transfer();
    }
    fn transfer(&mut self, frame: super::serial::Frame, now_ns: u64) -> u16 {
        self.advance(now_ns);
        self.exchange(frame.word as u8).into()
    }
    fn set_input_bits(&mut self, register: u8, mask: u16, value: u16) -> Result<(), String> {
        if register > 0x7f || value & !mask != 0 {
            return Err("power-controller input bits outside the register or mask".into());
        }
        let old = self.register(register);
        let n = register as usize;
        if self.inputs.len() != 128 {
            self.inputs.resize(128, 0);
        }
        self.inputs[n] |= mask;
        self.set_register(register, (old & !mask) | value);
        Ok(())
    }
    fn input_bits(&self, register: u8) -> Result<u16, String> {
        if register > 0x7f {
            return Err("power-controller register is outside 0..=0x7f".into());
        }
        Ok(self.register(register))
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let state: Self = saved.decode(self.name())?;
        if state.registers.len() != 128
            || state.position >= 4
            || !matches!(state.inputs.len(), 0 | 128)
        {
            return Err("invalid power controller checkpoint".into());
        }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let rail = self.rail.take();
        let serial_hold = self.serial_hold.take();
        *self = saved.decode(self.name())?;
        self.rail = rail;
        self.serial_hold = serial_hold;
        self.publish();
        Ok(())
    }
    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap()
    }
    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        let decoded: Self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        if decoded.registers.len() != 128
            || decoded.position >= 4
            || !matches!(decoded.inputs.len(), 0 | 128)
        {
            return Err("invalid power controller checkpoint".into());
        }
        let rail = self.rail.take();
        let serial_hold = self.serial_hold.take();
        *self = decoded;
        self.rail = rail;
        self.serial_hold = serial_hold;
        self.publish();
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Rtc {
    seconds: u32,
    anchor_ns: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Alarm {
    low: u8,
    high: u8,
    enable: u8,
    enable_value: u16,
    due_ns: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PowerController {
    registers: Vec<u16>,
    request: [u8; 4],
    position: usize,
    reply: u16,
    pub bad_checksums: u64,
    #[serde(default)]
    rtc: Option<Rtc>,
    #[serde(default)]
    now_ns: u64,
    #[serde(default)]
    alarm: Option<Alarm>,
    /// Bits of each register driven from outside (cable, switches). Driver
    /// writes leave them alone: a status bit reports the outside world, and a
    /// write that cleared it would hide a cable present before the write.
    #[serde(default)]
    inputs: Vec<u16>,
    /// The supply rail this controller keeps its registers for and arms its
    /// wake alarm on. Wiring, not state: a checkpoint does not carry it.
    #[serde(skip)]
    rail: Option<PowerRail>,
    #[serde(skip)]
    serial_hold: Option<SerialHold>,
}
impl Default for PowerController {
    fn default() -> Self {
        Self::new()
    }
}
impl PowerController {
    pub fn new() -> Self {
        let mut registers = vec![0; 128];
        registers[0] = 0x200; // Default active power state; bit 10 is clear.
        registers[3] = 600; // Declared battery-voltage sample.
        registers[7] = 500; // Declared thermistor sample.
        registers[0xe] = 1; // Declared installed-battery state.
        Self {
            registers,
            request: [0; 4],
            position: 0,
            reply: 0,
            bad_checksums: 0,
            rtc: None,
            now_ns: 0,
            alarm: None,
            inputs: vec![0; 128],
            rail: None,
            serial_hold: None,
        }
    }
    /// Wire this controller to the supply rail: its register bank is what the
    /// rail retains while the supply is off, and its armed wake alarm is the
    /// rail's wake deadline. A cold-built rail loads the registers the previous
    /// supply cycle retained.
    pub fn attach_rail(&mut self, rail: PowerRail) -> Result<(), String> {
        if let Some(words) = rail.take_restored() {
            if words.len() != self.registers.len() {
                return Err("retained power-controller registers differ in size".into());
            }
            self.registers = words;
        }
        self.rail = Some(rail);
        self.publish();
        Ok(())
    }
    /// Restore only the backed words on a controller whose checksum write
    /// releases the XP5 rail.
    pub fn attach_serial_hold(&mut self, rail: PowerRail, hold: SerialHold) -> Result<(), String> {
        let registers = &hold.retained_registers;
        if self.rail.is_some()
            || hold.register >= 0x80
            || registers.iter().any(|&index| index >= 0x80)
            || registers
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != registers.len()
        {
            return Err("invalid checksum power supply wiring".into());
        }
        if let Some(words) = rail.take_restored() {
            if words.len() != registers.len() {
                return Err("retained power-controller registers differ in size".into());
            }
            for (&index, word) in registers.iter().zip(words) {
                self.set_register(index, word);
            }
        }
        rail.retain_registers(registers.clone());
        self.rail = Some(rail);
        self.serial_hold = Some(hold);
        self.publish();
        Ok(())
    }

    fn publish(&self) {
        if let Some(rail) = &self.rail {
            rail.publish_registers(&self.registers);
            rail.set_alarm_due(self.alarm_due_ns());
        }
    }
    pub fn reset_transfer(&mut self) {
        self.position = 0;
    }
    /// Byte position within the current four-byte transfer; 0 means the next
    /// byte is a command.
    pub fn transfer_position(&self) -> usize {
        self.position
    }
    /// Seconds since 2000-01-01, advanced by the VM clock. Invalid/unset
    /// profiles retain bit1 clear until a calendar is committed.
    pub fn configure_rtc(&mut self, seconds: u32, valid: bool) {
        self.rtc = Some(Rtc {
            seconds,
            anchor_ns: self.now_ns,
        });
        self.registers[0x27] = (self.registers[0x27] & !2) | if valid { 2 } else { 0 };
        self.latch_rtc();
    }
    pub fn advance(&mut self, now_ns: u64) {
        self.now_ns = now_ns;
    }
    fn latch_rtc(&mut self) {
        if let Some(rtc) = &self.rtc {
            let seconds = rtc
                .seconds
                .wrapping_add((self.now_ns.saturating_sub(rtc.anchor_ns) / 1_000_000_000) as u32);
            self.registers[0x23] = seconds as u16;
            self.registers[0x24] = (seconds >> 16) as u16;
        }
        self.publish();
    }
    /// Declare the wake alarm: writing `enable_value` to `enable` arms it for the
    /// number of seconds held in the `low`/`high` registers from that write, and
    /// any other value to `enable` disarms it.
    pub fn configure_alarm(&mut self, low: u8, high: u8, enable: u8, enable_value: u16) {
        self.alarm = Some(Alarm {
            low,
            high,
            enable,
            enable_value,
            due_ns: None,
        });
        self.publish();
    }
    /// The virtual time at which the armed wake alarm fires.
    pub fn alarm_due_ns(&self) -> Option<u64> {
        self.alarm.as_ref().and_then(|alarm| alarm.due_ns)
    }
    pub fn register(&self, address: u8) -> u16 {
        self.registers[(address & 0x7f) as usize]
    }
    pub fn set_register(&mut self, address: u8, value: u16) {
        let address = (address & 0x7f) as usize;
        self.registers[address] = value;
        if let Some(alarm) = &self.alarm
            && address == alarm.enable as usize
        {
            let seconds = u64::from(self.registers[alarm.low as usize])
                | u64::from(self.registers[alarm.high as usize]) << 16;
            let driven = value & !self.inputs.get(address).copied().unwrap_or(0);
            let due = (driven == alarm.enable_value).then(|| {
                self.now_ns
                    .saturating_add(seconds.saturating_mul(1_000_000_000))
            });
            if let Some(alarm) = &mut self.alarm {
                alarm.due_ns = due;
            }
        }
        if address == 0x27 && value & 0x200 != 0 {
            let seconds = self.registers[0x1d] as u32 | ((self.registers[0x1e] as u32) << 16);
            self.rtc = Some(Rtc {
                seconds,
                anchor_ns: self.now_ns,
            });
            self.latch_rtc();
        }
        self.publish();
    }
    pub fn exchange(&mut self, byte: u8) -> u8 {
        let n = self.position;
        self.request[n] = byte;
        let command = self.request[0];
        let write = command & 0x80 != 0;
        if n == 0 {
            // Reading the low half latches both halves, preventing a rollover
            // between transfers from tearing the value.
            if !write && command & 0x7f == 0x23 {
                self.latch_rtc();
            }
            self.reply = self.register(command);
        }
        let response = match n {
            0 => command,
            1 => (self.reply >> 8) as u8,
            2 => self.reply as u8,
            3 => {
                let expected = !(command
                    .wrapping_add(self.request[1])
                    .wrapping_add(self.request[2]));
                if byte != expected {
                    self.bad_checksums += 1;
                    // Deliberately fail the driver's checksum comparison.
                    if write {
                        !byte
                    } else {
                        !command
                            .wrapping_add((self.reply >> 8) as u8)
                            .wrapping_add(self.reply as u8)
                            ^ 1
                    }
                } else if write {
                    let held = self
                        .inputs
                        .get((command & 0x7f) as usize)
                        .copied()
                        .unwrap_or(0);
                    let value = u16::from_be_bytes([self.request[1], self.request[2]]);
                    let old = self.register(command);
                    self.set_register(command, (value & !held) | (old & held));
                    if let Some(hold) = &self.serial_hold
                        && command & 0x7f == hold.register
                        && value & !held == hold.off_value & !held
                        && let Some(rail) = &self.rail
                    {
                        rail.request_serial_release();
                    }
                    expected
                } else {
                    !command
                        .wrapping_add((self.reply >> 8) as u8)
                        .wrapping_add(self.reply as u8)
                }
            }
            _ => unreachable!(),
        };
        self.position = (n + 1) & 3;
        response
    }
}

/// Battery fuel gauge behind the I2C register-pointer protocol. Register 4
/// holds a declared charge word read most-significant byte first. No chip
/// identity or behavior for unmodeled registers is implied; I2C controller
/// behavior is separate.
#[derive(Clone, Serialize, Deserialize)]
pub struct FuelGauge {
    registers: Vec<u8>,
    known: Vec<bool>,
}
impl Default for FuelGauge {
    fn default() -> Self {
        Self::new()
    }
}
impl FuelGauge {
    pub fn new() -> Self {
        let mut s = Self {
            registers: vec![0; 256],
            known: vec![false; 256],
        };
        // Declared Q8.8 charge sample.
        s.measurement(4, 0x5f00);
        // Declared retained OCV sample; no physical calibration is implied.
        s.measurement(0xe, 0xd000);
        s
    }
    fn measurement(&mut self, register: u8, value: u16) {
        let n = register as usize;
        self.registers[n..n + 2].copy_from_slice(&value.to_be_bytes());
        self.known[n..n + 2].fill(true);
    }
    pub fn read(&self, register: u8) -> Result<u8, String> {
        let n = register as usize;
        if self.known[n] {
            Ok(self.registers[n])
        } else {
            Err(format!("unmodeled battery-gauge register {register:#x}"))
        }
    }
    pub fn write(&mut self, register: u8, value: u8) -> Result<(), String> {
        // SOC is read-only in this model; reject writes to its two bytes.
        if matches!(register, 4 | 5) {
            return Err("unmodeled battery-gauge SOC write".into());
        }
        self.registers[register as usize] = value;
        self.known[register as usize] = true;
        Ok(())
    }
    /// Read sequential big-endian bytes starting at the selected register.
    /// Unmodeled registers remain unsupported by `read`.
    pub fn read_bytes(&self, register: u8, length: usize) -> Result<Vec<u8>, String> {
        if length > 256 {
            return Err("battery-gauge transfer exceeds register file".into());
        }
        (0..length)
            .map(|n| self.read(register.wrapping_add(n as u8)))
            .collect()
    }
    pub fn write_bytes(&mut self, register: u8, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() > 256 {
            return Err("battery-gauge transfer exceeds register file".into());
        }
        if (0..bytes.len()).any(|n| matches!(register.wrapping_add(n as u8), 4 | 5)) {
            return Err("unmodeled battery-gauge SOC write".into());
        }
        for (n, value) in bytes.iter().enumerate() {
            self.write(register.wrapping_add(n as u8), *value)?;
        }
        Ok(())
    }
}

impl crate::i2c::Registers for FuelGauge {
    fn name(&self) -> &'static str {
        "fuel-gauge"
    }
    fn write(&mut self, register: u8, value: u8) -> Result<(), String> {
        FuelGauge::write(self, register, value)
    }
    fn read(&mut self, register: u8) -> Result<u8, String> {
        FuelGauge::read(self, register)
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let state: Self = saved.decode(self.name())?;
        if state.registers.len() != 256 || state.known.len() != 256 {
            return Err("invalid fuel-gauge checkpoint".into());
        }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        *self = saved.decode(self.name())?;
        Ok(())
    }
    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap()
    }
    fn restore(&mut self, state: &serde_json::Value) -> Result<(), String> {
        let restored: Self = serde_json::from_value(state.clone()).map_err(|e| e.to_string())?;
        if restored.registers.len() != 256 || restored.known.len() != 256 {
            return Err("invalid fuel-gauge checkpoint".into());
        }
        *self = restored;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::power_supply::Supply;

    #[test]
    fn checksum_hold_releases_the_rail_and_switch_wake_restores_backed_words() {
        let rail = PowerRail::new();
        rail.enable_switch_wake();
        let hold = SerialHold {
            register: 0x11,
            off_value: 0x5700,
            retained_registers: vec![0x1f],
        };
        let mut controller = PowerController::new();
        controller
            .attach_serial_hold(rail.clone(), hold.clone())
            .unwrap();
        let _ = [0x9f, 0x12, 0x34, 0x1a].map(|byte| controller.exchange(byte));
        assert_eq!(controller.register(0x1f), 0x1234);
        controller.set_register(0x30, 0x4321);
        let _ = [0x91, 0x57, 0x00, 0x00].map(|byte| controller.exchange(byte));
        assert!(!rail.finish_serial_transfer(20).unwrap());
        assert_eq!(rail.supply().lock().unwrap().supply(), Supply::On);
        for byte in [0x91, 0x57, 0x00] {
            controller.exchange(byte);
            assert!(!rail.finish_serial_transfer(30).unwrap());
        }
        controller.exchange(0x17);
        assert!(rail.finish_serial_transfer(31).unwrap());
        assert!(!rail.finish_serial_transfer(32).unwrap());

        let shared = rail.supply();
        let mut supply = shared.lock().unwrap();
        assert_eq!(supply.supply(), Supply::Off);
        supply.switch(40, false).unwrap();
        assert_eq!(supply.supply(), Supply::Off);
        supply.switch(50, true).unwrap();
        assert_eq!(supply.supply(), Supply::Wake);
        let cold = PowerRail::cold(&supply.retained().unwrap()).unwrap();
        let mut controller = PowerController::new();
        controller.attach_serial_hold(cold.clone(), hold).unwrap();
        assert_eq!(cold.supply().lock().unwrap().supply(), Supply::On);
        assert_eq!(controller.register(0x1f), 0x1234);
        assert_eq!(
            controller.register(0x30),
            PowerController::new().register(0x30)
        );
    }

    #[test]
    fn external_input_bits_change_only_their_mask() {
        use crate::serial::Endpoint;
        let mut m = PowerController::new();
        m.set_register(0x12, 0xc305);
        m.set_input_bits(0x12, 0x30, 0x10).unwrap();
        assert_eq!(m.register(0x12), 0xc315);
        m.set_input_bits(0x12, 0x30, 0).unwrap();
        assert_eq!(m.register(0x12), 0xc305);
        assert!(m.set_input_bits(0x12, 0x30, 0x40).is_err());
        assert!(m.set_input_bits(0x80, 0x30, 0x10).is_err());
    }
    #[test]
    fn driver_write_keeps_external_input_bits() {
        use crate::serial::Endpoint;
        fn write(m: &mut PowerController, r: u8, value: u16) {
            let [hi, lo] = value.to_be_bytes();
            let command = 0x80 | r;
            for byte in [
                command,
                hi,
                lo,
                !(command.wrapping_add(hi).wrapping_add(lo)),
            ] {
                m.exchange(byte);
            }
        }
        let mut m = PowerController::new();
        // Cable present before the driver initialises the supply register.
        m.set_input_bits(0x12, 0x30, 0x10).unwrap();
        write(&mut m, 0x12, 0x0100);
        assert_eq!(m.register(0x12), 0x0110);
        write(&mut m, 0x12, 0x0330);
        assert_eq!(m.register(0x12), 0x0310);
        m.set_input_bits(0x12, 0x30, 0).unwrap();
        assert_eq!(m.register(0x12), 0x0300);
        // Registers without inputs stay fully writable.
        write(&mut m, 0x11, 0xffff);
        assert_eq!(m.register(0x11), 0xffff);
    }
    #[test]
    fn byte_order_checksum_and_rejected_write() {
        let mut m = PowerController::new();
        let reply: Vec<_> = [3, 0, 0, !3].map(|b| m.exchange(b)).into();
        assert_eq!(reply, [3, 2, 88, !93]);
        assert_eq!([0x92, 0x12, 0x34, !0xd8].map(|b| m.exchange(b))[3], !0xd8);
        assert_eq!(m.register(0x12), 0x1234);
        let _ = [0x92, 0xab, 0xcd, 0].map(|b| m.exchange(b));
        assert_eq!(m.register(0x12), 0x1234);
        assert_eq!(m.bad_checksums, 1);
    }
    #[test]
    fn rtc_commit_rollover_and_checkpoint() {
        fn read(m: &mut PowerController, r: u8) -> u16 {
            let b = [r, 0, 0, !r].map(|v| m.exchange(v));
            u16::from_be_bytes([b[1], b[2]])
        }
        fn write(m: &mut PowerController, r: u8, value: u16) {
            let cmd = r | 0x80;
            let [hi, lo] = value.to_be_bytes();
            for byte in [cmd, hi, lo, !cmd.wrapping_add(hi).wrapping_add(lo)] {
                m.exchange(byte);
            }
        }
        let mut m = PowerController::new();
        m.configure_rtc(0xffff, false);
        assert_eq!(read(&mut m, 0x27) & 2, 0);
        assert_eq!(read(&mut m, 0x23), 0xffff);
        m.advance(1_000_000_000);
        assert_eq!(read(&mut m, 0x24), 0); // same latched read, despite rollover
        assert_eq!(read(&mut m, 0x23), 0);
        assert_eq!(read(&mut m, 0x24), 1);
        write(&mut m, 0x1d, 0x1234);
        write(&mut m, 0x1e, 0x5678);
        assert_eq!(read(&mut m, 0x23), 0); // staging has no effect
        write(&mut m, 0x27, 0x202);
        assert_eq!(read(&mut m, 0x23), 0x1234);
        assert_eq!(read(&mut m, 0x24), 0x5678);
        assert_eq!(read(&mut m, 0x27) & 2, 2);
        let saved = serde_json::to_value(&m).unwrap();
        let mut restored: PowerController = serde_json::from_value(saved).unwrap();
        restored.advance(3_000_000_000);
        assert_eq!(read(&mut restored, 0x23), 0x1236);
        assert_eq!(read(&mut restored, 0x24), 0x5678);
        write(&mut restored, 0x27, 3); // retained sleep packet, no RTC commit
        assert_eq!(read(&mut restored, 0x23), 0x1236);
    }
    #[test]
    fn an_external_input_bit_in_the_enable_register_does_not_stop_the_alarm_arming() {
        use crate::serial::Endpoint;
        fn write(m: &mut PowerController, r: u8, value: u16) {
            let [hi, lo] = value.to_be_bytes();
            let command = 0x80 | r;
            for byte in [
                command,
                hi,
                lo,
                !(command.wrapping_add(hi).wrapping_add(lo)),
            ] {
                m.exchange(byte);
            }
        }
        let mut m = PowerController::new();
        m.configure_alarm(0x25, 0x26, 0x12, 0x101);
        m.set_register(0x25, 1);
        m.set_register(0x26, 0);
        m.set_input_bits(0x12, 0x30, 0x10).unwrap();
        write(&mut m, 0x12, 0x0101);
        assert_eq!(m.register(0x12), 0x0111);
        assert_eq!(m.alarm_due_ns(), Some(1_000_000_000));
        m.set_input_bits(0x12, 0x30, 0).unwrap();
        assert_eq!(m.alarm_due_ns(), Some(1_000_000_000));
    }

    #[test]
    fn the_wake_alarm_arms_from_the_enable_write_and_disarms_on_any_other_value() {
        let mut m = PowerController::new();
        m.configure_alarm(0x25, 0x26, 0x12, 0x101);
        m.advance(3_000_000_000);
        m.set_register(0x25, 1);
        m.set_register(0x26, 0);
        assert_eq!(m.alarm_due_ns(), None);
        m.set_register(0x12, 0x101);
        assert_eq!(m.alarm_due_ns(), Some(4_000_000_000));
        m.advance(10_000_000_000);
        m.set_register(0x25, 2);
        assert_eq!(m.alarm_due_ns(), Some(4_000_000_000));
        m.set_register(0x12, 0x100);
        assert_eq!(m.alarm_due_ns(), None);
        m.set_register(0x12, 0x101);
        assert_eq!(m.alarm_due_ns(), Some(12_000_000_000));
    }

    #[test]
    fn a_rail_follows_the_registers_and_the_armed_alarm_and_reloads_them_cold() {
        use fujimod_emulator_devices::power_supply::Supply;
        let rail = PowerRail::new();
        let mut m = PowerController::new();
        m.configure_alarm(0x25, 0x26, 0x12, 257);
        m.attach_rail(rail.clone()).unwrap();
        m.advance(2_000);
        m.set_register(0x25, 3);
        m.set_register(0x30, 0xbeef);
        assert_eq!(rail.supply().lock().unwrap().next_deadline(), None);
        m.set_register(0x12, 257);
        let due = 2_000 + 3_000_000_000;
        assert_eq!(rail.supply().lock().unwrap().next_deadline(), Some(due));
        m.set_register(0x12, 0);
        assert_eq!(rail.supply().lock().unwrap().next_deadline(), None);
        m.set_register(0x12, 257);
        rail.release(5_000).unwrap();
        let supply = rail.supply();
        supply.lock().unwrap().advance(due - 1).unwrap();
        assert_eq!(supply.lock().unwrap().supply(), Supply::Off);
        supply.lock().unwrap().advance(due).unwrap();
        assert_eq!(supply.lock().unwrap().supply(), Supply::Wake);
        let kept = supply.lock().unwrap().retained().unwrap();
        // A fresh controller on a cold rail starts from the retained bank.
        let cold = PowerRail::cold(&kept).unwrap();
        let mut fresh = PowerController::new();
        fresh.attach_rail(cold.clone()).unwrap();
        assert_eq!(fresh.register(0x30), 0xbeef);
        assert_eq!(fresh.register(0x25), 3);
        assert_eq!(fresh.register(0x12), 257);
        assert_eq!(cold.supply().lock().unwrap().retained().unwrap(), kept);
        assert_eq!(cold.supply().lock().unwrap().supply(), Supply::On);
    }
    #[test]
    fn a_checkpoint_restore_keeps_the_rail_wiring() {
        use crate::serial::Endpoint;
        let rail = PowerRail::new();
        let mut m = PowerController::new();
        m.attach_rail(rail.clone()).unwrap();
        let saved = m.checkpoint().unwrap();
        m.set_register(0x30, 7);
        m.restore_checkpoint(&saved).unwrap();
        m.set_register(0x31, 9);
        let kept = rail.supply().lock().unwrap().retained().unwrap();
        let words: Vec<u16> = kept
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        assert_eq!((words[0x30], words[0x31]), (0, 9));
    }
    #[test]
    fn rtc_uses_only_elapsed_guest_time_after_restore() {
        let mut m = PowerController::new();
        m.configure_rtc(700, true);
        m.advance(1_000_000_000);
        m.set_register(0x1d, 0x1234);
        m.set_register(0x1e, 0x5678);
        m.set_register(0x27, 0x202);
        let saved = serde_json::to_value(&m).unwrap();
        let mut restored: PowerController = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(serde_json::to_value(&restored).unwrap(), saved);
        restored.advance(1_000_000_000 + 5_000_000_000);
        restored.latch_rtc();
        let value = restored.register(0x23) as u32 | ((restored.register(0x24) as u32) << 16);
        assert_eq!(value, 0x56781234 + 5);
        assert_eq!(restored.register(0x27) & 2, 2);
    }
}
