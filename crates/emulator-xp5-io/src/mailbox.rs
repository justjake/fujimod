//! XP5 interprocessor register mailbox. Payload words are opaque transport.
//! The two CPU aliases dispatch to one instance; only requester identity and
//! register accesses select interrupt outputs. There are no deadlines, memory
//! writes, command handlers or firmware execution state in this device.
//!
//! Word 7 (offset 0x1c), written by the main core, masks causes: a set bit
//! holds that cause's interrupt output low while the cause stays latched.
//! UNVERIFIED reading of the stock code: the main core writes it 0 after
//! clearing every cause when it starts the companion and 0x7f, every cause,
//! before it stops the companion; no code reads it and the companion never
//! addresses it.
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

// Cause bit 4 is the companion's notify word (+0x08): the GFX100RF companion writes 4 to the
// cause register and then (kind << 16 | argument) to +0x08; the A53 handler (1.14 0x14fbdcc)
// acknowledges cause 4 and dispatches on the word's high half.
const CAUSES: u32 = 0x7d;
const MASK: usize = 7;
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    words: [u32; 8],
    causes: u32,
    traffic: Vec<Value>,
}
/// Observational state shared with runtime status reporting. CPU checkpoints
/// and substitution policy are deliberately outside this channel.
#[derive(Clone, Default)]
pub struct Channel(Arc<Mutex<State>>);
impl Channel {
    pub fn status(&self) -> Value {
        serde_json::to_value(&*self.0.lock().unwrap()).unwrap()
    }
}
#[derive(Clone, Copy)]
pub struct Pins {
    pub companion: usize,
    pub request: u32,
    pub control: u32,
    pub reply: u32,
    /// A53 interrupt of the companion's notify word (+0x08, cause 4); `None` keeps the
    /// word unmodeled for a board that has not named the line.
    pub notify: Option<u32>,
    pub status: u32,
    pub fault: u32,
}
pub struct Mailbox {
    base: u64,
    pins: Pins,
    channel: Channel,
}
impl Mailbox {
    pub fn new(base: u64, pins: Pins, channel: Channel) -> Self {
        Self {
            base,
            pins,
            channel,
        }
    }
    fn offset(&self, address: u64, size: u8) -> Option<u64> {
        let o = address.wrapping_sub(self.base);
        (size == 4 && o & 3 == 0 && o <= 0x20).then_some(o)
    }
}
impl Device for Mailbox {
    fn name(&self) -> &'static str {
        "interprocessor-mailbox"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some(o) = self.offset(address, size) else {
            cx.unmodeled();
            return 0;
        };
        let s = self.channel.0.lock().unwrap();
        if o == 0x20 {
            s.causes as u64
        } else {
            s.words[(o / 4) as usize] as u64
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(o) = self.offset(address, size) else {
            cx.unmodeled();
            return;
        };
        let companion = cx.cpu == self.pins.companion;
        let bit = match (o, companion) {
            (0, false) => 1,
            (8, true) if self.pins.notify.is_some() => 4,
            (0xc, false) => 8,
            (0x10, true) => 0x10,
            (0x14, true) => 0x20,
            (0x18, true) => 0x40,
            // Word 7, the cause mask. X-T5 4.31 playback entry (0x13f7dfc..0x13f7e08) waits for
            // the companion link state 3, then writes 0x7f here, masking every cause, before it
            // clears +0x00.
            (0x1c, false) if value as u32 & !0x7f == 0 => 0,
            // The mask ROM's secondary-core park path stores one word per core here before it
            // waits (0xfff02150: +0x04 = 0x1000580d, 0xfff0216c: +0x08 = 0x2000580d), and its
            // flash timing scan (`rom_flash_scan_sampling`, 0xfff07814) stores the calibrated
            // `(divider << 16) | (read_delay << 8) | read_mode` word to +0x10 from core 0.
            // Stored only, no companion-reply cause raised.
            (4 | 8 | 0x10, false) => 0,
            (0x20, _) => 0,
            _ if value == 0 => 0,
            _ => {
                cx.unmodeled();
                return;
            }
        };
        let mut s = self.channel.0.lock().unwrap();
        let old = s.causes & !s.words[MASK];
        if o == 0x20 {
            s.causes &= !(value as u32);
        } else {
            s.words[(o / 4) as usize] = value as u32;
            s.causes |= bit;
        }
        let causes = s.causes & !s.words[MASK];
        s.traffic
            .push(json!({"cpu":cx.cpu,"offset":o,"word":value as u32}));
        if s.traffic.len() > 64 {
            s.traffic.remove(0);
        }
        drop(s);
        for (mask, line) in [(1, self.pins.request), (8, self.pins.control)] {
            if (old ^ causes) & mask != 0
                && let Err(e) = cx.set_core_irq(self.pins.companion, line, causes & mask != 0)
            {
                cx.fail(e);
            }
        }
        if let Some(line) = self.pins.notify
            && (old ^ causes) & 4 != 0
        {
            cx.set_irq(line, causes & 4 != 0);
        }
        for (mask, line) in [
            (0x10, self.pins.reply),
            (0x20, self.pins.status),
            (0x40, self.pins.fault),
        ] {
            if (old ^ causes) & mask != 0 {
                cx.set_irq(line, causes & mask != 0);
            }
        }
    }
    fn pollable(&self, address: u64, size: u8) -> bool {
        self.offset(address, size).is_some()
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &*self.channel.0.lock().unwrap())
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let state: State = saved.decode(self.name())?;
        if state.causes & !CAUSES != 0 || state.words[MASK] & !0x7f != 0 || state.traffic.len() > 64
        {
            return Err("unsupported mailbox checkpoint state".into());
        }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        *self.channel.0.lock().unwrap() = saved.decode(self.name())?;
        Ok(())
    }
    fn save(&self) -> Value {
        self.channel.status()
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let s: State = serde_json::from_value(value.clone())
            .map_err(|e| format!("mailbox checkpoint: {e}"))?;
        if s.causes & !CAUSES != 0 || s.words[MASK] & !0x7f != 0 || s.traffic.len() > 64 {
            return Err("unsupported mailbox checkpoint state".into());
        }
        *self.channel.0.lock().unwrap() = s;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Host, Record};
    #[derive(Default)]
    struct TestHost {
        core: Vec<(usize, u32, bool)>,
        irqs: Vec<(u32, bool)>,
    }
    impl Host for TestHost {
        fn now(&self) -> u64 {
            0
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            panic!("a mailbox never schedules completions")
        }
        fn set_irq(&mut self, line: u32, level: bool) {
            self.irqs.push((line, level));
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            panic!("mailbox IRQs are level inputs")
        }
        fn set_core_irq(&mut self, cpu: usize, line: u32, level: bool) -> Result<(), String> {
            self.core.push((cpu, line, level));
            Ok(())
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            panic!("mailbox payloads are opaque")
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!("mailbox never writes private RAM")
        }
        fn record(&mut self, _: Record) {}
    }
    fn device() -> Mailbox {
        Mailbox::new(
            0xff90e100,
            Pins {
                companion: 4,
                request: 55,
                control: 58,
                reply: 141,
                notify: Some(139),
                status: 142,
                fault: 143,
            },
            Channel::default(),
        )
    }
    fn write(m: &mut Mailbox, h: &mut TestHost, cpu: usize, offset: u64, value: u64) {
        let mut cx = Cx::new(h, cpu, 0, 0);
        m.write(&mut cx, 0xff90e100 + offset, 4, value);
        assert_eq!(cx.refusal(), None);
    }
    #[test]
    fn boot_rom_park_words_are_stored_without_a_cause() {
        let mut m = device();
        let mut h = TestHost::default();
        write(&mut m, &mut h, 1, 4, 0x1000_580d);
        write(&mut m, &mut h, 2, 8, 0x2000_580d);
        assert!(h.core.is_empty() && h.irqs.is_empty());
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        assert_eq!(m.read(&mut cx, 0xff90e104, 4), 0x1000_580d);
        assert_eq!(m.read(&mut cx, 0xff90e108, 4), 0x2000_580d);
        assert_eq!(m.read(&mut cx, 0xff90e120, 4), 0);
    }

    #[test]
    fn every_opaque_request_uses_the_same_register_and_level_contract() {
        for word in [0, 0x2a << 6, 0x2b << 6, 0x80 << 6, 0xa9 << 6, 0xffffffff] {
            let mut m = device();
            let mut h = TestHost::default();
            write(&mut m, &mut h, 0, 0, word);
            assert_eq!(h.core, vec![(4, 55, true)]);
            assert!(h.irqs.is_empty());
            let saved = m.save();
            let mut cx = Cx::new(&mut h, 4, 0xffff, 0);
            assert_eq!(m.read(&mut cx, 0xff90e100, 4), word);
            assert_eq!(m.read(&mut cx, 0xff90e120, 4), 1);
            m.advance(&mut cx);
            m.event(&mut cx, 1);
            assert_eq!(m.next_deadline(u64::MAX), None);
            assert_eq!(m.save(), saved);
            write(&mut m, &mut h, 4, 0x20, 1);
            assert_eq!(h.core, vec![(4, 55, true), (4, 55, false)]);
            assert!(h.irqs.is_empty());
        }
    }
    #[test]
    fn request_reply_lifecycle_preserves_independent_causes() {
        let mut m = device();
        let mut h = TestHost::default();
        let request = 0x12345678;
        let reply = 0x87654321;

        // An A53 request is retained and signals the companion only.
        write(&mut m, &mut h, 0, 0, request);
        {
            let mut cx = Cx::new(&mut h, 4, 0, 0);
            assert_eq!(m.read(&mut cx, 0xff90e100, 4), request);
            assert_eq!(m.read(&mut cx, 0xff90e120, 4), 1);
            m.advance(&mut cx);
            m.event(&mut cx, 1);
            assert_eq!(m.next_deadline(u64::MAX), None);
            assert_eq!(m.read(&mut cx, 0xff90e110, 4), 0);
            assert_eq!(m.read(&mut cx, 0xff90e120, 4), 1);
        }
        assert_eq!(h.core, vec![(4, 55, true)]);
        assert!(h.irqs.is_empty());

        // A separate control cause remains asserted when the request is acknowledged.
        write(&mut m, &mut h, 0, 0xc, 0x55);
        write(&mut m, &mut h, 4, 0x20, 1);
        assert_eq!(m.save()["causes"], 8);
        assert_eq!(h.core, vec![(4, 55, true), (4, 58, true), (4, 55, false)]);
        assert!(h.irqs.is_empty());

        // Only a companion write supplies a reply; status is an independent cause.
        write(&mut m, &mut h, 4, 0x10, reply);
        write(&mut m, &mut h, 4, 0x14, 0xaa);
        {
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            assert_eq!(m.read(&mut cx, 0xff90e110, 4), reply);
            assert_eq!(m.read(&mut cx, 0xff90e120, 4), 0x38);
        }
        assert_eq!(h.irqs, vec![(141, true), (142, true)]);
        write(&mut m, &mut h, 0, 0x20, 0x10);
        assert_eq!(m.save()["causes"], 0x28);
        assert_eq!(h.irqs, vec![(141, true), (142, true), (141, false)]);
        write(&mut m, &mut h, 0, 0x20, 0x28);
        assert_eq!(m.save()["causes"], 0);
        assert_eq!(h.core.last(), Some(&(4, 58, false)));
        assert_eq!(h.irqs.last(), Some(&(142, false)));
    }
    #[test]
    fn independent_causes_acknowledge_without_affecting_other_outputs() {
        let mut m = device();
        let mut h = TestHost::default();
        write(&mut m, &mut h, 3, 0xc, 0x1234);
        write(&mut m, &mut h, 4, 0x10, 0xfeed);
        write(&mut m, &mut h, 4, 0x14, 0x22);
        write(&mut m, &mut h, 4, 0x18, 0x33);
        assert_eq!(h.core, vec![(4, 58, true)]);
        assert_eq!(h.irqs, vec![(141, true), (142, true), (143, true)]);
        let saved = m.save();
        let mut restored = device();
        restored.restore(&saved).unwrap();
        assert_eq!(restored.save(), saved);
        write(&mut restored, &mut h, 0, 0x20, 0x20);
        assert_eq!(h.irqs.last(), Some(&(142, false)));
        assert_eq!(restored.save()["causes"], 0x58);
        assert_eq!(m.save(), saved);
        write(&mut m, &mut h, 0, 0x20, 0xffffffff);
        assert_eq!(m.save()["causes"], 0);
    }
    #[test]
    fn main_core_mask_holds_latched_causes_low_until_cleared() {
        let mut m = device();
        let mut h = TestHost::default();
        write(&mut m, &mut h, 4, 0x14, 0x22);
        write(&mut m, &mut h, 0, 0x1c, 0x7f);
        write(&mut m, &mut h, 3, 0xc, 0x10);
        assert_eq!(h.irqs, vec![(142, true), (142, false)]);
        assert!(h.core.is_empty());
        assert_eq!(m.save()["causes"], 0x28);
        write(&mut m, &mut h, 0, 0x20, 0x7f);
        write(&mut m, &mut h, 0, 0x1c, 0);
        assert!(h.core.is_empty());
        write(&mut m, &mut h, 0, 0, 1);
        assert_eq!(h.core, vec![(4, 55, true)]);
        for (cpu, value) in [(4, 1), (0, 0x80)] {
            let mut cx = Cx::new(&mut h, cpu, 0, 0);
            m.write(&mut cx, 0xff90e11c, 4, value);
            assert!(cx.is_unmodeled());
        }
    }
    #[test]
    fn companion_notify_word_raises_and_acknowledges_its_own_line() {
        let mut m = device();
        let mut h = TestHost::default();
        // The companion clears cause 4, then writes the notify word.
        write(&mut m, &mut h, 4, 0x20, 4);
        write(&mut m, &mut h, 4, 8, 0x20000);
        assert_eq!(h.irqs, vec![(139, true)]);
        assert!(h.core.is_empty());
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        assert_eq!(m.read(&mut cx, 0xff90e108, 4), 0x20000);
        assert_eq!(m.read(&mut cx, 0xff90e120, 4), 4);
        write(&mut m, &mut h, 0, 0x20, 4);
        assert_eq!(h.irqs, vec![(139, true), (139, false)]);
        assert_eq!(m.save()["causes"], 0);
    }
    #[test]
    fn invalid_accesses_and_execution_metadata_are_refused_without_mutation() {
        let mut m = device();
        let mut h = TestHost::default();
        let initial = m.save();
        for (cpu, offset, size, value) in [
            (0, 0x14, 4, 1),
            (4, 0, 4, 1),
            (0, 1, 4, 1),
            (0, 0, 2, 1),
            (0, 0x24, 4, 1),
        ] {
            let mut cx = Cx::new(&mut h, cpu, 0, 0);
            m.write(&mut cx, 0xff90e100 + offset, size, value);
            assert!(cx.is_unmodeled());
            assert_eq!(m.save(), initial);
        }
        let mut invalid = initial.clone();
        invalid["snapshot"] = json!({"pc":0x3780});
        assert!(m.restore(&invalid).is_err());
        invalid = initial.clone();
        invalid["causes"] = json!(2);
        assert!(m.restore(&invalid).is_err());
        assert!(h.core.is_empty() && h.irqs.is_empty());
    }
}
