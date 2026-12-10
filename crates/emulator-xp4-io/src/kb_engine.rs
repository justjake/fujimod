//! XP4 "KB" imaging engine at 0xfffba000: the register contract of its own
//! X-E4 driver (the block carries the `KB_*` trace tags, so it is named for
//! them; what it computes is unknown).
//!
//! | Offset | Written | Read |
//! |---|---|---|
//! | +0x00 | 31 start; 0 run flag; other bits | 31: busy, then the last write |
//! | +0x04 | positions the driver snapshots and restores | last write |
//! | +0x0c, +0x10, +0x14 | positions | last write |
//! | +0x18, +0x1c, +0x20 | picture descriptor | last write |
//! | +0x40 | 15 and 31 command | 8 and 24 set while no job runs |
//! | +0x44 | - | 0: no unacknowledged completion, 1: done |
//! | +0x48 | 0 clear, 1 acknowledge | 0 |
//! | +0x4c | 0 disable, 1 enable | last write |
//!
//! The driver waits for +0x40 bits 8 and 24 before it programs a job and
//! after it clears the two command bits, so both read set while the engine is
//! idle. A write of +0x00 bit 31 latches the words it carries and reads set
//! until the engine has taken them; the driver polls that bit clear with the
//! rest of the word zero, and it only ever writes a run flag (bit 0) after a
//! descriptor load, which is the one sequence whose completion handler it
//! registers. A start that follows a descriptor load therefore raises the
//! completion line once the latch finishes; a start that only latches
//! positions does not, because that sequence runs with its handler removed.
//!
//! Modeled: the words read back their last write, the busy bit clears after
//! `run_ticks`, and the completion line stays raised until +0x48 is written.
//! The picture, the memory type words at 0xfff4a770 (source) and 0xfff4a774
//! (destination) and what the engine computes are not modeled: the type
//! words belong to the register bank that already owns that page. The run
//! time is a stand-in, not a measurement.
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const WINDOW: u64 = 0x1000;
const CONTROL: u64 = 0x00;
const DESCRIPTOR: [u64; 3] = [0x18, 0x1c, 0x20];
const STATUS: u64 = 0x40;
const FINISHED: u64 = 0x44;
const ACKNOWLEDGE: u64 = 0x48;
const ENABLE: u64 = 0x4c;
/// Bits 8 and 24 of +0x40 read set while no job runs.
const READY_BITS: u32 = 0x0100_0100;
/// The highest modeled word.
const LAST_WORD: u64 = 0x4c;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    words: BTreeMap<u64, u32>,
    /// +0x18, +0x1c or +0x20 was written since the last completion.
    #[serde(default)]
    descriptor: bool,
    /// The start in flight was preceded by a descriptor load.
    #[serde(default)]
    job: bool,
    finished: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    due: Option<u64>,
    runs: u64,
}

pub struct KbEngine {
    base: u64,
    irq: u32,
    ticks: u64,
    state: State,
}

fn word(offset: u64) -> bool {
    offset <= LAST_WORD && offset & 3 == 0
}

impl KbEngine {
    pub fn new(base: u64, irq: u32, ticks: u64) -> Result<Self, String> {
        if base & 0xfff != 0
            || base > u64::from(u32::MAX)
            || !(32..512).contains(&irq)
            || ticks == 0
        {
            return Err("Invalid XP4 KB engine".into());
        }
        Ok(Self {
            base,
            irq,
            ticks,
            state: State::default(),
        })
    }
    /// The physical window the engine owns.
    pub fn windows(&self) -> Vec<(u64, u64)> {
        vec![(self.base, self.base + WINDOW)]
    }
    fn check(&self, state: &State) -> Result<(), String> {
        if state
            .words
            .iter()
            .any(|(offset, _)| !word(*offset) || *offset == FINISHED)
            || state.due.is_some() && state.finished
            || state.job && state.due.is_none()
        {
            return Err("Invalid XP4 KB engine checkpoint".into());
        }
        Ok(())
    }
}

impl Device for KbEngine {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "xp4-kb-engine"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.advance(cx);
        let offset = address.wrapping_sub(self.base);
        if size != 4 || !word(offset) {
            cx.unmodeled();
            return 0;
        }
        u64::from(match offset {
            CONTROL => {
                let busy = if self.state.due.is_some() {
                    0x8000_0000
                } else {
                    0
                };
                self.state.words.get(&CONTROL).copied().unwrap_or(0) & 0x7fff_ffff | busy
            }
            STATUS => READY_BITS,
            FINISHED => u32::from(self.state.finished),
            ACKNOWLEDGE => 0,
            o => self.state.words.get(&o).copied().unwrap_or(0),
        })
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.advance(cx);
        let Ok(value) = u32::try_from(value) else {
            return cx.unmodeled();
        };
        let offset = address.wrapping_sub(self.base);
        if size != 4 || !word(offset) {
            return cx.unmodeled();
        }
        match offset {
            STATUS => {}
            FINISHED => return cx.unmodeled(),
            ACKNOWLEDGE => {
                self.state.words.insert(ACKNOWLEDGE, value & 1);
                if value & 1 != 0 {
                    self.state.finished = false;
                    cx.set_irq(self.irq, false);
                }
            }
            ENABLE => {
                self.state.words.insert(ENABLE, value & 1);
            }
            CONTROL => {
                self.state.words.insert(CONTROL, value & 0x7fff_ffff);
                if value & 0x8000_0000 != 0 {
                    self.state.job = self.state.descriptor && value & 1 != 0;
                    self.state.due = cx.now().checked_add(self.ticks);
                    if self.state.due.is_none() {
                        cx.fail("XP4 KB engine deadline overflow")
                    }
                }
            }
            o if DESCRIPTOR.contains(&o) => {
                self.state.words.insert(o, value);
                self.state.descriptor = true;
            }
            o => {
                self.state.words.insert(o, value);
            }
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if !self.state.due.is_some_and(|at| at <= cx.now()) {
            return;
        }
        let job = self.state.job;
        self.state.due = None;
        self.state.job = false;
        self.state.descriptor = false;
        self.state.runs += 1;
        if job {
            self.state.finished = true;
            cx.set_irq(self.irq, true);
        }
    }
    fn next_deadline(&self, _now: u64) -> Option<u64> {
        self.state.due
    }
    fn save(&self) -> Value {
        serde_json::to_value(&self.state).unwrap_or(Value::Null)
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.check(&state)?;
        self.state = state;
        Ok(())
    }
    fujimod_emulator_devices::checkpoint_state!(state: State, Self::check);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{TestHost, advance, read, write};

    const BASE: u64 = 0xfffba000;

    #[test]
    fn the_driver_sequence_runs_and_finishes() {
        let mut d = KbEngine::new(BASE, 139, 10).unwrap();
        let mut h = TestHost::new();
        // Open: the readiness wait, the latch clear and the acknowledge.
        assert_eq!(read(&mut d, &mut h, BASE + STATUS) as u32, READY_BITS);
        let control = read(&mut d, &mut h, BASE + CONTROL) as u32;
        write(&mut d, &mut h, BASE + CONTROL, control & 0x7fff_ffff);
        assert_eq!(read(&mut d, &mut h, BASE + CONTROL), 0);
        write(&mut d, &mut h, BASE + ACKNOWLEDGE, 1);
        // Program and start.
        write(&mut d, &mut h, BASE + 0x18, 0x4000_0000);
        write(&mut d, &mut h, BASE + 0x20, 640);
        write(&mut d, &mut h, BASE + ENABLE, 1);
        write(&mut d, &mut h, BASE + CONTROL, 0x8000_0001);
        assert_eq!(read(&mut d, &mut h, BASE + CONTROL) as u32 >> 31, 1);
        advance(&mut d, &mut h, 10);
        assert_eq!(read(&mut d, &mut h, BASE + CONTROL) as u32 >> 31, 0);
        assert_eq!(read(&mut d, &mut h, BASE + FINISHED), 1);
        assert_eq!(h.levels.get(&(0, 139)), Some(&true));
        let saved = d.save();
        write(&mut d, &mut h, BASE + ACKNOWLEDGE, 1);
        assert_eq!(read(&mut d, &mut h, BASE + FINISHED), 0);
        assert!(!h.levels.get(&(0, 139)).copied().unwrap_or(false));
        let mut other = KbEngine::new(BASE, 139, 10).unwrap();
        other.restore(&saved).unwrap();
        assert_eq!(read(&mut other, &mut h, BASE + FINISHED), 1);
    }

    #[test]
    fn a_position_latch_completes_without_raising_the_line() {
        let mut d = KbEngine::new(BASE, 139, 10).unwrap();
        let mut h = TestHost::new();
        write(&mut d, &mut h, BASE + 0x0c, 0x0100_0001);
        write(&mut d, &mut h, BASE + CONTROL, 0x8000_0000);
        write(&mut d, &mut h, BASE + 0x0c, 0);
        write(&mut d, &mut h, BASE + CONTROL, 0);
        assert_eq!(read(&mut d, &mut h, BASE + CONTROL) as u32 >> 31, 1);
        advance(&mut d, &mut h, 10);
        assert_eq!(read(&mut d, &mut h, BASE + CONTROL), 0);
        assert_eq!(read(&mut d, &mut h, BASE + FINISHED), 0);
        assert!(!h.levels.get(&(0, 139)).copied().unwrap_or(false));
    }

    #[test]
    fn undeclared_words_are_refused() {
        let mut d = KbEngine::new(BASE, 139, 10).unwrap();
        let mut h = TestHost::new();
        let mut cx = h.cx();
        d.read(&mut cx, BASE + 0x50, 4);
        assert!(cx.refusal().is_some());
        let mut cx = h.cx();
        d.write(&mut cx, BASE + FINISHED, 4, 1);
        assert!(cx.refusal().is_some());
        assert!(
            d.restore(&serde_json::json!({"words": {"80": 1}, "finished": false, "runs": 0}))
                .is_err()
        );
    }
}
