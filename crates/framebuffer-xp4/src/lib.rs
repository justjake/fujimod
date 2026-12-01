//! XP4 LCDC framebuffer decoding without timing or device effects.
use fujimod_framebuffer::{
    Layer, Output,
    raster::{PixelOrder, Plane},
};
/// Selected by the processor graph; no implicit pixel-format fallback.
#[derive(Clone, Copy, Debug)]
pub enum Picture {
    /// Memory bytes alpha, blue, green, red; straight alpha over the video.
    /// An X-T3 5.11 shows the ARGB word 0xff2080e0 stored by the CPU as pink
    /// (2026-11-11), and 0xff000000 and 0x80000000 not at all
    /// while 0xff101010 only tints the live view (aspect ratio bands,
    /// 2026-11-12): the lowest byte is alpha and the highest red.
    Abgr8888Straight,
}
/// Explicit linear video transport; hardware packing is not inferred from RAM.
#[derive(Clone, Copy, Debug)]
pub enum Video {
    YyCbCr422,
}
/// The overlay plane (enable bit 8), composed above the video and below the
/// picture with one alpha for the whole plane. Its registers repeat the video
/// plane's 0x34 bytes lower; +0x160 holds the plane's alpha. The words between
/// its geometry and its alpha (+0x154..+0x15c), like the video plane's
/// +0x188..+0x190, are not read.
#[derive(Clone, Copy, Debug)]
pub enum Overlay {
    /// Format 0: 4:2:2 pixel pairs, each the little-endian word
    /// `Cr << 24 | Cb << 16 | Y1 << 8 | Y0`.
    YyCbCr422,
}
/// The plane transports a processor graph declares. An enabled plane without
/// one refuses.
#[derive(Clone, Copy, Debug, Default)]
pub struct Layouts {
    pub picture: Option<Picture>,
    pub overlay: Option<Overlay>,
    pub video: Option<Video>,
}
impl Layouts {
    pub fn any(&self) -> bool {
        self.picture.is_some() || self.overlay.is_some() || self.video.is_some()
    }
}
pub const BASES: [u64; 2] = [0xfff7a000, 0xfffa9000];
pub const REGISTER_BYTES: usize = 0x1a0;
/// Planes by enable bit, bottom to top.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Video,
    Overlay,
    Picture,
}
const PLANES: [(u32, Kind); 3] = [(4, Kind::Video), (8, Kind::Overlay), (12, Kind::Picture)];
struct Decoder<'a> {
    regs: &'a [u32],
    layouts: Layouts,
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
    /// modeled, so no frame is published for it. The same holds for an
    /// overlay window past the panel.
    ///
    /// A video window that starts on the panel is cut at the panel's edge.
    /// Playing a 16:9 movie, the 5.11 firmware centers it in its 480-line
    /// window: the 720x405 picture sits at the top of a 720x480 buffer, shown
    /// at 1:1 from y 37 = (480 - 405) / 2. The 37 rows past the panel are the
    /// unused bottom of that buffer, below the picture.
    fn plane(&self, kind: Kind, width: u32, height: u32) -> Result<Option<Plane>, String> {
        let (address, stride, geometry, order, alpha) = match kind {
            Kind::Video | Kind::Overlay => {
                let (base, declared) = if kind == Kind::Video {
                    (0x164, self.layouts.video.is_some())
                } else {
                    (0x130, self.layouts.overlay.is_some())
                };
                // The word after the address holds the pitch in bits 0-11,
                // the format in bits 16 and 20 and the packing in bits 24-25.
                // Only format 0 with packing 0 is modeled.
                let word = self.r(base + 8);
                if declared && self.r(base) <= 3 && word & !0x100_0fff == 0 && word >> 24 == 1 {
                    // The X-T4 2.12 sets this field to 1 on the rear screen's
                    // video and overlay planes (and bit 24 of +0x19c) after a
                    // VIEW MODE press and leaves the planes enabled; its flush
                    // toggles the field between 0 and 1 together with a
                    // one-unit move of the plane's start. What 1 does to the
                    // pixels is not measured, so no frame is published, as
                    // for a window past the panel.
                    return Ok(None);
                }
                if !declared || self.r(base) > 3 || word & !0xfff != 0 {
                    return Err(if kind == Kind::Video {
                        "Unsupported XP4 LCDC video transport/address/packing".into()
                    } else {
                        "Unsupported XP4 LCDC overlay transport/address/format".into()
                    });
                }
                let alpha = if kind == Kind::Video {
                    255
                } else {
                    let alpha = self.r(0x160);
                    if alpha > 0xff {
                        return Err("Unsupported XP4 LCDC overlay alpha bits".into());
                    }
                    alpha as u8
                };
                // 010ed130 writes descriptor+1ea (pitch in pixels) /4 to +16c.
                // This selected packed422 transport therefore consumes 8 bytes
                // per pitch unit, unlike the raw BGRA plane's pixel pitch at+50.
                // The overlay's pitch counts 4 pixels too.
                (
                    ((u64::from(self.r(base))) << 32) | u64::from(self.r(base + 4)),
                    (self.r(base + 8) & 0xfff) * 8,
                    base + 0xc,
                    PixelOrder::YyCbCr,
                    alpha,
                )
            }
            Kind::Picture => {
                let source = (u64::from(self.r(0x40)) << 32) | u64::from(self.r(0x44));
                let alternate = (u64::from(self.r(0x48)) << 32) | u64::from(self.r(0x4c));
                if self.layouts.picture.is_none() || self.r(0x40) > 3 || source != alternate {
                    return Err("Unsupported XP4 LCDC alternate picture selection".into());
                }
                if self.r(0x50) & !0xfff != 0x10000 {
                    return Err("Unsupported XP4 LCDC raw picture mode".into());
                }
                (
                    source,
                    (self.r(0x50) & 0xfff) * 4,
                    0x54,
                    PixelOrder::Abgr,
                    255,
                )
            }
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
        let (w, h) = if kind == Kind::Video && x < width && y < height {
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
            plane_alpha: alpha,
        }))
    }
}
pub fn decode(regs: &[u32], layouts: Layouts) -> Result<Option<Output>, String> {
    if regs.len() < REGISTER_BYTES / 4 {
        return Err("XP4 display register snapshot is truncated".into());
    }
    if regs[1] != 1 {
        return Ok(None);
    }
    let d = Decoder { regs, layouts };
    let enable = d.r(8);
    if enable & !0x11110 != 0 {
        return Err("Unsupported XP4 LCDC active layer selection".into());
    }
    let width = d.r(0x14) & 0x3fff;
    let height = d.r(0x20) & 0x1fff;
    fujimod_framebuffer::pixel_bytes(width, height)?;
    let mut layers = vec![];
    for (bit, kind) in PLANES {
        if enable & (1 << bit) != 0 {
            let Some(plane) = d.plane(kind, width, height)? else {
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
    const PICTURE: Layouts = Layouts {
        picture: Some(Picture::Abgr8888Straight),
        overlay: None,
        video: None,
    };
    const VIDEO: Layouts = Layouts {
        picture: None,
        overlay: None,
        video: Some(Video::YyCbCr422),
    };
    const ALL: Layouts = Layouts {
        picture: Some(Picture::Abgr8888Straight),
        overlay: Some(Overlay::YyCbCr422),
        video: Some(Video::YyCbCr422),
    };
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
        let out = decode(&regs, PICTURE).unwrap().unwrap();
        assert_eq!(out.layers[0].id, "12");
        let rgba = out
            .render(|a, n| {
                assert_eq!((a, n), (16, 8));
                Ok(vec![255, 30, 20, 10, 255, 50, 40, 30])
            })
            .unwrap();
        assert_eq!(&rgba[..8], &[10, 20, 30, 255, 10, 20, 30, 255]);
        regs[8 / 4] |= 2;
        assert!(decode(&regs, PICTURE).is_err());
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
        assert!(decode(&regs, PICTURE).unwrap().is_none());
        regs[0x50 / 4] = 0x102d0;
        regs[0x54 / 4] = 0x1e002d0;
        regs[0x5c / 4] = 0x1e002d0;
        let out = decode(&regs, PICTURE).unwrap().unwrap();
        assert_eq!((out.width, out.height, out.layers.len()), (720, 480, 1));
        regs[0x60 / 4] = 0;
        assert!(decode(&regs, PICTURE).is_err());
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
        let out = decode(&regs, ALL).unwrap().unwrap();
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
        let out = decode(&regs, VIDEO).unwrap().unwrap();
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
        let mut packed = regs.clone();
        packed[0x16c / 4] |= 1 << 24;
        assert!(decode(&packed, VIDEO).unwrap().is_none());
        regs[0x174 / 4] = 480 << 16;
        assert!(decode(&regs, VIDEO).unwrap().is_none());
    }
    /// A `width` x 1 panel showing only the overlay: `pixels` source pixels
    /// at 0x300 in one row, at 1:1, opaque.
    fn overlay(width: u32, pixels: u32) -> Vec<u32> {
        let mut regs = vec![0; REGISTER_BYTES / 4];
        for (o, v) in [
            (4, 1),
            (8, 0x100),
            (0x14, width),
            (0x20, 1),
            (0x134, 0x300),
            (0x138, pixels.div_ceil(4)),
            (0x13c, 0x10000 | pixels),
            (0x144, 0x10000 | pixels),
            (0x148, 0x1000_1000),
            (0x160, 0xff),
        ] {
            regs[o / 4] = v;
        }
        regs
    }
    /// Format 0 pairs as the CPU stores them: `Cr << 24 | Cb << 16 | Y1 << 8 | Y0`.
    fn pairs(pairs: &[[u8; 3]]) -> Vec<u8> {
        pairs
            .iter()
            .flat_map(|&[y, cb, cr]| {
                (u32::from(cr) << 24 | u32::from(cb) << 16 | u32::from(y) << 8 | u32::from(y))
                    .to_le_bytes()
            })
            .collect()
    }
    /// Camera runs on an X-T4 2.12 (2026-11-29), shooting mode with the
    /// overlay plane enabled: standard color bars stored as format 0 pairs
    /// showed white, yellow, cyan, green, magenta, red, blue and black.
    #[test]
    fn overlay_format_0_pairs_show_the_color_bars_the_camera_showed() {
        let bars = [
            ([235, 128, 128], [1, 1, 1]),
            ([210, 16, 146], [1, 1, 0]),
            ([170, 166, 16], [0, 1, 1]),
            ([145, 54, 34], [0, 1, 0]),
            ([106, 202, 222], [1, 0, 1]),
            ([81, 90, 240], [1, 0, 0]),
            ([41, 240, 110], [0, 0, 1]),
            ([16, 128, 128], [0, 0, 0]),
        ];
        let regs = overlay(16, 16);
        let out = decode(&regs, ALL).unwrap().unwrap();
        assert_eq!(out.layers.len(), 1);
        assert_eq!(out.layers[0].id, "8");
        assert_eq!(out.layers[0].plane.stride, 32);
        let memory = pairs(&bars.map(|(pair, _)| pair));
        let rgba = out
            .render(|a, n| {
                assert_eq!(a, 0x300);
                Ok(memory[..n].to_vec())
            })
            .unwrap();
        for (bar, (_, lit)) in bars.iter().enumerate() {
            for pixel in [2 * bar, 2 * bar + 1] {
                let rgb = &rgba[4 * pixel..4 * pixel + 3];
                let shown = rgb.iter().zip(lit).all(|(&c, &on)| match on {
                    1 => c >= 230,
                    _ => c <= 25,
                });
                assert!(shown, "bar {bar}: {rgb:?}");
            }
        }
        assert!(
            decode(
                &regs,
                Layouts {
                    overlay: None,
                    ..ALL
                }
            )
            .unwrap_err()
            .contains("overlay")
        );
    }
    /// Camera runs on an X-T4 2.12 (2026-11-29): the overlay plane showed
    /// above the live view and below the OSD, whose pixels covered it.
    /// Alpha 0x80 at +0x160 blended the whole plane about half over the live
    /// view; 0xff showed it opaque.
    #[test]
    fn overlay_composes_above_video_and_below_picture_with_one_alpha() {
        let mut regs = overlay(4, 2);
        for (o, v) in [
            (8, 0x1110),
            (0x44, 0x100),
            (0x4c, 0x100),
            (0x50, 0x10004),
            (0x54, 0x10004),
            (0x5c, 0x10004),
            (0x60, 0x1000_1000),
            (0x168, 0x200),
            (0x16c, 1),
            (0x170, 0x10004),
            (0x178, 0x10004),
            (0x17c, 0x1000_1000),
        ] {
            regs[o / 4] = v;
        }
        let shown = |regs: &[u32]| {
            let out = decode(regs, ALL).unwrap().unwrap();
            let ids: Vec<_> = out.layers.iter().map(|l| l.id.as_str()).collect();
            assert_eq!(ids, ["4", "8", "12"]);
            let rgba = out
                .render(|a, n| {
                    let bytes = match a {
                        // Picture: transparent but for one opaque red pixel.
                        0x100 => [[0; 4], [255, 0, 0, 255], [0; 4], [0; 4]].concat(),
                        // Gray live view.
                        0x200 => [128; 8].to_vec(),
                        // A white overlay pair.
                        0x300 => pairs(&[[235, 128, 128]]),
                        _ => unreachable!(),
                    };
                    Ok(bytes[..n].to_vec())
                })
                .unwrap();
            let pixels = rgba.as_chunks::<4>().0.iter();
            pixels.map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>()
        };
        let gray = shown(&regs)[3];
        assert!(
            (120..140).contains(&gray[0]) && gray[1] == gray[0],
            "{gray:?}"
        );
        // Opaque: white, the OSD's red over the overlay, then the live view.
        let red = [255, 0, 0];
        assert_eq!(shown(&regs), [[255; 3], red, gray, gray]);
        regs[0x160 / 4] = 0x80;
        let half = shown(&regs)[0];
        assert!(half[0] > gray[0] + 50 && half[0] < 255 - 50, "{half:?}");
        assert_eq!(shown(&regs)[1..], [red, gray, gray]);
        regs[0x160 / 4] = 0;
        assert_eq!(shown(&regs)[0], gray);
    }
    /// Camera runs on an X-T4 2.12 (2026-11-29): steps 0x800 showed the
    /// overlay at twice its size; 0x1000 is 1:1.
    #[test]
    fn overlay_steps_scale_by_nearest_source_pixels() {
        let mut regs = overlay(4, 2);
        regs[0x20 / 4] = 2;
        regs[0x144 / 4] = 0x20004;
        regs[0x148 / 4] = 0x0800_0800;
        let out = decode(&regs, ALL).unwrap().unwrap();
        let rgba = out
            .render(|_, n| Ok(vec![16, 235, 128, 128][..n].to_vec()))
            .unwrap();
        let red: Vec<_> = rgba.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        assert_eq!(red, [0, 0, 255, 255].repeat(2));
        regs[0x144 / 4] = 0x20005;
        assert!(
            decode(&regs, ALL).is_err(),
            "a fifth column reads past the source"
        );
    }
    /// Format 3 (4 bytes a pixel) showed no alpha per pixel in any packing on
    /// the camera and is not modeled; neither are formats 1 and 2, other
    /// packings, a crop or phase, or alpha bits above the low byte. A window
    /// past the panel publishes no frame.
    #[test]
    fn overlay_settings_outside_the_camera_runs_refuse() {
        let regs = overlay(4, 2);
        assert!(decode(&regs, ALL).unwrap().is_some());
        for (o, v) in [
            (0x138, 0x0010_0001),
            (0x138, 0x0001_0001),
            (0x138, 0x0011_0001),
            (0x138, 0x0200_0001),
            (0x138, 0x0300_0001),
            (0x130, 4),
            (0x134, 0x302),
            (0x14c, 2),
            (0x150, 1 << 16),
            (0x160, 0x1ff),
            (0x148, 0),
        ] {
            let mut regs = regs.clone();
            regs[o / 4] = v;
            assert!(decode(&regs, ALL).is_err(), "{o:x}={v:x}");
        }
        let mut past = regs.clone();
        past[0x140 / 4] = 3;
        assert!(decode(&past, ALL).unwrap().is_none());
        let mut packed = regs.clone();
        packed[0x138 / 4] |= 1 << 24;
        assert!(decode(&packed, ALL).unwrap().is_none());
    }
}
