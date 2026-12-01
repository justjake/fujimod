//! XP4 LCDC framebuffer decoding without timing or device effects.
use fujimod_framebuffer::{
    Layer, Output,
    raster::{PixelOrder, Plane},
};
/// Selected by the processor graph; no implicit pixel-format fallback.
#[derive(Clone, Copy)]
pub enum Picture {
    /// Memory bytes alpha, blue, green, red; straight alpha over the video.
    /// An X-T3 5.11 shows the ARGB word 0xff2080e0 stored by the CPU as pink
    /// (2026-11-11), and 0xff000000 and 0x80000000 not at all
    /// while 0xff101010 only tints the live view (aspect ratio bands,
    /// 2026-11-12): the lowest byte is alpha and the highest red.
    Abgr8888Straight,
}
/// Explicit linear video transport; hardware packing is not inferred from RAM.
#[derive(Clone, Copy)]
pub enum Video {
    YyCbCr422,
}
pub const BASES: [u64; 2] = [0xfff7a000, 0xfffa9000];
pub const REGISTER_BYTES: usize = 0x1a0;
struct Decoder<'a> {
    regs: &'a [u32],
    picture: Option<Picture>,
    video: Option<Video>,
}
impl Decoder<'_> {
    fn r(&self, o: usize) -> u32 {
        self.regs[o / 4]
    }
    fn pair(&self, offset: usize, mask: u32) -> Result<(u32, u32), String> {
        let word = self.r(offset);
        if word & !(mask | mask << 16) != 0 {
            return Err("Unsupported XP4 LCDC geometry bits".into());
        }
        Ok((word & mask, word >> 16))
    }
    /// `None`: the layer's window lies outside the active area. The X-T3 5.11
    /// returns from the 1280x960 viewfinder to the 720x480 rear screen by
    /// re-timing the output and enabling the picture layer while that layer
    /// still holds the viewfinder's 1280x960 window; its next present writes
    /// the 720x480 window. What the panel shows for such a frame is not
    /// modeled, so no frame is published for it.
    ///
    /// A video window that starts on the panel is cut at the panel's edge.
    /// Playing a 16:9 movie, the 5.11 firmware centers it in its 480-line
    /// window: the 720x405 picture sits at the top of a 720x480 buffer, shown
    /// at 1:1 from y 37 = (480 - 405) / 2. The 37 rows past the panel are the
    /// unused bottom of that buffer, below the picture.
    fn plane(&self, video: bool, width: u32, height: u32) -> Result<Option<Plane>, String> {
        let (address, stride, geometry, order) = if video {
            if self.video.is_none() || self.r(0x164) > 3 || self.r(0x16c) & !0xfff != 0 {
                return Err("Unsupported XP4 LCDC video transport/address/packing".into());
            }
            // 010ed130 writes descriptor+1ea (pitch in pixels) /4 to +16c.
            // This selected packed422 transport therefore consumes 8 bytes
            // per pitch unit, unlike the raw BGRA plane's pixel pitch at+50.
            (
                ((u64::from(self.r(0x164))) << 32) | u64::from(self.r(0x168)),
                (self.r(0x16c) & 0xfff) * 8,
                0x170,
                PixelOrder::YyCbCr,
            )
        } else {
            let source = (u64::from(self.r(0x40)) << 32) | u64::from(self.r(0x44));
            let alternate = (u64::from(self.r(0x48)) << 32) | u64::from(self.r(0x4c));
            if self.picture.is_none() || self.r(0x40) > 3 || source != alternate {
                return Err("Unsupported XP4 LCDC alternate picture selection".into());
            }
            if self.r(0x50) & !0xfff != 0x10000 {
                return Err("Unsupported XP4 LCDC raw picture mode".into());
            }
            (source, (self.r(0x50) & 0xfff) * 4, 0x54, PixelOrder::Abgr)
        };
        if self.r(geometry + 0x10) != 0 || self.r(geometry + 0x14) != 0 {
            return Err("Unsupported XP4 LCDC picture crop or fractional phase".into());
        }
        let (sw, sh) = self.pair(geometry, 0xfff)?;
        let (x, y) = self.pair(geometry + 4, 0x1fff)?;
        let (w, h) = self.pair(geometry + 8, 0xfff)?;
        let (dx, dy) = self.pair(geometry + 12, 0x7fff)?;
        if sw == 0
            || sh == 0
            || w == 0
            || h == 0
            || dx == 0
            || dy == 0
            || address == 0
            || address & 3 != 0
            || (((w - 1) * dx) >> 12) >= sw
            || (((h - 1) * dy) >> 12) >= sh
        {
            return Err("Invalid XP4 LCDC picture geometry/address".into());
        }
        let (w, h) = if video && x < width && y < height {
            (w.min(width - x), h.min(height - y))
        } else {
            (w, h)
        };
        if x + w > width || y + h > height {
            return Ok(None);
        }
        Ok(Some(Plane {
            address,
            stride,
            source_x: 0,
            source_y: 0,
            source_width: sw,
            source_height: sh,
            sampling: Some([dx, dy]),
            work_x: x,
            work_y: y,
            work_width: w,
            work_height: h,
            order,
            alpha: Default::default(),
        }))
    }
}
pub fn decode(
    regs: &[u32],
    picture: Option<Picture>,
    video: Option<Video>,
) -> Result<Option<Output>, String> {
    if regs.len() < REGISTER_BYTES / 4 {
        return Err("XP4 display register snapshot is truncated".into());
    }
    if regs[1] != 1 {
        return Ok(None);
    }
    let d = Decoder {
        regs,
        picture,
        video,
    };
    let enable = d.r(8);
    if enable & !0x11010 != 0 {
        return Err("Unsupported XP4 LCDC active layer selection".into());
    }
    let width = d.r(0x14) & 0x3fff;
    let height = d.r(0x20) & 0x1fff;
    fujimod_framebuffer::pixel_bytes(width, height)?;
    let mut layers = vec![];
    for (bit, video) in [(4, true), (12, false)] {
        if enable & (1 << bit) != 0 {
            let Some(plane) = d.plane(video, width, height)? else {
                return Ok(None);
            };
            layers.push(Layer {
                id: bit.to_string(),
                plane,
            });
        }
    }
    Ok((!layers.is_empty()).then_some(Output {
        width,
        height,
        layers,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raw_plane_preserves_stride_scaling_and_alpha() {
        let mut regs = vec![0; REGISTER_BYTES / 4];
        for (o, v) in [
            (4, 1),
            (8, 0x1000),
            (0x14, 4),
            (0x20, 2),
            (0x44, 16),
            (0x4c, 16),
            (0x50, 0x10002),
            (0x54, 0x10002),
            (0x5c, 0x20004),
            (0x60, 0x8000800),
        ] {
            regs[o / 4] = v;
        }
        let out = decode(&regs, Some(Picture::Abgr8888Straight), None)
            .unwrap()
            .unwrap();
        assert_eq!(out.layers[0].id, "12");
        let rgba = out
            .render(|a, n| {
                assert_eq!((a, n), (16, 8));
                Ok(vec![255, 30, 20, 10, 255, 50, 40, 30])
            })
            .unwrap();
        assert_eq!(&rgba[..8], &[10, 20, 30, 255, 10, 20, 30, 255]);
        regs[8 / 4] |= 2;
        assert!(decode(&regs, Some(Picture::Abgr8888Straight), None).is_err());
    }
    /// Strict X-T3 5.11 board, VIEW MODE from EVF ONLY back to the rear screen
    /// (2026-11-12, stock firmware without mods): the output is
    /// re-timed to 720x480 and the picture layer enabled while the layer still
    /// holds the viewfinder's 1280x960 window. No frame is published for it;
    /// the 720x480 window the next present writes is scanned again.
    #[test]
    fn a_layer_window_left_from_the_viewfinder_publishes_no_frame() {
        let mut regs = vec![0; REGISTER_BYTES / 4];
        for (o, v) in [
            (4, 1),
            (8, 0x11000),
            (0x14, 0x302d0),
            (0x20, 0x201e0),
            (0x44, 0x4bfd000),
            (0x4c, 0x4bfd000),
            (0x50, 0x10500),
            (0x54, 0x3c00500),
            (0x5c, 0x3c00500),
            (0x60, 0x10001000),
        ] {
            regs[o / 4] = v;
        }
        let picture = Some(Picture::Abgr8888Straight);
        assert!(decode(&regs, picture, None).unwrap().is_none());
        regs[0x50 / 4] = 0x102d0;
        regs[0x54 / 4] = 0x1e002d0;
        regs[0x5c / 4] = 0x1e002d0;
        let out = decode(&regs, picture, None).unwrap().unwrap();
        assert_eq!((out.width, out.height, out.layers.len()), (720, 480, 1));
        regs[0x60 / 4] = 0;
        assert!(decode(&regs, picture, None).is_err());
    }
    /// Camera runs on an X-T3 5.11: CPU words stored in the LCD picture
    /// plane over the REC live view. A test rectangle (2026-11-11) showed ARGB
    /// 0xff2080e0 as solid pink; aspect ratio bands drawn by a mod
    /// (2026-11-12) left 0xff000000 and 0x80000000 bands invisible
    /// and drew 0xff101010 bands as a faint tint, not black.
    #[test]
    fn cpu_argb_words_show_as_the_camera_showed_them_over_the_live_view() {
        let mut regs = vec![0; REGISTER_BYTES / 4];
        for (o, v) in [
            (4, 1),
            (8, 0x1010),
            (0x14, 4),
            (0x20, 1),
            (0x44, 16),
            (0x4c, 16),
            (0x50, 0x10004),
            (0x54, 0x10004),
            (0x5c, 0x10004),
            (0x60, 0x10001000),
            (0x168, 0x100),
            (0x16c, 1),
            (0x170, 0x10004),
            (0x178, 0x10004),
            (0x17c, 0x10001000),
        ] {
            regs[o / 4] = v;
        }
        let out = decode(
            &regs,
            Some(Picture::Abgr8888Straight),
            Some(Video::YyCbCr422),
        )
        .unwrap()
        .unwrap();
        let words: [u32; 4] = [0xff2080e0, 0xff000000, 0x80000000, 0xff101010];
        let rgba = out
            .render(|a, n| {
                Ok(if a == 16 {
                    words.iter().flat_map(|w| w.to_le_bytes()).collect()
                } else {
                    // Gray live view: luma 128 with neutral chroma.
                    [128, 128, 128, 128].repeat(n / 4)
                })
            })
            .unwrap();
        let pixel = |i: usize| [rgba[4 * i], rgba[4 * i + 1], rgba[4 * i + 2]];
        let gray = pixel(1);
        assert!(gray[0] > 100 && gray[0] == gray[1] && gray[1] == gray[2]);
        let pink = pixel(0);
        assert!(pink[0] > 220 && pink[2] > 100 && pink[1] < 60, "{pink:?}");
        assert_eq!(pixel(2), gray);
        let tint = pixel(3);
        assert!(
            tint[0] > gray[0] && tint[1] < gray[1] && tint[1] > gray[1] - 20,
            "{tint:?}"
        );
    }
    /// X-T3 5.11 playing a 1920x1080 movie on the 720x480 rear screen: the
    /// video window is the whole 720x480 buffer at 1:1 from y 37, and the
    /// panel scans its rows 0 to 442. A video window starting past the panel,
    /// and a picture window past the panel, still publish no frame.
    #[test]
    fn a_video_window_past_the_panel_is_cut_at_its_edge() {
        let mut regs = vec![0; REGISTER_BYTES / 4];
        for (o, v) in [
            (4, 1),
            (8, 0x10),
            (0x14, 720),
            (0x20, 480),
            (0x168, 0x2b46_5000),
            (0x16c, 0xb8),
            (0x170, 0x1e0_02d0),
            (0x174, 0x25_0000),
            (0x178, 0x1e0_02d0),
            (0x17c, 0x1000_1000),
        ] {
            regs[o / 4] = v;
        }
        let out = decode(&regs, None, Some(Video::YyCbCr422))
            .unwrap()
            .unwrap();
        let p = &out.layers[0].plane;
        assert_eq!(out.layers[0].id, "4");
        assert_eq!(
            (p.work_x, p.work_y, p.work_width, p.work_height),
            (0, 37, 720, 443)
        );
        assert_eq!(
            (p.source_width, p.source_height, p.stride),
            (720, 480, 0xb8 * 8)
        );
        let rgba = out
            .render(|a, n| {
                assert!(a >= 0x2b46_5000);
                Ok([128, 128, 128, 128].repeat(n / 4))
            })
            .unwrap();
        assert_eq!(rgba.len(), 720 * 480 * 4);
        // Red of column 0: black above the window, gray on it to the last row.
        let row = |y: usize| rgba[4 * 720 * y];
        assert_eq!(row(36), 0);
        assert!(row(37) > 100 && row(479) == row(37));
        regs[0x174 / 4] = 480 << 16;
        let video = Some(Video::YyCbCr422);
        assert!(decode(&regs, None, video).unwrap().is_none());
    }
}
