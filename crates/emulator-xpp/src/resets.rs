//! X-Processor Pro reset and gate controls at 0xfff0a000.
//!
//! Words read back their last write. The X-T20 2.11 SD start-up 0xc65b18
//! drives +0x1c bit 18, 19 or 20 low and then high for SD channel 0, 1 or 2
//! and then sets bit 0. A falling edge of a channel bit is a hardware reset
//! pulse for that SD host: the UHS-II fallback at 0xc65dc4 runs it before it
//! rewrites power and clock words by read-modify-write, which relies on the
//! cleared UHS-II settings. 0xc65a04/0xc65e58 set and clear +0x14 bit 22
//! around the UHS-II attempt; 0xc621d0/0xc620b8 set and clear pad bits in
//! +0x70 and +0x88. X-Pro2 5.11 SD pad drive selection at 0xb22dc4..0xb22e6c
//! updates the low 12 bits of +0x8c for channel 1, as the neighboring channel 0
//! branch updates fields in +0x70. The drive settings are retained control
//! words. Electrical effects and physical reset values are unmeasured.
//! The section 6 USB start-up 0x15274f0 sets +0x100 bit 5,
//! clears +0x118 bit 13 and +0x110 bit 2, then drives +0x10c bit 0 low and
//! high again before it programs the DWC3. What those bits gate is not
//! modeled.
//!
//! +0x200..+0x228 are PCIe PHY words. The X-T2 4.41 storage driver start-up
//! 0x97c1e0 (and its copy linked 0x100000 higher) sets +0x218 bits 22 and 0,
//! writes tuning fields from configuration bytes to +0x21c..+0x224, then
//! polls +0x208 bit 7 for link up before it programs the PCIe controller. The
//! words read back their last write, so the link never comes up: no PCIe
//! endpoint is modeled and the driver takes its timeout path. GFX 50R 3.11
//! 0xa9c44c runs the same wait and takes its link-down return.
//!
//! +0x08 holds the polarity of the sixteen external interrupt lines: bit n
//! set inverts line n (0xc694d4). Line n is interrupt 151 + n (0xc5cfd4 maps
//! interrupt rows to lines). [`ExternalLines`] drives the interrupt of each
//! connected line at its pin level, inverted by its polarity bit, whenever
//! the polarity word is written or a connected part changes its pin. Level
//! or edge sensitivity is the interrupt controller's configuration. Lines
//! without a connected part stay low.
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_ip::socionext::gpio::SharedPins;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Register window size in bytes.
pub const WINDOW: u64 = 0x1000;
const WORDS: [u64; 22] = [
    0x08, 0x14, 0x1c, 0x20, 0x6c, 0x70, 0x88, 0x8c, 0x9c, 0x100, 0x10c, 0x110, 0x118, 0x11c, 0x200,
    0x204, 0x208, 0x218, 0x21c, 0x220, 0x224, 0x228,
];
/// X-T2 4.41 (USB 3.0) start-up 0x157d41c also sets +0x11c bit 10 and drives a
/// request/acknowledge PHY register port: +0x110 bits 25:10 carry a 16-bit
/// payload, a rising bit 8 latches it as the PHY register address, a rising
/// bit 9 latches it as write data, a rising bit 27 stores the data and bit 26
/// requests a read. +0x120 (read-only) holds the acknowledge in bit 16, set
/// while any of those four strobes is held, and the addressed register in
/// bits 15:0. The driver polls the acknowledge 50 times without a timeout and
/// never branches on a PHY value; registers start at zero and the acknowledge
/// follows at once (a model choice). The X-T20 2.11 start-up never sets these
/// strobes or reads +0x120. GFX 50R 3.11 0x186c5c4..0x186c710 runs the same
/// port and waits without a timeout for the acknowledge to rise after each
/// strobe and to fall after it drops the strobe.
const PHY_PORT: u64 = 0x110;
const PHY_STATUS: u64 = 0x120;
const PHY_ADDRESS_STROBE: u32 = 1 << 8;
const PHY_DATA_STROBE: u32 = 1 << 9;
const PHY_READ: u32 = 1 << 26;
const PHY_WRITE: u32 = 1 << 27;
const PHY_STROBES: u32 = PHY_ADDRESS_STROBE | PHY_DATA_STROBE | PHY_READ | PHY_WRITE;
const PHY_ACK: u32 = 1 << 16;
const PHY_PAYLOAD_SHIFT: u32 = 10;
const SD_RESETS: u64 = 0x1c;
const SD_CHANNELS: usize = 3;
const SD_FIRST_BIT: u32 = 18;
const POLARITY: u64 = 0x08;
/// Interrupt of external line 0.
pub const FIRST_LINE_IRQ: u32 = 151;
/// External interrupt lines.
pub const LINES: usize = 16;

struct Connection {
    line: usize,
    port: usize,
    pin: usize,
}
#[derive(Default)]
struct Lines {
    pins: Option<SharedPins>,
    connections: Vec<Connection>,
    polarity: u32,
    levels: u32,
}
/// External interrupt lines with parts connected to GPIO pins.
#[derive(Clone, Default)]
pub struct ExternalLines(Arc<Mutex<Lines>>);
impl ExternalLines {
    /// Connect line `line` to GPIO `port`/`pin` of `pins`.
    pub fn connect(
        &self,
        pins: SharedPins,
        line: usize,
        port: usize,
        pin: usize,
    ) -> Result<(), String> {
        let mut lines = self.0.lock().map_err(|_| "External lines poisoned")?;
        if line >= LINES
            || port >= 16
            || pin >= 16
            || lines.connections.iter().any(|c| c.line == line)
            || lines.pins.as_ref().is_some_and(|p| !Arc::ptr_eq(p, &pins))
        {
            return Err("Invalid external interrupt connection".into());
        }
        lines.pins = Some(pins);
        lines.connections.push(Connection { line, port, pin });
        Ok(())
    }
    /// Drive each connected line's interrupt at its current level.
    pub fn update(&self, cx: &mut Cx<'_>) {
        let mut lines = self.0.lock().unwrap();
        let Some(pins) = lines.pins.clone() else {
            return;
        };
        let pins = pins.lock().unwrap();
        let mut levels = lines.levels;
        for c in &lines.connections {
            let high = (pins.input(c.port, c.pin) as u32 ^ lines.polarity >> c.line) & 1 != 0;
            let bit = 1 << c.line;
            if high != (levels & bit != 0) {
                levels ^= bit;
                cx.set_irq(FIRST_LINE_IRQ + c.line as u32, high);
            }
        }
        lines.levels = levels;
    }
    fn set_polarity(&self, cx: &mut Cx<'_>, polarity: u32) {
        self.0.lock().unwrap().polarity = polarity;
        self.update(cx);
    }
    fn levels(&self) -> u32 {
        self.0.lock().unwrap().levels
    }
    fn restore(&self, polarity: u32, levels: u32) {
        let mut lines = self.0.lock().unwrap();
        lines.polarity = polarity;
        lines.levels = levels;
    }
}

/// Count of reset pulses on one line; a receiver resets once per new pulse.
#[derive(Clone, Default)]
pub struct ResetPulses(Arc<AtomicU64>);
impl ResetPulses {
    pub fn count(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
    fn set(&self, count: u64) {
        self.0.store(count, Ordering::Relaxed);
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    words: BTreeMap<u64, u32>,
    pulses: [u64; SD_CHANNELS],
    #[serde(default, skip_serializing_if = "is_zero")]
    lines: u32,
    #[serde(default, skip_serializing_if = "Phy::is_reset")]
    phy: Phy,
}
fn is_zero(levels: &u32) -> bool {
    *levels == 0
}
/// The USB 3.0 PHY register port behind +0x110/+0x120.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Phy {
    registers: BTreeMap<u16, u16>,
    address: u16,
    data: u16,
}
impl Phy {
    fn is_reset(&self) -> bool {
        *self == Self::default()
    }
    /// Apply the edges of a write to +0x110.
    fn port(&mut self, old: u32, new: u32) {
        let rising = new & !old;
        let payload = (new >> PHY_PAYLOAD_SHIFT) as u16;
        if rising & PHY_ADDRESS_STROBE != 0 {
            self.address = payload;
        }
        if rising & PHY_DATA_STROBE != 0 {
            self.data = payload;
        }
        if rising & PHY_WRITE != 0 {
            self.registers.insert(self.address, self.data);
        }
    }
    fn status(&self, port: u32) -> u32 {
        let ack = if port & PHY_STROBES != 0 { PHY_ACK } else { 0 };
        ack | u32::from(self.registers.get(&self.address).copied().unwrap_or(0))
    }
}
pub struct Gates {
    base: u64,
    phy: Phy,
    words: BTreeMap<u64, u32>,
    sd: [ResetPulses; SD_CHANNELS],
    lines: ExternalLines,
    selector: Option<(Vec<fujimod_emulator_devices::signals::Level>, u32, u32)>,
}
impl Gates {
    pub fn new(base: u64) -> Result<Self, String> {
        if base & 0xfff != 0 {
            return Err("Invalid X-Processor Pro reset/gate base".into());
        }
        Ok(Self {
            base,
            phy: Phy::default(),
            words: BTreeMap::new(),
            sd: Default::default(),
            lines: ExternalLines::default(),
            selector: None,
        })
    }
    /// Reset strap values sampled from physical contacts at register +0.
    pub fn with_selector(
        mut self,
        contacts: Vec<fujimod_emulator_devices::signals::Level>,
        normal: u32,
        card: u32,
    ) -> Self {
        self.selector = Some((contacts, normal, card));
        self
    }
    fn known(&self, offset: u64) -> bool {
        WORDS.contains(&offset) || self.selector.is_some() && offset < WINDOW && offset & 3 == 0
    }
    /// The external interrupt lines whose polarity this block holds.
    pub fn external_lines(&self) -> ExternalLines {
        self.lines.clone()
    }
    /// The reset line of SD channel `channel`.
    pub fn sd_reset(&self, channel: usize) -> Result<ResetPulses, String> {
        self.sd
            .get(channel)
            .cloned()
            .ok_or_else(|| "Invalid SD reset channel".into())
    }
    fn offset(&self, address: u64, size: u8) -> Option<u64> {
        let offset = address.checked_sub(self.base)?;
        (size == 4 && self.known(offset)).then_some(offset)
    }
}
impl Device for Gates {
    fn name(&self) -> &'static str {
        "xpp-reset-gates"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if address == self.base
            && size == 4
            && let Some((contacts, normal, card)) = &self.selector
        {
            return u64::from(if contacts.iter().all(|v| v.high()) {
                *card
            } else {
                *normal
            });
        }
        if address == self.base + PHY_STATUS && size == 4 {
            let port = self.words.get(&PHY_PORT).copied().unwrap_or(0);
            return self.phy.status(port).into();
        }
        match self.offset(address, size) {
            Some(offset) => self.words.get(&offset).copied().unwrap_or(0).into(),
            None => {
                cx.unmodeled();
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(offset) = self.offset(address, size) else {
            cx.unmodeled();
            return;
        };
        if value > u32::MAX.into() || offset == 0 && self.selector.is_some() {
            cx.unmodeled();
            return;
        }
        let value = value as u32;
        if offset == PHY_PORT {
            let old = self.words.get(&offset).copied().unwrap_or(0);
            self.phy.port(old, value);
        }
        if offset == SD_RESETS {
            let old = self.words.get(&offset).copied().unwrap_or(0);
            for (channel, line) in self.sd.iter().enumerate() {
                let bit = 1 << (SD_FIRST_BIT + channel as u32);
                if old & bit != 0 && value & bit == 0 {
                    line.set(line.count() + 1);
                }
            }
        }
        self.words.insert(offset, value);
        if offset == POLARITY {
            self.lines.set_polarity(cx, value);
        }
    }
    fn save(&self) -> Value {
        serde_json::to_value(self.state()).unwrap_or(Value::Null)
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.check(&state)?;
        self.apply(state);
        Ok(())
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(), &self.state())
    }
    fn validate_checkpoint(
        &self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        if !saved.children().is_empty() || !saved.blobs().is_empty() {
            return Err("Reset/gate checkpoint has unexpected parts".into());
        }
        self.check(&saved.decode(self.name())?)
    }
    /// The shared line levels and reset counters are restored in place.
    fn restore_checkpoint(
        &mut self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let state = saved.decode(self.name())?;
        self.apply(state);
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.checkpoint()?.state())
    }
}
impl Gates {
    fn state(&self) -> State {
        State {
            words: self.words.clone(),
            pulses: std::array::from_fn(|channel| self.sd[channel].count()),
            lines: self.lines.levels(),
            phy: self.phy.clone(),
        }
    }
    fn check(&self, state: &State) -> Result<(), String> {
        if state.words.keys().any(|offset| !self.known(*offset))
            || u64::from(state.lines) >> LINES != 0
        {
            return Err("Invalid reset/gate checkpoint".into());
        }
        Ok(())
    }
    fn apply(&mut self, state: State) {
        let polarity = state.words.get(&POLARITY).copied().unwrap_or(0);
        self.lines.restore(polarity, state.lines);
        self.words = state.words;
        self.phy = state.phy;
        for (line, count) in self.sd.iter().zip(state.pulses) {
            line.set(count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{TestHost, read, write};

    const BASE: u64 = 0xfff0a000;

    #[test]
    fn falling_sd_bits_pulse_their_channel_and_words_read_back() {
        let mut gates = Gates::new(BASE).unwrap();
        let mut h = TestHost::new();
        let line = gates.sd_reset(0).unwrap();
        // 0xc65b50: clear bit 18 (already low), set it, then set bit 0.
        for value in [0, 0x40000, 0x40001] {
            write(&mut gates, &mut h, BASE + 0x1c, value);
        }
        assert_eq!(line.count(), 0);
        assert_eq!(read(&mut gates, &mut h, BASE + 0x1c), 0x40001);
        for value in [0x1, 0x40001] {
            write(&mut gates, &mut h, BASE + 0x1c, value);
        }
        assert_eq!(line.count(), 1);
        assert_eq!(gates.sd_reset(1).unwrap().count(), 0);
        write(&mut gates, &mut h, BASE + 0x14, 0x400000);
        let saved = gates.save();
        write(&mut gates, &mut h, BASE + 0x1c, 0);
        assert_eq!(line.count(), 2);
        gates.restore(&saved).unwrap();
        assert_eq!(line.count(), 1);
        assert_eq!(read(&mut gates, &mut h, BASE + 0x14), 0x400000);
        assert!(gates.sd_reset(3).is_err());
    }

    #[test]
    fn channel_one_pad_drive_retains_the_full_word_without_affecting_other_controls() {
        let mut gates = Gates::new(BASE).unwrap();
        let mut h = TestHost::new();
        let pad = BASE + 0x8c;
        assert_eq!(read(&mut gates, &mut h, pad), 0);
        write(&mut gates, &mut h, BASE + 0x70, 0x19000);
        write(&mut gates, &mut h, BASE + 0x88, 0x40);
        write(&mut gates, &mut h, BASE + 0x1c, 1 << 19);
        write(&mut gates, &mut h, pad, 0xa5a5_5000);
        // The X-Pro2 driver reads the word, changes its six 2-bit drive fields
        // and writes back the same address.
        let original = u32::try_from(read(&mut gates, &mut h, pad)).unwrap();
        write(&mut gates, &mut h, pad, (original & !0xfff) | 0x6a9);
        let checkpoint = gates.checkpoint().unwrap();
        let mut restored = Gates::new(BASE).unwrap();
        restored.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(read(&mut restored, &mut h, pad), 0xa5a5_56a9);
        assert_eq!(read(&mut restored, &mut h, BASE + 0x70), 0x19000);
        assert_eq!(read(&mut restored, &mut h, BASE + 0x88), 0x40);
        assert_eq!(read(&mut restored, &mut h, BASE + 0x1c), 1 << 19);
        assert_eq!(restored.sd_reset(1).unwrap().count(), 0);
    }

    #[test]
    fn channel_one_pad_drive_requires_a_word_and_does_not_map_the_next_offset() {
        let mut gates = Gates::new(BASE).unwrap();
        let mut h = TestHost::new();
        let pad = BASE + 0x8c;
        for (address, size) in [(pad, 1), (pad, 2), (pad + 4, 4)] {
            let mut cx = h.cx();
            gates.read(&mut cx, address, size);
            assert!(cx.is_unmodeled());
            let mut cx = h.cx();
            gates.write(&mut cx, address, size, 1);
            assert!(cx.is_unmodeled());
        }
        assert_eq!(read(&mut gates, &mut h, pad), 0);
    }

    #[test]
    fn pcie_phy_words_read_back_and_the_link_never_comes_up() {
        let mut gates = Gates::new(BASE).unwrap();
        let mut h = TestHost::new();
        // 0x97c294..0x97c2a8: set +0x218 bits 22 and 0 by read-modify-write.
        write(&mut gates, &mut h, BASE + 0x218, 0x400001);
        assert_eq!(read(&mut gates, &mut h, BASE + 0x218), 0x400001);
        write(&mut gates, &mut h, BASE + 0x21c, 0x1234_5678);
        assert_eq!(read(&mut gates, &mut h, BASE + 0x21c), 0x1234_5678);
        // 0x97c4cc polls +0x208 bit 7; no endpoint trains the link.
        let mut cx = h.cx();
        assert_eq!(gates.read(&mut cx, BASE + 0x208, 4) & 0x80, 0);
        assert!(!cx.is_unmodeled());
        let mut cx = h.cx();
        gates.read(&mut cx, BASE + 0x20c, 4);
        assert!(cx.is_unmodeled());
    }

    #[test]
    fn usb3_phy_port_acknowledges_strobes_and_stores_registers() {
        let mut gates = Gates::new(BASE).unwrap();
        let mut h = TestHost::new();
        let ack = |g: &mut Gates, h: &mut TestHost| read(g, h, BASE + 0x120) >> 16 & 1;
        // 0x157d5e4: +0x11c is a plain word.
        write(&mut gates, &mut h, BASE + 0x11c, 0x400);
        assert_eq!(read(&mut gates, &mut h, BASE + 0x11c), 0x400);
        assert_eq!(ack(&mut gates, &mut h), 0);
        // Address phase (0x157d660/0x157d66c): payload 0x1006, then bit 8.
        let payload = 0x400000 | 0x1800;
        write(&mut gates, &mut h, BASE + 0x110, payload);
        write(&mut gates, &mut h, BASE + 0x110, payload | 0x100);
        assert_eq!(ack(&mut gates, &mut h), 1);
        write(&mut gates, &mut h, BASE + 0x110, 0);
        assert_eq!(ack(&mut gates, &mut h), 0);
        // Data phase: payload 0x00bf, bit 9; then write execute (bit 27).
        write(&mut gates, &mut h, BASE + 0x110, 0xbf << 10 | 0x200);
        write(&mut gates, &mut h, BASE + 0x110, 0);
        write(&mut gates, &mut h, BASE + 0x110, 1 << 27);
        assert_eq!(ack(&mut gates, &mut h), 1);
        write(&mut gates, &mut h, BASE + 0x110, 0);
        // Read execute (bit 26) returns the stored register in bits 15:0.
        write(&mut gates, &mut h, BASE + 0x110, 1 << 26);
        assert_eq!(read(&mut gates, &mut h, BASE + 0x120), 0x1_00bf);
        // The port survives save/restore; an unwritten register reads zero.
        let saved = gates.save();
        let mut other = Gates::new(BASE).unwrap();
        other.restore(&saved).unwrap();
        assert_eq!(read(&mut other, &mut h, BASE + 0x120), 0x1_00bf);
        write(&mut other, &mut h, BASE + 0x110, (0x30 << 10) | 0x100);
        assert_eq!(read(&mut other, &mut h, BASE + 0x120), 0x1_0000);
        // +0x120 is read-only.
        let mut cx = h.cx();
        gates.write(&mut cx, BASE + 0x120, 4, 1);
        assert!(cx.is_unmodeled());
    }

    #[test]
    fn usb3_phy_port_follows_the_gfx50r_handshake() {
        let mut gates = Gates::new(BASE).unwrap();
        let mut h = TestHost::new();
        let ack = |g: &mut Gates, h: &mut TestHost| read(g, h, BASE + 0x120) >> 16 & 1;
        // 0x186c5d4/0x186c5e0: payload 0x1006, then bit 8; 0x186c5f0 waits for 1.
        write(&mut gates, &mut h, BASE + 0x110, 0x401800);
        write(&mut gates, &mut h, BASE + 0x110, 0x401900);
        assert_eq!(ack(&mut gates, &mut h), 1);
        // 0x186c620 clears the payload; 0x186c634 masks with 0xfc0002ff, which
        // drops bit 8; 0x186c640 waits for 0.
        write(&mut gates, &mut h, BASE + 0x110, 0x100);
        assert_eq!(ack(&mut gates, &mut h), 1);
        write(&mut gates, &mut h, BASE + 0x110, 0);
        assert_eq!(ack(&mut gates, &mut h), 0);
        // 0x186c668 sets bit 26 and waits for 1; 0x186c6ac clears it and waits for 0.
        write(&mut gates, &mut h, BASE + 0x110, 1 << 26);
        assert_eq!(ack(&mut gates, &mut h), 1);
        write(&mut gates, &mut h, BASE + 0x110, 0);
        assert_eq!(ack(&mut gates, &mut h), 0);
        // 0x186c6f8: the next address phase raises bit 8 again.
        write(&mut gates, &mut h, BASE + 0x110, 0x401800);
        write(&mut gates, &mut h, BASE + 0x110, 0x401900);
        assert_eq!(ack(&mut gates, &mut h), 1);
    }

    #[test]
    fn connected_lines_follow_their_pin_and_polarity() {
        use fujimod_emulator_ip::socionext::gpio::Pins;
        let mut gates = Gates::new(BASE).unwrap();
        let lines = gates.external_lines();
        let pins = Pins::new([0; 16]);
        pins.lock().unwrap().set_input(14, 1, true);
        lines.connect(pins.clone(), 15, 14, 1).unwrap();
        assert!(lines.connect(pins.clone(), 15, 14, 2).is_err());
        let mut h = TestHost::new();
        // 0xc7b118: line 15 inverted, waiting for the pin to go low.
        write(&mut gates, &mut h, BASE + 0x08, 1 << 15);
        assert_eq!(gates.external_lines().levels(), 0);
        pins.lock().unwrap().set_input(14, 1, false);
        lines.update(&mut h.cx());
        assert_eq!(lines.levels(), 1 << 15);
        let saved = gates.save();
        // 0xc7b14c: not inverted, waiting for the pin to rise.
        write(&mut gates, &mut h, BASE + 0x08, 0);
        assert_eq!(lines.levels(), 0);
        gates.restore(&saved).unwrap();
        assert_eq!(lines.levels(), 1 << 15);
        assert_eq!(read(&mut gates, &mut h, BASE + 0x08), 1 << 15);
    }
}
