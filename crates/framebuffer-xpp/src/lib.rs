//! X-Processor Pro framebuffer composition from a read-only register snapshot.
use fujimod_framebuffer::raster::{self, PixelOrder, Plane};
use std::collections::BTreeMap;
use std::sync::Arc;
pub const CONTROL: u64 = 0x000;
/// +0x000 bit 0 enables the output and its video plane, bit 2 the OSD layer group.
pub const VIDEO_ENABLE: u32 = 1 << 0;
pub const OSD_ENABLE: u32 = 1 << 2;
pub const VIDEO_FORMAT: u64 = 0x010;
pub const PACKED_422: u32 = 0x333;
pub const OUTPUT_SIZE: u64 = 0x014;
pub const VIDEO_SIZE: u64 = 0x02c;
pub const VIDEO_BUFFER: u64 = 0x030;
/// OSD group mode, low 3 bits. X-T20 and X-T2 firmware write 1; the X-T20
/// 2.11 output-off path clears these bits like the other group mode fields.
/// Other modes are not modeled.
pub const GROUP_MODE: u64 = 0x200;
pub const GROUP_MODE_STOCK: u32 = 1;
/// OSD window enables and window map. Bit `4 * k` enables window k. The high
/// halfword is the window map: nibble i names the window in slot i, and slot 0
/// is the top. With the X-T20 2.11's own map, window 0 is above window 1.
pub const WINDOW_ENABLE: u64 = 0x20c;
pub const LAYER_ORIGIN: u64 = 0x210;
pub const LAYER_SIZE: u64 = 0x220;
pub const LAYER_BUFFER: u64 = 0x230;
/// Window k's row skip in pixels: its rows are `width + skip` pixels apart.
pub const ROW_SKIP: u64 = 0x320;

pub const BASES: [u64; 2] = [0xfff59000, 0xfff64000];
pub fn register_ranges(output: usize) -> Result<Vec<(u64, usize)>, String> {
    let b = *BASES.get(output).ok_or("Unknown XPP output")?;
    Ok(vec![(b, 0x34), (b + 0x200, 0x40), (b + ROW_SKIP, 0x10)])
}
pub const REGISTER_BYTES: usize = ROW_SKIP as usize + 0x10;
/// Bytes and geometry that determine the rendered pixels.
#[derive(PartialEq)]
pub struct Capture {
    width: u32,
    height: u32,
    video: Option<raster::Snapshot>,
    layers: Vec<Layer>,
}

/// One OSD window, `rows` rows of `width` pixels whose starts are `stride`
/// pixels apart.
#[derive(PartialEq)]
struct Layer {
    width: usize,
    stride: usize,
    rows: usize,
    pixels: Arc<Vec<u8>>,
}

pub struct Decoder<'a> {
    pub words: &'a BTreeMap<u64, u32>,
}
impl Decoder<'_> {
    fn word(&self, o: u64) -> u32 {
        self.words.get(&o).copied().unwrap_or(0)
    }
    /// `(width, height)` of a size word, or `None` for unsupported bits.
    pub fn extent(word: u32) -> Option<(u32, u32)> {
        (word & 0xf000_f000 == 0).then_some(((word >> 16) + 1, (word & 0xfff) + 1))
    }
    /// Whether the video plane is shown. A plane whose words are all zero
    /// (format, size and buffer) is not yet programmed: the firmware enables
    /// the output (0x1010101) before REC sets it up.
    pub fn video_shown(&self) -> bool {
        self.word(CONTROL) & VIDEO_ENABLE != 0
            && (self.word(VIDEO_FORMAT) != 0
                || self.word(VIDEO_SIZE) != 0
                || self.word(VIDEO_BUFFER) != 0)
    }
    /// The enabled OSD windows as bit k for window k, or none while the OSD
    /// group is off.
    pub fn layers_shown(&self) -> u32 {
        if self.word(CONTROL) & OSD_ENABLE == 0 {
            return 0;
        }
        let enable = self.word(WINDOW_ENABLE);
        (0..4)
            .filter(|k| enable & 1 << (4 * k) != 0)
            .fold(0, |bits, k| bits | 1 << k)
    }
    /// The shown windows from the bottom up. Windows the map names come in
    /// map order, slot 0 last (on top). An enabled window the map doesn't
    /// name goes beneath them in window order; that case has not been seen
    /// on a camera. `None` for map nibbles past window 3.
    fn window_order(&self) -> Option<Vec<usize>> {
        let shown = self.layers_shown();
        let map = self.word(WINDOW_ENABLE) >> 16;
        let mut top_down = Vec::new();
        for slot in 0..4 {
            let window = (map >> (4 * slot) & 0xf) as usize;
            if window > 3 {
                return None;
            }
            if shown & 1 << window != 0 && !top_down.contains(&window) {
                top_down.push(window);
            }
        }
        for window in 0..4 {
            if shown & 1 << window != 0 && !top_down.contains(&window) {
                top_down.push(window);
            }
        }
        top_down.reverse();
        Some(top_down)
    }
    /// Composite the video layer and the enabled OSD layers; `Ok(None)` when
    /// no layer is enabled.
    ///
    /// The output size (+0x014) is the active area the panel reads each frame.
    /// A plane larger than it shows its top-left part: rows and columns past the
    /// active area are not fetched. The X-T20 2.11 VIEW MODE switch from the EVF
    /// back to the rear screen produces this: the firmware writes the rear
    /// screen's timing (720 x 480) and re-enables the OSD group in one step,
    /// while the plane sizes still hold the EVF's 1024 x 768 (OSD) and
    /// 1024 x 682 (video) until its next commit, and a frame is scanned in
    /// between. The law is inferred from that sequence, not measured on the
    /// panel.
    // Err(()) only says the layer setup is unsupported; callers fall back without a reason.
    #[allow(clippy::result_unit_err)]
    pub fn compose(
        &self,
        mut read: impl FnMut(u64, usize) -> Result<Vec<u8>, String>,
    ) -> Result<Option<(u32, u32, Vec<u8>, u64)>, ()> {
        let Some((capture, top)) =
            self.capture(None, |address, len, _| read(address, len).map(Some))?
        else {
            return Ok(None);
        };
        Ok(Some((
            capture.width,
            capture.height,
            capture.render()?,
            top,
        )))
    }

    /// Sample the planes once. The reported source address is separate from
    /// the pixel inputs so a buffer flip can reuse identical rendered pixels.
    /// The reader can return `None` after matching a supplied previous span.
    #[allow(clippy::result_unit_err)]
    pub fn capture(
        &self,
        previous: Option<&Capture>,
        mut read: impl FnMut(u64, usize, Option<&[u8]>) -> Result<Option<Vec<u8>>, String>,
    ) -> Result<Option<(Capture, u64)>, ()> {
        let video = self.video_shown();
        let enable = self.layers_shown();
        if enable == 0 && !video {
            return Ok(None);
        }
        if enable != 0 && self.word(GROUP_MODE) & 7 != GROUP_MODE_STOCK {
            return Err(());
        }
        let order = self.window_order().ok_or(())?;
        let (width, height) = Self::extent(self.word(OUTPUT_SIZE)).ok_or(())?;
        let mut capture = Capture {
            width,
            height,
            video: None,
            layers: Vec::new(),
        };
        let mut top = 0;
        if video {
            let (w, h) = Self::extent(self.word(VIDEO_SIZE)).ok_or(())?;
            let buffer = u64::from(self.word(VIDEO_BUFFER));
            // The video path can be on with no plane committed: the X-T20's
            // update page switches bit 2 of +0x000 on while +0x02c and +0x030
            // both stay zero, and the layers then compose over black. A plane
            // with only one of them set is still refused.
            // A plane larger than the output is clipped to the output's active
            // area (see `compose`).
            let committed = self.word(VIDEO_SIZE) != 0 || buffer != 0;
            if committed && (self.word(VIDEO_FORMAT) != PACKED_422 || w & 1 != 0 || buffer & 3 != 0)
            {
                return Err(());
            }
            if committed {
                let plane = Plane {
                    address: 0,
                    stride: w * 2,
                    source_x: 0,
                    source_y: 0,
                    source_width: w,
                    source_height: h,
                    sampling: None,
                    work_x: 0,
                    work_y: 0,
                    work_width: w,
                    work_height: h,
                    order: PixelOrder::YyCbCr,
                    alpha: Default::default(),
                    plane_alpha: 255,
                };
                capture.video = Some(
                    raster::capture(
                        |offset, count| {
                            read(buffer + offset, count, None)?
                                .ok_or_else(|| "missing video plane bytes".into())
                        },
                        plane,
                        width,
                        height,
                    )
                    .map_err(|_| ())?,
                );
                top = buffer;
            }
        }
        for layer in order {
            let at = |offset: u64| offset + 4 * layer as u64;
            let (w, h) = Self::extent(self.word(at(LAYER_SIZE))).ok_or(())?;
            let buffer = u64::from(self.word(at(LAYER_BUFFER)));
            if self.word(at(LAYER_ORIGIN)) != 0 || buffer & 3 != 0 {
                return Err(());
            }
            let width = w as usize;
            let stride = width + self.word(at(ROW_SKIP)) as usize;
            let rows = h.min(height) as usize;
            let len = (stride * (rows - 1) + width) * 4;
            let previous = previous
                .and_then(|frame| frame.layers.get(capture.layers.len()))
                .map(|layer| &layer.pixels)
                .filter(|pixels| pixels.len() == len);
            let pixels = match read(buffer, len, previous.map(|pixels| pixels.as_slice()))
                .map_err(|_| ())?
            {
                Some(bytes) => Arc::new(bytes),
                None => previous.cloned().ok_or(())?,
            };
            capture.layers.push(Layer {
                width,
                stride,
                rows,
                pixels,
            });
            top = buffer;
        }
        Ok(Some((capture, top)))
    }
}

impl Capture {
    pub fn extent(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The composed picture as red, green, blue, alpha bytes: the video
    /// layer, then the OSD windows over it with straight alpha. Windows do
    /// not blend with each other: within a window's extent the windows below
    /// it are hidden, and its clear pixels show the video layer. An X-T20 2.11
    /// rear LCD (2026-12-05) with an opaque full-screen window 1 below a
    /// window 0 that covers the top rows shows the video layer, not window 1,
    /// through window 0's clear pixels. OSD buffers
    /// hold alpha, blue, green, red bytes. An X-T20 2.11 in REC (2026-12-03)
    /// stores its aperture readout, blue on the screen, as `[255, 255, 200,
    /// 140]`, a translucent shadow as `[86, 0, 0, 0]`, and translucent grey
    /// as `[106, 118, 118, 118]`, whose colour above its alpha rules out
    /// premultiplied pixels.
    #[allow(clippy::result_unit_err)]
    pub fn render(&self) -> Result<Vec<u8>, ()> {
        let (width, height) = self.extent();
        let mut rgba = vec![0; width as usize * height as usize * 4];
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        if let Some(video) = &self.video {
            raster::composite_snapshot(video, width, height, &mut rgba).map_err(|_| ())?;
        }
        // The video-only picture, restored under each window that covers a
        // lower one.
        let base = (self.layers.len() > 1).then(|| rgba.clone());
        for (n, layer) in self.layers.iter().enumerate() {
            let shown_w = layer.width.min(width as usize);
            for y in 0..layer.rows {
                let row = &layer.pixels[y * layer.stride * 4..][..shown_w * 4];
                let at = y * width as usize * 4;
                let line = &mut rgba[at..][..shown_w * 4];
                if let Some(base) = base.as_ref().filter(|_| n > 0) {
                    line.copy_from_slice(&base[at..][..shown_w * 4]);
                }
                let (source, tail) = row.as_chunks::<4>().0.as_chunks::<16>();
                let (destination, tail_out) = line.as_chunks_mut::<4>().0.as_chunks_mut::<16>();
                for (out, src) in destination.iter_mut().zip(source) {
                    if *src != [[0; 4]; 16] {
                        blend_osd(out, src);
                    }
                }
                blend_osd(tail_out, tail);
            }
        }
        Ok(rgba)
    }
}

/// Blend straight-alpha OSD pixels, stored alpha, blue, green, red, over
/// red, green, blue, alpha output pixels.
fn blend_osd(output: &mut [[u8; 4]], source: &[[u8; 4]]) {
    for (out, src) in output.iter_mut().zip(source) {
        let [alpha, blue, green, red] = *src;
        match alpha {
            0 => {}
            255 => *out = [red, green, blue, 255],
            _ => {
                let a = u32::from(alpha);
                for (n, value) in [red, green, blue].into_iter().enumerate() {
                    let value = u32::from(value) * a + u32::from(out[n]) * (255 - a);
                    out[n] = ((value + 127) / 255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [255, 255, 0, 0];
    const CLEAR: [u8; 4] = [0; 4];

    /// Compose a 2 x 2 output over black from `words` and OSD pixels stored
    /// at `ram[0..]`, as red, green, blue, alpha pixels.
    fn compose(words: &[(u64, u32)], ram: &[[u8; 4]]) -> Result<Vec<[u8; 4]>, ()> {
        let mut all: BTreeMap<u64, u32> = [
            (CONTROL, OSD_ENABLE),
            (OUTPUT_SIZE, 0x1_0001),
            (GROUP_MODE, 1),
        ]
        .into();
        all.extend(words.iter().copied());
        let bytes = ram.concat();
        let (_, _, rgba, _) = Decoder { words: &all }
            .compose(|address, len| Ok(bytes[address as usize..][..len].to_vec()))?
            .unwrap();
        Ok(rgba.as_chunks::<4>().0.to_vec())
    }

    #[test]
    fn the_window_map_orders_windows_and_a_window_hides_those_below_it() {
        // Window 0: 2 x 1 at 0, clear then red. Window 1: 2 x 2 opaque blue at 8.
        let ram = [CLEAR, RED, BLUE, BLUE, BLUE, BLUE];
        let windows = [
            (LAYER_SIZE, 0x1_0000),
            (LAYER_BUFFER, 0),
            (LAYER_SIZE + 4, 0x1_0001),
            (LAYER_BUFFER + 4, 8),
        ];
        let black = [0, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        // Window 0 in slot 0, on top. Its clear pixel shows the black
        // background, not window 1.
        let ordered = [&windows[..], &[(WINDOW_ENABLE, 0x0010_0011)]].concat();
        assert_eq!(
            compose(&ordered, &ram),
            Ok(vec![black, [255, 0, 0, 255], blue, blue])
        );
        // Slots 0 and 1 swapped: window 1 on top.
        let swapped = [&windows[..], &[(WINDOW_ENABLE, 0x0001_0011)]].concat();
        assert_eq!(compose(&swapped, &ram), Ok(vec![blue; 4]));
        // A map that names no window above 0 keeps window 0 on top.
        let zero = [&windows[..], &[(WINDOW_ENABLE, 0x11)]].concat();
        assert_eq!(compose(&zero, &ram), compose(&ordered, &ram));
        // Map nibbles past window 3 are not modeled.
        let bad = [&windows[..], &[(WINDOW_ENABLE, 0x0004_0011)]].concat();
        assert_eq!(compose(&bad, &ram), Err(()));
    }

    #[test]
    fn rows_are_width_plus_row_skip_pixels_apart() {
        // A 2 x 2 window with row skip 1: rows start 3 pixels apart.
        let ram = [RED, BLUE, CLEAR, BLUE, RED];
        let words = [
            (WINDOW_ENABLE, 1),
            (LAYER_SIZE, 0x1_0001),
            (LAYER_BUFFER, 0),
            (ROW_SKIP, 1),
        ];
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        assert_eq!(compose(&words, &ram), Ok(vec![red, blue, blue, red]));
    }

    #[test]
    fn windows_are_enabled_by_the_window_enable_word_in_the_stock_group_mode() {
        let ram = [RED; 4];
        let window = [(LAYER_SIZE, 0x1_0001), (LAYER_BUFFER, 0)];
        let red = [255, 0, 0, 255];
        let enabled = [&window[..], &[(WINDOW_ENABLE, 1)]].concat();
        assert_eq!(compose(&enabled, &ram), Ok(vec![red; 4]));
        // The group mode word does not enable windows.
        let all: BTreeMap<u64, u32> = [
            (CONTROL, OSD_ENABLE),
            (OUTPUT_SIZE, 0x1_0001),
            (GROUP_MODE, 3),
        ]
        .into();
        assert_eq!(Decoder { words: &all }.layers_shown(), 0);
        // Group modes other than 1 are not modeled.
        let mode_3 = [&enabled[..], &[(GROUP_MODE, 3)]].concat();
        assert_eq!(compose(&mode_3, &ram), Err(()));
    }

    #[test]
    fn osd_pixels_are_alpha_blue_green_red_with_straight_alpha() {
        // X-T20 2.11 REC samples over green: the blue aperture readout, a
        // translucent shadow and translucent grey.
        let mut out = [[0, 255, 0, 255]; 4];
        blend_osd(
            &mut out,
            &[
                [255, 255, 200, 140],
                [86, 0, 0, 0],
                [106, 118, 118, 118],
                [0, 9, 9, 9],
            ],
        );
        assert_eq!(
            out,
            [
                [140, 200, 255, 255],
                [0, 169, 0, 255],
                [49, 198, 49, 255],
                [0, 255, 0, 255]
            ]
        );
    }
}
