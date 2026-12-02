//! PAF 0xff976000 (phase-detection page): reset handshake and the job completion interrupt.
//! Not a phase-detection algorithm: a run writes no results.
//!
//! Driver (X100VI 1.31 0x2f16e98..0x2f17e08; the X-T5 runs the same driver code), static
//! evidence:
//! * +0x000 bit 16: ready. Reset (0x2f1712c) writes +0x000 = 0 and polls bit 16 with no
//!   timeout. Start (0x2f17d04) sets +0x300 bit 8 and +0x308 bit 8 read-modify-write, then
//!   +0x000 bit 0 read-modify-write (live view: 0x100 -> 0x101). Stop (0x2f17d88) clears both
//!   bit 8 again.
//! * +0x204: write 1 clears the completion (0x2f17de8; at init and first in the ISR, which reads
//!   no status). +0x208: 1 before a start, 0 at the stop (0x2f17ce0); kept as written.
//! * The start (0x2f16fd8) registers ISR 0x2f16e98 on logical interrupt 0x83, which the
//!   X100VI 1.31 interrupt table (0x19e7780) maps to INTID 195. The ISR clears the
//!   completion, calls the client callback and resets the block.
//! * The live-view client needs that completion: X100VI 1.31 starts one PAF run at the
//!   live-view start (+0x208 = 1, +0x300 0x105, +0x308 0x125, +0x000 0x101) and its job does
//!   not finish until the run completes, so the live-view stop that MENU, Q and PLAY request
//!   never completes and the camera stays on the shooting screen.
//!
//! The model completes a run `completion_us` after +0x000 bit 0 is set, latches the completion
//! and raises INTID 195 while +0x300 bit 8 and +0x308 bit 8 are both set [inferred: the driver
//! always sets and clears the two together; which of them is the interrupt enable is not
//! decoded]. Clearing +0x000 bit 0 (reset) cancels a run in progress and the completion.
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// INTID of the PAF completion (logical interrupt 0x83, module notes).
const COMPLETION_IRQ: u32 = 195;
/// Token bit that marks a run completion event (reset events use the bare generation).
const RUN_TOKEN: u64 = 1 << 63;

#[derive(Default, Serialize, Deserialize)]
pub struct Paf {
    registers: BTreeMap<u64, u32>,
    generation: u64,
    deadline: Option<u64>,
    /// Run completion: the deadline of the run in progress and the latched completion.
    #[serde(default)]
    run_deadline: Option<u64>,
    #[serde(default)]
    completed: bool,
    /// Device configuration from the manifest, not guest state. Retained words live in
    /// `registers`.
    #[serde(skip)]
    retain_words: bool,
    /// Device configuration: the run time in ticks, or `None` when runs never complete.
    #[serde(skip)]
    completion_ticks: Option<u64>,
}
impl Paf {
    /// Bring-up option: every aligned word with no modeled meaning reads back its last write.
    pub fn with_retained_words(mut self) -> Self {
        self.retain_words = true;
        self
    }
    /// Complete each run after `ticks` with interrupt 195 (module notes).
    pub fn with_completion(mut self, ticks: u64) -> Result<Self, String> {
        if ticks == 0 {
            return Err("PAF completion needs a positive interval".into());
        }
        self.completion_ticks = Some(ticks);
        Ok(self)
    }
    fn retains(&self, offset: u64, size: u8) -> bool {
        self.retain_words && size == 4 && offset & 3 == 0 && offset < 0x1000
    }
    fn modeled(offset: u64) -> bool {
        matches!(offset, 0 | 0x204 | 0x208 | 0x300 | 0x308)
    }
    fn irq_enabled(&self) -> bool {
        let r = |o| self.registers.get(&o).copied().unwrap_or(0);
        r(0x300) & 0x100 != 0 && r(0x308) & 0x100 != 0
    }
    fn update_irq(&self, cx: &mut Cx<'_>) {
        if self.completion_ticks.is_some() {
            cx.set_irq(COMPLETION_IRQ, self.completed && self.irq_enabled());
        }
    }
}
impl Device for Paf {
    fn name(&self) -> &'static str {
        "imaging-paf"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let offset = address.wrapping_sub(0xff976000);
        self.advance(cx);
        if size != 4 || !Self::modeled(offset) {
            if self.retains(offset, size) {
                return u64::from(self.registers.get(&offset).copied().unwrap_or(0));
            }
            cx.unmodeled();
            return 0;
        }
        if offset == 0x204 {
            return 0;
        }
        u64::from(
            self.registers
                .get(&offset)
                .copied()
                .unwrap_or(if offset == 0 { 0x10000 } else { 0 }),
        )
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let offset = address.wrapping_sub(0xff976000);
        self.advance(cx);
        if size != 4 || !Self::modeled(offset) {
            if self.retains(offset, size) {
                self.registers.insert(offset, value as u32);
            } else {
                cx.unmodeled();
            }
            return;
        }
        if offset == 0x204 {
            if value & 1 != 0 {
                self.completed = false;
                self.update_irq(cx);
            }
            return;
        }
        let old = self.registers.get(&offset).copied().unwrap_or(0);
        self.registers.insert(offset, value as u32);
        if offset == 0 && value & 1 == 0 {
            self.generation = self.generation.wrapping_add(1);
            self.deadline = Some(cx.now() + 100_000);
            cx.schedule(self.deadline.unwrap(), self.generation);
            self.run_deadline = None;
            self.completed = false;
        } else if offset == 0 && old & 1 == 0 && self.run_deadline.is_none() {
            if let Some(ticks) = self.completion_ticks {
                let Some(at) = cx.now().checked_add(ticks) else {
                    cx.fail("PAF run deadline overflow");
                    return;
                };
                self.run_deadline = Some(at);
                cx.schedule(at, self.generation | RUN_TOKEN);
            }
        }
        self.update_irq(cx);
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        if token & !RUN_TOKEN == self.generation {
            self.advance(cx);
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if self.deadline.is_some_and(|at| at <= cx.now()) {
            self.deadline = None;
            *self.registers.entry(0).or_default() |= 0x10000;
        }
        if self.run_deadline.is_some_and(|at| at <= cx.now()) {
            self.run_deadline = None;
            self.completed = true;
            self.update_irq(cx);
        }
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        match (self.deadline, self.run_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
    fujimod_emulator_devices::checkpoint_fields!(
        registers: BTreeMap<u64, u32>,
        generation: u64,
        deadline: Option<u64>,
        #[serde(default)]
        run_deadline: Option<u64>,
        #[serde(default)]
        completed: bool
    );
    fn save(&self) -> Value {
        serde_json::to_value(self).unwrap()
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let retain_words = self.retain_words;
        let completion_ticks = self.completion_ticks;
        *self =
            serde_json::from_value(value.clone()).map_err(|e| format!("PAF checkpoint: {e}"))?;
        self.retain_words = retain_words;
        self.completion_ticks = completion_ticks;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    fn irq(host: &RecordingHost) -> bool {
        host.irqs
            .iter()
            .rev()
            .find(|(n, _)| *n == COMPLETION_IRQ)
            .is_some_and(|(_, v)| *v)
    }

    #[test]
    fn run_completes_with_interrupt_until_cleared() {
        let mut host = RecordingHost::default();
        let mut paf = Paf::default().with_completion(1_000_000).unwrap();
        let w = |paf: &mut Paf, host: &mut RecordingHost, o: u64, v: u64| {
            paf.write(&mut Cx::new(host, 0, 0, 0), 0xff976000 + o, 4, v)
        };
        w(&mut paf, &mut host, 0x300, 0x105);
        w(&mut paf, &mut host, 0x308, 0x125);
        w(&mut paf, &mut host, 0x208, 1);
        w(&mut paf, &mut host, 0, 0x101);
        assert!(!irq(&host));
        host.now = 999_999;
        paf.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert!(!irq(&host));
        host.now = 1_000_000;
        paf.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert!(irq(&host));
        w(&mut paf, &mut host, 0x204, 1);
        assert!(!irq(&host));
        // The ISR then resets the block: ready returns after the reset interval.
        w(&mut paf, &mut host, 0, 0);
        host.now = 1_100_000;
        assert_eq!(
            paf.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff976000, 4) & 0x10000,
            0x10000
        );
    }

    #[test]
    fn reset_cancels_run_and_disabled_interrupt_stays_low() {
        let mut host = RecordingHost::default();
        let mut paf = Paf::default().with_completion(1_000).unwrap();
        paf.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff976000, 4, 0x101);
        host.now = 2_000;
        paf.advance(&mut Cx::new(&mut host, 0, 0, 0));
        // Completed, but +0x300/+0x308 bit 8 are clear.
        assert!(!irq(&host));
        paf.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff976000, 4, 0);
        paf.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff976300, 4, 0x100);
        paf.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff976308, 4, 0x100);
        assert!(!irq(&host));
    }
}
