//! Input-buffer write-select enables, frame causes and statistics DMA.
//! Processor wiring supplies the CSR layout, supported outputs and frame clock.
use super::statistics::{Planes, Statistics};
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub struct Output {
    pub enable_word: usize,
    pub bit: u32,
    pub low: u64,
    pub high: u64,
    pub high_mask: u32,
    pub columns: usize,
    pub rows: usize,
    pub planes: Planes,
    /// Registers holding the x and y words of a focus statistics window
    /// ([`crate::statistics::FocusWindow`]); `None` measures the full-frame grid.
    pub window: Option<(u64, u64)>,
    /// An optical-black sum table instead of `planes` (see [`Black`]).
    pub black: Option<Black>,
}
/// Where a field of an optical-black region is programmed: register offset, shift, mask.
pub type Field = (u64, u32, u32);
/// One optical-black statistics output of a still frame: per area, the sum of the pixels of
/// each of the eight colour positions, as a 64-bit little-endian value, positions without
/// pixels left out (GFX100RF 1.14 readers 0x318a060, 0x318a5b0 and 0x318a860; they divide by
/// the pixel count of 0x3189c30 and log the result as "[OFFSET] COL").
///
/// The colour position of a pixel is `2 * (column % 4) + (line % 2)` (the firmware's own two
/// tables, 00 02 04 06.. for even lines and 01 03 05 07.. for odd ones). The model has no
/// optical-black pixels in its sensor frame, so every pixel counts as the pedestal
/// ([`fujimod_emulator_imaging::xtrans::BLACK`]): the sums are functional, not measured from
/// the frame.
#[derive(Clone, Copy)]
pub struct Black {
    /// First column, width minus one and height minus one of an area.
    pub x: Field,
    pub width: Field,
    pub height: Field,
    /// Areas in the table (1 or 16) and, for areas side by side, the register holding the
    /// columns between two areas; without it every area has the first one's columns.
    pub areas: usize,
    pub gap: Option<u64>,
    /// Line pairs the hardware leaves out of each area. The firmware subtracts 8 for the
    /// outputs of +0x448..+0x470 while its flags at +0x168 / +0x16c of the statistics
    /// description are 1 (0x3189bc4); the register behind those flags is not decoded.
    pub trim_pairs: u32,
}
impl Black {
    fn table(&self, r: &dyn Fn(u64) -> u32) -> Vec<u8> {
        let field = |(register, shift, mask): Field| (r(register) >> shift) & mask;
        let (x, width, height) = (field(self.x), field(self.width) + 1, field(self.height) + 1);
        let pairs = u64::from((height / 2).saturating_sub(self.trim_pairs));
        let step = self.gap.map_or(0, |gap| r(gap) + width);
        let mut bytes = vec![0; self.areas * 0x40];
        for area in 0..self.areas {
            let first = x + step * area as u32;
            let mut columns = [0u64; 4];
            for column in first..first + width {
                columns[(column % 4) as usize] += 1;
            }
            let mut at = area * 0x40;
            for position in 0..8 {
                let count = columns[position / 2] * pairs;
                if count != 0 {
                    let sum = count * u64::from(fujimod_emulator_imaging::xtrans::BLACK);
                    bytes[at..at + 8].copy_from_slice(&sum.to_le_bytes());
                    at += 8;
                }
            }
        }
        bytes
    }
}
#[derive(Clone)]
pub struct Wiring {
    pub base: u64,
    pub irq: u32,
    pub status: u64,
    pub irq_control: u64,
    pub ready: u64,
    pub max_offset: u64,
    pub write_limit: u64,
    pub enables: [u32; 2],
    pub causes: [u32; 2],
    pub outputs: Vec<Output>,
    pub reset_ticks: u64,
    /// None receives frame edges from an explicitly connected upstream model.
    pub period_ticks: Option<u64>,
}
/// Optical-black statistics blocks the buffer writes at every frame (opt-in,
/// [`InputBuffer::with_optical_black`]): for each block whose destination is set, four
/// little-endian u64 sums (one per colour site) of `level` over the block's window.
///
/// X-T4 2.12 measures the sensor's black from three such blocks (statistics ids 0x10..0x12,
/// read by 0x2282968 for 0x22855b8): block i's window is width - 1 and height - 1 in the low
/// halves of 0x1ac + 8i and 0x1b0 + 8i, its destination 0x274 + 8i (bits 1..0 of
/// 0x278 + 8i above it). The still read-out's black level (0x20c8078 through 0x20c5f84)
/// follows the blocks' mean, at about a quarter of the level per sample less one: 512 gives
/// the 127 live view uses. With no blocks written the still black comes out as 0xffff, which
/// clears every colour statistic of the capture (live view falls back to 127).
#[derive(Clone, Copy, Debug)]
pub struct OpticalBlack {
    /// Register of the first block's window width less one (low half).
    pub width: u64,
    /// Register of the first block's window height less one (low half).
    pub height: u64,
    /// Register of the first block's destination (low word).
    pub low: u64,
    /// Register of the first block's destination high bits.
    pub high: u64,
    /// Mask of the high register's destination bits.
    pub high_mask: u32,
    /// Offset from one block's registers to the next's.
    pub stride: u64,
    /// Number of blocks.
    pub blocks: u64,
    /// The level each sample sums.
    pub level: u64,
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    regs: BTreeMap<u64, u32>,
    generation: u64,
    armed: bool,
    frames: u64,
    deadline: Option<u64>,
    reset_deadline: Option<u64>,
}
impl State {
    fn r(&self, o: u64) -> u32 {
        self.regs.get(&o).copied().unwrap_or(0)
    }
}
#[derive(Clone)]
pub struct InputBuffer {
    state: Arc<Mutex<State>>,
    wiring: Wiring,
    statistics: Option<Statistics>,
    /// Bring-up option: aligned words outside the wired register map read back their last
    /// write (kept in `State::regs`, so they are part of the checkpoint).
    retain_window: bool,
    /// The sensor whose frames a free-running clock (`Wiring::period_ticks`) follows.
    frame_clock: Option<crate::sensor::Sensor>,
    /// Optical-black statistics blocks ([`InputBuffer::with_optical_black`]).
    optical_black: Option<Box<OpticalBlack>>,
}
impl InputBuffer {
    /// Let every aligned word of the 4 KiB window beyond the wired register map read back its
    /// last write (0 before any write) instead of stopping as unmodeled.
    pub fn with_retained_window(mut self) -> Self {
        self.retain_window = true;
        self
    }
    /// Let the free-running frame clock follow the sensor's frame length
    /// ([`crate::sensor::Sensor::frame_ticks`]): each frame of statistics ends one sensor
    /// frame after the previous one, in a decoded readout as in the stand-in period.
    pub fn with_frame_clock(mut self, sensor: crate::sensor::Sensor) -> Self {
        self.frame_clock = Some(sensor);
        self
    }
    /// Write optical-black statistics blocks at every frame (see [`OpticalBlack`]).
    pub fn with_optical_black(mut self, blocks: OpticalBlack) -> Self {
        self.optical_black = Some(Box::new(blocks));
        self
    }
    fn retains(&self, o: u64, n: u8) -> bool {
        self.retain_window && n == 4 && o & 3 == 0 && o < 0x1000 && o > self.wiring.write_limit
    }
    pub fn set_statistics(&mut self, statistics: Statistics) {
        self.statistics = Some(statistics);
    }
    /// The statistics source this buffer completes frames into.
    pub fn statistics(&self) -> Option<&Statistics> {
        self.statistics.as_ref()
    }
    pub fn new(wiring: Wiring, statistics: Option<Statistics>) -> Result<Self, String> {
        if wiring.base & 0xfff != 0
            || wiring.period_ticks == Some(0)
            || wiring.enables.iter().any(|m| m & !0xffff != 0)
            || wiring.outputs.iter().any(|o| {
                o.enable_word > 1
                    || o.bit.count_ones() != 1
                    || o.bit & wiring.enables[o.enable_word] == 0
                    || !(1..=16).contains(&o.columns)
                    || !(1..=16).contains(&o.rows)
            })
        {
            return Err("invalid input-buffer wiring".into());
        }
        Ok(Self {
            state: Arc::default(),
            wiring,
            statistics,
            retain_window: false,
            frame_clock: None,
            optical_black: None,
        })
    }
    fn irq(&self, s: &State, cx: &mut Cx<'_>) {
        cx.set_irq(
            self.wiring.irq,
            s.r(self.wiring.status) != 0 && s.r(self.wiring.irq_control) & 0x100 != 0,
        );
    }
    /// A physical upstream frame edge. No firmware task or program state is read.
    pub fn frame(&self, cx: &mut Cx<'_>) -> Result<(), String> {
        let mut s = self.state.lock().unwrap();
        if !s.armed || s.reset_deadline.is_some() {
            return Ok(());
        }
        let mut pending =
            (s.r(4) & self.wiring.causes[0]) | ((s.r(8) & self.wiring.causes[1]) << 16);
        for output in &self.wiring.outputs {
            if s.r(4 + output.enable_word as u64 * 4) & output.bit != 0 {
                let address = u64::from(s.r(output.low))
                    | (u64::from(s.r(output.high) & output.high_mask) << 32);
                if address == 0 {
                    pending &= !(output.bit << (output.enable_word * 16));
                } else if let Some(black) = &output.black {
                    cx.ram_write(address, &black.table(&|register| s.r(register)))?;
                } else {
                    self.statistics
                        .as_ref()
                        .ok_or("input-buffer output has no statistics source")?
                        .complete(
                            cx,
                            address,
                            output.columns,
                            output.rows,
                            output.planes,
                            output.window.and_then(|(x, y)| {
                                crate::statistics::FocusWindow::from_words(s.r(x), s.r(y))
                            }),
                        )?;
                }
            }
        }
        if let Some(ob) = self.optical_black.as_deref() {
            let statistics = self
                .statistics
                .as_ref()
                .ok_or("input-buffer optical black has no statistics source")?;
            for i in 0..ob.blocks {
                let at = |register: u64| s.r(register + ob.stride * i);
                let address = u64::from(at(ob.low)) | (u64::from(at(ob.high) & ob.high_mask) << 32);
                if address == 0 {
                    continue;
                }
                let samples = (u64::from(at(ob.width) & 0xffff) + 1)
                    * (u64::from(at(ob.height) & 0xffff) + 1);
                let sum = (ob.level * samples).to_le_bytes();
                statistics.write_raw(cx, address, &sum.repeat(4))?;
            }
        }
        let pending = s.r(self.wiring.status) | pending;
        s.regs.insert(self.wiring.status, pending);
        s.frames += 1;
        self.irq(&s, cx);
        Ok(())
    }
    fn schedule(&self, s: &mut State, cx: &mut Cx<'_>, anchor: u64) {
        if let Some(period) = self.wiring.period_ticks {
            let period = self
                .frame_clock
                .as_ref()
                .map_or(period, |sensor| sensor.frame_ticks(period));
            let Some(at) = anchor.checked_add(period) else {
                cx.fail("input-buffer deadline overflow");
                return;
            };
            s.deadline = Some(at);
            cx.schedule(at, s.generation);
        }
    }
}
impl Device for InputBuffer {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "imaging-input-buffer"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, n: u8) -> u64 {
        self.advance(cx);
        let o = address.wrapping_sub(self.wiring.base);
        if self.retains(o, n) && o > self.wiring.max_offset {
            return u64::from(self.state.lock().unwrap().r(o));
        }
        if n != 4 || o & 3 != 0 || o > self.wiring.max_offset {
            cx.unmodeled();
            return 0;
        }
        let s = self.state.lock().unwrap();
        u64::from(if o == 0 {
            (s.r(o) & !1) | u32::from(s.reset_deadline.is_none())
        } else if o == self.wiring.ready {
            s.r(o)
                | if s.r(self.wiring.irq_control) & 0x100 == 0 && s.reset_deadline.is_none() {
                    0x10000
                } else {
                    0
                }
        } else {
            s.r(o)
        })
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, n: u8, value: u64) {
        self.advance(cx);
        let o = address.wrapping_sub(self.wiring.base);
        if self.retains(o, n) && o != self.wiring.ready {
            self.state.lock().unwrap().regs.insert(o, value as u32);
            return;
        }
        if n != 4 || o & 3 != 0 || o > self.wiring.max_offset {
            cx.unmodeled();
            return;
        }
        if o > self.wiring.write_limit {
            cx.unmodeled();
            return;
        }
        let value = value as u32;
        let mut s = self.state.lock().unwrap();
        if o == 0 && value & 1 == 0 {
            s.generation = s.generation.wrapping_add(1);
            s.armed = false;
            s.deadline = None;
            s.regs.insert(0, value & !1);
            s.regs.insert(self.wiring.status, 0);
            s.reset_deadline = None;
            if self.wiring.reset_ticks != 0 {
                let Some(at) = cx.now().checked_add(self.wiring.reset_ticks) else {
                    cx.fail("input-buffer reset overflow");
                    return;
                };
                s.reset_deadline = Some(at);
                cx.schedule(at, s.generation);
            }
        } else if o == self.wiring.status {
            let pending = s.r(o) & !value;
            s.regs.insert(o, pending);
        } else if matches!(o, 4 | 8) {
            let word = (o / 4 - 1) as usize;
            if value & (value >> 16) & !self.wiring.enables[word] != 0 {
                cx.unmodeled();
            }
            let mask = (value >> 16) & self.wiring.enables[word];
            let enabled = (s.r(o) & !mask) | (value & mask);
            s.regs.insert(o, enabled);
            let active =
                s.r(4) & self.wiring.enables[0] != 0 || s.r(8) & self.wiring.enables[1] != 0;
            if active && !s.armed {
                s.armed = true;
                s.generation = s.generation.wrapping_add(1);
                let now = cx.now();
                self.schedule(&mut s, cx, now);
            } else if !active && s.armed {
                s.armed = false;
                s.deadline = None;
                s.generation = s.generation.wrapping_add(1);
            }
        } else {
            s.regs.insert(o, value);
        }
        self.irq(&s, cx);
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        {
            let mut s = self.state.lock().unwrap();
            if s.reset_deadline.is_some_and(|at| at <= cx.now()) {
                s.reset_deadline = None;
            }
        }
        loop {
            let at = {
                let mut s = self.state.lock().unwrap();
                let Some(at) = s.deadline.filter(|at| *at <= cx.now()) else {
                    break;
                };
                s.deadline = None;
                at
            };
            if let Err(error) = self.frame(cx) {
                cx.fail(error);
                return;
            }
            let mut s = self.state.lock().unwrap();
            if s.armed {
                self.schedule(&mut s, cx, at);
            }
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, _: u64) {
        // Reset and periodic frame clocks may overlap. Each has an exact saved
        // deadline; stale or early service cannot manufacture either effect.
        self.advance(cx);
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        let s = self.state.lock().unwrap();
        s.deadline.into_iter().chain(s.reset_deadline).min()
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &*self.state.lock().unwrap())
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let state: State = saved.decode(self.name())?;
        if state.deadline.is_some() && (!state.armed || self.wiring.period_ticks.is_none()) {
            return Err("input-buffer clock/deadline disagree".into());
        }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        *self.state.lock().unwrap() = saved.decode(self.name())?;
        Ok(())
    }
    fn save(&self) -> Value {
        serde_json::json!({"state":*self.state.lock().unwrap()})
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State = serde_json::from_value(value["state"].clone())
            .map_err(|e| format!("input-buffer checkpoint: {e}"))?;
        if state.deadline.is_some() && (!state.armed || self.wiring.period_ticks.is_none()) {
            return Err("input-buffer clock/deadline disagree".into());
        }
        *self.state.lock().unwrap() = state;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;
    /// Each optical-black block with a destination gets four sums of the level over its
    /// window at every frame; a block without one is skipped.
    #[test]
    fn frames_write_optical_black_blocks() {
        let statistics = Statistics::new(0x100000, 0x7000).unwrap();
        let mut input = InputBuffer::new(
            Wiring {
                base: 0x200000,
                irq: 106,
                status: 12,
                irq_control: 0x2e4,
                ready: 0x2e8,
                max_offset: 0x2e8,
                write_limit: 0x2e4,
                enables: [0x100, 0],
                causes: [0x100, 0],
                outputs: vec![],
                reset_ticks: 8,
                period_ticks: None,
            },
            Some(statistics.clone()),
        )
        .unwrap()
        .with_optical_black(OpticalBlack {
            width: 0x1ac,
            height: 0x1b0,
            low: 0x274,
            high: 0x278,
            high_mask: 3,
            stride: 8,
            blocks: 3,
            level: 512,
        });
        let mut host = RecordingHost {
            now: 10,
            ..Default::default()
        };
        input.write(&mut Cx::new(&mut host, 0, 0, 0), 0x200000, 4, 0);
        host.now = 18;
        input.event(&mut Cx::new(&mut host, 0, 0, 0), 1);
        for (offset, value) in [
            (4, 0x1000100),
            (0x1ac, 3),
            (0x1b0, 1),
            (0x274, 0x101000),
            (0x1bc, 0x10007),
            (0x1c0, 0),
            (0x284, 0x102000),
        ] {
            input.write(
                &mut Cx::new(&mut host, 0, 0, 0),
                0x200000 + offset,
                4,
                value,
            );
        }
        input.frame(&mut Cx::new(&mut host, 0, 0, 0)).unwrap();
        let read = |host: &mut RecordingHost, address| {
            statistics
                .clone()
                .read(&mut Cx::new(host, 0, 0, 0), address, 4)
        };
        for site in 0..4 {
            assert_eq!(read(&mut host, 0x101000 + 8 * site), 512 * 8);
            assert_eq!(read(&mut host, 0x101004 + 8 * site), 0);
            assert_eq!(read(&mut host, 0x102000 + 8 * site), 512 * 8);
        }
        assert_eq!(read(&mut host, 0x101020), 0);
    }
    #[test]
    fn upstream_edges_dma_and_w1c_are_independent_of_program_and_early_service() {
        fn experiment(cpu: usize, pc: u64) -> Value {
            let mut statistics = Statistics::new(0x100000, 0x7000).unwrap();
            statistics.set_scene(&serde_json::json!({"luma":10,"black_level":0,"signal_shift":0,"samples_per_cell":4})).unwrap();
            let mut input = InputBuffer::new(
                Wiring {
                    base: 0x200000,
                    irq: 106,
                    status: 12,
                    irq_control: 0x2e4,
                    ready: 0x2e8,
                    max_offset: 0x2e8,
                    write_limit: 0x2e4,
                    enables: [0x100, 0],
                    causes: [0x100, 0],
                    outputs: vec![Output {
                        enable_word: 0,
                        bit: 0x100,
                        low: 0x254,
                        high: 0x258,
                        high_mask: 3,
                        columns: 16,
                        rows: 16,
                        planes: Planes::Rgb,
                        window: None,
                        black: None,
                    }],
                    reset_ticks: 8,
                    period_ticks: None,
                },
                Some(statistics.clone()),
            )
            .unwrap();
            let mut host = RecordingHost {
                now: 10,
                ..Default::default()
            };
            input.write(&mut Cx::new(&mut host, cpu, pc, 0), 0x200000, 4, 0);
            assert_eq!(input.next_deadline(10), Some(18));
            let saved = input.save();
            host.now = 17;
            input.event(&mut Cx::new(&mut host, cpu, pc, 0), 1);
            assert_eq!(input.save(), saved);
            host.now = 18;
            input.event(&mut Cx::new(&mut host, cpu, pc, 0), 1);
            assert_eq!(input.next_deadline(18), None);
            assert_eq!(
                input.read(&mut Cx::new(&mut host, cpu, pc, 0), 0x200000, 4),
                1
            );
            for (offset, value) in [(4, 0x1000100), (0x2e4, 0x120)] {
                input.write(
                    &mut Cx::new(&mut host, cpu, pc, 0),
                    0x200000 + offset,
                    4,
                    value,
                );
            }
            assert_eq!(input.next_deadline(18), None); // No invented periodic poll.
            input.frame(&mut Cx::new(&mut host, cpu, pc, 0)).unwrap();
            assert_eq!(
                input.read(&mut Cx::new(&mut host, cpu, pc, 0), 0x20000c, 4),
                0
            );
            input.write(&mut Cx::new(&mut host, cpu, pc, 0), 0x200254, 4, 0x101060);
            host.now = 100;
            input.frame(&mut Cx::new(&mut host, cpu, pc, 0)).unwrap();
            assert_eq!(
                input.read(&mut Cx::new(&mut host, cpu, pc, 0), 0x20000c, 4),
                0x100
            );
            for address in [0x101060, 0x101460, 0x101860] {
                assert_eq!(
                    statistics.read(&mut Cx::new(&mut host, cpu, pc, 0), address, 4),
                    40
                );
            }
            assert_eq!(host.irqs.last(), Some(&(106, true)));
            input.write(&mut Cx::new(&mut host, cpu, pc, 0), 0x20000c, 4, 0x100);
            assert_eq!(host.irqs.last(), Some(&(106, false)));
            {
                let mut cx = Cx::new(&mut host, cpu, pc, 0);
                input.write(&mut cx, 0x200004, 4, 0x3ff03ff);
                assert!(cx.is_unmodeled()); // Remaining active channels have no completion.
            }
            let saved = input.save();
            let pixels = statistics.save();
            assert_eq!(input.save(), saved);
            assert_eq!(statistics.save(), pixels);
            assert!(host.ram.is_empty());
            serde_json::json!([saved, pixels])
        }
        assert_eq!(experiment(0, 0x1000), experiment(3, 0xabcdef));
    }
}
