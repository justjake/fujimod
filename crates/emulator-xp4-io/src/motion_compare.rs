//! Register-driven comparison of two packed luminance/chroma image regions.
//!
//! Mode 2, one region, compares the two luma samples in each YYCbCr
//! pixel pair. Other modes and memory types require separate models.
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const WINDOW: u64 = 0x1000;
const RESET: u64 = 0;
const START: u64 = 4;
const STATUS: u64 = 0xa8;
const IDLE: u32 = 0x10100;
const CHANNEL_ENABLE: u32 = 1 << 28;
const RESULT: u64 = 0x130;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    words: BTreeMap<u64, u32>,
    due: Option<u64>,
    result: Option<u32>,
    interrupt: bool,
}

pub struct MotionCompare {
    base: u64,
    memory_types: u64,
    irq: u32,
    run_ticks: u64,
    state: State,
}

#[derive(Clone, Copy)]
struct Region {
    start: u64,
    stride: u64,
}

impl MotionCompare {
    pub fn new(base: u64, memory_types: u64, irq: u32, run_ticks: u64) -> Result<Self, String> {
        if base & (WINDOW - 1) != 0
            || base > u32::MAX as u64
            || memory_types & 3 != 0
            || memory_types > u32::MAX as u64 - 7
            || (base..base + WINDOW).contains(&memory_types)
            || !(32..512).contains(&irq)
            || run_ticks == 0
        {
            return Err("Invalid motion comparison wiring".into());
        }
        Ok(Self {
            base,
            memory_types,
            irq,
            run_ticks,
            state: State::default(),
        })
    }

    pub fn windows(&self) -> [(u64, u64); 2] {
        [
            (self.base, self.base + WINDOW),
            (self.memory_types, self.memory_types + 8),
        ]
    }

    fn register_mask(offset: u64) -> Option<u32> {
        match offset {
            0x08 => Some(3),
            0x10 | 0x14 | 0x18 | 0x1c => Some(0xfffffff8),
            0x20 | 0x28 => Some(0xfffe),
            0x24 | 0x2c | 0x34 | 0x40 | 0x70 => Some(0x3fff3fff),
            0x38 => Some(15),
            0xa0 => Some(CHANNEL_ENABLE | 0x00ff0007),
            0xa4 => Some(CHANNEL_ENABLE | 0x00ff0307),
            _ => None,
        }
    }

    fn word(&self, offset: u64) -> u32 {
        self.state.words.get(&offset).copied().unwrap_or(0)
    }

    fn region(&self, offset: u64, width: u32, height: u32) -> Result<Region, String> {
        let address = self.word(0x10 + offset / 2);
        let stride = self.word(0x20 + offset);
        let (y, x) = split(self.word(0x40 + offset * 6));
        let (source_height, source_width) = split(self.word(0x24 + offset));
        if address == 0
            || x % 2 != 0
            || width + x > source_width
            || height + y > source_height
            || stride < source_width
        {
            return Err("Invalid motion comparison source region".into());
        }
        Ok(Region {
            start: u64::from(address) + u64::from((y * stride + x) * 2),
            stride: u64::from(stride) * 2,
        })
    }

    fn job(&self) -> Result<([Region; 2], u32, u32), String> {
        if self.word(0x08) != 2
            || self.word(0x38) != 1
            || self.word(0xa0) != CHANNEL_ENABLE | 4
            || self.word(0xa4) != CHANNEL_ENABLE | 0x204
            || self.word(0x18) != 0
            || self.word(0x1c) != 0
        {
            return Err("Unsupported motion comparison mode or channel configuration".into());
        }
        let (height, width) = split(self.word(0x34));
        if height == 0 || width == 0 || width % 2 != 0 || width * height > 0x1000000 {
            return Err("Invalid motion comparison size".into());
        }
        Ok((
            [
                self.region(0, width, height)?,
                self.region(8, width, height)?,
            ],
            width,
            height,
        ))
    }

    fn compare(&self, cx: &Cx<'_>) -> Result<u32, String> {
        let ([left, right], width, height) = self.job()?;
        let mut lhs = vec![0; width as usize * 2];
        let mut rhs = lhs.clone();
        let mut sum = 0;
        for row in 0..u64::from(height) {
            cx.ram_read(left.start + left.stride * row, &mut lhs)?;
            cx.ram_read(right.start + right.stride * row, &mut rhs)?;
            for (a, b) in lhs.chunks_exact(4).zip(rhs.chunks_exact(4)) {
                sum += u32::from(a[0].abs_diff(b[0])) + u32::from(a[1].abs_diff(b[1]));
            }
        }
        Ok(sum)
    }

    fn check(&self, state: &State) -> Result<(), String> {
        if state
            .words
            .iter()
            .any(|(&o, &v)| Self::register_mask(o).is_none_or(|m| v & !m != 0))
            || state.due.is_some() && (state.result.is_some() || state.interrupt)
            || state.interrupt && state.result.is_none()
        {
            return Err("Invalid motion comparison checkpoint".into());
        }
        Ok(())
    }
}

fn split(word: u32) -> (u32, u32) {
    (word >> 16, word & 0xffff)
}

impl Device for MotionCompare {
    fn name(&self) -> &'static str {
        "motion-compare"
    }

    fn future_deadline_is_stable(&self) -> bool {
        true
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.advance(cx);
        if size != 4 {
            cx.unmodeled();
            return 0;
        }
        if address == self.memory_types || address == self.memory_types + 4 {
            return 0;
        }
        let offset = address.wrapping_sub(self.base);
        u64::from(match offset {
            RESET => u32::from(self.state.due.is_none()),
            STATUS => {
                (if self.state.due.is_none() { IDLE } else { 0 }) | u32::from(self.state.interrupt)
            }
            RESULT => self.state.result.unwrap_or(0),
            o if (RESULT + 4..RESULT + 40).contains(&o) && o % 4 == 0 => 0,
            o if Self::register_mask(o).is_some() => self.word(o),
            _ => {
                cx.unmodeled();
                return 0;
            }
        })
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.advance(cx);
        let Ok(value) = u32::try_from(value) else {
            return cx.unmodeled();
        };
        if size != 4 {
            return cx.unmodeled();
        }
        if address == self.memory_types || address == self.memory_types + 4 {
            if value != 0 {
                cx.fail("Unsupported motion comparison memory type");
            }
            return;
        }
        let offset = address.wrapping_sub(self.base);
        match offset {
            RESET if value == 0 => {
                self.state = State::default();
                cx.set_irq(self.irq, false);
            }
            STATUS if value == 1 => {
                self.state.interrupt = false;
                cx.set_irq(self.irq, false);
            }
            START if value == 1 && self.state.due.is_none() && !self.state.interrupt => {
                if let Err(reason) = self.job() {
                    return cx.fail(reason);
                }
                let Some(due) = cx.now().checked_add(self.run_ticks) else {
                    return cx.fail("Motion comparison deadline overflow");
                };
                self.state.due = Some(due);
                self.state.result = None;
            }
            o if self.state.due.is_none()
                && Self::register_mask(o).is_some_and(|m| value & !m == 0) =>
            {
                self.state.words.insert(o, value);
            }
            _ => cx.unmodeled(),
        }
    }

    fn advance(&mut self, cx: &mut Cx<'_>) {
        if !self.state.due.is_some_and(|due| due <= cx.now()) {
            return;
        }
        self.state.due = None;
        match self.compare(cx) {
            Ok(result) => {
                self.state.result = Some(result);
                self.state.interrupt = true;
                cx.set_irq(self.irq, true);
            }
            Err(error) => cx.fail(error),
        }
    }

    fn next_deadline(&self, _now: u64) -> Option<u64> {
        self.state.due
    }

    fn save(&self) -> Value {
        serde_json::to_value(&self.state).unwrap_or(Value::Null)
    }

    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.check(&state)?;
        self.state = state;
        Ok(())
    }

    fujimod_emulator_devices::checkpoint_state!(state: State, Self::check);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{TestHost, advance_from_checkpoint, read, write};

    const BASE: u64 = 0x10000000;

    #[test]
    fn compares_addressed_luma_after_the_deadline() {
        let mut engine = MotionCompare::new(BASE, BASE + WINDOW, 124, 10).unwrap();
        let mut host = TestHost::new();
        for y in [1, 2] {
            let a = 0x100 + y * 16 + 4;
            let b = 0x200 + y * 16 + 8;
            host.ram[a..a + 8].copy_from_slice(&[8, 2, 10, 90, 15, 7, 20, 80]);
            host.ram[b..b + 8].copy_from_slice(&[5, 5, 80, 20, 6, 10, 60, 40]);
        }
        for (offset, value) in [
            (0x08, 2),
            (0x38, 1),
            (0x10, 0x100),
            (0x14, 0x200),
            (0x20, 8),
            (0x28, 8),
            (0x24, (4 << 16) | 8),
            (0x2c, (4 << 16) | 8),
            (0x40, (1 << 16) | 2),
            (0x70, (1 << 16) | 4),
            (0x34, (2 << 16) | 4),
            (0xa0, CHANNEL_ENABLE | 4),
            (0xa4, CHANNEL_ENABLE | 0x204),
            (START, 1),
        ] {
            write(&mut engine, &mut host, BASE + offset, value);
        }
        host.now = 9;
        assert_eq!(read(&mut engine, &mut host, BASE + STATUS), 0);
        assert!(host.irqs.is_empty());
        advance_from_checkpoint(&mut engine, &mut host, 10);
        assert_eq!(read(&mut engine, &mut host, BASE + RESULT), 36);
        assert_eq!(
            read(&mut engine, &mut host, BASE + STATUS),
            u64::from(IDLE | 1)
        );
        assert_eq!(host.irqs.len(), 1);
        write(&mut engine, &mut host, BASE + STATUS, 1);
        assert_eq!(read(&mut engine, &mut host, BASE + STATUS), u64::from(IDLE));
        write(&mut engine, &mut host, BASE + RESET, 0);
        assert_eq!(read(&mut engine, &mut host, BASE + RESULT), 0);
    }

    #[test]
    fn starting_an_unknown_mode_reports_a_refusal() {
        let mut engine = MotionCompare::new(BASE, BASE + WINDOW, 124, 10).unwrap();
        let mut host = TestHost::new();
        let mut cx = host.cx();
        engine.write(&mut cx, BASE + START, 4, 1);
        assert!(cx.refusal().is_some());
        assert_eq!(engine.next_deadline(0), None);
    }
}
