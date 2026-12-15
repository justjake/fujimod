//! XP4 LCDC timing and explicitly selected raw picture transport.
//! X-T3 010e4920 programs totals/porches; 010f6010 selects physical
//! phase routes. The input pixel clock and phase law are explicit functional
//! assumptions, not measured silicon timing. No guest software is inspected.
use fujimod_emulator_devices::{Cx, Device, graphics::scanout::Frame};
use fujimod_framebuffer::raster::{self, PixelOrder, Snapshot};
use fujimod_framebuffer_xp4::Layouts;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Optional host-only minimum wall-clock interval (ms) between LCDC captures.
/// Default 0 captures every guest frame (exact behavior for tests and headless runs).
static SCANOUT_MIN_INTERVAL_MS: AtomicU64 = AtomicU64::new(0);

/// Limit host-side LCDC RAM capture/compositing to at most once every `ms`
/// wall-clock milliseconds without affecting guest LCDC timing or IRQs.
pub fn set_scanout_min_interval_ms(ms: u64) {
    SCANOUT_MIN_INTERVAL_MS.store(ms, Ordering::Relaxed);
}

#[derive(Clone, Serialize, Deserialize)]
struct State {
    regs: Vec<u32>,
    deadline: Option<u64>,
    phase: usize,
    frames: u64,
    sequence: u64,
    last_image: Option<(u32, u32, Arc<[u8]>)>,
    /// The phase delays of the last consistent timing (see `timing`).
    #[serde(default)]
    timing: Option<[u64; 2]>,
}
pub struct Lcdc {
    base: u64,
    ticks_per_pixel: u64,
    irqs: [u32; 2],
    layouts: Layouts,
    state: State,
    /// The rows behind `state.last_image`, as captured at its scanout. Host
    /// memory only: equal rows compose to the same image, so it is reused,
    /// whichever buffer they were read from.
    input: Option<(u32, u32, Vec<Snapshot>)>,
    /// Host only: consecutive captures whose registers did not decode. With
    /// concurrent processors a capture can fall between two writes of one
    /// update (a torn update); that frame keeps the last image, and only a
    /// state that persists over `TORN_LIMIT` captures is an error.
    torn: u32,
    /// Host only: wall-clock time of the last completed capture.
    last_capture_wall: Option<Instant>,
}
const TORN_LIMIT: u32 = 8;
impl Lcdc {
    pub fn new(
        base: u64,
        ticks_per_pixel: u64,
        irqs: [u32; 2],
        layouts: Layouts,
    ) -> Result<Self, String> {
        if ![0xfff7a000, 0xfffa9000].contains(&base)
            || !(1..=1024).contains(&ticks_per_pixel)
            || irqs.iter().any(|i| !(32..512).contains(i))
            || irqs[0] == irqs[1]
        {
            return Err("Invalid XP4 LCDC base, pixel clock or phase IRQ routes".into());
        }
        Ok(Self {
            base,
            ticks_per_pixel,
            irqs,
            layouts,
            state: State {
                regs: vec![0; 0x604 / 4],
                deadline: None,
                phase: 0,
                frames: 0,
                sequence: 0,
                last_image: None,
                timing: None,
            },
            input: None,
            torn: 0,
            last_capture_wall: None,
        })
    }
    fn r(&self, offset: usize) -> u32 {
        self.state.regs[offset / 4]
    }
    fn phases(&self) -> Result<[u64; 2], String> {
        let h = self.r(0x14);
        let hp = self.r(0x18);
        let v = self.r(0x20);
        let vp = self.r(0x24);
        let width = h & 0x3fff;
        let height = v & 0x1fff;
        let blank = ((v >> 16) & 0x1ff) + (vp & 0xfff) + ((vp >> 16) & 0xfff);
        let total = width + ((h >> 16) & 0x1ff) + (hp & 0xfff) + ((hp >> 16) & 0xfff);
        if width == 0
            || height == 0
            || blank == 0
            || total == 0
            || self.r(0x10) != total
            || self.r(0x1c) != height + blank
        {
            return Err("XP4 LCDC active area, porches or horizontal total not programmed".into());
        }
        let line = u64::from(total) * self.ticks_per_pixel;
        // End of active picture -> vertical blank -> next active picture.
        Ok([line * u64::from(height), line * u64::from(blank)])
    }
    /// The phase delays for the next phase. Firmware re-times a running
    /// output in more than one batch: the X-T4 2.12 rear screen, on a
    /// half press in live view, first writes the new active height
    /// (+0x20, 600 -> 714 lines) and +0x24, and the totals and porches
    /// that match it (+0x10, +0x18, +0x1c, +0x24) a frame later. Between
    /// the batches the registers describe no frame, so the output keeps the
    /// last consistent timing until they do again. Whether the silicon
    /// latches timing at a frame boundary is not measured; this is the
    /// smallest assumption that runs both batches.
    fn timing(&mut self) -> Result<[u64; 2], String> {
        match self.phases() {
            Ok(delays) => {
                self.state.timing = Some(delays);
                Ok(delays)
            }
            Err(error) => self.state.timing.ok_or(error),
        }
    }
    fn output(&self) -> usize {
        usize::from(self.base == 0xfffa9000)
    }
    fn status(
        &self,
        cx: &mut Cx<'_>,
        active: bool,
        source: u64,
        format: Option<&str>,
        layers: usize,
    ) -> Result<(), String> {
        cx.output_status(
            self.output(),
            serde_json::json!({
                "enabled": self.r(4) == 1, "active": active,
                "format": format, "layers": layers,
                "source": format!("0x{source:x}"), "sequence": self.state.sequence,
                "width": self.r(0x14) & 0x3fff, "height": self.r(0x20) & 0x1fff,
                "tick": cx.now(), "capture": "active-picture-phase",
            }),
        )
    }
    fn capture(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        if !self.layouts.any() {
            return Ok(());
        }
        let min_ms = SCANOUT_MIN_INTERVAL_MS.load(Ordering::Relaxed);
        if min_ms > 0
            && self
                .last_capture_wall
                .is_some_and(|at| at.elapsed().as_millis() < u128::from(min_ms))
        {
            return Ok(());
        }
        let decoded = match fujimod_framebuffer_xp4::decode(&self.state.regs, self.layouts) {
            Ok(decoded) => {
                self.torn = 0;
                decoded
            }
            Err(_) if self.torn < TORN_LIMIT => {
                self.torn += 1;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let Some(output) = decoded else {
            return self.status(cx, false, 0, None, 0);
        };
        let (width, height) = (output.width, output.height);
        let planes: Vec<_> = output.layers.iter().map(|layer| layer.plane).collect();
        let top = planes.last().unwrap();
        let source = top.address;
        let format = if top.order == PixelOrder::YyCbCr {
            "yycbcr422"
        } else {
            "abgr8888-straight"
        };
        let captured = planes
            .iter()
            .map(|plane| raster::capture_into(|a, out| cx.ram_read(a, out), *plane, width, height))
            .collect::<Result<Vec<_>, _>>()?;
        // Rotating scanout buffers often hold the same rows.
        let unchanged = self.input.as_ref().is_some_and(|(w, h, rows)| {
            (*w, *h) == (width, height)
                && rows.len() == captured.len()
                && rows.iter().zip(&captured).all(|(a, b)| a.composes_like(b))
        });
        let rgba = match &self.state.last_image {
            Some((_, _, image)) if unchanged => image.clone(),
            _ => {
                let mut rgba = fujimod_framebuffer::canvas(width, height)?;
                for rows in &captured {
                    raster::composite_snapshot(rows, width, height, &mut rgba)?;
                }
                let last = self.state.last_image.as_ref();
                self.input = Some((width, height, captured));
                if let Some((w, h, image)) = last
                    && (*w, *h, image.as_ref()) == (width, height, rgba.as_slice())
                {
                    image.clone()
                } else {
                    let rgba: Arc<[u8]> = rgba.into();
                    self.state.sequence += 1;
                    self.state.last_image = Some((width, height, rgba.clone()));
                    rgba
                }
            }
        };
        self.last_capture_wall = Some(Instant::now());
        cx.scanout(Frame {
            output: self.output(),
            sequence: self.state.sequence,
            width,
            height,
            rgba,
        })?;
        self.status(cx, true, source, Some(format), planes.len())
    }
    fn register(offset: u64) -> bool {
        matches!(
            offset,
            0 | 4 | 8 | 0x10 | 0x14 | 0x18 | 0x1c | 0x20 | 0x24 | 0x2c | 0x600
        ) || (0x28..=0x3c).contains(&offset)
            || (0x40..=0x320).contains(&offset)
            || (0x400..=0x514).contains(&offset)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedLcdc {
    base: u64,
    ticks_per_pixel: u64,
    irqs: [u32; 2],
    regs: Vec<u32>,
    deadline: Option<u64>,
    phase: usize,
    frames: u64,
    sequence: u64,
    image_size: Option<(u32, u32)>,
    #[serde(default)]
    timing: Option<[u64; 2]>,
}

impl SavedLcdc {
    fn decode(
        display: &Lcdc,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<State, String> {
        let saved: Self = data.decode(display.name())?;
        if (saved.base, saved.ticks_per_pixel, saved.irqs)
            != (display.base, display.ticks_per_pixel, display.irqs)
            || data.blobs().len() != usize::from(saved.image_size.is_some())
        {
            return Err("XP4 LCDC checkpoint wiring differs".into());
        }
        let last_image = saved
            .image_size
            .map(|(width, height)| {
                let length = usize::try_from(u64::from(width) * u64::from(height))
                    .ok()
                    .and_then(|n| n.checked_mul(4));
                if length != Some(data.blobs()[0].len()) {
                    return Err("XP4 LCDC checkpoint image size differs".to_owned());
                }
                Ok((width, height, data.blobs()[0].clone()))
            })
            .transpose()?;
        Ok(State {
            regs: saved.regs,
            deadline: saved.deadline,
            phase: saved.phase,
            frames: saved.frames,
            sequence: saved.sequence,
            last_image,
            timing: saved.timing,
        })
    }
}

impl Lcdc {
    fn validate_state(&self, s: &State) -> Result<(), String> {
        if s.regs.len() != 0x604 / 4
            || s.phase > 1
            || s.regs[1] > 1
            || s.deadline.is_some() != (s.regs[1] == 1)
        {
            return Err("Invalid XP4 LCDC timing checkpoint".into());
        }
        Ok(())
    }
}

impl Device for Lcdc {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        if self.base == 0xfff7a000 {
            "xp4-lcdc0"
        } else {
            "xp4-lcdc1"
        }
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.advance(cx);
        let offset = address.wrapping_sub(self.base);
        if size != 4 || offset & 3 != 0 || !Self::register(offset) {
            cx.unmodeled();
            return 0;
        }
        if offset == 0 {
            1
        } else {
            u64::from(self.r(offset as usize))
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.advance(cx);
        let offset = address.wrapping_sub(self.base);
        if size != 4 || offset & 3 != 0 || !Self::register(offset) {
            cx.unmodeled();
            return;
        }
        let value = value as u32;
        if offset == 0 {
            if value != 0 {
                cx.fail("Unsupported XP4 LCDC reset value");
            }
            return; // Reset handshake retains programmed timing/output latches.
        }
        if offset == 4 {
            if value > 1 {
                cx.fail("Unsupported XP4 LCDC output-enable bits");
                return;
            }
            if value == self.r(4) {
                return;
            }
            if value != 0 {
                match self.phases() {
                    Ok(delays) => {
                        self.state.timing = Some(delays);
                        self.state.phase = 0;
                        self.state.deadline = cx.now().checked_add(delays[0]);
                        if self.state.deadline.is_none() {
                            cx.fail("LCDC deadline overflow");
                            return;
                        }
                    }
                    Err(error) => {
                        cx.fail(error);
                        return;
                    }
                }
            } else {
                self.state.deadline = None;
                self.state.timing = None;
            }
        }
        self.state.regs[offset as usize / 4] = value;
        if offset == 4
            && value == 0
            && let Err(error) = self.status(cx, false, 0, None, 0)
        {
            cx.fail(error);
        }
        if offset == 8 && value != 0 && !self.layouts.any() {
            // Pixel transport is a separate unsupported hardware boundary.
            // Discovery may retain its writes, but this never publishes pixels.
            cx.unmodeled();
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        while let Some(at) = self.state.deadline.filter(|at| *at <= cx.now()) {
            let delays = match self.timing() {
                Ok(delays) => delays,
                Err(error) => {
                    self.state.deadline = None;
                    cx.fail(error);
                    return;
                }
            };
            let phase = self.state.phase;
            if phase == 1
                && let Err(error) = self.capture(cx)
            {
                self.state.deadline = None;
                cx.fail(error);
                return;
            }
            cx.set_irq(self.irqs[phase], true);
            cx.set_irq(self.irqs[phase], false);
            if phase == 0 {
                self.state.frames += 1;
            }
            self.state.phase ^= 1;
            self.state.deadline = at.checked_add(delays[self.state.phase]);
            if self.state.deadline.is_none() {
                cx.fail("LCDC deadline overflow");
                return;
            }
        }
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.state.deadline
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        let image = self.state.last_image.as_ref();
        let saved = SavedLcdc {
            base: self.base,
            ticks_per_pixel: self.ticks_per_pixel,
            irqs: self.irqs,
            regs: self.state.regs.clone(),
            deadline: self.state.deadline,
            phase: self.state.phase,
            frames: self.state.frames,
            sequence: self.state.sequence,
            image_size: image.map(|(width, height, _)| (*width, *height)),
            timing: self.state.timing,
        };
        Ok(
            fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(), &saved)?
                .with_blobs(
                    image
                        .into_iter()
                        .map(|(_, _, bytes)| bytes.clone())
                        .collect(),
                ),
        )
    }
    fn validate_checkpoint(
        &self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_state(&SavedLcdc::decode(self, data)?)
    }
    fn restore_checkpoint(
        &mut self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let state = SavedLcdc::decode(self, data)?;
        self.validate_state(&state)?;
        self.state = state;
        self.input = None;
        Ok(())
    }
    fn save(&self) -> Value {
        serde_json::to_value(&self.state).unwrap()
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let s: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.validate_state(&s)?;
        self.state = s;
        self.input = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Host, Record};
    use fujimod_framebuffer_xp4::{Overlay, Picture, Video};
    const PICTURE: Layouts = Layouts {
        picture: Some(Picture::Abgr8888Straight),
        overlay: None,
        video: None,
    };
    #[derive(Default)]
    struct Clock {
        now: u64,
        edges: Vec<(u64, u32)>,
        ram: Vec<u8>,
        images: Vec<Frame>,
        outputs: Vec<Value>,
    }
    impl Host for Clock {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            unreachable!()
        }
        fn set_irq(&mut self, irq: u32, level: bool) {
            if level {
                self.edges.push((self.now, irq));
            }
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            unreachable!()
        }
        fn ram_read(&self, address: u64, out: &mut [u8]) -> Result<(), String> {
            let bytes = self
                .ram
                .get(address as usize..address as usize + out.len())
                .ok_or("Test DMA outside RAM")?;
            out.copy_from_slice(bytes);
            Ok(())
        }
        fn scanout(&mut self, frame: Frame) -> Result<(), String> {
            self.images.push(frame);
            Ok(())
        }
        fn output_status(&mut self, _: usize, state: Value) -> Result<(), String> {
            self.outputs.push(state);
            Ok(())
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            unreachable!()
        }
        fn record(&mut self, _: Record) {}
    }
    fn write(d: &mut Lcdc, h: &mut Clock, pc: u64, offset: u64, value: u64) {
        let base = d.base;
        let mut cx = Cx::new(h, 3, pc, 0);
        d.write(&mut cx, base + offset, 4, value);
        assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
    }
    fn experiment(pc: u64, noisy: bool) -> (Value, Vec<(u64, u32)>) {
        let mut d = Lcdc::new(0xfffa9000, 2, [117, 118], Layouts::default()).unwrap();
        let mut h = Clock::default();
        for (offset, value) in [
            (0x10, 8),
            (0x14, 0x10004),
            (0x18, 0x10002),
            (0x1c, 5),
            (0x20, 0x10002),
            (0x24, 0x10001),
            (4, 1),
        ] {
            write(&mut d, &mut h, pc, offset, value);
        }
        assert_eq!(d.next_deadline(0), Some(32));
        for tick in 1..=160 {
            h.now = tick;
            if noisy {
                let before = d.save();
                assert_eq!(d.save(), before);
                d.advance(&mut Cx::new(&mut h, 1, pc + 4, 0));
                if tick < 32 {
                    assert_eq!(d.save(), before);
                }
            } else if d.next_deadline(tick).is_some_and(|at| at <= tick) {
                d.advance(&mut Cx::new(&mut h, 0, pc, 0));
            }
        }
        assert_eq!(h.edges, [(32, 117), (80, 118), (112, 117), (160, 118)]);
        assert_eq!(d.next_deadline(160), Some(192));
        let before = d.save();
        let mut restored = Lcdc::new(0xfffa9000, 2, [117, 118], Layouts::default()).unwrap();
        restored.restore(&before).unwrap();
        assert_eq!(restored.save(), before);
        write(&mut d, &mut h, pc, 4, 0);
        assert_eq!(d.next_deadline(160), None);
        (before, h.edges)
    }
    #[test]
    fn exact_phase_deadlines_early_ticks_and_observations_are_program_independent() {
        assert_eq!(experiment(0x1000, false), experiment(0x987654, true));
    }
    fn picture() -> (Lcdc, Clock) {
        let mut d = Lcdc::new(0xfffa9000, 2, [117, 118], PICTURE).unwrap();
        let mut h = Clock {
            ram: vec![0; 64],
            ..Clock::default()
        };
        h.ram[16..24].copy_from_slice(&[255, 30, 20, 10, 128, 100, 80, 60]);
        // Two source pixels scaled horizontally by 2, over opaque black.
        for (offset, value) in [
            (0x10, 8),
            (0x14, 0x10004),
            (0x18, 0x10002),
            (0x1c, 5),
            (0x20, 0x10002),
            (0x24, 0x10001),
            (0x44, 16),
            (0x4c, 16),
            (0x50, 0x10002),
            (0x54, 0x10002),
            (0x5c, 0x20004),
            (0x60, 0x8000800),
            (8, 0x11000),
            (4, 1),
        ] {
            write(&mut d, &mut h, 0xdeadbeef, offset, value);
        }
        (d, h)
    }
    #[test]
    fn dma_capture_is_phase_driven_scaled_alpha_composited_and_observational() {
        let (mut d, mut h) = picture();
        for at in [0, 31, 32, 79] {
            h.now = at;
            d.advance(&mut Cx::new(&mut h, 2, 0x1234, 0));
            assert!(h.images.is_empty());
        }
        h.now = 80;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        let frame = &h.images[0];
        assert_eq!(
            (frame.output, frame.sequence, frame.width, frame.height),
            (1, 1, 4, 2)
        );
        assert_eq!(
            frame.rgba.as_ref(),
            &[
                10, 20, 30, 255, 10, 20, 30, 255, 30, 40, 50, 255, 30, 40, 50, 255
            ]
            .repeat(2)
        );
        let saved = d.save();
        for _ in 0..100 {
            assert_eq!(d.save(), saved);
        }
        h.now = 160;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[1], h.images[0]);
        let mut restored = Lcdc::new(0xfffa9000, 2, [117, 118], PICTURE).unwrap();
        restored.restore(&d.save()).unwrap();
        h.now = 240;
        restored.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[2], h.images[0]); // Republish even with a fresh host.
        h.ram[16] = 44;
        h.now = 320;
        restored.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[3].sequence, 2);
        write(&mut restored, &mut h, 0, 4, 0);
        assert_eq!(h.outputs.last().unwrap()["active"], false);
    }
    #[test]
    fn unchanged_rows_reuse_the_image_and_changed_rows_compose_again() {
        let (mut d, mut h) = picture();
        for at in [80, 160] {
            h.now = at;
            d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        }
        assert_eq!(h.images[1], h.images[0]);
        h.ram[16] = 44;
        h.now = 240;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[2].sequence, 2);
        assert_ne!(h.images[2].rgba, h.images[0].rgba);
        h.now = 320;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[3], h.images[2]);
    }
    #[test]
    fn a_rotated_buffer_with_the_same_rows_reuses_the_image() {
        let (mut d, mut h) = picture();
        h.now = 80;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        // The guest flips to a second buffer holding the same pixels.
        let pixels = h.ram[16..24].to_vec();
        h.ram[32..40].copy_from_slice(&pixels);
        for offset in [0x44, 0x4c] {
            write(&mut d, &mut h, 0, offset, 32);
        }
        h.now = 160;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[1], h.images[0]);
        assert_eq!(h.outputs.last().unwrap()["source"], "0x20");
        h.ram[32] = 44;
        h.now = 240;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[2].sequence, 2);
        assert_ne!(h.images[2].rgba, h.images[0].rgba);
        // Back to the first buffer, still unchanged since the first frame.
        for offset in [0x44, 0x4c] {
            write(&mut d, &mut h, 0, offset, 16);
        }
        h.now = 320;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(h.images[3].sequence, 3);
        assert_eq!(h.images[3].rgba, h.images[0].rgba);
    }
    /// Run the LCDC to the end of its next capture phase; any refusal.
    fn next_capture(d: &mut Lcdc, h: &mut Clock) -> Option<String> {
        loop {
            let capturing = d.state.phase == 1;
            h.now = d.next_deadline(h.now).expect("a running output");
            let mut cx = Cx::new(h, 0, 0, 0);
            d.advance(&mut cx);
            if let Some(refusal) = cx.take_refusal() {
                return Some(refusal);
            }
            if capturing {
                return None;
            }
        }
    }
    /// Registers that do not decode keep the last image for `TORN_LIMIT`
    /// captures (a torn update) and refuse at the next; none publishes.
    fn refusal_after_torn_captures(d: &mut Lcdc, h: &mut Clock) -> String {
        let images = h.images.len();
        for capture in 0..TORN_LIMIT {
            assert_eq!(next_capture(d, h), None, "capture {capture}");
        }
        let refusal = next_capture(d, h).expect("a persistent decode error refuses");
        assert_eq!(h.images.len(), images);
        refusal
    }
    #[test]
    fn a_torn_update_keeps_the_last_image_and_a_completed_one_resumes() {
        let (mut d, mut h) = picture();
        assert_eq!(next_capture(&mut d, &mut h), None);
        assert_eq!(h.images.len(), 1);
        write(&mut d, &mut h, 0, 0x50, 0x20002);
        assert_eq!(next_capture(&mut d, &mut h), None);
        assert_eq!(h.images.len(), 1);
        write(&mut d, &mut h, 0, 0x50, 0x10002);
        assert_eq!(next_capture(&mut d, &mut h), None);
        assert_eq!(h.images.len(), 2);
        assert_eq!(d.torn, 0);
    }
    #[test]
    fn unknown_layers_and_picture_modes_refuse() {
        for (offset, value) in [(0x50, 0x20002), (0x4c, 32), (8, 0x12000), (0x54, 0)] {
            let (mut d, mut h) = picture();
            write(&mut d, &mut h, 0, offset, value);
            refusal_after_torn_captures(&mut d, &mut h);
            assert!(h.images.is_empty(), "offset {offset:x}");
        }
    }
    #[test]
    fn packed_video_reads_pixel_pitch_at_the_phase_and_composes_below_raw_osd() {
        let (mut d, mut h) = picture();
        d.layouts.video = Some(Video::YyCbCr422);
        h.ram.resize(128, 0xaa);
        h.ram[64..72].copy_from_slice(&[16, 235, 128, 128, 81, 145, 128, 128]);
        h.ram[80..88].copy_from_slice(&[235, 16, 128, 128, 145, 81, 128, 128]);
        for (offset, value) in [
            (0x168, 64),
            (0x16c, 2), // 8 pixels / 16 bytes per row, including padding.
            (0x170, 0x20004),
            (0x178, 0x20004),
            (0x17c, 0x10001000),
            (8, 0x10010),
        ] {
            write(&mut d, &mut h, 0x1234, offset, value);
        }
        let before = d.save();
        h.now = 79;
        d.advance(&mut Cx::new(&mut h, 3, 0x9876, 0));
        assert!(h.images.is_empty());
        assert_eq!(d.save()["sequence"], before["sequence"]);
        h.now = 80;
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        let gray = |v| [v, v, v, 255];
        assert_eq!(
            h.images[0].rgba.as_ref(),
            &[0, 255, 76, 150, 255, 0, 150, 76]
                .into_iter()
                .flat_map(gray)
                .collect::<Vec<_>>()
        );
        assert_eq!(h.outputs.last().unwrap()["format"], "yycbcr422");
        assert_eq!(h.outputs.last().unwrap()["source"], "0x40");
        // Same DMA phase, with the existing straight-alpha raw plane above video.
        write(&mut d, &mut h, 0, 8, 0x11010);
        h.now = 160;
        d.advance(&mut Cx::new(&mut h, 1, 0xabcdef, 0));
        assert_eq!(&h.images[1].rgba[..8], &[10, 20, 30, 255, 10, 20, 30, 255]);
        assert_eq!(&h.images[1].rgba[8..12], &[68, 78, 88, 255]);
        assert_eq!(d.next_deadline(h.now), Some(192));
        // An unsupported packing bit must fail without publishing an image.
        write(&mut d, &mut h, 0, 0x16c, 0x10002);
        assert!(refusal_after_torn_captures(&mut d, &mut h).contains("packing"));
        assert_eq!(h.images.len(), 2);
    }
    /// The picture fixture with a white 2x1 overlay at x 2, y 1 enabled.
    fn overlay(declared: bool) -> (Lcdc, Clock) {
        let (mut d, mut h) = picture();
        if declared {
            d.layouts.overlay = Some(Overlay::YyCbCr422);
        }
        h.ram.resize(128, 0);
        h.ram[96..100].copy_from_slice(&[235, 235, 128, 128]);
        for (offset, value) in [
            (0x134, 96),
            (0x138, 1),
            (0x13c, 0x10002),
            (0x140, 0x10002),
            (0x144, 0x10002),
            (0x148, 0x1000_1000),
            (0x160, 0xff),
            (8, 0x11100),
        ] {
            write(&mut d, &mut h, 0x1234, offset, value);
        }
        h.now = 80;
        (d, h)
    }
    #[test]
    fn overlay_plane_composes_below_the_picture_and_refuses_undeclared() {
        let (mut d, mut h) = overlay(false);
        assert!(refusal_after_torn_captures(&mut d, &mut h).contains("overlay"));
        assert!(h.images.is_empty());
        let (mut d, mut h) = overlay(true);
        d.advance(&mut Cx::new(&mut h, 0, 0, 0));
        // The picture's opaque pixel covers the overlay; its half-transparent
        // pixel blends over the overlay's white where the overlay lies.
        let row = |y: usize| h.images[0].rgba[16 * y..16 * (y + 1)].to_vec();
        let picture = [
            10, 20, 30, 255, 10, 20, 30, 255, 30, 40, 50, 255, 30, 40, 50, 255,
        ];
        assert_eq!(row(0), picture);
        assert_eq!(row(1)[..8], picture[..8]);
        assert_eq!(row(1)[8..], [157, 167, 177, 255, 157, 167, 177, 255]);
        let status = h.outputs.last().unwrap();
        assert_eq!(status["layers"], 2);
        assert_eq!(status["format"], "abgr8888-straight");
    }
    #[test]
    fn unsupported_timing_refuses_before_output_enable() {
        let mut d = Lcdc::new(0xfff7a000, 2, [112, 113], Layouts::default()).unwrap();
        let mut h = Clock::default();
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.write(&mut cx, 0xfff7a004, 4, 1);
        assert!(cx.refusal().is_some());
        assert_eq!(d.next_deadline(0), None);
        assert_eq!(d.r(4), 0);
    }
    #[test]
    fn a_retiming_in_two_batches_keeps_the_last_consistent_timing() {
        let (mut d, mut h) = picture();
        let line = 8 * 2;
        // Active height first (2 -> 3 lines), totals a frame later.
        write(&mut d, &mut h, 0xdeadbeef, 0x20, 0x10003);
        h.now = 10 * line;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.advance(&mut cx);
        assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
        assert!(d.state.deadline.is_some());
        assert_eq!(d.state.timing, Some([2 * line, 3 * line]));
        write(&mut d, &mut h, 0xdeadbeef, 0x1c, 6);
        h.now = 20 * line;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.advance(&mut cx);
        assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
        assert_eq!(d.state.timing, Some([3 * line, 3 * line]));
        let saved = d.checkpoint().unwrap();
        let mut e = Lcdc::new(0xfffa9000, 2, [117, 118], PICTURE).unwrap();
        e.restore_checkpoint(&saved).unwrap();
        assert_eq!(e.state.timing, d.state.timing);
    }
    #[test]
    fn second_channel_publishes_scanout_with_declared_plane_layouts() {
        let layouts = Layouts {
            video: Some(Video::YyCbCr422),
            ..PICTURE
        };
        let mut d = Lcdc::new(0xfff7a000, 2, [112, 113], layouts).unwrap();
        let mut h = Clock {
            ram: vec![0; 64],
            ..Clock::default()
        };
        h.ram[16..24].copy_from_slice(&[255, 30, 20, 10, 128, 100, 80, 60]);
        for (offset, value) in [
            (0x10, 8),
            (0x14, 0x10004),
            (0x18, 0x10002),
            (0x1c, 5),
            (0x20, 0x10002),
            (0x24, 0x10001),
            (0x44, 16),
            (0x4c, 16),
            (0x50, 0x10002),
            (0x54, 0x10002),
            (0x5c, 0x20004),
            (0x60, 0x8000800),
            (8, 0x11000),
            (4, 1),
        ] {
            write(&mut d, &mut h, 0xdeadbeef, offset, value);
        }
        h.now = 80;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        d.advance(&mut cx);
        assert!(cx.refusal().is_none(), "{:?}", cx.refusal());
        assert_eq!(h.images.len(), 1, "the second channel publishes a frame");
        assert_eq!(h.images[0].output, 0);
        assert_eq!(h.outputs.last().unwrap()["active"], true);
        assert_eq!(h.outputs.last().unwrap()["format"], "abgr8888-straight");
    }
}
