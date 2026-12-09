//! Eight-channel flash-storage/general DMA.
use crate::flash_storage::{self, Medium};
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub const BASE: u64 = 0xff939000;
#[derive(Default, Serialize, Deserialize)]
struct State {
    channels: [[u32; 14]; 8],
    generation: [u64; 8],
    start: u32,
    #[serde(default)]
    started_at: [u64; 8],
    busy: u32,
    enabled: u32,
    pending: u32,
    global: u32,
    mode: u32,
    #[serde(default)]
    ignored_disabled_requests: u64,
}
pub struct Dma {
    state: State,
    medium: Medium,
}
impl Dma {
    pub fn new(medium: Medium) -> Self {
        Self {
            state: State {
                enabled: 0xff,
                ..State::default()
            },
            medium,
        }
    }
    fn touches_flash(&self, n: usize) -> bool {
        let r = &self.state.channels[n];
        let src = r[2] as u64 | ((r[1] & 7) as u64) << 32;
        let dst = r[7] as u64 | ((r[6] & 7) as u64) << 32;
        (flash_storage::BASE..flash_storage::BASE + flash_storage::SIZE).contains(&src)
            || (flash_storage::BASE..flash_storage::BASE + flash_storage::SIZE).contains(&dst)
    }
    fn channel(o: u64) -> Option<(usize, usize)> {
        if (0x100..0x900).contains(&o) && o & 3 == 0 && o % 0x100 <= 0x34 {
            Some(((o / 0x100 - 1) as usize, (o % 0x100 / 4) as usize))
        } else {
            None
        }
    }
    fn irq(&self, cx: &mut Cx<'_>) {
        cx.set_irq(225, self.state.pending != 0);
    }
    fn started_by(&self, tick: u64) -> u32 {
        self.state
            .started_at
            .iter()
            .enumerate()
            .fold(self.state.start, |start, (channel, &at)| {
                start & !(u32::from(at > tick) << channel)
            })
    }
    /// The NOR controller's completion flag; the NAND boot path polls the DMA
    /// pending register directly and has no controller handshake to notify.
    fn set_controller_complete(&self, complete: bool) {
        if let crate::flash_storage::Medium::Nor(s) = &self.medium {
            s.lock().unwrap().session.controller_complete = complete;
        }
    }
    fn copy(&mut self, cx: &mut Cx<'_>, n: usize) -> Result<(), String> {
        // +0x2c is 3 or 5 on channel 0 (the NOR loader uses 3; the mask ROM's
        // `rom_flash_dma_copy` at 0xfff07458 writes 5) and 5 elsewhere where a driver programs it.
        // The boot-setup stage's own flash read channel never writes it, so its reset value 0 is
        // accepted on either medium.
        let r = &mut self.state.channels[n];
        let mode_ok = matches!((n, r[11]), (0, 3) | (_, 0 | 5));
        if r[0] != 0 || r[12] != 2 || r[13] != 0 || !mode_ok {
            return Err(format!(
                "unsupported DMA channel mode: channel {n} word0 {:#x} mode {:#x} word12 {:#x} word13 {:#x}",
                r[0], r[11], r[12], r[13]
            ));
        }
        let src = r[2] as u64 | ((r[1] & 7) as u64) << 32;
        let dst = r[7] as u64 | ((r[6] & 7) as u64) << 32;
        let (sr, sc, ss) = (r[4] as usize, r[5] as usize, r[3] as u64);
        let (dr, dc, ds) = (r[9] as usize, r[10] as usize, r[8] as u64);
        let total = sr.checked_mul(sc).ok_or("DMA length overflow")?;
        if total == 0
            || total > flash_storage::SIZE as usize
            || sr > 0x1ffff
            || dr > 0x1ffff
            || sc > 0xffff
            || dc > 0xffff
            || dr.checked_mul(dc) != Some(total)
        {
            return Err("invalid DMA row geometry".into());
        }
        // Rows a stride apart are one span when the stride is the row length;
        // a zero stride repeats one row (a fill). Either is one source read.
        let read = |cx: &mut Cx<'_>, a: u64, len: usize| -> Result<Vec<u8>, String> {
            if (flash_storage::BASE..flash_storage::BASE + flash_storage::SIZE).contains(&a) {
                self.medium.read_device(a - flash_storage::BASE, len)
            } else {
                cx.ram_bytes(a, len)
            }
        };
        let bytes = if ss == sr as u64 {
            src.checked_add(total as u64).ok_or("DMA source overflow")?;
            read(cx, src, total)?
        } else if ss == 0 {
            read(cx, src, sr)?.repeat(sc)
        } else {
            let mut bytes = Vec::with_capacity(total);
            for row in 0..sc {
                let a = src
                    .checked_add(row as u64 * ss)
                    .ok_or("DMA source overflow")?;
                bytes.extend_from_slice(&read(cx, a, sr)?);
            }
            bytes
        };
        if (flash_storage::BASE..flash_storage::BASE + flash_storage::SIZE).contains(&dst) {
            let mut s = match &self.medium {
                crate::flash_storage::Medium::Nor(s) => s.lock().unwrap(),
                crate::flash_storage::Medium::Nand(nand) => {
                    // The aperture window is the program-load buffer of the serial-NAND
                    // controller: its offset is the column within the page, and the controller's
                    // program execute commits the page.
                    let mut nand = nand.lock().unwrap();
                    for row in 0..dc {
                        let a = dst
                            .checked_add(row as u64 * ds)
                            .ok_or("DMA destination overflow")?
                            - flash_storage::BASE;
                        nand.load_program_data(a as usize, &bytes[row * dr..(row + 1) * dr])?;
                    }
                    let src = src + sc as u64 * ss;
                    let dst = dst + dc as u64 * ds;
                    r[1] = (src >> 32) as u32;
                    r[2] = src as u32;
                    r[6] = (dst >> 32) as u32;
                    r[7] = dst as u32;
                    return Ok(());
                }
            };
            if !s.session.program_mode {
                return Err("DMA to flash storage without controller program mode".into());
            }
            s.program(dst - flash_storage::BASE, &bytes)?;
        } else if ds == dr as u64 {
            dst.checked_add(total as u64)
                .ok_or("DMA destination overflow")?;
            cx.ram_write(dst, &bytes)?;
        } else {
            for row in 0..dc {
                let a = dst
                    .checked_add(row as u64 * ds)
                    .ok_or("DMA destination overflow")?;
                cx.ram_write(a, &bytes[row * dr..(row + 1) * dr])?;
            }
        }
        let src = src + sc as u64 * ss;
        let dst = dst + dc as u64 * ds;
        r[1] = (src >> 32) as u32;
        r[2] = src as u32;
        r[6] = (dst >> 32) as u32;
        r[7] = dst as u32;
        Ok(())
    }
}
impl Device for Dma {
    fn name(&self) -> &'static str {
        "flash-storage-dma"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, n: u8) -> u64 {
        let o = address.wrapping_sub(BASE);
        if n != 4 {
            cx.unmodeled();
            return 0;
        }
        if let Some((c, r)) = Self::channel(o) {
            return self.state.channels[c][r] as u64;
        }
        match o {
            0 => 1,
            4 => self.state.start as u64,
            8 => self.state.busy as u64,
            0xc => self.state.mode as u64,
            0x10 => self.state.global as u64,
            0x14 => {
                if self.state.busy == 0 {
                    3
                } else {
                    0
                }
            }
            0x18 | 0x1c => self.state.pending as u64,
            0x20 => self.state.enabled as u64,
            _ => {
                cx.unmodeled();
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, n: u8, v: u64) {
        let o = address.wrapping_sub(BASE);
        if n != 4 {
            cx.unmodeled();
            return;
        }
        let v = v as u32;
        if let Some((c, r)) = Self::channel(o) {
            if self.state.busy & (1 << c) != 0 && self.state.channels[c][r] != v {
                cx.fail("reconfiguring active DMA");
                return;
            }
            self.state.channels[c][r] = v;
            return;
        }
        match o {
            0 if v == 0 => {
                for g in &mut self.state.generation {
                    *g += 1;
                }
                let generation = self.state.generation;
                self.state = State {
                    generation,
                    enabled: 0xff,
                    ..State::default()
                };
                self.irq(cx);
            }
            4 => {
                if v & !255 != 0 {
                    cx.fail("invalid DMA start bits");
                    return;
                }
                // 1486f18 disables a channel at+20 before RMW-clearing+4.
                // Its saved start word may replay a different core's stopped
                // bit. Disabled requests are inert, not malformed DMA submits.
                let disabled = v & !self.state.enabled;
                if disabled != 0 {
                    self.state.ignored_disabled_requests += 1;
                    if self.state.ignored_disabled_requests <= 8 {
                        cx.log(&format!("flash storage DMA ignored disabled requests{disabled:#x}, enabled{:#x}, vcpu{}", self.state.enabled, cx.cpu));
                    }
                }
                // Workers can reach the controller out of guest-time order.
                // A write can clear only requests that had started at its tick.
                let now = cx.now();
                let future = self.state.start & !self.started_by(now);
                let v = (v & self.state.enabled) | future;
                // The request latch and an accepted transfer have distinct
                // lifetimes. Clearing a request does not abort its copy;
                // explicit channel disable or controller reset does that. A new
                // request edge on a busy channel is unmodeled: it is refused
                // whole, so no request is latched without a transfer.
                let reasserted = v & !self.state.start & self.state.busy;
                if reasserted != 0 {
                    cx.unsupported(format!(
                        "DMA request {reasserted:#x} reasserted while its transfer is busy"
                    ));
                    return;
                }
                for c in 0..8 {
                    let bit = 1 << c;
                    if v & bit != 0 && self.state.start & bit == 0 {
                        if self.state.global != 3 {
                            cx.fail(format!("DMA start during global drain: ch{c}, requests{v:#x}, start{:#x}, enabled{:#x}", self.state.start, self.state.enabled));
                            return;
                        }
                        self.state.busy |= bit;
                        if self.touches_flash(c) {
                            self.set_controller_complete(false);
                        }
                        self.state.started_at[c] = now;
                        self.state.generation[c] += 1;
                        // Timing is an explicit functional approximation, not measured silicon latency.
                        cx.schedule(now + 1000, (self.state.generation[c] << 3) | c as u64);
                    }
                }
                self.state.start = v;
            }
            0xc if v <= 1 => self.state.mode = v,
            0x10 if v == 0 || v == 3 => self.state.global = v,
            0x1c => {
                self.state.pending &= !(v & (v >> 16) & 255);
                self.irq(cx);
            }
            0x20 => {
                let mask = (v >> 16) & 255;
                let old = self.state.enabled;
                self.state.enabled = (old & !mask) | (v & mask);
                let disabled = old & !self.state.enabled;
                self.state.start &= !disabled;
                self.state.busy &= !disabled;
                for (c, generation) in self.state.generation.iter_mut().enumerate() {
                    if disabled & (1 << c) != 0 {
                        *generation += 1;
                    }
                }
            }
            _ => cx.unmodeled(),
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        let n = (token & 7) as usize;
        if self.state.busy & (1 << n) == 0 || self.state.generation[n] != token >> 3 {
            return;
        }
        let touches_flash = self.touches_flash(n);
        if let Err(e) = self.copy(cx, n) {
            cx.fail(e);
            return;
        }
        // The real aperture DMA also completes the serial-controller path
        // polled/ACKed by14721dc. Never notify on cancellation or copy failure.
        if touches_flash {
            self.set_controller_complete(true);
        }
        self.state.busy &= !(1 << n);
        self.state.pending |= 1 << n;
        self.irq(cx);
    }
    fujimod_emulator_devices::checkpoint_fields!(state: State);
    fn save(&self) -> Value {
        serde_json::to_value(&self.state).unwrap()
    }
    fn restore(&mut self, v: &Value) -> Result<(), String> {
        self.state = serde_json::from_value(v.clone())
            .map_err(|e| format!("invalid DMA checkpoint: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::{bus::TestBus, recording::RecordingHost};
    fn wr(bus: &mut TestBus, h: &mut RecordingHost, o: u64, v: u64) {
        bus.write(&mut Cx::new(h, 0, 0, 0), 0xff939000 + o, 4, v)
            .unwrap();
    }
    fn rd(bus: &mut TestBus, h: &mut RecordingHost, o: u64) -> u64 {
        bus.read(&mut Cx::new(h, 0, 0, 0), 0xff939000 + o, 4)
            .unwrap()
    }
    #[test]
    fn asynchronous_rows_cancel_and_level_ack() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            flash_storage::Storage::new((0..32).collect()).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            0xff939000,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nor(storage.clone()))),
        )
        .unwrap();
        let mut h = RecordingHost {
            ram: vec![0xff; 64],
            events: vec![],
            irq: false,
            ..RecordingHost::default()
        };
        // Three 4-byte source rows with gaps, repacked into two 6-byte destination rows.
        for (o, v) in [
            (0x108, flash_storage::BASE),
            (0x10c, 8),
            (0x110, 4),
            (0x114, 3),
            (0x11c, 16),
            (0x120, 10),
            (0x124, 6),
            (0x128, 2),
            (0x12c, 3),
            (0x130, 2),
            (0x10, 3),
            (0x20, 0x10001),
            (4, 1),
        ] {
            wr(&mut bus, &mut h, o, v);
        }
        assert_eq!(rd(&mut bus, &mut h, 8), 1);
        // Repeating the active source value must leave the transfer intact.
        wr(&mut bus, &mut h, 0x108, flash_storage::BASE);
        assert_eq!(
            bus.write(
                &mut Cx::new(&mut h, 0, 0, 0),
                0xff939108,
                4,
                flash_storage::BASE + 4,
            ),
            Err("reconfiguring active DMA".into())
        );
        assert_eq!(rd(&mut bus, &mut h, 0x108), flash_storage::BASE);
        assert_eq!(h.ram[16], 0xff);
        let (d, at, t) = h.events[0];
        h.now = at;
        // Explicit disable stops the transfer and makes its deadline stale.
        wr(&mut bus, &mut h, 0x20, 0x10000);
        wr(&mut bus, &mut h, 4, 0);
        wr(&mut bus, &mut h, 0x20, 0x10001);
        wr(&mut bus, &mut h, 4, 1);
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert_eq!(h.ram[16], 0xff);
        let saved = bus.save();
        let (d, at, t) = h.events[1];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert_eq!(&h.ram[16..22], &[0, 1, 2, 3, 8, 9]);
        assert_eq!(&h.ram[26..32], &[10, 11, 16, 17, 18, 19]);
        assert_eq!(storage.lock().unwrap().session.reads.bytes, 12);
        assert_eq!(
            storage.lock().unwrap().session.reads.ranges,
            [(0, 4), (8, 12), (16, 20)]
        );
        assert_eq!(rd(&mut bus, &mut h, 8), 0);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 1);
        assert!(h.irq);
        wr(&mut bus, &mut h, 0x1c, 1); // High-half mask is required.
        assert!(h.irq);
        wr(&mut bus, &mut h, 0x1c, 0x10001);
        assert!(!h.irq);
        bus.restore(&saved).unwrap();
        assert_eq!(rd(&mut bus, &mut h, 8), 1);
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert!(h.irq);
    }
    #[test]
    fn zero_stride_source_fills_contiguous_rows() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            flash_storage::Storage::new((0..32).collect()).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            0xff939000,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nor(storage))),
        )
        .unwrap();
        let mut h = RecordingHost {
            ram: vec![0xff; 64],
            events: vec![],
            irq: false,
            ..RecordingHost::default()
        };
        h.ram[0..3].copy_from_slice(&[1, 2, 3]);
        // One 3-byte RAM row repeated five times into 15 contiguous bytes.
        for (o, v) in [
            (0x108, 0),
            (0x10c, 0),
            (0x110, 3),
            (0x114, 5),
            (0x11c, 16),
            (0x120, 3),
            (0x124, 3),
            (0x128, 5),
            (0x12c, 3),
            (0x130, 2),
            (0x10, 3),
            (0x20, 0x10001),
            (4, 1),
        ] {
            wr(&mut bus, &mut h, o, v);
        }
        let (d, at, t) = h.events[0];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert_eq!(&h.ram[16..31], &[1, 2, 3].repeat(5)[..]);
        assert_eq!(h.ram[31], 0xff);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 1);
    }
    fn setup_two_channels(bus: &mut TestBus, h: &mut RecordingHost) {
        for c in 0..2 {
            let b = 0x100 + c * 0x100;
            for (o, v) in [
                (8, flash_storage::BASE + c * 4),
                (0xc, 4),
                (0x10, 4),
                (0x14, 1),
                (0x1c, 16 + c * 8),
                (0x20, 4),
                (0x24, 4),
                (0x28, 1),
                (0x2c, if c == 0 { 3 } else { 5 }),
                (0x30, 2),
            ] {
                wr(bus, h, b + o, v);
            }
        }
        wr(bus, h, 0x10, 3);
    }
    fn two_channel_fixture() -> (TestBus, RecordingHost) {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            flash_storage::Storage::new((0..32).collect()).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            BASE,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nor(storage))),
        )
        .unwrap();
        let mut host = RecordingHost {
            ram: vec![0xff; 64],
            ..RecordingHost::default()
        };
        setup_two_channels(&mut bus, &mut host);
        wr(&mut bus, &mut host, 0x20, 0x30003);
        (bus, host)
    }
    fn check_shared_request_rmw(first_tick: u64, second_tick: u64) {
        let (mut bus, mut h) = two_channel_fixture();
        // Both CPUs read the shared request register before either writes.
        let first_request = rd(&mut bus, &mut h, 4);
        let second_request = rd(&mut bus, &mut h, 4);
        h.now = first_tick;
        wr(&mut bus, &mut h, 4, first_request | 1);
        h.now = second_tick;
        bus.write(
            &mut Cx::new(&mut h, 1, 0, 0),
            BASE + 4,
            4,
            second_request | 2,
        )
        .unwrap();
        for (device, at, token) in h.events.clone() {
            h.now = at;
            bus.event(&mut Cx::new(&mut h, 0, 0, 0), device, token)
                .unwrap();
        }
        assert_eq!(
            &h.ram[16..20],
            &[0, 1, 2, 3],
            "ticks {first_tick}/{second_tick}"
        );
        assert_eq!(&h.ram[24..28], &[4, 5, 6, 7]);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 3);
        assert!(h.irq);
        wr(&mut bus, &mut h, 0x1c, 0x10001);
        assert!(
            h.irq,
            "the other channel still has an unacknowledged completion"
        );
        wr(&mut bus, &mut h, 0x1c, 0x20002);
        assert!(!h.irq);
    }
    #[test]
    fn later_tick_request_rmw_preserves_both_accepted_transfers() {
        check_shared_request_rmw(100, 101);
    }
    #[test]
    fn same_tick_request_rmw_preserves_both_accepted_transfers() {
        check_shared_request_rmw(100, 100);
    }
    #[test]
    fn earlier_tick_request_rmw_preserves_both_accepted_transfers() {
        check_shared_request_rmw(101, 100);
    }
    #[test]
    fn request_reassertion_while_busy_is_refused_and_not_latched() {
        let (mut bus, mut h) = two_channel_fixture();
        wr(&mut bus, &mut h, 4, 1);
        wr(&mut bus, &mut h, 4, 0);
        assert_eq!(rd(&mut bus, &mut h, 4), 0);
        assert_eq!(
            bus.write(&mut Cx::new(&mut h, 0, 0, 0), BASE + 0x108, 4, 8),
            Err("reconfiguring active DMA".into())
        );
        // A checkpoint must preserve the accepted transfer independently of
        // the currently deasserted request register.
        let saved = bus.save();
        bus.restore(&saved).unwrap();
        // A new request edge while the channel is busy is unmodeled: it is
        // refused and leaves no request latched for a transfer never queued.
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        bus.write(&mut cx, BASE + 4, 4, 1).unwrap_err();
        assert!(cx.is_unmodeled());
        assert_eq!(rd(&mut bus, &mut h, 4), 0);
        assert_eq!(h.events.len(), 1);
        // The guest waits for the accepted transfer, which completes once.
        assert_eq!(rd(&mut bus, &mut h, 8), 1);
        let (device, at, token) = h.events[0];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), device, token)
            .unwrap();
        assert_eq!(rd(&mut bus, &mut h, 8), 0);
        assert_eq!(&h.ram[16..20], &[0, 1, 2, 3]);
        assert_eq!(&h.ram[20..24], &[0xff; 4]);
        assert_eq!(rd(&mut bus, &mut h, 0x108), flash_storage::BASE + 4);
        assert_eq!(rd(&mut bus, &mut h, 0x11c), 20);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 1);
        assert!(h.irq);
        // After completion, a request edge queues a real second transfer.
        wr(&mut bus, &mut h, 0x1c, 0x10001);
        wr(&mut bus, &mut h, 4, 1);
        assert_eq!(h.events.len(), 2);
        let (device, at, token) = h.events[1];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), device, token)
            .unwrap();
        assert_eq!(&h.ram[20..24], &[4, 5, 6, 7]);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 1);
    }
    #[test]
    fn restored_transfer_completes_with_its_request_deasserted() {
        let (mut bus, mut h) = two_channel_fixture();
        wr(&mut bus, &mut h, 4, 1);
        wr(&mut bus, &mut h, 4, 0);
        let saved = bus.save();
        bus.restore(&saved).unwrap();
        let (device, at, token) = h.events[0];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), device, token)
            .unwrap();
        assert_eq!(&h.ram[16..20], &[0, 1, 2, 3]);
        assert_eq!(rd(&mut bus, &mut h, 4), 0);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 1);
        assert!(h.irq);
    }
    #[test]
    fn explicit_stop_cancels_accepted_transfer_after_request_deassertion() {
        for (offset, value) in [(0, 0), (0x20, 0x10000)] {
            let (mut bus, mut h) = two_channel_fixture();
            wr(&mut bus, &mut h, 4, 1);
            wr(&mut bus, &mut h, 4, 0);
            wr(&mut bus, &mut h, offset, value);
            let (device, at, token) = h.events[0];
            h.now = at;
            bus.event(&mut Cx::new(&mut h, 0, 0, 0), device, token)
                .unwrap();
            assert_eq!(&h.ram[16..20], &[0xff; 4]);
            assert_eq!(rd(&mut bus, &mut h, 0x18), 0);
            assert!(!h.irq);
        }
    }
    #[test]
    fn an_older_start_write_preserves_a_request_from_a_later_tick() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            flash_storage::Storage::new((0..32).collect()).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            BASE,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nor(storage))),
        )
        .unwrap();
        let mut h = RecordingHost {
            ram: vec![0xff; 64],
            ..RecordingHost::default()
        };
        setup_two_channels(&mut bus, &mut h);
        wr(&mut bus, &mut h, 0x20, 0x30003);
        wr(&mut bus, &mut h, 4, 1);
        let (device, at, token) = h.events[0];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, device), device, token)
            .unwrap();

        h.now = 2_900;
        let saved_start = rd(&mut bus, &mut h, 4);
        assert_eq!(saved_start, 1);
        h.now = 3_000;
        bus.write(&mut Cx::new(&mut h, 1, 0, 0), BASE + 4, 4, 3)
            .unwrap();
        h.now = 2_901;
        assert_eq!(rd(&mut bus, &mut h, 4), 3);
        wr(&mut bus, &mut h, 4, saved_start);

        let (device, at, token) = h.events[1];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, device), device, token)
            .unwrap();
        assert_eq!(&h.ram[24..28], &[4, 5, 6, 7]);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 3);
    }
    #[test]
    fn two_core_stop_rmw_replay_does_not_restart_disabled_channels() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            flash_storage::Storage::new((0..32).collect()).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            0xff939000,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nor(storage.clone()))),
        )
        .unwrap();
        let mut h = RecordingHost {
            ram: vec![0xff; 64],
            events: vec![],
            irq: false,
            ..RecordingHost::default()
        };
        setup_two_channels(&mut bus, &mut h);
        wr(&mut bus, &mut h, 0x20, 0x30003);
        wr(&mut bus, &mut h, 4, 3);
        for (d, at, t) in h.events.clone() {
            h.now = at;
            bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        }
        assert_eq!(&h.ram[16..20], &[0, 1, 2, 3]);
        assert_eq!(&h.ram[24..28], &[4, 5, 6, 7]);
        let old_start = rd(&mut bus, &mut h, 4);
        // Core1 saves a shared start word in1486f18, then core0 stops its
        // channel before that old word is written back. Original model fails
        // on the replayed channel0 bit despite this being a stop operation.
        bus.write(&mut Cx::new(&mut h, 1, 0x9ed60, 0), 0xff939020, 4, 0x20000)
            .unwrap();
        wr(&mut bus, &mut h, 0x20, 0x10000);
        wr(&mut bus, &mut h, 4, old_start & !1);
        bus.write(
            &mut Cx::new(&mut h, 1, 0x9ed60, 0),
            0xff939004,
            4,
            old_start & !2,
        )
        .unwrap();
        assert_eq!(rd(&mut bus, &mut h, 4), 0);
        assert_eq!(rd(&mut bus, &mut h, 8), 0);
        assert_eq!(h.events.len(), 2);
        assert!(storage.lock().unwrap().session.controller_complete);
        // A stale disabled bit must not suppress a concurrent valid start.
        wr(&mut bus, &mut h, 0x1c, 0x30003);
        wr(&mut bus, &mut h, 0x20, 0x10001);
        wr(&mut bus, &mut h, 4, 3);
        assert_eq!(rd(&mut bus, &mut h, 4), 1);
        assert_eq!(rd(&mut bus, &mut h, 8), 1);
        assert_eq!(h.events.len(), 3);
        let (d, at, t) = h.events[2];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert_eq!(&h.ram[20..24], &[4, 5, 6, 7]);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 1);
        assert!(h.irq);
    }
    #[test]
    fn serial_nand_channel_copies_with_the_reset_mode_word() {
        let mut image = vec![0xff; 0x20000];
        image[0x10000..0x10004].copy_from_slice(&[1, 2, 3, 4]);
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            crate::nand_storage::NandStorage::new(image).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            0xff939000,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nand(storage))),
        )
        .unwrap();
        let mut h = RecordingHost {
            ram: vec![0; 32],
            events: vec![],
            irq: false,
            ..RecordingHost::default()
        };
        // One 4-byte row from flash offset 0x10000 to RAM 8; +0x2c is never written.
        for (o, v) in [
            (0x108, flash_storage::BASE + 0x10000),
            (0x10c, 4),
            (0x110, 4),
            (0x114, 1),
            (0x11c, 8),
            (0x120, 4),
            (0x124, 4),
            (0x128, 1),
            (0x130, 2),
            (0x10, 3),
            (0x20, 0x10001),
            (4, 1),
        ] {
            wr(&mut bus, &mut h, o, v);
        }
        let (d, at, t) = h.events[0];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert_eq!(&h.ram[8..12], &[1, 2, 3, 4]);
        assert_eq!(rd(&mut bus, &mut h, 0x18), 1);
    }
    #[test]
    fn serial_nand_aperture_dma_loads_the_program_buffer() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            crate::nand_storage::NandStorage::new(vec![0xff; 0x20000]).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            0xff939000,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nand(
                storage.clone(),
            ))),
        )
        .unwrap();
        let mut h = RecordingHost {
            ram: vec![0; 32],
            events: vec![],
            irq: false,
            ..RecordingHost::default()
        };
        h.ram[4..8].copy_from_slice(&[9, 8, 7, 6]);
        // One 4-byte row from RAM 4 to window offset 8.
        for (o, v) in [
            (0x108, 4),
            (0x10c, 4),
            (0x110, 4),
            (0x114, 1),
            (0x11c, flash_storage::BASE + 8),
            (0x120, 4),
            (0x124, 4),
            (0x128, 1),
            (0x130, 2),
            (0x10, 3),
            (0x20, 0x10001),
            (4, 1),
        ] {
            wr(&mut bus, &mut h, o, v);
        }
        let (d, at, t) = h.events[0];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        let mut nand = storage.lock().unwrap();
        nand.session.write_enable = true;
        nand.execute_program(0).unwrap();
        assert_eq!(
            nand.read(6, 8).unwrap(),
            [0xff, 0xff, 9, 8, 7, 6, 0xff, 0xff]
        );
    }
    #[test]
    fn disable_cancels_deadline_and_stale_start_is_not_latched() {
        let storage = std::sync::Arc::new(std::sync::Mutex::new(
            flash_storage::Storage::new((0..32).collect()).unwrap(),
        ));
        let mut bus = TestBus::default();
        bus.register(
            0xff939000,
            0x1000,
            Box::new(Dma::new(crate::flash_storage::Medium::Nor(storage.clone()))),
        )
        .unwrap();
        let mut h = RecordingHost {
            ram: vec![0xff; 64],
            events: vec![],
            irq: false,
            ..RecordingHost::default()
        };
        setup_two_channels(&mut bus, &mut h);
        wr(&mut bus, &mut h, 0x20, 0x10001);
        wr(&mut bus, &mut h, 4, 1);
        let (d, at, t) = h.events[0];
        h.now = at;
        wr(&mut bus, &mut h, 0x20, 0x10000);
        wr(&mut bus, &mut h, 4, 1);
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert_eq!(&h.ram[16..20], &[0xff; 4]);
        assert!(!h.irq);
        assert!(!storage.lock().unwrap().session.controller_complete);
        wr(&mut bus, &mut h, 0x20, 0x10001);
        assert_eq!(h.events.len(), 1);
        assert_eq!(rd(&mut bus, &mut h, 4), 0);
        wr(&mut bus, &mut h, 4, 1);
        let saved = bus.save();
        bus.restore(&saved).unwrap();
        let (d, at, t) = h.events[1];
        h.now = at;
        bus.event(&mut Cx::new(&mut h, 0, 0, 0), d, t).unwrap();
        assert_eq!(&h.ram[16..20], &[0, 1, 2, 3]);
        assert!(h.irq);
        assert!(storage.lock().unwrap().session.controller_complete);
    }
}
