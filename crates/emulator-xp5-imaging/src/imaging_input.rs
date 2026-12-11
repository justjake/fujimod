//! XP5 receiver PHY and input-engine ready gates.
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
pub struct Phy {
    regs: BTreeMap<u64, u32>,
    #[serde(default)]
    generation: u64,
    deadline: Option<u64>,
}
impl Phy {
    fn known(o: u64) -> bool {
        matches!(o, 0 | 4 | 8 | 12) || (0x100..0x500).contains(&o) && o % 0x100 <= 0x48
    }
}
impl Device for Phy {
    fn name(&self) -> &'static str {
        "imaging-phy"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, n: u8) -> u64 {
        let o = address.wrapping_sub(0xff944000);
        self.advance(cx);
        if n != 4 || o & 3 != 0 || !Self::known(o) {
            cx.unmodeled();
            return 0;
        }
        u64::from(self.regs.get(&o).copied().unwrap_or(0))
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, n: u8, v: u64) {
        let o = address.wrapping_sub(0xff944000);
        self.advance(cx);
        if n != 4 || o & 3 != 0 || !Self::known(o) {
            cx.unmodeled();
            return;
        }
        self.regs.insert(o, v as u32);
        if o == 0 {
            // 319a338 writes the control word, then waits for bit0 to become1.
            // Functional reset/ready completion; the silicon latency is unknown.
            self.regs.insert(0, v as u32 & !1);
            self.generation = self.generation.wrapping_add(1);
            self.deadline = Some(cx.now() + 100_000);
            cx.schedule(self.deadline.unwrap(), self.generation);
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        if token == self.generation {
            self.advance(cx);
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if self.deadline.is_some_and(|at| at <= cx.now()) {
            self.deadline = None;
            *self.regs.entry(0).or_default() |= 1;
        }
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.deadline
    }
    fujimod_emulator_devices::checkpoint_fields!(regs: BTreeMap<u64, u32>, generation: u64, deadline: Option<u64>);
    fn save(&self) -> Value {
        serde_json::to_value(self).unwrap()
    }
    fn restore(&mut self, v: &Value) -> Result<(), String> {
        *self = serde_json::from_value(v.clone())
            .map_err(|e| format!("receiver PHY checkpoint: {e}"))?;
        Ok(())
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum FrameEdge {
    Start,
    End,
}

/// ff946000 input engine reset/ready gate (2f37170/2f3719c).
/// Other input-engine configuration remains visible in explore reports.
#[derive(Default, Serialize, Deserialize)]
pub struct Input {
    ready: bool,
    generation: u64,
    #[serde(default)]
    running: bool,
    #[serde(default)]
    pending: u32,
    #[serde(default)]
    frames: u64,
    deadline: Option<u64>,
    frame_completion: bool,
    /// Bit 0 of the one-bit acknowledge register at +0x48: written 1 after reset and once per
    /// completion. It does not gate the frame interrupt, so it is only latched.
    #[serde(default)]
    acknowledge: bool,
    /// Configuration words at +0x140..=+0x17c: sixteen full 32-bit setter and getter pairs, each a
    /// single register write and read, read back unchanged. X-T5 2c718cc/2c718f0 ..
    /// 2c71d7c/2c71da0 are the same pairs; its REC task keeps input-engine state there
    /// (3040cd4 word 0, 3041e9c word 15). See `idle_status` for word 15 on that body.
    #[serde(default)]
    configuration: [u32; 16],
    /// Full 32-bit word at +0x08 (setter 2f37230, getter 2f37254), read back unchanged.
    #[serde(default)]
    word_08: u32,
    /// 17-bit word at +0x0c: setter 2f37288 and getter 2f372b4 both mask with 0x1ffff.
    #[serde(default)]
    word_0c: u32,
    /// Bring-up: unmodeled aligned words and their last written value (`retain_words`).
    #[serde(default)]
    retained: BTreeMap<u64, u32>,
    /// Device configuration from the manifest, not guest state.
    #[serde(skip)]
    retain_words: bool,
    /// Device configuration from the manifest, not guest state.
    #[serde(skip)]
    idle_status: bool,
    /// Functional frame period and active interval declared by the board.
    #[serde(skip)]
    cadence: Option<[u64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frame_edge: Option<(u64, FrameEdge)>,
    /// Device configuration from the manifest, not guest state.
    #[serde(skip)]
    busy_status: bool,
    /// Bit 0 of the last write to +0x04 (engine run), kept after the frame completes.
    #[serde(default)]
    enabled: bool,
}
impl Input {
    pub fn with_cadence(mut self, period: u64, active: u64) -> Result<Self, String> {
        if active == 0 || active >= period {
            return Err(
                "input engine active interval must be between zero and the frame period".into(),
            );
        }
        self.cadence = Some([period, active]);
        Ok(self)
    }

    fn advance_frame_edges(&mut self, cx: &mut Cx<'_>) {
        let Some([period, active]) = self.cadence else {
            return;
        };
        while let Some((at, edge)) = self.frame_edge {
            if at > cx.now() {
                break;
            }
            let (mask, delay, next) = match edge {
                FrameEdge::Start => (2, active, FrameEdge::End),
                FrameEdge::End => (4, period - active, FrameEdge::Start),
            };
            self.frame_edge = at.checked_add(delay).map(|at| (at, next));
            // Preserve the one pending cause until acknowledged. The
            // behavior of coincident edges is a functional approximation.
            if self.pending == 0 {
                self.pending = mask;
                cx.set_irq(229, true);
            }
        }
    }

    /// Let every aligned word of the window that has no modeled meaning read back its last
    /// write (0 before any write) instead of stopping as unmodeled. A bring-up option.
    pub fn with_retained_words(mut self) -> Self {
        self.retain_words = true;
        self
    }
    /// Read word 15 (+0x17c) as a status word instead of the last write: bit 31 set while bit 0
    /// of word 0 (+0x140) is clear. X-T5 3030610 treats "word 0 bit 0 clear and word 15 bit 31
    /// set" as idle; 303ddd0 clears bit 0 to stop the engine and the REC task then waits for
    /// idle (2ff7930 in 2ffac88). Inferred: bit 31 follows the run bit with no modelled delay.
    pub fn with_idle_status(mut self) -> Self {
        self.idle_status = true;
        self
    }
    /// Read word 15 (+0x17c) as a busy status: bit 31 set while the engine is enabled (last +0x04
    /// write had bit 0 set) and bit 0 of word 0 (+0x140) is clear. X-E5 0x34f0070 treats both
    /// clear as idle; the live-view stop 0x34a861c only unregisters frame callbacks when the
    /// check 0x34e1e60 sees bit 31 set. The firmware never writes +0x17c. Inferred polarity.
    pub fn with_busy_status(mut self) -> Self {
        self.busy_status = true;
        self
    }
    fn retains(&self, offset: u64, size: u8) -> bool {
        self.retain_words && size == 4 && offset & 3 == 0 && offset < 0x1000
    }
}
impl Device for Input {
    fn name(&self) -> &'static str {
        "imaging-input"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let offset = address.wrapping_sub(0xff946000);
        self.advance(cx);
        if size != 4 {
            cx.unmodeled();
            return 0;
        }
        match offset {
            0 => u64::from(self.ready || self.generation == 0),
            4 => u64::from(self.running),
            8 => u64::from(self.word_08),
            0xc => u64::from(self.word_0c),
            0x48 => u64::from(self.acknowledge),
            0x17c if self.busy_status => {
                u64::from(self.enabled && self.configuration[0] & 1 == 0) << 31
            }
            0x17c if self.idle_status => u64::from(self.configuration[0] & 1 == 0) << 31,
            0x140..=0x17c if offset.is_multiple_of(4) => {
                u64::from(self.configuration[((offset - 0x140) / 4) as usize])
            }
            0x10c => u64::from(self.pending),
            _ if self.retains(offset, size) => {
                u64::from(self.retained.get(&offset).copied().unwrap_or(0))
            }
            _ => {
                cx.unmodeled();
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let offset = address.wrapping_sub(0xff946000);
        self.advance(cx);
        if size == 4 && offset == 0 {
            self.frame_edge = None;
            self.frame_completion = false;
            self.ready = value & 1 != 0;
            self.generation = self.generation.wrapping_add(1);
            self.deadline = None;
            if !self.ready {
                self.deadline = Some(cx.now() + 100_000);
                cx.schedule(self.deadline.unwrap(), self.generation);
            }
        } else if size == 4 && offset == 4 {
            self.frame_edge = None;
            self.frame_completion = true;
            self.generation = self.generation.wrapping_add(1);
            self.deadline = None;
            self.running = value & 1 != 0;
            self.enabled = self.running;
            if self.running {
                self.deadline = Some(cx.now() + 1_000_000);
                cx.schedule(self.deadline.unwrap(), self.generation | (1 << 63));
            }
        } else if size == 4 && offset == 8 {
            self.word_08 = value as u32;
        } else if size == 4 && offset == 0xc {
            self.word_0c = value as u32 & 0x1ffff;
        } else if size == 4 && offset == 0x48 {
            self.acknowledge = value & 1 != 0;
        } else if size == 4 && (0x140..=0x17c).contains(&offset) && offset.is_multiple_of(4) {
            self.configuration[((offset - 0x140) / 4) as usize] = value as u32;
        } else if size == 4 && offset == 0x10c {
            // 318bc5c clears every pending cause by writing sixteen zero flags.
            self.pending &= value as u32 & 0xffff;
            cx.set_irq(229, self.pending != 0);
        } else if self.retains(offset, size) {
            self.retained.insert(offset, value as u32);
        } else {
            cx.unmodeled();
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        if token & !(1 << 63) == self.generation {
            self.advance(cx);
        }
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.deadline
            .into_iter()
            .chain(self.frame_edge.map(|(at, _)| at))
            .min()
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        self.advance_frame_edges(cx);
        let Some(at) = self.deadline.filter(|&at| at <= cx.now()) else {
            return;
        };
        self.deadline = None;
        if self.frame_completion && self.running {
            self.frame_edge = self
                .cadence
                .and_then(|[period, _]| at.checked_add(period))
                .map(|time| (time, FrameEdge::Start));

            self.running = false;
            self.pending |= 1;
            self.frames += 1;
            // Descriptor35eff84=14 ->19e78c0 ->INTID229. Bit0 maps to
            // 331ebb4 status[15] ->331ea44 ->stock event100 in3320c10.
            cx.set_irq(229, true);
        } else {
            self.ready = true;
        }
    }
    fujimod_emulator_devices::checkpoint_fields!(ready: bool, generation: u64, running: bool, pending: u32, frames: u64, deadline: Option<u64>, frame_completion: bool, acknowledge: bool, configuration: [u32; 16], word_08: u32, word_0c: u32, #[serde(default)] retained: BTreeMap<u64, u32>, #[serde(default)] frame_edge: Option<(u64, FrameEdge)>, #[serde(default)] enabled: bool);
    fn save(&self) -> Value {
        serde_json::to_value(self).unwrap()
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let (retain_words, idle_status, busy_status, cadence) = (
            self.retain_words,
            self.idle_status,
            self.busy_status,
            self.cadence,
        );
        *self = serde_json::from_value(value.clone())
            .map_err(|e| format!("input engine checkpoint: {e}"))?;
        (
            self.retain_words,
            self.idle_status,
            self.busy_status,
            self.cadence,
        ) = (retain_words, idle_status, busy_status, cadence);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;
    fn irq(host: &RecordingHost, line: u32) -> bool {
        host.irqs
            .iter()
            .rev()
            .find(|(n, _)| *n == line)
            .is_some_and(|(_, v)| *v)
    }
    #[test]
    fn input_edges_follow_a_start_and_resume_from_a_checkpoint() {
        let period = 33_333_000;
        let active = 10_000_000;
        let mut host = RecordingHost::default();
        let mut input = Input::default().with_cadence(period, active).unwrap();
        assert_eq!(input.next_deadline(0), None);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946004, 4, 1);
        host.now = 1_000_000;
        input.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(input.pending, 1);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff94610c, 4, 0);
        assert!(!irq(&host, 229));

        let checkpoint = input.checkpoint().unwrap();
        let mut restored = Input::default().with_cadence(period, active).unwrap();
        restored.restore_checkpoint(&checkpoint).unwrap();
        host.now += period - 1;
        restored.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(restored.pending, 0);
        host.now += 1;
        restored.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(restored.pending, 2);
        assert!(irq(&host, 229));
        restored.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff94610c, 4, 0);
        host.now += active;
        restored.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(restored.pending, 4);
        restored.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff94610c, 4, 0);
        restored.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946004, 4, 0);
        assert_eq!(restored.next_deadline(host.now), None);
        assert!(!irq(&host, 229));
    }

    #[test]
    fn input_acknowledge_register_latches_bit_zero() {
        let mut input = Input::default();
        let mut host = RecordingHost::default();
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946048, 4, 3);
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946048, 4),
            1
        );
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946048, 4, 0);
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946048, 4),
            0
        );
        assert!(!irq(&host, 229));
    }
    #[test]
    fn input_low_words_latch_and_the_17_bit_word_masks() {
        let mut input = Input::default();
        let mut host = RecordingHost::default();
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946008, 4, 0xdead_beef);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff94600c, 4, 0xffff_22f8);
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946008, 4),
            0xdead_beef
        );
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff94600c, 4),
            0x1_22f8
        );
        assert!(!irq(&host, 229));
    }
    #[test]
    fn input_configuration_word_reads_back_what_was_written() {
        let mut input = Input::default();
        let mut host = RecordingHost::default();
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946144, 4, 0x29d3e4);
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946144, 4),
            0x29d3e4
        );
        assert!(!irq(&host, 229));
    }
    #[test]
    fn input_configuration_range_latches_every_word() {
        let mut input = Input::default();
        let mut host = RecordingHost::default();
        for slot in 0..16u64 {
            let address = 0xff946140 + slot * 4;
            input.write(&mut Cx::new(&mut host, 0, 0, 0), address, 4, 0x1000 + slot);
        }
        for slot in 0..16u64 {
            let address = 0xff946140 + slot * 4;
            assert_eq!(
                input.read(&mut Cx::new(&mut host, 0, 0, 0), address, 4),
                0x1000 + slot
            );
        }
        assert!(!irq(&host, 229));
    }
    #[test]
    fn phy_stores_global_and_lane_words_and_refuses_others() {
        let mut phy = Phy::default();
        let mut host = RecordingHost::default();
        // Global words +0x4..+0xc and lane words +0x100..+0x148 at a 0x100 stride,
        // read back for the stock read-modify-write lane loops.
        for (offset, value) in [
            (0x4, 0x30003),
            (0xc, 1),
            (0x104, 0x1f0f01),
            (0x204, 0x100),
            (0x348, 0xf701),
            (0x444, 0x1f0f303),
        ] {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            phy.write(&mut cx, 0xff944000 + offset, 4, value);
            assert_eq!(phy.read(&mut cx, 0xff944000 + offset, 4), value);
            assert!(cx.refusal().is_none());
        }
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        assert_eq!(phy.read(&mut cx, 0xff944108, 4), 0);
        assert!(cx.refusal().is_none());
        for offset in [0x10, 0x14c, 0x500] {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            phy.read(&mut cx, 0xff944000 + offset, 4);
            assert!(cx.is_unmodeled(), "+{offset:#x}");
        }
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        phy.write(&mut cx, 0xff944104, 2, 1);
        assert!(cx.is_unmodeled());
    }
    #[test]
    fn input_retains_unmodeled_words_only_when_enabled() {
        let mut host = RecordingHost::default();
        let mut strict = Input::default();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        strict.write(&mut cx, 0xff946050, 4, 1);
        assert!(cx.is_unmodeled());

        let mut input = Input::default().with_retained_words();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        assert_eq!(input.read(&mut cx, 0xff94600c, 4), 0);
        input.write(&mut cx, 0xff946050, 4, 1);
        input.write(&mut cx, 0xff946054, 4, 0x22f8);
        input.write(&mut cx, 0xff946058, 4, 0x36f9b50);
        assert_eq!(input.read(&mut cx, 0xff946050, 4), 1);
        assert_eq!(input.read(&mut cx, 0xff946054, 4), 0x22f8);
        assert_eq!(input.read(&mut cx, 0xff946058, 4), 0x36f9b50);
        // Modeled registers keep their behaviour.
        input.write(&mut cx, 0xff94600c, 4, 0xffff_22f8);
        assert_eq!(input.read(&mut cx, 0xff94600c, 4), 0x1_22f8);
        assert!(!cx.is_unmodeled());

        let checkpoint = input.checkpoint().unwrap();
        let mut restored = Input::default().with_retained_words();
        restored.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(restored.checkpoint().unwrap(), checkpoint);
        assert_eq!(
            restored.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946054, 4),
            0x22f8
        );
        // The legacy JSON restore keeps the manifest option.
        restored.restore(&input.save()).unwrap();
        assert_eq!(
            restored.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946058, 4),
            0x36f9b50
        );
    }
    #[test]
    fn input_idle_status_option_reports_idle_in_word_15() {
        let mut input = Input::default().with_idle_status();
        let mut host = RecordingHost::default();
        // Run bit clear: the status word reports idle (bit 31).
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff94617c, 4),
            1 << 31
        );
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946140, 4, 0x8000_0001);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946178, 4, 0x1234_5678);
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946140, 4),
            0x8000_0001
        );
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946178, 4),
            0x1234_5678
        );
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff94617c, 4),
            0
        );
        let checkpoint = input.checkpoint().unwrap();
        let mut restored = Input::default().with_idle_status();
        restored.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(
            restored.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946178, 4),
            0x1234_5678
        );
        // A checkpoint saved before the words existed still restores.
        let mut old = input.save();
        old.as_object_mut().unwrap().remove("configuration");
        restored.restore(&old).unwrap();
        assert_eq!(
            restored.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946140, 4),
            0
        );
    }
    #[test]
    fn input_busy_status_option_reports_busy_while_enabled() {
        let mut input = Input::default().with_busy_status();
        let mut host = RecordingHost::default();
        let read = |input: &mut Input, host: &mut RecordingHost| {
            input.read(&mut Cx::new(host, 0, 0, 0), 0xff94617c, 4)
        };
        // Never started: idle.
        assert_eq!(read(&mut input, &mut host), 0);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946004, 4, 1);
        assert_eq!(read(&mut input, &mut host), 1 << 31);
        // The frame completion clears `running`, but the engine stays enabled.
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946140, 4, 0x12c0_0002);
        assert_eq!(read(&mut input, &mut host), 1 << 31);
        // Word 0 bit 0 set: not busy.
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946140, 4, 0x12c0_ff03);
        assert_eq!(read(&mut input, &mut host), 0);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946140, 4, 0x12c0_0002);
        let checkpoint = input.checkpoint().unwrap();
        let mut restored = Input::default().with_busy_status();
        restored.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(read(&mut restored, &mut host), 1 << 31);
        // Disabled through +0x04: idle.
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946004, 4, 0);
        assert_eq!(read(&mut input, &mut host), 0);
    }
    #[test]
    fn phy_and_input_reset_wait_for_their_guest_deadlines() {
        let mut phy = Phy::default();
        let mut input = Input::default();
        let mut host = RecordingHost::default();
        phy.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff944000, 4, 0);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946000, 4, 0);
        host.now = 99_999;
        phy.advance(&mut Cx::new(&mut host, 0, 0, 0));
        input.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(
            phy.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff944000, 4) & 1,
            0
        );
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946000, 4),
            0
        );
        host.now = 100_000;
        assert_eq!(
            phy.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff944000, 4) & 1,
            1
        );
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946000, 4),
            1
        );
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946004, 4, 1);
        host.now = 1_099_999;
        input.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert!(!irq(&host, 229));
        host.now = 1_100_000;
        input.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert!(irq(&host, 229));
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff94610c, 4, 0);
        assert!(!irq(&host, 229));
        // Reset replaces a pending frame completion, rather than delivering
        // the canceled job's interrupt at the reset deadline.
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946004, 4, 1);
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff946000, 4, 0);
        host.now = 1_200_000;
        input.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(
            input.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff946000, 4),
            1
        );
        assert!(!irq(&host, 229));
        let mut paf = crate::imaging::paf::Paf::default();
        paf.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff976000, 4, 0);
        host.now = 1_299_999;
        assert_eq!(
            paf.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff976000, 4) & 0x10000,
            0
        );
        host.now = 1_300_000;
        assert_eq!(
            paf.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff976000, 4) & 0x10000,
            0x10000
        );
    }
}
