//! XP4 MOVDC output DMA. The packed422 source and clock are explicit scenario
//! inputs, not an ISP implementation or measured silicon timing.
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_imaging::frame;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Default, Serialize, Deserialize)]
struct State {
    regs: Vec<u32>,
    reset_deadline: Option<u64>,
    frame_deadline: Option<u64>,
    pending: bool,
    frames: u64,
}
/// The frames a MOVDC output follows: given a tick, the end of the first source frame that ends
/// after it, or `None` while the source has no frame clock (then the output keeps its stand-in
/// period).
pub type FrameSource = std::sync::Arc<dyn Fn(u64) -> Option<u64> + Send + Sync>;
pub struct Movdc {
    base: u64,
    irq: u32,
    reset_ticks: u64,
    period_ticks: u64,
    luma: u8,
    /// See [`Movdc::accept_packed10`]; construction input, not state.
    packed10: bool,
    /// See [`Movdc::with_frame_source`]; construction input, not state.
    frame_source: Option<FrameSource>,
    state: State,
}
impl Movdc {
    pub fn new(
        base: u64,
        irq: u32,
        reset_ticks: u64,
        period_ticks: u64,
        luma: u8,
    ) -> Result<Self, String> {
        if ![0xfff72000, 0xfff73000].contains(&base)
            || !(32..512).contains(&irq)
            || reset_ticks == 0
            || period_ticks <= reset_ticks
            || !(16..=235).contains(&luma)
        {
            return Err("Invalid XP4 MOVDC wiring or source clock/luma".into());
        }
        Ok(Self {
            base,
            irq,
            reset_ticks,
            period_ticks,
            luma,
            packed10: false,
            frame_source: None,
            state: State {
                regs: vec![0; 0x10c / 4],
                ..State::default()
            },
        })
    }
    fn r(&self, offset: usize) -> u32 {
        self.state.regs[offset / 4]
    }
    fn active(&self) -> bool {
        self.state.reset_deadline.is_none() && self.r(4) == 1 && self.r(0xd4) & 0x10000000 != 0
    }
    fn irq(&self, cx: &mut Cx<'_>) {
        cx.set_irq(
            self.irq,
            self.state.pending && self.r(0xd4) & 0x10000000 != 0,
        );
    }
    /// The tick the frame after `after` completes: one tick after the end of the source frame
    /// it processes while the source has a frame clock ([`Movdc::with_frame_source`]), else one
    /// stand-in period later.
    fn next_frame(&self, after: u64) -> Option<u64> {
        match self.frame_source.as_ref().and_then(|source| source(after)) {
            Some(end) => end.checked_add(1),
            None => after.checked_add(self.period_ticks),
        }
    }
    /// The tick the first frame of an output started at `now` completes. The source frame being
    /// read out at `now` began before the output ran, so the output's first frame is the source
    /// frame after it: it completes one tick after the second source frame end after `now`.
    /// X-S10 3.11 camera, movie standby at 59.94P: the 3A task, which starts MOVDC1 within a
    /// sensor frame, counts two sensor end-of-frame interrupts (GIC 100, 0x031c156c = 2) before
    /// the first MOVDC1 completion reaches its frame callback (0x031c1570 = 1).
    fn first_frame(&self, now: u64) -> Option<u64> {
        match self.frame_source.as_ref().and_then(|source| source(now)) {
            Some(end) => self.next_frame(end),
            None => now.checked_add(self.period_ticks),
        }
    }
    fn arm(&mut self, cx: &mut Cx<'_>) {
        if !self.active() {
            self.state.frame_deadline = None;
        } else if self.state.frame_deadline.is_none() {
            self.state.frame_deadline = self.first_frame(cx.now());
            if self.state.frame_deadline.is_none() {
                cx.fail("XP4 MOVDC deadline overflow");
            }
        }
        self.irq(cx);
    }
    fn produce(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        // 011117ac selects +d4[18:16] by divisibility of the output width
        // by (8 << exponent) for this format. 01f31664/01f31aa8 select
        // +d8[17:16] with table 0140a944 = [3,3,3,2,1,0]. These are
        // horizontal transfer controls, not alternate pixel formats.
        // +d8[3:0] is 2 in live view and 3 in X-T3 5.11's magnified view,
        // whose source window (+0c) shrinks to 544x368 for the same 640x426
        // output. As on XP5 (51d955d01), the nibble follows the source scale
        // and does not change the output pixel layout, so 2 and 3 write the
        // same rows. X-T4 2.12 writes 4 on its second output while the
        // shutter button is half pressed in AF-S, with the source window (+0c)
        // moved to 0x10b0c39 for the same 928x600 output; it is accepted on
        // the same reading. Other nibbles are still refused.
        // +08[1:0] is the output format written by 01055d74 (0x100 | format).
        // 011117ac's divisor base is 01111770's per-format factor
        // [8, 6, 16, 4] beside 01111818's row units [0x100, 0xc0, 0x200,
        // 0x80]. Format 1 (X-T3 5.11 FHD movie recording, 1920x1080) is the
        // pixel format 0x80402 (code 1 in 01e74404): 10-bit 4:2:2 lines of
        // 8n/3 bytes for n pixels (011563bc), six pixels to 16 bytes; it is
        // accepted only with `accept_packed10`.
        // Format 3 (0x103, X-T4 2.12 4K movie live view 1920x1080, exp 5,
        // stride 0x2400) is 10-bit 4:2:0 Y0L2 in line pairs: `width * 4`
        // bytes per 2-line pitch row, single plane, divisor factor 4.
        let exponent = (self.r(0xd4) >> 16) & 7;
        let selector = [3, 3, 3, 2, 1, 0].get(exponent as usize);
        let width = (self.r(0x18) & 0x7ff) + 1;
        let d8 = self.r(0xd8);
        let packed10 = self.packed10 && self.r(8) == 0x101;
        let y0l2 = self.r(8) == 0x103;
        let factor = match self.r(8) {
            0x101 if packed10 => 6,
            0x103 => 4,
            _ => 8,
        };
        if !(self.r(8) == 0x100 || packed10 || y0l2)
            || selector.is_none_or(|selector| d8 & !0xf != 0x10000000 | selector << 16)
            || !matches!(d8 & 0xf, 2..=4)
            || self.r(0xd4) & !0x10070000 != 0
            || !width.is_multiple_of(factor << exponent)
            || self.r(0x18) & !0x07ff07ff != 0
            || self.r(0xc0) > 3
            || self.r(0xc8) != 0
            || self.r(0xcc) != 0
        {
            return Err("Unsupported XP4 MOVDC output mode/size/address".into());
        }
        let size = self.r(0x18);
        let address = (u64::from(self.r(0xc0)) << 32) | u64::from(self.r(0xc4));
        if address == 0 || address & 7 != 0 {
            return Err("XP4 MOVDC needs a nonzero aligned DMA destination".into());
        }
        if packed10 {
            return self.packed10_rows(cx, address, width, (size >> 16) + 1);
        }
        if y0l2 {
            return self.y0l2_rows(cx, address, width, (size >> 16) + 1);
        }
        if !frame::paint_scene(
            cx,
            address,
            width,
            (size >> 16) + 1,
            self.r(0xd0),
            frame::YuvLayout::Packed422,
            self.state.frames,
        )? {
            frame::paint(
                cx,
                address,
                width,
                (size >> 16) + 1,
                self.r(0xd0),
                self.luma,
            )?;
        }
        self.state.frames += 1;
        self.state.pending = true;
        self.irq(cx);
        Ok(())
    }
    /// Format 1 output: the declared luma (widened to 10 bits) with neutral
    /// chroma (512), as 10-bit 4:2:2 lines of `width / 6 x 16` bytes at the
    /// programmed stride. Each six pixels are four little-endian words of
    /// three samples at bits 0, 10 and 20, in the declared order Cb0 Y0 Cr0,
    /// Y1 Cb2 Y2, Cr2 Y3 Cb4, Y4 Cr4 Y5. The width is a multiple of six.
    fn packed10_rows(
        &mut self,
        cx: &mut Cx<'_>,
        address: u64,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let (y, c) = (u32::from(self.luma) << 2, 512);
        let word = |a: u32, b: u32, d: u32| (a | b << 10 | d << 20).to_le_bytes();
        let group = [word(c, y, c), word(y, c, y), word(c, y, c), word(y, c, y)].concat();
        self.write_yuv_rows(cx, address, width, height, height, width / 6 * 16, || {
            group.repeat(width as usize / 6)
        })
    }
    /// Format 3 output (`0x103`): the declared luma (widened to 10 bits) with
    /// neutral chroma (512), as 10-bit 4:2:0 Y0L2 in line pairs (`width * 4`
    /// bytes per 2-line pitch row, `ceil(height / 2)` pitch rows).
    fn y0l2_rows(
        &mut self,
        cx: &mut Cx<'_>,
        address: u64,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let y = u16::from(self.luma) << 2;
        let block = frame::y0l2_block([y; 4], 512, 512).to_le_bytes();
        self.write_yuv_rows(
            cx,
            address,
            width,
            height,
            height.div_ceil(2),
            width * 4,
            || block.repeat(width as usize / 2),
        )
    }
    fn write_yuv_rows(
        &mut self,
        cx: &mut Cx<'_>,
        address: u64,
        width: u32,
        height: u32,
        rows: u32,
        line: u32,
        row: impl FnOnce() -> Vec<u8>,
    ) -> Result<(), String> {
        let stride = self.r(0xd0);
        if width > 4096
            || height > 4096
            || stride < line
            || stride & 3 != 0
            || u64::from(stride) * u64::from(rows) > 32 * 1024 * 1024
        {
            return Err("YUV picture geometry exceeds modeled bounds".into());
        }
        address
            .checked_add(u64::from(stride) * u64::from(rows))
            .ok_or("YUV DMA address overflow")?;
        let row = row();
        for r in 0..u64::from(rows) {
            cx.ram_write(address + r * u64::from(stride), &row)?;
        }
        self.state.frames += 1;
        self.state.pending = true;
        self.irq(cx);
        Ok(())
    }
    /// Complete each frame just after a frame of `source` ends instead of on the stand-in
    /// clock, while the source has a frame clock. The output processes the source's frames,
    /// so none completes before the source frame it holds has been read out, and an output
    /// started within a source frame takes the next one ([`Movdc::first_frame`]). X-T4 2.12 4K
    /// recording relies on that order: after the record start (frame state 0xd) the first
    /// MOVDC1 completion arms a callback whose message moves the state on (0xe), and the
    /// sensor's first end-of-frame interrupt in that state must come before it, or the sound
    /// recorder's start message (0x1288) is never sent and the next one (0x1289) halts the
    /// camera. How long processing takes is not modelled (one tick).
    pub fn with_frame_source(mut self, source: FrameSource) -> Self {
        self.frame_source = Some(source);
        self
    }
    /// Also accept output format 1 (`+08 = 0x101`), which X-T3 5.11 programs
    /// for FHD movie recording, as 10-bit 4:2:2 lines with the firmware's
    /// width divisor 6.
    pub fn accept_packed10(mut self) -> Self {
        self.packed10 = true;
        self
    }
    fn known(offset: u64) -> bool {
        // This is the DMA front end with an explicit processed-frame input.
        // ISP coefficients, crop/filter controls, watermark fields and +e0
        // counters stay unmodeled and in the discovery ledger.
        matches!(
            offset,
            0 | 4 | 8 | 0x18 | 0xc0 | 0xc4 | 0xc8 | 0xcc | 0xd0 | 0xd4 | 0xd8 | 0xdc
        )
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedMovdc {
    base: u64,
    irq: u32,
    reset_ticks: u64,
    period_ticks: u64,
    luma: u8,
    #[serde(default)]
    packed10: bool,
    state: State,
}

impl Movdc {
    fn validate_savedmovdc(&self, saved: &SavedMovdc) -> Result<(), String> {
        let s = &saved.state;
        if (
            saved.base,
            saved.irq,
            saved.reset_ticks,
            saved.period_ticks,
            saved.luma,
            saved.packed10,
        ) != (
            self.base,
            self.irq,
            self.reset_ticks,
            self.period_ticks,
            self.luma,
            self.packed10,
        ) || s.regs.len() != 0x10c / 4
            || s.regs[1] > 1
            || s.frame_deadline.is_some()
                != (s.regs[1] == 1
                    && s.regs[0xd4 / 4] & 0x10000000 != 0
                    && s.reset_deadline.is_none())
        {
            return Err("Invalid XP4 MOVDC checkpoint".into());
        }
        Ok(())
    }
}

impl Device for Movdc {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        if self.base == 0xfff72000 {
            "xp4-movdc0"
        } else {
            "xp4-movdc1"
        }
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.advance(cx);
        let offset = address.wrapping_sub(self.base);
        if size != 4 || offset & 3 != 0 || offset >= 0x10c {
            cx.unmodeled();
            return 0;
        }
        if !Self::known(offset) {
            // ISP, crop and counter words (+e0's two 5-bit counters are unresolved) keep their
            // last write and drive nothing.
            return u64::from(self.r(offset as usize));
        }
        match offset {
            0 => u64::from(self.state.reset_deadline.is_none()),
            0xdc => u64::from(self.state.pending) | if self.active() { 0 } else { 0x100 },
            _ => u64::from(self.r(offset as usize)),
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.advance(cx);
        let offset = address.wrapping_sub(self.base);
        if size != 4 || offset & 3 != 0 || offset >= 0x10c {
            cx.unmodeled();
            return;
        }
        let value = value as u32;
        if !Self::known(offset) {
            self.state.regs[offset as usize / 4] = value;
            return;
        }
        match offset {
            0 => {
                if value != 0 {
                    cx.unmodeled();
                    return;
                }
                self.state.regs[1] = 0;
                self.state.frame_deadline = None;
                self.state.pending = false;
                self.state.reset_deadline = cx.now().checked_add(self.reset_ticks);
                if self.state.reset_deadline.is_none() {
                    cx.fail("XP4 MOVDC reset deadline overflow");
                }
            }
            0xdc => {
                if value & 1 != 0 {
                    self.state.pending = false;
                }
            }
            _ => {
                if offset == 4 && value > 1 {
                    cx.unmodeled();
                    return;
                }
                if offset == 4 && value == 1 && self.state.reset_deadline.is_some() {
                    cx.fail("XP4 MOVDC started during reset");
                    return;
                }
                self.state.regs[offset as usize / 4] = value;
            }
        }
        self.arm(cx);
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if self.state.reset_deadline.is_some_and(|at| at <= cx.now()) {
            self.state.reset_deadline = None;
        }
        while let Some(at) = self.state.frame_deadline.filter(|at| *at <= cx.now()) {
            self.state.frame_deadline = None;
            if let Err(error) = self.produce(cx) {
                cx.fail(error);
                return;
            }
            if self.active() {
                self.state.frame_deadline = self.next_frame(at);
                if self.state.frame_deadline.is_none() {
                    cx.fail("XP4 MOVDC deadline overflow");
                    return;
                }
            }
        }
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        [self.state.reset_deadline, self.state.frame_deadline]
            .into_iter()
            .flatten()
            .min()
    }
    fn save(&self) -> Value {
        serde_json::to_value(&self.state).unwrap()
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(
            self.name(),
            &SavedMovdc {
                base: self.base,
                irq: self.irq,
                reset_ticks: self.reset_ticks,
                period_ticks: self.period_ticks,
                luma: self.luma,
                packed10: self.packed10,
                state: self.state.clone(),
            },
        )
    }
    fn validate_checkpoint(
        &self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_savedmovdc(&data.decode(self.name())?)
    }
    fn restore_checkpoint(
        &mut self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let saved: SavedMovdc = data.decode(self.name())?;
        self.validate_savedmovdc(&saved)?;
        self.state = saved.state;
        Ok(())
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let s: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.validate_savedmovdc(&SavedMovdc {
            base: self.base,
            irq: self.irq,
            reset_ticks: self.reset_ticks,
            period_ticks: self.period_ticks,
            luma: self.luma,
            packed10: self.packed10,
            state: s.clone(),
        })?;
        self.state = s;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Host, Record};
    struct Clock {
        now: u64,
        ram: Vec<u8>,
        irqs: Vec<(u64, u32, bool)>,
    }
    impl Host for Clock {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            unreachable!()
        }
        fn set_irq(&mut self, irq: u32, level: bool) {
            self.irqs.push((self.now, irq, level));
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            unreachable!()
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            unreachable!()
        }
        fn ram_write(&mut self, address: u64, bytes: &[u8]) -> Result<(), String> {
            self.ram
                .get_mut(address as usize..address as usize + bytes.len())
                .ok_or("test DMA bounds")?
                .copy_from_slice(bytes);
            Ok(())
        }
        fn record(&mut self, _: Record) {}
    }
    fn put(d: &mut Movdc, h: &mut Clock, pc: u64, offset: u64, value: u64) {
        let base = d.base;
        let mut cx = Cx::new(h, 3, pc, 0);
        d.write(&mut cx, base + offset, 4, value);
        assert_eq!(cx.refusal(), None);
    }
    fn setup(pc: u64, mode: u64) -> (Movdc, Clock) {
        let mut d = Movdc::new(0xfff73000, 108, 3, 20, 81).unwrap();
        let mut h = Clock {
            now: 10,
            ram: vec![0xaa; 256],
            irqs: vec![],
        };
        put(&mut d, &mut h, pc, 0, 0);
        assert_eq!(d.next_deadline(10), Some(13));
        h.now = 12;
        let before = d.save();
        d.advance(&mut Cx::new(&mut h, 1, pc, 0));
        assert_eq!(d.save(), before);
        h.now = 13;
        d.advance(&mut Cx::new(&mut h, 0, pc, 0));
        for (offset, value) in [
            (8, 0x100),
            (0x18, 0x1001f),
            (0xc4, 64),
            (0xd0, 80),
            (0xd8, mode),
            (0xd4, 0x10020000),
            (4, 1),
        ] {
            put(&mut d, &mut h, pc, offset, value);
        }
        (d, h)
    }
    fn experiment(pc: u64, early: bool) -> (Value, Vec<u8>, Vec<(u64, u32, bool)>) {
        let (mut d, mut h) = setup(pc, 0x10030002);
        assert_eq!(d.next_deadline(13), Some(33));
        if early {
            for at in 14..33 {
                h.now = at;
                let before = d.save();
                d.advance(&mut Cx::new(&mut h, 2, pc, 0));
                assert_eq!(d.save(), before);
            }
        }
        assert!(h.ram.iter().all(|v| *v == 0xaa));
        h.now = 33;
        d.advance(&mut Cx::new(&mut h, 0, pc, 0));
        assert_eq!(&h.ram[64..128], [81, 81, 128, 128].repeat(16));
        assert_eq!(&h.ram[144..208], &h.ram[64..128]);
        assert_eq!(&h.ram[128..144], &[0xaa; 16]);
        assert!(h.irqs.contains(&(33, 108, true)));
        assert_eq!(d.read(&mut Cx::new(&mut h, 0, pc, 0), 0xfff730dc, 4), 1);
        assert!(d.state.pending); // Status reads do not acknowledge.
        put(&mut d, &mut h, pc, 0xdc, 1);
        assert!(!d.state.pending);
        assert_eq!(d.next_deadline(33), Some(53));
        let before = d.save();
        for _ in 0..100 {
            assert_eq!(d.save(), before);
        }
        let mut restored = Movdc::new(0xfff73000, 108, 3, 20, 81).unwrap();
        restored.restore(&before).unwrap();
        assert_eq!(restored.save(), before);
        put(&mut d, &mut h, pc, 0xd4, 0x20000);
        assert_eq!(d.next_deadline(33), None);
        h.now = 100;
        d.advance(&mut Cx::new(&mut h, 1, pc, 0));
        assert_eq!(d.state.frames, 1);
        assert_eq!(d.read(&mut Cx::new(&mut h, 0, pc, 0), 0xfff730dc, 4), 0x100);
        (d.save(), h.ram, h.irqs)
    }
    #[test]
    fn dma_deadline_irq_ack_stop_and_observations_are_program_independent() {
        assert_eq!(experiment(0x1000, false), experiment(0x987654, true));
    }
    #[test]
    fn horizontal_transfer_exponent_and_selector_preserve_packed_rows() {
        for exponent in 0..6 {
            let (mut d, mut h) = setup(0, 0x10030002);
            let width = 8 << exponent;
            let stride = width * 2 + 16;
            h.ram = vec![0xaa; 64 + stride as usize * 2];
            put(&mut d, &mut h, 0, 0x18, 0x10000 | (width - 1));
            put(&mut d, &mut h, 0, 0xd0, stride);
            put(&mut d, &mut h, 0, 0xd4, 0x10000000 | exponent << 16);
            put(
                &mut d,
                &mut h,
                0,
                0xd8,
                0x10000002 | [3, 3, 3, 2, 1, 0][exponent as usize] << 16,
            );
            h.now = 33;
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            assert_eq!(cx.refusal(), None);
            let row = [81, 81, 128, 128].repeat(width as usize / 2);
            assert_eq!(&h.ram[64..64 + row.len()], row);
            assert_eq!(
                &h.ram[64 + stride as usize..64 + stride as usize + row.len()],
                row
            );
            assert!(
                h.ram[64 + row.len()..64 + stride as usize]
                    .iter()
                    .all(|v| *v == 0xaa)
            );
            assert_eq!(d.state.frames, 1);
        }
        for (offset, value) in [(0xd4, 0x10060000), (0xd4, 0x10040000), (0xd8, 0x10010002)] {
            let (mut d, mut h) = setup(0, 0x10030002);
            put(&mut d, &mut h, 0, offset, value);
            h.now = 33;
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            assert!(cx.refusal().is_some());
            assert!(!d.state.pending);
            assert!(h.ram.iter().all(|v| *v == 0xaa));
        }
    }
    /// The magnified view's `+d8` nibble 3 and the X-T4 half-press view's
    /// nibble 4 write the same rows, interrupt and frame count as live view's
    /// nibble 2; other nibbles are still refused.
    #[test]
    fn d8_scale_nibbles_two_to_four_write_the_same_rows_and_others_are_refused() {
        let run = |mode: u64| {
            let (mut d, mut h) = setup(0, mode);
            h.now = 33;
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            let refused = cx.refusal().is_some();
            (refused, d.state.frames, d.state.pending, h.ram, h.irqs)
        };
        let live = run(0x10030002);
        assert_eq!((live.0, live.1, live.2), (false, 1, true));
        assert!(live.4.contains(&(33, 108, true)));
        assert_eq!(run(0x10030003), live);
        assert_eq!(run(0x10030004), live);
        for mode in [0x10030000, 0x10030001, 0x10030005, 0x1003000b, 0x10020003] {
            let (refused, frames, pending, ram, _) = run(mode);
            assert!(refused, "{mode:#x}");
            assert_eq!((frames, pending), (0, false), "{mode:#x}");
            assert!(ram.iter().all(|v| *v == 0xaa), "{mode:#x}");
        }
    }
    #[test]
    fn unmodeled_words_are_retained_and_unselected_modes_still_refuse_at_completion() {
        let (mut d, mut h) = setup(0, 0x10030001);
        for offset in [0x20, 0x40, 0xe0, 0xe4, 0x100] {
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.write(&mut cx, 0xfff73000 + offset, 4, 0x1234);
            assert!(!cx.is_unmodeled());
            assert_eq!(d.read(&mut cx, 0xfff73000 + offset, 4), 0x1234);
        }
        h.now = 33;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.advance(&mut cx);
        assert!(cx.refusal().unwrap().contains("output mode"));
        assert_eq!(d.state.frames, 0);
        assert!(!d.state.pending);
        assert!(h.ram.iter().all(|v| *v == 0xaa));
    }

    /// Output setup: `+08 = format`, `width` x `height`, exponent `exponent`.
    fn output_size(
        d: Movdc,
        format: u64,
        width: u32,
        height: u32,
        exponent: u32,
        stride: u32,
    ) -> (Movdc, Clock) {
        let mut d = d;
        let rows = if format == 0x103 {
            height.div_ceil(2)
        } else {
            height
        };
        let mut h = Clock {
            now: 10,
            ram: vec![0xaa; 64 + stride as usize * rows as usize + 64],
            irqs: vec![],
        };
        put(&mut d, &mut h, 0, 0, 0);
        h.now = 13;
        d.advance(&mut Cx::new(&mut h, 1, 0, 0));
        for (offset, value) in [
            (8, format),
            (0x18, (u64::from(height - 1) << 16) | u64::from(width - 1)),
            (0xc4, 64),
            (0xd0, u64::from(stride)),
            (
                0xd8,
                0x10000002 | [3, 3, 3, 2, 1, 0][exponent as usize] << 16,
            ),
            (0xd4, 0x10000000 | u64::from(exponent) << 16),
            (4, 1),
        ] {
            put(&mut d, &mut h, 0, offset, value);
        }
        h.now = 33;
        (d, h)
    }
    /// Output setup: `+08 = format`, `width` x 2 rows, exponent `exponent`.
    fn output(d: Movdc, format: u64, width: u32, exponent: u32, stride: u32) -> (Movdc, Clock) {
        output_size(d, format, width, 2, exponent, stride)
    }
    #[test]
    fn format_one_stays_refused_without_the_option() {
        let (mut d, mut h) = output(
            Movdc::new(0xfff73000, 108, 3, 20, 81).unwrap(),
            0x101,
            192,
            5,
            200,
        );
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.advance(&mut cx);
        assert!(cx.refusal().unwrap().contains("output mode"));
        assert_eq!(d.state.frames, 0);
        assert!(h.ram.iter().all(|v| *v == 0xaa));
    }
    #[test]
    fn format_one_writes_neutral_10_bit_4_2_2_lines_with_the_firmware_divisor() {
        let new = || {
            Movdc::new(0xfff73000, 108, 3, 20, 81)
                .unwrap()
                .accept_packed10()
        };
        // Luma 81 is 324 in 10 bits; chroma is 512. Six pixels are the words
        // Cb0 Y0 Cr0, Y1 Cb2 Y2, Cr2 Y3 Cb4, Y4 Cr4 Y5 (bits 0, 10, 20).
        let (cyc, ycy) = (512 | 324 << 10 | 512 << 20, 324 | 512 << 10 | 324 << 20);
        let group: Vec<u8> = [cyc, ycy, cyc, ycy]
            .iter()
            .flat_map(|w: &u32| w.to_le_bytes())
            .collect();
        // 1920 = 10 x (6 << 5): the X-T3 5.11 FHD recording output, 5120
        // bytes a line at the firmware's pitch 0x1800.
        for (width, exponent, stride) in
            [(1920, 5, 0x1800), (192, 5, 576), (96, 4, 256), (12, 1, 32)]
        {
            let (mut d, mut h) = output(new(), 0x101, width, exponent, stride);
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            assert_eq!(cx.refusal(), None, "{width}");
            let (w, s) = (width as usize / 6 * 16, stride as usize);
            assert_eq!(h.ram[64..64 + w], group.repeat(width as usize / 6));
            assert_eq!(h.ram[64 + s..64 + s + w], h.ram[64..64 + w]);
            assert!(h.ram[64 + w..64 + s].iter().all(|v| *v == 0xaa), "{width}");
            assert!(
                h.ram[..64]
                    .iter()
                    .chain(&h.ram[64 + 2 * s..])
                    .all(|v| *v == 0xaa)
            );
            assert!(h.irqs.contains(&(33, 108, true)));
            assert_eq!(d.state.frames, 1);
            assert!(d.state.pending);
        }
        // A width the factor 6 does not divide and a pitch shorter than the
        // line stay refused, as do format 2 and non-0x100 formats.
        for (width, stride) in [(1920 - 64, 0x1800), (1920, 5120 - 4)] {
            let (mut d, mut h) = output(new(), 0x101, width, 5, stride);
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            assert!(cx.refusal().is_some(), "{width} {stride}");
            assert_eq!(d.state.frames, 0);
            assert!(h.ram.iter().all(|v| *v == 0xaa));
        }
        for format in [0x102, 0x1] {
            let (mut d, mut h) = output(new(), format, 192, 5, 200);
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            assert!(cx.refusal().is_some(), "{format:#x}");
            assert_eq!(d.state.frames, 0);
        }
    }
    #[test]
    fn format_three_writes_neutral_10_bit_4_2_0_y0l2_line_pairs() {
        // 1920 = 15 x (4 << 5): X-T4 2.12 4K movie live view output at stride 0x2400
        // across 540 line-pair pitch rows (1080 / 2).
        let (mut d, mut h) = output_size(
            Movdc::new(0xfff72000, 108, 3, 20, 81).unwrap(),
            0x103,
            1920,
            1080,
            5,
            0x2400,
        );
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.advance(&mut cx);
        assert_eq!(cx.refusal(), None);
        let block = frame::y0l2_block([81 << 2; 4], 512, 512).to_le_bytes();
        assert_eq!(block, [0x44, 0x01, 0x48, 0x14, 0x44, 0x01, 0x48, 0x14]);
        let expected_row = block.repeat(1920 / 2);
        assert_eq!(expected_row.len(), 1920 * 4);
        let rows = 1080usize / 2;
        let stride = 0x2400usize;
        for r in 0..rows {
            let start = 64 + r * stride;
            assert_eq!(
                h.ram[start..start + expected_row.len()],
                expected_row,
                "row {r}"
            );
            assert!(
                h.ram[start + expected_row.len()..start + stride]
                    .iter()
                    .all(|v| *v == 0xaa),
                "row {r} padding"
            );
        }
        assert!(
            h.ram[..64]
                .iter()
                .chain(&h.ram[64 + rows * stride..])
                .all(|v| *v == 0xaa)
        );
        assert!(h.irqs.contains(&(33, 108, true)));
        assert_eq!(d.state.frames, 1);
        assert!(d.state.pending);

        // Odd height rounds pitch row count up to ceil(height / 2).
        let (mut d, mut h) = output_size(
            Movdc::new(0xfff72000, 108, 3, 20, 81).unwrap(),
            0x103,
            8,
            3,
            1,
            32,
        );
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.advance(&mut cx);
        assert_eq!(cx.refusal(), None);
        assert_eq!(h.ram[64..96], block.repeat(4));
        assert_eq!(h.ram[96..128], block.repeat(4));
        assert!(h.ram[..64].iter().chain(&h.ram[128..]).all(|v| *v == 0xaa));
    }
    #[test]
    fn format_three_refuses_bad_width_stride_or_chroma_plane() {
        let new = || Movdc::new(0xfff72000, 108, 3, 20, 81).unwrap();
        // 1920 - 64 = 1856 is a multiple of 64, not of 4 << 5 = 128.
        for (width, stride) in [
            (1920 - 64, 0x2400),
            (1920, 1920 * 4 - 4),
            (1920, 1920 * 4 + 2),
        ] {
            let (mut d, mut h) = output_size(new(), 0x103, width, 1080, 5, stride);
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            assert!(cx.refusal().is_some(), "{width} {stride}");
            assert_eq!(d.state.frames, 0);
            assert!(!d.state.pending);
            assert!(h.ram.iter().all(|v| *v == 0xaa));
        }
        for offset in [0xc8, 0xcc] {
            let (mut d, mut h) = output_size(new(), 0x103, 1920, 1080, 5, 0x2400);
            // Set the chroma plane before the frame is due: a register write
            // first advances the block, so writing it at 33 would emit the frame.
            h.now = 13;
            put(&mut d, &mut h, 0, offset, 0x1000);
            h.now = 33;
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            d.advance(&mut cx);
            assert!(cx.refusal().is_some(), "{offset:#x}");
            assert_eq!(d.state.frames, 0);
            assert!(!d.state.pending);
            assert!(h.ram.iter().all(|v| *v == 0xaa));
        }
    }
    #[test]
    fn the_option_leaves_format_zero_unchanged() {
        let (mut d, mut h) = setup(0x1000, 0x10030002);
        d.packed10 = true;
        h.now = 33;
        d.advance(&mut Cx::new(&mut h, 0, 0x1000, 0));
        let (mut f, mut g) = setup(0x1000, 0x10030002);
        g.now = 33;
        f.advance(&mut Cx::new(&mut g, 0, 0x1000, 0));
        assert_eq!((d.save(), &h.ram, &h.irqs), (f.save(), &g.ram, &g.irqs));
    }
    #[test]
    fn frames_follow_a_source_frame_clock_once_it_has_one() {
        // A source whose frames end at 50, 90, 130, ... and that has no frame clock before 40.
        let source: FrameSource =
            std::sync::Arc::new(|after: u64| (after >= 40).then(|| (after + 30) / 40 * 40 + 10));
        let (d, mut h) = setup(0x1000, 0x10030002);
        let mut d = d.with_frame_source(source);
        let mut at = |d: &mut Movdc, now: u64| {
            h.now = now;
            d.advance(&mut Cx::new(&mut h, 0, 0x1000, 0));
            d.next_deadline(now)
        };
        // No source clock yet: the stand-in period.
        assert_eq!(at(&mut d, 33), Some(53));
        // Then each frame completes one tick after the source frame it processes.
        assert_eq!(at(&mut d, 53), Some(91));
        assert_eq!(at(&mut d, 91), Some(131));
        assert_eq!(d.state.frames, 3);
    }
    #[test]
    fn an_output_started_within_a_source_frame_takes_the_next_one() {
        // A source whose frames end at 50, 90, 130, ...
        let source: FrameSource =
            std::sync::Arc::new(|after: u64| Some((after + 30) / 40 * 40 + 10));
        let (d, mut h) = setup(0x1000, 0x10030002);
        let mut d = d.with_frame_source(source);
        // Started at 30, within the frame that ends at 50: its first frame is the one ending at
        // 90, and each later one follows the frame before.
        h.now = 30;
        put(&mut d, &mut h, 0x1000, 4, 0);
        put(&mut d, &mut h, 0x1000, 4, 1);
        assert_eq!(d.next_deadline(30), Some(91));
        h.now = 91;
        d.advance(&mut Cx::new(&mut h, 0, 0x1000, 0));
        assert_eq!(d.state.frames, 1);
        assert_eq!(d.next_deadline(91), Some(131));
        // Stopped and started again within a frame (at 100): the frame ending at 130 is skipped.
        h.now = 100;
        put(&mut d, &mut h, 0x1000, 4, 0);
        put(&mut d, &mut h, 0x1000, 4, 1);
        assert_eq!(d.next_deadline(100), Some(171));
    }
    #[test]
    fn checkpoints_keep_the_format_option() {
        let plain = Movdc::new(0xfff73000, 108, 3, 20, 81).unwrap();
        let packed10 = Movdc::new(0xfff73000, 108, 3, 20, 81)
            .unwrap()
            .accept_packed10();
        let saved = packed10.checkpoint().unwrap();
        assert!(packed10.validate_checkpoint(&saved).is_ok());
        assert!(plain.validate_checkpoint(&saved).is_err());
        assert!(
            packed10
                .validate_checkpoint(&plain.checkpoint().unwrap())
                .is_err()
        );
    }
}
