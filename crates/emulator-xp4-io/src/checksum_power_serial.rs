//! Four-byte power-peer frames: seven-bit register, write flag, data and checksum.
//! Fixed inputs, inert disables, stored registers, a wake alarm and an RTC law
//! are declared.
use crate::{
    rtc::{BackedClock, StagedClock, StagedConfig},
    spi::Input,
};
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::power_supply::{PowerSupply, SerialHold, Supply, SwitchSupply};
use fujimod_emulator_ip::socionext::gpio::SharedPins;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// A declared wake alarm. Writing 1 to `enable` arms it with the countdown last
/// written to the stored register `seconds`; writing 0 disarms it. The peer keeps
/// the armed countdown for the host. It does not count down or power the board on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlarmConfig {
    pub enable: u8,
    pub seconds: u8,
}

/// Declared stock write-backs a peer accepts beyond its inputs and stored words.
/// Every rule changes no other register and supplies no power effect.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeerRules {
    /// Plain words: a write stores the value and a read returns the last write.
    /// They take no part in the retained-word commit. An unwritten word refuses reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stored_registers: Vec<u8>,
    /// Fixed inputs that accept a write of exactly their declared value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub echo_input_writes: Vec<u8>,
    /// Bits an echoed input's write may set or clear, by register: the stock
    /// writes back the value it read with its own flags merged in. The write
    /// changes nothing; reads keep returning the declared input.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub echo_write_masks: BTreeMap<u8, u16>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    kind: String,
    port: usize,
    pin: usize,
    active_high: bool,
    idle: bool,
    inputs: BTreeMap<u8, u16>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    moved: BTreeMap<u8, u16>,
    disable_writes: BTreeSet<(u8, u16)>,
    rtc: Option<StagedClock>,
    retained_registers: BTreeSet<u8>,
    stored: BTreeMap<u8, u16>,
    retained_written: BTreeSet<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    alarm: Option<AlarmConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    armed_seconds: Option<u16>,
    #[serde(default, skip_serializing_if = "is_default_rules")]
    rules: PeerRules,
    /// Present exactly when the rules declare stored registers, so a checkpoint
    /// that drops its written plain words is refused rather than restored empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plain: Option<BTreeMap<u8, u16>>,
    edge: u64,
    phase: u8,
    frame: [u8; 4],
    response: u16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    powered_off: bool,
}

fn is_default_rules(rules: &PeerRules) -> bool {
    *rules == PeerRules::default()
}

pub struct ChecksumPowerSerial {
    pins: SharedPins,
    state: State,
    input_masks: BTreeMap<u8, u16>,
    supply: Option<(SerialHold, Arc<Mutex<SwitchSupply>>)>,
}

const BACKED_POWER: &str = "xp4-checksum-power-retained";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackedPower {
    words: Vec<u16>,
    clock: Option<BackedClock>,
}

impl ChecksumPowerSerial {
    pub fn new(
        pins: SharedPins,
        port: usize,
        pin: usize,
        active_high: bool,
        idle: bool,
        inputs: BTreeMap<u8, u16>,
        disable_writes: Vec<(u8, u16)>,
        rtc: Option<StagedConfig>,
        retained_registers: Vec<u8>,
        alarm: Option<AlarmConfig>,
    ) -> Result<Self, String> {
        if port >= 16 || pin >= 16 || inputs.keys().any(|r| *r > 127) {
            return Err(
                "Checksum power SPI needs bounded registers and physical GPIO wiring".into(),
            );
        }
        let disables: BTreeSet<_> = disable_writes.iter().copied().collect();
        if disables.len() != disable_writes.len()
            || disables
                .iter()
                .any(|(register, value)| *register > 127 || *value != 0)
        {
            return Err("Checksum power SPI disable admissions require unique seven-bit registers and zero values".into());
        }
        if rtc.as_ref().is_some_and(|r| {
            inputs.keys().any(|k| r.owns(*k)) || disables.iter().any(|(k, _)| r.owns(*k))
        }) {
            return Err("Staged RTC overlaps fixed inputs or disable admissions".into());
        }
        let retained: BTreeSet<_> = retained_registers.iter().copied().collect();
        if retained.len() != retained_registers.len()
            || retained.iter().any(|register| {
                *register > 127
                    || disables.contains(&(*register, 0))
                    || rtc.as_ref().is_some_and(|r| r.owns(*register))
            })
        {
            return Err(
                "Stored power registers require unique seven-bit addresses without command overlap"
                    .into(),
            );
        }
        if let Some(group) = rtc
            .as_ref()
            .and_then(|config| config.retained_commit_group.as_ref())
        {
            let unique: BTreeSet<_> = group.iter().copied().collect();
            if unique.is_empty() || unique.len() != group.len() || !unique.is_subset(&retained) {
                return Err("Retained commit group must contain unique declared registers".into());
            }
        }
        if alarm.is_some_and(|a| {
            a.enable > 127
                || !retained.contains(&a.seconds)
                || retained.contains(&a.enable)
                || disables.iter().any(|(register, _)| *register == a.enable)
                || rtc.as_ref().is_some_and(|r| r.owns(a.enable))
        }) {
            return Err(
                "Power alarm requires a seven-bit enable register without command overlap and a stored countdown register"
                    .into(),
            );
        }
        let rtc = rtc.map(StagedClock::new).transpose()?;
        Ok(Self {
            pins,
            state: State {
                kind: "checksum-power-registers".into(),
                port,
                pin,
                active_high,
                idle,
                inputs,
                moved: BTreeMap::new(),
                disable_writes: disables,
                rtc,
                retained_registers: retained,
                stored: BTreeMap::new(),
                retained_written: BTreeSet::new(),
                alarm,
                armed_seconds: None,
                rules: PeerRules::default(),
                plain: None,
                edge: 0,
                phase: 0,
                frame: [0; 4],
                response: 0,
                powered_off: false,
            },
            input_masks: BTreeMap::new(),
            supply: None,
        })
    }

    pub fn with_input_masks(mut self, masks: BTreeMap<u8, u16>) -> Result<Self, String> {
        if masks.iter().any(|(register, mask)| {
            *mask == 0
                || !self.state.inputs.contains_key(register)
                || self.state.retained_registers.contains(register)
        }) {
            return Err("Checksum power SPI contact does not name a fixed input".into());
        }
        self.input_masks = masks;
        Ok(self)
    }
}

impl ChecksumPowerSerial {
    /// Apply declared write-back rules once, at construction; each must name a
    /// register of the right kind.
    pub fn with_rules(mut self, rules: PeerRules) -> Result<Self, String> {
        let s = &self.state;
        if !is_default_rules(&s.rules) || s.plain.is_some() {
            return Err("Checksum power peer rules are declared once".into());
        }
        let stored: BTreeSet<_> = rules.stored_registers.iter().copied().collect();
        let echo: BTreeSet<_> = rules.echo_input_writes.iter().copied().collect();
        if stored.len() != rules.stored_registers.len()
            || stored.iter().any(|r| {
                *r > 127
                    || s.inputs.contains_key(r)
                    || s.retained_registers.contains(r)
                    || s.disable_writes.iter().any(|(d, _)| d == r)
                    || s.rtc.as_ref().is_some_and(|c| c.config.owns(*r))
                    || s.alarm.is_some_and(|a| a.enable == *r)
            })
        {
            return Err("Plain stored power words require unique free seven-bit registers".into());
        }
        // An echo is admitted only where no other write path would see the
        // register first or answer it differently.
        if echo.len() != rules.echo_input_writes.len()
            || echo.iter().any(|r| {
                !s.inputs.contains_key(r)
                    || s.retained_registers.contains(r)
                    || s.disable_writes.iter().any(|(d, _)| d == r)
                    || s.alarm.is_some_and(|a| a.enable == *r)
            })
        {
            return Err(
                "Input write-back admissions require unique declared inputs without another write path"
                    .into(),
            );
        }
        if rules
            .echo_write_masks
            .iter()
            .any(|(r, mask)| *mask == 0 || !echo.contains(r))
        {
            return Err("Echo write masks require a nonzero mask on an echoed input".into());
        }
        self.state.plain = (!rules.stored_registers.is_empty()).then(BTreeMap::new);
        self.state.rules = rules;
        Ok(self)
    }

    fn validate_state(&self, state: &State) -> Result<(), String> {
        let s = &self.state;
        if state.kind != s.kind
            || state.port != s.port
            || state.pin != s.pin
            || state.active_high != s.active_high
            || state.idle != s.idle
            || state.inputs != s.inputs
            || state.moved.iter().any(|(&register, &value)| {
                self.input_masks
                    .get(&register)
                    .is_none_or(|&mask| (value ^ s.inputs[&register]) & !mask != 0)
            })
            || state.disable_writes != s.disable_writes
            || state.retained_registers != s.retained_registers
            || state
                .stored
                .keys()
                .any(|r| !s.retained_registers.contains(r))
            || state
                .retained_written
                .iter()
                .any(|r| !s.retained_registers.contains(r) || !state.stored.contains_key(r))
            || state.alarm != s.alarm
            || state.rules != s.rules
            || state.plain.is_some() != s.plain.is_some()
            || state
                .plain
                .iter()
                .flat_map(BTreeMap::keys)
                .any(|r| !s.rules.stored_registers.contains(r))
            || (state.armed_seconds.is_some() && state.alarm.is_none())
            || state.phase > 3
            || state.powered_off && self.supply.is_none()
        {
            return Err("Invalid checksum power SPI checkpoint or physical input".into());
        }
        match (&state.rtc, &s.rtc) {
            (Some(saved), Some(current)) => saved.validate_restore(current)?,
            (None, None) => {}
            _ => return Err("Staged RTC selection differs from checkpoint".into()),
        }
        Ok(())
    }

    fn sync_supply(&self) -> Result<(), String> {
        if let Some((wiring, supply)) = &self.supply {
            let backed = BackedPower {
                words: wiring
                    .retained_registers
                    .iter()
                    .map(|register| {
                        self.state
                            .stored
                            .get(register)
                            .or_else(|| self.state.inputs.get(register))
                            .copied()
                            .unwrap_or_default()
                    })
                    .collect(),
                clock: self.state.rtc.as_ref().map(StagedClock::backed),
            };
            let retained = Checkpoint::encode(BACKED_POWER, &backed)?.to_bytes()?;
            let state = if self.state.powered_off {
                Supply::Off
            } else {
                Supply::On
            };
            supply.lock().unwrap().restore(state, retained);
        }
        Ok(())
    }
}

impl Input for ChecksumPowerSerial {
    fn timed_dma(&self) -> bool {
        self.supply.is_some()
    }

    fn exchange(&mut self, bits: u32, tx: u16, tick: u64) -> Result<u16, String> {
        let s = &mut self.state;
        let (level, edge) = self.pins.lock().unwrap().output(s.port, s.pin);
        if edge != s.edge {
            s.phase = 0;
            s.edge = edge;
        }
        if level != s.active_high {
            return Ok(if s.idle { u16::MAX >> (16 - bits) } else { 0 });
        }
        if bits != 8 {
            return Err("Checksum power SPI requires eight-bit serial words".into());
        }
        s.frame[usize::from(s.phase)] = tx as u8;
        let header = s.frame[0];
        let register = header & 127;
        let reply = match s.phase {
            0 => {
                s.response = if header & 128 == 0 {
                    if s.rules.stored_registers.contains(&register) {
                        *s.plain
                            .as_ref()
                            .and_then(|p| p.get(&register))
                            .ok_or_else(|| {
                                format!("Unwritten plain power word read register{register}")
                            })?
                    } else if let Some(rtc) = s.rtc.as_ref().filter(|r| r.config.owns(register)) {
                        rtc.read(register, tick)?
                    } else if s.retained_registers.contains(&register) {
                        *s.stored
                            .get(&register)
                            .or_else(|| s.inputs.get(&register))
                            .unwrap_or(&0)
                    } else {
                        *s.moved
                            .get(&register)
                            .or_else(|| s.inputs.get(&register))
                            .ok_or_else(|| {
                                format!("Unsupported checksum power SPI read register{register}")
                            })?
                    }
                } else {
                    0
                };
                0
            }
            1 => s.response >> 8,
            2 => s.response & 255,
            _ => {
                if s.frame
                    .iter()
                    .fold(0u8, |sum, byte| sum.wrapping_add(*byte))
                    != 255
                {
                    return Err("Invalid checksum power SPI request checksum".into());
                }
                if header & 128 != 0 {
                    let value = u16::from_be_bytes([s.frame[1], s.frame[2]]);
                    if s.rules.stored_registers.contains(&register) {
                        // Storage only; no commit, retention or power effect.
                        s.plain
                            .as_mut()
                            .ok_or("Plain power words are not declared")?
                            .insert(register, value);
                        u16::from(s.frame[3])
                    } else if let Some(rtc) = s.rtc.as_mut().filter(|r| r.config.owns(register)) {
                        if register == rtc.config.control && value == rtc.retained_control_value() {
                            let group: BTreeSet<_> = rtc
                                .config
                                .retained_commit_group
                                .as_ref()
                                .map(|group| group.iter().copied().collect())
                                .unwrap_or_else(|| s.retained_registers.clone());
                            let repeated = rtc.config.idempotent_retained_commit
                                && rtc.retained_committed()
                                && group.is_disjoint(&s.retained_written);
                            if group.is_empty()
                                || (!group.is_subset(&s.retained_written) && !repeated)
                            {
                                return Err("Retained control commit requires fresh writes to every declared word".into());
                            }
                            rtc.commit_retained(value, tick)?;
                            for register in group {
                                s.retained_written.remove(&register);
                            }
                        } else {
                            rtc.write(register, value, tick)?;
                        }
                        u16::from(s.frame[3])
                    } else if s.retained_registers.contains(&register) {
                        // Register storage only; this supplies no commit,
                        // reset retention or power-domain transition.
                        s.stored.insert(register, value);
                        s.retained_written.insert(register);
                        u16::from(s.frame[3])
                    } else if let Some(alarm) = s.alarm.filter(|a| a.enable == register) {
                        s.armed_seconds = match value {
                            0 => None,
                            1 => Some(
                                *s.stored
                                    .get(&alarm.seconds)
                                    .ok_or("Power alarm enable requires a written countdown")?,
                            ),
                            _ => {
                                return Err(format!(
                                    "Unsupported power alarm control register{register} value0x{value:04x}"
                                ));
                            }
                        };
                        u16::from(s.frame[3])
                    } else if s.rules.echo_input_writes.contains(&register)
                        && s.inputs.get(&register).is_some_and(|input| {
                            let mask = s.rules.echo_write_masks.get(&register).copied();
                            (input ^ value) & !mask.unwrap_or(0) == 0
                        })
                    {
                        // Stock writes back the value it read; nothing changes.
                        u16::from(s.frame[3])
                    } else if s.disable_writes.contains(&(register, value)) {
                        // No countdown/alarm is implemented or armed. A declared
                        // disable leaves it inert; this does not admit readback
                        // or any enabling/status transition.
                        u16::from(s.frame[3])
                    } else if s.disable_writes.contains(&(register, 0)) {
                        return Err(format!(
                            "Checksum power SPI countdown/alarm enable is not modeled: register{register} value0x{value:04x}"
                        ));
                    } else {
                        return Err(format!(
                            "Unsupported checksum power SPI write register{register} value0x{value:04x}"
                        ));
                    }
                } else {
                    u16::from(
                        !register
                            .wrapping_add((s.response >> 8) as u8)
                            .wrapping_add(s.response as u8),
                    )
                }
            }
        };
        let mut backing_changed = false;
        if s.phase == 3 && header & 128 != 0 {
            let value = u16::from_be_bytes([s.frame[1], s.frame[2]]);
            if let Some((wiring, _)) = &self.supply {
                backing_changed = wiring.retained_registers.contains(&register)
                    || s.rtc
                        .as_ref()
                        .is_some_and(|rtc| register == rtc.config.control);
                if (register, value) == (wiring.register, wiring.off_value) {
                    s.powered_off = true;
                    backing_changed = true;
                }
            }
        }
        s.phase = (s.phase + 1) % 4;
        if backing_changed {
            self.sync_supply()?;
        }
        Ok(reply)
    }

    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode("xp4-spi-checksum-power", &self.state)
    }

    fn set_input(&mut self, register: u8, value: u16) -> Result<bool, String> {
        let Some(&mask) = self.input_masks.get(&register) else {
            return Ok(false);
        };
        if (self.state.inputs[&register] ^ value) & !mask != 0 {
            return Err("Checksum power SPI input changes bits outside its contact mask".into());
        }
        self.state.moved.insert(register, value);
        Ok(true)
    }

    fn input_word(&self, register: u8) -> Option<u16> {
        self.input_masks.get(&register)?;
        self.state
            .moved
            .get(&register)
            .or_else(|| self.state.inputs.get(&register))
            .copied()
    }

    /// The X-S10 3.11 sends `92 00 97 d6` on SPI1 DATA (`0xfff33008`)
    /// after shutdown writes when the register 0 power-switch contact opens.
    /// Register 0x12 receives 0x0097, releasing the modeled external supply.
    fn connect_supply(
        &mut self,
        wiring: SerialHold,
        retained: Option<&[u8]>,
    ) -> Result<Arc<Mutex<SwitchSupply>>, String> {
        let words = &wiring.retained_registers;
        if self.supply.is_some()
            || wiring.register > 127
            || words.iter().collect::<BTreeSet<_>>().len() != words.len()
            || words
                .iter()
                .any(|word| !self.state.retained_registers.contains(word))
        {
            return Err("Invalid checksum power SPI supply or retained words".into());
        }
        if let Some(bytes) = retained {
            let backed: BackedPower = Checkpoint::from_bytes(bytes)?.decode(BACKED_POWER)?;
            if backed.words.len() != words.len() {
                return Err("Checksum power SPI backed register count differs".into());
            }
            match (&mut self.state.rtc, backed.clock) {
                (Some(clock), Some(backed)) => clock.restore_backed(backed)?,
                (None, None) => {}
                _ => return Err("Checksum power SPI backed clock selection differs".into()),
            }
            for (&register, word) in words.iter().zip(backed.words) {
                self.state.stored.insert(register, word);
            }
        }
        let supply = Arc::new(Mutex::new(SwitchSupply::default()));
        self.supply = Some((wiring, supply.clone()));
        self.sync_supply()?;
        Ok(supply)
    }

    fn supply_is_off(&self) -> bool {
        self.supply
            .as_ref()
            .is_some_and(|(_, supply)| supply.lock().unwrap().supply() == Supply::Off)
    }
    fn validate_checkpoint(&self, data: &Checkpoint) -> Result<(), String> {
        self.validate_state(&data.decode("xp4-spi-checksum-power")?)
    }
    fn restore_checkpoint(&mut self, data: &Checkpoint) -> Result<(), String> {
        let state: State = data.decode("xp4-spi-checksum-power")?;
        self.validate_state(&state)?;
        self.state = state;
        self.sync_supply()
    }

    fn save(&self) -> Value {
        serde_json::to_value(&self.state).unwrap()
    }

    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.validate_state(&state)?;
        self.state = state;
        self.sync_supply()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_ip::socionext::gpio::{Gpio, Pins};
    const BASE: u64 = 0x10000;
    use fujimod_emulator_devices::{Cx, Device, Host, Record};

    struct Clock;
    impl Host for Clock {
        fn now(&self) -> u64 {
            0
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
    fn selected() -> (ChecksumPowerSerial, Gpio) {
        let pins = Pins::new([0; 16]);
        let peer = ChecksumPowerSerial::new(
            pins.clone(),
            12,
            5,
            true,
            false,
            [(0, 0), (18, 0x1234), (65, 0xabcd)].into(),
            vec![],
            None,
            vec![],
            None,
        )
        .unwrap();
        let mut gpio = Gpio::new(BASE, pins).unwrap();
        select(&mut gpio, true);
        (peer, gpio)
    }
    fn select(gpio: &mut Gpio, high: bool) {
        gpio.write(
            &mut Cx::new(&mut Clock, 0, 0, 0),
            BASE + 12 * 64,
            4,
            (1 << 21) | if high { 1 << 5 } else { 0 },
        );
    }
    fn frame(peer: &mut ChecksumPowerSerial, bytes: [u16; 4]) -> Result<Vec<u16>, String> {
        bytes.into_iter().map(|b| peer.exchange(8, b, 0)).collect()
    }

    #[test]
    fn checksum_supply_releases_only_on_an_accepted_complete_write() {
        let (peer, mut gpio) = selected();
        let mut peer = peer
            .with_rules(PeerRules {
                stored_registers: vec![20],
                ..PeerRules::default()
            })
            .unwrap();
        let supply = peer
            .connect_supply(
                SerialHold {
                    register: 20,
                    off_value: 0x97,
                    retained_registers: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut bad = packet(0x80 | 20, 0x97);
        bad[3] ^= 1;
        assert!(frame(&mut peer, bad).is_err());
        assert_eq!(supply.lock().unwrap().supply(), Supply::On);
        select(&mut gpio, false);
        select(&mut gpio, true);
        frame(&mut peer, packet(0x80 | 20, 0x98)).unwrap();
        assert_eq!(supply.lock().unwrap().supply(), Supply::On);
        frame(&mut peer, packet(0x80 | 20, 0x97)).unwrap();
        assert_eq!(supply.lock().unwrap().supply(), Supply::Off);
        supply.lock().unwrap().switch(1, true).unwrap();
        assert_eq!(supply.lock().unwrap().supply(), Supply::Wake);
    }

    #[test]
    fn plain_words_store_writes_and_refuse_unwritten_reads() {
        let (peer, _gpio) = selected();
        let mut peer = peer
            .with_rules(PeerRules {
                stored_registers: vec![20],
                ..PeerRules::default()
            })
            .unwrap();
        assert!(
            frame(&mut peer, packet(20, 0))
                .unwrap_err()
                .contains("Unwritten plain power word read register20")
        );
        frame(&mut peer, packet(0x80 | 20, 0x0097)).unwrap();
        assert_eq!(frame(&mut peer, packet(20, 0)).unwrap()[1..3], [0x00, 0x97]);
        assert_eq!(peer.save()["plain"], serde_json::json!({"20": 0x97}));
        let saved = peer.checkpoint().unwrap();
        peer.validate_checkpoint(&saved).unwrap();
    }

    #[test]
    fn input_echo_accepts_only_the_declared_value() {
        let (peer, _gpio) = selected();
        let mut peer = peer
            .with_rules(PeerRules {
                echo_input_writes: vec![18],
                ..PeerRules::default()
            })
            .unwrap();
        frame(&mut peer, packet(0x80 | 18, 0x1234)).unwrap();
        assert_eq!(frame(&mut peer, packet(18, 0)).unwrap()[1..3], [0x12, 0x34]);
        assert_eq!(
            frame(&mut peer, packet(0x80 | 18, 0x1235)).unwrap_err(),
            "Unsupported checksum power SPI write register18 value0x1235"
        );
    }

    #[test]
    fn an_echo_write_mask_admits_only_its_bits_and_changes_nothing() {
        let (peer, _gpio) = selected();
        let mut peer = peer
            .with_rules(PeerRules {
                echo_input_writes: vec![18],
                echo_write_masks: [(18, 0x00c1)].into(),
                ..PeerRules::default()
            })
            .unwrap();
        frame(&mut peer, packet(0x80 | 18, 0x1234 | 0x40)).unwrap();
        frame(&mut peer, packet(0x80 | 18, 0x1234 & !0x0001 | 0x80)).unwrap();
        assert_eq!(frame(&mut peer, packet(18, 0)).unwrap()[1..3], [0x12, 0x34]);
        assert_eq!(
            frame(&mut peer, packet(0x80 | 18, 0x1236)).unwrap_err(),
            "Unsupported checksum power SPI write register18 value0x1236"
        );
    }

    #[test]
    fn rules_refuse_registers_of_the_wrong_kind() {
        for rules in [
            PeerRules {
                stored_registers: vec![18],
                ..PeerRules::default()
            },
            PeerRules {
                stored_registers: vec![128],
                ..PeerRules::default()
            },
            PeerRules {
                echo_input_writes: vec![19],
                ..PeerRules::default()
            },
            PeerRules {
                echo_input_writes: vec![18, 18],
                ..PeerRules::default()
            },
            PeerRules {
                echo_write_masks: [(18, 0x40)].into(),
                ..PeerRules::default()
            },
            PeerRules {
                echo_input_writes: vec![18],
                echo_write_masks: [(18, 0)].into(),
                ..PeerRules::default()
            },
        ] {
            assert!(selected().0.with_rules(rules).is_err());
        }
    }

    /// A peer whose registers each belong to one other write path: 42 is a
    /// retained word that is also a declared input, 30 a declared disable,
    /// 25 the alarm enable and 37 its countdown.
    fn peer_with_every_write_path() -> ChecksumPowerSerial {
        ChecksumPowerSerial::new(
            Pins::new([0; 16]),
            12,
            5,
            true,
            false,
            [(18, 0x1234), (25, 0x10), (30, 5), (42, 7)].into(),
            vec![(30, 0)],
            None,
            vec![37, 42],
            Some(AlarmConfig {
                enable: 25,
                seconds: 37,
            }),
        )
        .unwrap()
    }

    #[test]
    fn rules_refuse_registers_another_write_path_owns() {
        let stored = |r: Vec<u8>| PeerRules {
            stored_registers: r,
            ..PeerRules::default()
        };
        let echo = |r: Vec<u8>| PeerRules {
            echo_input_writes: r,
            ..PeerRules::default()
        };
        for rules in [
            stored(vec![20, 20]),
            stored(vec![42]),
            stored(vec![30]),
            stored(vec![25]),
            echo(vec![42]),
            echo(vec![30]),
            echo(vec![25]),
        ] {
            let refused = peer_with_every_write_path().with_rules(rules.clone());
            assert!(refused.is_err(), "{rules:?} was admitted");
        }
        peer_with_every_write_path()
            .with_rules(PeerRules {
                stored_registers: vec![20],
                echo_input_writes: vec![18],
                ..PeerRules::default()
            })
            .unwrap();
    }

    #[test]
    fn rules_are_declared_once() {
        let rules = |r: u8| PeerRules {
            stored_registers: vec![r],
            ..PeerRules::default()
        };
        let peer = selected().0.with_rules(rules(20)).unwrap();
        assert_eq!(
            peer.with_rules(rules(21)).err().unwrap(),
            "Checksum power peer rules are declared once"
        );
    }

    #[test]
    fn checkpoints_keep_declared_plain_words() {
        let (peer, _gpio) = selected();
        let mut peer = peer
            .with_rules(PeerRules {
                stored_registers: vec![20],
                ..PeerRules::default()
            })
            .unwrap();
        assert_eq!(peer.save()["plain"], serde_json::json!({}));
        frame(&mut peer, packet(0x80 | 20, 0x0097)).unwrap();
        let saved = peer.save();
        let mut dropped = saved.clone();
        dropped.as_object_mut().unwrap().remove("plain");
        assert!(peer.restore(&dropped).is_err());
        let mut undeclared = saved.clone();
        undeclared["plain"]["21"] = 1.into();
        assert!(peer.restore(&undeclared).is_err());
        peer.restore(&saved).unwrap();
        assert_eq!(frame(&mut peer, packet(20, 0)).unwrap()[1..3], [0x00, 0x97]);
        // A peer without stored registers keeps its earlier checkpoint shape.
        assert!(selected().0.save().get("plain").is_none());
    }

    #[test]
    fn checksum_is_the_fourth_byte_and_register_address_is_seven_bits() {
        let (mut peer, _) = selected();
        assert_eq!(frame(&mut peer, [0, 0, 0, 255]).unwrap(), [0, 0, 0, 255]);
        assert_eq!(
            frame(&mut peer, [18, 0, 0, 237]).unwrap(),
            [0, 0x12, 0x34, 0xa7]
        );
        assert_eq!(
            frame(&mut peer, [65, 0, 0, 190]).unwrap(),
            [0, 0xab, 0xcd, 0x46]
        );
        assert!(
            peer.exchange(8, 127, 0)
                .unwrap_err()
                .contains("read register127")
        );
    }

    #[test]
    fn partial_frames_resume_and_chip_select_aborts_them() {
        let (mut peer, mut gpio) = selected();
        peer.exchange(8, 18, 0).unwrap();
        let saved = peer.save();
        peer.exchange(8, 0, 0).unwrap();
        peer.restore(&saved).unwrap();
        assert_eq!(peer.exchange(8, 0, 0).unwrap(), 0x12);
        assert_eq!(peer.exchange(8, 0, 0).unwrap(), 0x34);
        assert_eq!(peer.exchange(8, 237, 0).unwrap(), 0xa7);
        peer.exchange(8, 18, 0).unwrap();
        select(&mut gpio, false);
        assert_eq!(peer.exchange(8, 255, 0).unwrap(), 0);
        select(&mut gpio, true);
        assert_eq!(frame(&mut peer, [0, 0, 0, 255]).unwrap(), [0, 0, 0, 255]);
        let saved = peer.save();
        assert_eq!(peer.save(), saved);
        let mut wrong = saved.clone();
        wrong["inputs"]["0"] = 1.into();
        assert!(peer.restore(&wrong).is_err());
    }

    #[test]
    fn bad_checksum_and_unsupported_write_have_no_register_effect() {
        let (mut peer, mut gpio) = selected();
        assert!(
            frame(&mut peer, [0, 0, 0, 0])
                .unwrap_err()
                .contains("checksum")
        );
        select(&mut gpio, false);
        select(&mut gpio, true);
        assert_eq!(
            frame(&mut peer, [0x92, 0x12, 0x34, 0x27]).unwrap_err(),
            "Unsupported checksum power SPI write register18 value0x1234"
        );
        select(&mut gpio, false);
        select(&mut gpio, true);
        assert_eq!(
            frame(&mut peer, [18, 0, 0, 237]).unwrap(),
            [0, 0x12, 0x34, 0xa7]
        );
    }

    #[test]
    fn stored_registers_use_declared_initial_values_and_resume_partial_writes() {
        fn packet(header: u16, value: u16) -> [u16; 4] {
            let high = value >> 8;
            let low = value & 255;
            [header, high, low, !(header + high + low) & 255]
        }
        let pins = Pins::new([0; 16]);
        let mut gpio = Gpio::new(BASE, pins.clone()).unwrap();
        let mut peer = ChecksumPowerSerial::new(
            pins,
            12,
            5,
            true,
            false,
            [(65, 0x1234)].into(),
            vec![],
            None,
            vec![65, 66],
            None,
        )
        .unwrap();
        select(&mut gpio, true);
        assert_eq!(
            frame(&mut peer, packet(65, 0)).unwrap(),
            [0, 0x12, 0x34, 0x78]
        );
        assert_eq!(frame(&mut peer, packet(66, 0)).unwrap(), [0, 0, 0, 0xbd]);
        assert!(
            frame(&mut peer, [0xc2, 0xab, 0xcd, 0])
                .unwrap_err()
                .contains("checksum")
        );
        assert_eq!(peer.save()["stored"], serde_json::json!({}));
        assert_eq!(peer.save()["retained_written"], serde_json::json!([]));
        select(&mut gpio, false);
        select(&mut gpio, true);
        let write = packet(0xc2, 0xabcd);
        peer.exchange(8, write[0], 0).unwrap();
        peer.exchange(8, write[1], 0).unwrap();
        let partial = peer.save();
        peer.exchange(8, write[2], 0).unwrap();
        assert_eq!(peer.exchange(8, write[3], 0).unwrap(), write[3]);
        let complete = peer.save();
        assert_eq!(complete["stored"], serde_json::json!({"66":0xabcd}));
        assert_eq!(complete["retained_written"], serde_json::json!([66]));
        peer.restore(&partial).unwrap();
        assert_eq!(peer.save()["stored"], serde_json::json!({}));
        assert_eq!(peer.save()["retained_written"], serde_json::json!([]));
        peer.exchange(8, write[2], 0).unwrap();
        peer.exchange(8, write[3], 0).unwrap();
        assert_eq!(peer.save(), complete);
        assert_eq!(
            frame(&mut peer, packet(66, 0)).unwrap(),
            [0, 0xab, 0xcd, 0x45]
        );
        let saved = peer.save();
        let mut invalid = saved.clone();
        invalid["stored"]["67"] = 1.into();
        assert!(peer.restore(&invalid).is_err());
        invalid = saved.clone();
        invalid["retained_registers"] = serde_json::json!([65]);
        assert!(peer.restore(&invalid).is_err());
        invalid = saved.clone();
        invalid["retained_written"] = serde_json::json!([67]);
        assert!(peer.restore(&invalid).is_err());
        invalid = saved.clone();
        invalid["retained_written"] = serde_json::json!([65]);
        assert!(peer.restore(&invalid).is_err());
        assert_eq!(peer.save(), saved);
        assert!(
            peer.exchange(8, 67, 0)
                .unwrap_err()
                .contains("read register67")
        );
    }

    #[test]
    fn stored_register_configuration_refuses_duplicates_and_command_overlap() {
        for (retained, disables) in [
            (vec![65, 65], vec![]),
            (vec![128], vec![]),
            (vec![65], vec![(65, 0)]),
        ] {
            assert!(
                ChecksumPowerSerial::new(
                    Pins::new([0; 16]),
                    12,
                    5,
                    true,
                    false,
                    BTreeMap::new(),
                    disables,
                    None,
                    retained,
                    None,
                )
                .is_err()
            );
        }
        let rtc = StagedConfig {
            control: 100,
            read_low: 101,
            read_high: 102,
            stage_low: 103,
            stage_high: 104,
            commit_value: 0x202,
            valid_mask: 2,
            retained_valid_mask: 1,
            strobe: crate::rtc::StrobeWindow {
                mask: 0x200,
                set_through_ticks: 2,
                clear_from_ticks: 5,
            },
            initial_control: 0,
            initial_seconds: 0,
            ticks_per_second: 10,
            initial_staged_word: None,
            retained_commit_group: None,
            stage_readback: false,
            idempotent_retained_commit: false,
            kept: None,
        };
        assert!(
            ChecksumPowerSerial::new(
                Pins::new([0; 16]),
                12,
                5,
                true,
                false,
                BTreeMap::new(),
                vec![],
                Some(rtc),
                vec![100],
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn optional_staging_readback_and_repeated_retained_commit() {
        fn packet(register: u16, value: u16, write: bool) -> [u16; 4] {
            let header = register | if write { 128 } else { 0 };
            let hi = value >> 8;
            let lo = value & 255;
            [header, hi, lo, !(header + hi + lo) & 255]
        }
        let pins = Pins::new([0; 16]);
        let mut gpio = Gpio::new(BASE, pins.clone()).unwrap();
        let rtc = StagedConfig {
            control: 100,
            read_low: 101,
            read_high: 102,
            stage_low: 103,
            stage_high: 104,
            commit_value: 0x202,
            valid_mask: 2,
            retained_valid_mask: 1,
            strobe: crate::rtc::StrobeWindow {
                mask: 0x200,
                set_through_ticks: 0,
                clear_from_ticks: 1,
            },
            initial_control: 0,
            initial_seconds: 0,
            ticks_per_second: 1,
            initial_staged_word: Some(0xffff),
            retained_commit_group: None,
            stage_readback: true,
            idempotent_retained_commit: true,
            kept: None,
        };
        let mut peer = ChecksumPowerSerial::new(
            pins,
            12,
            5,
            true,
            false,
            BTreeMap::new(),
            vec![],
            Some(rtc),
            vec![65, 66],
            None,
        )
        .unwrap();
        select(&mut gpio, true);
        let transaction = |peer: &mut ChecksumPowerSerial,
                           register,
                           value,
                           write,
                           tick|
         -> Result<Vec<u16>, String> {
            packet(register, value, write)
                .into_iter()
                .map(|b| peer.exchange(8, b, tick))
                .collect()
        };
        for register in [103, 104] {
            assert_eq!(
                &transaction(&mut peer, register, 0, false, 0).unwrap()[1..3],
                &[0xff, 0xff]
            );
        }
        transaction(&mut peer, 103, 0x1234, true, 0).unwrap();
        transaction(&mut peer, 104, 0x5678, true, 0).unwrap();
        transaction(&mut peer, 100, 0x202, true, 0).unwrap();
        assert_eq!(
            &transaction(&mut peer, 103, 0, false, 2).unwrap()[1..3],
            &[0x12, 0x34]
        );
        assert_eq!(
            &transaction(&mut peer, 104, 0, false, 2).unwrap()[1..3],
            &[0x56, 0x78]
        );
        assert_eq!(
            &transaction(&mut peer, 101, 0, false, 2).unwrap()[1..3],
            &[0x12, 0x36]
        );
        transaction(&mut peer, 65, 1, true, 2).unwrap();
        transaction(&mut peer, 66, 2, true, 2).unwrap();
        transaction(&mut peer, 100, 3, true, 2).unwrap();
        let checkpoint = peer.save();
        transaction(&mut peer, 100, 3, true, 3).unwrap();
        assert_eq!(peer.save()["retained_written"], serde_json::json!([]));
        peer.restore(&checkpoint).unwrap();
        transaction(&mut peer, 100, 3, true, 3).unwrap();
        transaction(&mut peer, 65, 1, true, 3).unwrap();
        assert!(transaction(&mut peer, 100, 3, true, 3).is_err());
        assert_eq!(peer.save()["retained_written"], serde_json::json!([65]));
    }

    #[test]
    fn declared_disable_acknowledges_only_zero_without_admitting_readback_or_enable() {
        let pins = Pins::new([0; 16]);
        let mut gpio = Gpio::new(BASE, pins.clone()).unwrap();
        let mut peer = ChecksumPowerSerial::new(
            pins,
            12,
            5,
            true,
            false,
            [(0, 0)].into(),
            vec![(65, 0)],
            None,
            vec![],
            None,
        )
        .unwrap();
        select(&mut gpio, true);
        assert_eq!(
            frame(&mut peer, [0xc1, 0, 0, 0x3e]).unwrap(),
            [0, 0, 0, 0x3e]
        );
        let saved = peer.save();
        let mut changed = saved.clone();
        changed["disable_writes"] = serde_json::json!([[64, 0]]);
        assert!(peer.restore(&changed).is_err());
        peer.restore(&saved).unwrap();
        assert!(
            frame(&mut peer, [0xc1, 0, 1, 0x3d])
                .unwrap_err()
                .contains("enable is not modeled")
        );
        select(&mut gpio, false);
        select(&mut gpio, true);
        assert!(
            peer.exchange(8, 65, 0)
                .unwrap_err()
                .contains("read register65")
        );
        select(&mut gpio, false);
        select(&mut gpio, true);
        assert_eq!(
            frame(&mut peer, [0xc2, 0, 0, 0x3d]).unwrap_err(),
            "Unsupported checksum power SPI write register66 value0x0000"
        );
        select(&mut gpio, false);
        select(&mut gpio, true);
        assert!(
            frame(&mut peer, [0xc1, 0, 0, 0])
                .unwrap_err()
                .contains("checksum")
        );
        for invalid in [vec![(65, 1)], vec![(65, 0), (65, 0)], vec![(128, 0)]] {
            assert!(
                ChecksumPowerSerial::new(
                    Pins::new([0; 16]),
                    12,
                    5,
                    true,
                    false,
                    [(0, 0)].into(),
                    invalid,
                    None,
                    vec![],
                    None,
                )
                .is_err()
            );
        }
    }

    fn packet(header: u16, value: u16) -> [u16; 4] {
        let high = value >> 8;
        let low = value & 255;
        [header, high, low, !(header + high + low) & 255]
    }

    #[test]
    fn declared_alarm_arms_from_the_stored_countdown_and_disarms_on_zero() {
        let pins = Pins::new([0; 16]);
        let mut gpio = Gpio::new(BASE, pins.clone()).unwrap();
        let mut peer = ChecksumPowerSerial::new(
            pins,
            12,
            5,
            true,
            false,
            [(25, 0x10)].into(),
            vec![],
            None,
            vec![37],
            Some(AlarmConfig {
                enable: 25,
                seconds: 37,
            }),
        )
        .unwrap();
        select(&mut gpio, true);
        assert!(
            frame(&mut peer, packet(0x99, 1))
                .unwrap_err()
                .contains("written countdown")
        );
        assert_eq!(peer.save()["armed_seconds"], Value::Null);
        select(&mut gpio, false);
        select(&mut gpio, true);
        frame(&mut peer, packet(0x99, 0)).unwrap();
        frame(&mut peer, packet(0xa5, 30)).unwrap();
        assert_eq!(peer.save()["armed_seconds"], Value::Null);
        frame(&mut peer, packet(0x99, 1)).unwrap();
        assert_eq!(peer.save()["armed_seconds"], 30);
        let checkpoint = peer.checkpoint().unwrap();
        frame(&mut peer, packet(0x99, 0)).unwrap();
        peer.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(peer.save()["armed_seconds"], 30);
        assert_eq!(&frame(&mut peer, packet(25, 0)).unwrap()[1..3], &[0, 0x10]);
        let armed = peer.save();
        frame(&mut peer, packet(0x99, 0)).unwrap();
        assert_eq!(peer.save()["armed_seconds"], Value::Null);
        peer.restore(&armed).unwrap();
        assert_eq!(peer.save()["armed_seconds"], 30);
        assert!(
            frame(&mut peer, packet(0x99, 2))
                .unwrap_err()
                .contains("alarm control register25 value0x0002")
        );
        assert_eq!(peer.save()["armed_seconds"], 30);
        let mut changed = armed.clone();
        changed["alarm"] = serde_json::json!({"enable": 25, "seconds": 38});
        assert!(peer.restore(&changed).is_err());
    }

    #[test]
    fn peer_without_a_declared_alarm_refuses_arming_and_armed_checkpoints() {
        let (mut peer, _) = selected();
        let saved = peer.save();
        assert!(saved.get("alarm").is_none() && saved.get("armed_seconds").is_none());
        let checkpoint = peer.checkpoint().unwrap();
        peer.restore_checkpoint(&checkpoint).unwrap();
        let mut armed = peer.save();
        armed["armed_seconds"] = 30.into();
        assert!(peer.restore(&armed).is_err());
        assert!(
            frame(&mut peer, packet(0x99, 1))
                .unwrap_err()
                .contains("Unsupported checksum power SPI write register25")
        );
    }

    #[test]
    fn alarm_configuration_refuses_unstored_countdowns_and_command_overlap() {
        let alarm = AlarmConfig {
            enable: 25,
            seconds: 37,
        };
        for (disables, retained, alarm) in [
            (vec![], vec![], alarm),
            (vec![], vec![25, 37], alarm),
            (vec![(25, 0)], vec![37], alarm),
            (
                vec![],
                vec![37],
                AlarmConfig {
                    enable: 128,
                    seconds: 37,
                },
            ),
        ] {
            assert!(
                ChecksumPowerSerial::new(
                    Pins::new([0; 16]),
                    12,
                    5,
                    true,
                    false,
                    BTreeMap::new(),
                    disables,
                    None,
                    retained,
                    Some(alarm),
                )
                .is_err()
            );
        }
    }

    #[test]
    fn retained_commit_group_is_explicit_fresh_and_preserves_other_pending_words() {
        fn setup(
            group: serde_json::Value,
            idempotent: bool,
        ) -> Result<(ChecksumPowerSerial, Gpio), String> {
            let pins = Pins::new([0; 16]);
            let config: StagedConfig = serde_json::from_value(serde_json::json!({
                "control":100,"read_low":101,"read_high":102,"stage_low":103,"stage_high":104,
                "commit_value":514,"valid_mask":2,"retained_valid_mask":1,
                "strobe":{"mask":512,"set_through_ticks":0,"clear_from_ticks":3},
                "initial_control":0,"initial_seconds":0,"ticks_per_second":1000,
                "retained_commit_group":group, "idempotent_retained_commit":idempotent
            }))
            .map_err(|error| error.to_string())?;
            let peer = ChecksumPowerSerial::new(
                pins.clone(),
                12,
                5,
                true,
                false,
                BTreeMap::new(),
                vec![],
                Some(config),
                vec![40, 41, 42],
                None,
            )?;
            let mut gpio = Gpio::new(BASE, pins).unwrap();
            select(&mut gpio, true);
            Ok((peer, gpio))
        }
        fn write(
            peer: &mut ChecksumPowerSerial,
            register: u16,
            value: u16,
            tick: u64,
        ) -> Result<Vec<u16>, String> {
            let header = register | 128;
            let high = value >> 8;
            let low = value & 255;
            [header, high, low, !(header + high + low) & 255]
                .into_iter()
                .map(|byte| peer.exchange(8, byte, tick))
                .collect()
        }
        fn clock(peer: &mut ChecksumPowerSerial) {
            write(peer, 103, 0x1234, 0).unwrap();
            write(peer, 104, 0x5678, 0).unwrap();
            write(peer, 100, 0x202, 0).unwrap();
        }
        for invalid in [
            serde_json::json!([]),
            serde_json::json!([41, 41]),
            serde_json::json!([41, 43]),
            serde_json::json!("41"),
        ] {
            assert!(setup(invalid, false).is_err());
        }
        let (mut default, _) = setup(serde_json::Value::Null, false).unwrap();
        clock(&mut default);
        for register in [41, 42] {
            write(&mut default, register, 1, 4).unwrap();
        }
        assert!(
            write(&mut default, 100, 3, 4)
                .unwrap_err()
                .contains("fresh writes")
        );
        let (mut partial, _) = setup(serde_json::json!([41, 42]), false).unwrap();
        clock(&mut partial);
        write(&mut partial, 41, 1, 4).unwrap();
        assert!(
            write(&mut partial, 100, 3, 4)
                .unwrap_err()
                .contains("fresh writes")
        );
        let (mut early, _) = setup(serde_json::json!([41, 42]), false).unwrap();
        clock(&mut early);
        for register in [41, 42] {
            write(&mut early, register, 1, 1).unwrap();
        }
        assert!(
            write(&mut early, 100, 3, 1)
                .unwrap_err()
                .contains("Unsupported staged RTC")
        );
        let (mut good, _) = setup(serde_json::json!([41, 42]), false).unwrap();
        clock(&mut good);
        for register in [40, 41, 42] {
            write(&mut good, register, 1, 4).unwrap();
        }
        assert_eq!(write(&mut good, 100, 3, 4).unwrap(), [0, 0, 0, 24]);
        assert_eq!(good.save()["retained_written"], serde_json::json!([40]));
        let saved = good.checkpoint().unwrap();
        let (mut same, _) = setup(serde_json::json!([41, 42]), false).unwrap();
        same.restore_checkpoint(&saved).unwrap();
        assert_eq!(same.save()["retained_written"], serde_json::json!([40]));
        let (different, _) = setup(serde_json::json!([40, 41]), false).unwrap();
        assert!(different.validate_checkpoint(&saved).is_err());
        assert!(
            write(&mut good, 100, 3, 5)
                .unwrap_err()
                .contains("fresh writes")
        );
        // An idempotent repeat may coexist with a pending unrelated word,
        // but a partially refreshed group must never be treated as a repeat.
        let (mut repeat, _) = setup(serde_json::json!([41, 42]), true).unwrap();
        clock(&mut repeat);
        for register in [40, 41, 42] {
            write(&mut repeat, register, 1, 4).unwrap();
        }
        write(&mut repeat, 100, 3, 4).unwrap();
        write(&mut repeat, 100, 3, 5).unwrap();
        assert_eq!(repeat.save()["retained_written"], serde_json::json!([40]));
        write(&mut repeat, 41, 2, 6).unwrap();
        assert!(
            write(&mut repeat, 100, 3, 6)
                .unwrap_err()
                .contains("fresh writes")
        );
        assert_eq!(
            repeat.save()["retained_written"],
            serde_json::json!([40, 41])
        );
        let (mut all, _) = setup(serde_json::Value::Null, false).unwrap();
        clock(&mut all);
        for register in [40, 41, 42] {
            write(&mut all, register, 1, 4).unwrap();
        }
        assert_eq!(write(&mut all, 100, 3, 4).unwrap(), [0, 0, 0, 24]);
        assert_eq!(all.save()["retained_written"], serde_json::json!([]));
    }
}
