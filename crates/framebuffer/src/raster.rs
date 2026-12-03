//! Linear DMA planes, Q12 sampling and pixel composition.
//! A register model must explicitly select a transport and its geometry.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PixelOrder {
    Rgba,
    Bgra,
    Argb,
    Abgr,
    /// Packed 4:2:2 transport, two luma then Cb/Cr.
    YyCbCr,
    /// 8-bit 4:2:0 luma with an interleaved Cb/Cr plane of the same byte stride.
    Nv12 {
        chroma_address: u64,
    },
    /// The XP5 OSD converter's run-length lines: each line in its own slot of `stride` bytes,
    /// 5-byte records (A, B, G, R, run - 1) whose runs add up to the line's width. Rows are
    /// expanded when they are captured.
    RunLength,
}
impl PixelOrder {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "rgba" => Ok(Self::Rgba),
            "bgra" => Ok(Self::Bgra),
            "argb" => Ok(Self::Argb),
            "abgr" => Ok(Self::Abgr),
            _ => Err(format!("unsupported raw pixel order {s:?}")),
        }
    }
    fn rgba(self, b: &[u8]) -> [u8; 4] {
        match self {
            Self::Rgba => [b[0], b[1], b[2], b[3]],
            Self::Bgra => [b[2], b[1], b[0], b[3]],
            Self::Argb => [b[1], b[2], b[3], b[0]],
            Self::Abgr => [b[3], b[2], b[1], b[0]],
            // Captured rows are already expanded to RGBA.
            Self::RunLength => [b[0], b[1], b[2], b[3]],
            Self::YyCbCr | Self::Nv12 { .. } => {
                let y = (b[0] as i32 - 16).max(0) * 298;
                let cb = b[1] as i32 - 128;
                let cr = b[2] as i32 - 128;
                let c = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
                [
                    c(y + 409 * cr),
                    c(y - 100 * cb - 208 * cr),
                    c(y + 516 * cb),
                    255,
                ]
            }
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alpha {
    #[default]
    Straight,
    Premultiplied,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub address: u64,
    pub stride: u32,
    pub source_x: u32,
    pub source_y: u32,
    pub source_width: u32,
    pub source_height: u32,
    /// Stock Q12 sampling increments; raw diagnostic fixtures use extents.
    pub sampling: Option<[u32; 2]>,
    pub work_x: u32,
    pub work_y: u32,
    pub work_width: u32,
    pub work_height: u32,
    pub order: PixelOrder,
    pub alpha: Alpha,
    /// One alpha for the whole plane, applied on top of each pixel's own
    /// alpha. 255 leaves the pixels' alpha unchanged.
    pub plane_alpha: u8,
}
/// Rows captured at the existing scanout phase, before any host composition.
#[derive(PartialEq)]
pub struct Snapshot {
    plane: Plane,
    row_bytes: usize,
    pixels: Vec<u8>,
}
impl Snapshot {
    fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.pixels.chunks_exact(self.row_bytes.max(1))
    }
    /// Whether both snapshots compose to the same pixels: the same geometry,
    /// format and captured bytes, wherever in memory the rows were read.
    pub fn composes_like(&self, other: &Self) -> bool {
        let unplaced = |s: &Self| Plane {
            address: 0,
            ..s.plane
        };
        unplaced(self) == unplaced(other)
            && self.row_bytes == other.row_bytes
            && self.pixels == other.pixels
    }
}
pub fn capture(
    mut read: impl FnMut(u64, usize) -> Result<Vec<u8>, String>,
    p: Plane,
    width: u32,
    height: u32,
) -> Result<Snapshot, String> {
    capture_into(
        |address, out| {
            let bytes = read(address, out.len())?;
            if bytes.len() != out.len() {
                return Err("short scanout DMA row".into());
            }
            out.copy_from_slice(&bytes);
            Ok(())
        },
        p,
        width,
        height,
    )
}

/// Capture sampled rows into one owned buffer, reading directly into each row.
pub fn capture_into(
    mut read: impl FnMut(u64, &mut [u8]) -> Result<(), String>,
    p: Plane,
    width: u32,
    height: u32,
) -> Result<Snapshot, String> {
    if p.source_width == 0 || p.source_height == 0 || p.work_width == 0 || p.work_height == 0 {
        return Ok(Snapshot {
            plane: p,
            row_bytes: 0,
            pixels: Vec::new(),
        });
    }
    if p.source_width > 8192
        || p.source_height > 8192
        || p.work_width > 8192
        || p.work_height > 8192
    {
        return Err("OSD extent exceeds8192".into());
    }
    let yuv = matches!(p.order, PixelOrder::YyCbCr | PixelOrder::Nv12 { .. });
    let run_length = matches!(p.order, PixelOrder::RunLength);
    if run_length && (p.source_x != 0 || p.stride == 0 || !p.stride.is_multiple_of(4)) {
        return Err("a run-length OSD plane is read from column 0 in whole 4-byte slots".into());
    }
    let row_start = if yuv { p.source_x & !1 } else { p.source_x };
    let row_end = if yuv {
        (p.source_x + p.source_width + 1) & !1
    } else if run_length {
        // A line's records cover the whole line: read its whole slot.
        p.stride / 4
    } else {
        p.source_x + p.source_width
    };
    let bpp = match p.order {
        PixelOrder::Nv12 { .. } => 1,
        PixelOrder::YyCbCr => 2,
        _ => 4,
    };
    if row_end as usize * bpp > p.stride as usize {
        return Err("OSD row exceeds programmed stride".into());
    }
    let rows = if width == 0 {
        p.work_y..p.work_y
    } else {
        p.work_y..p.work_y.saturating_add(p.work_height).min(height)
    };
    let columns = (row_end - row_start) as usize;
    let nv12 = matches!(p.order, PixelOrder::Nv12 { .. });
    let row_bytes = columns * if nv12 { 2 } else { bpp };
    let mut pixels = vec![0; rows.len() * row_bytes];
    if !pixels.is_empty()
        && !nv12
        && !run_length
        && row_start == 0
        && row_bytes == p.stride as usize
        && p.sampling
            .map_or(p.source_height == p.work_height, |q| q[1] == 4096)
    {
        let start = p
            .address
            .checked_add(u64::from(p.source_y) * u64::from(p.stride));
        // A host may support each row but refuse a transfer across a bank boundary.
        if let Some(start) = start
            && read(start, &mut pixels).is_ok()
        {
            return Ok(Snapshot {
                plane: p,
                row_bytes,
                pixels,
            });
        }
    }
    let mut luma = vec![0; if nv12 { columns } else { 0 }];
    let mut chroma = vec![0; luma.len()];
    for (y, row) in rows.zip(pixels.chunks_exact_mut(row_bytes)) {
        let sy = p.source_y
            + p.sampling.map_or_else(
                || (y - p.work_y) * p.source_height / p.work_height,
                |q| (y - p.work_y) * q[1] / 4096,
            );
        let address = p
            .address
            .checked_add(sy as u64 * p.stride as u64)
            .and_then(|a| a.checked_add(row_start as u64 * bpp as u64))
            .ok_or("OSD DMA overflow")?;
        if let PixelOrder::Nv12 { chroma_address } = p.order {
            read(address, &mut luma)?;
            let chroma_at = chroma_address
                .checked_add(u64::from(sy / 2) * u64::from(p.stride))
                .and_then(|a| a.checked_add(u64::from(row_start)))
                .ok_or("chroma DMA overflow")?;
            read(chroma_at, &mut chroma)?;
            // The compositor consumes a packed 4:2:2 row. Every pair in
            // this row uses the chroma pair from its 2x2 source block.
            let pairs = luma
                .as_chunks::<2>()
                .0
                .iter()
                .zip(chroma.as_chunks::<2>().0);
            for ((y, c), packed) in pairs.zip(row.as_chunks_mut::<4>().0) {
                *packed = [y[0], y[1], c[0], c[1]];
            }
        } else {
            read(address, row)?;
            if run_length {
                // The slot holds the line's records; the compositor takes pixels.
                let expanded = expand_runs(row, columns);
                row.copy_from_slice(&expanded);
            }
        }
    }
    Ok(Snapshot {
        plane: p,
        row_bytes,
        pixels,
    })
}
#[inline(always)]
fn div255(n: u32) -> u8 {
    // Bit-exact for every n in 0..=65534 (max blended numerator here is 255*255+127 = 65152).
    ((n + 1 + (n >> 8)) >> 8) as u8
}

#[inline(always)]
fn unpack_rgba<const ORDER: u8>(b: [u8; 4]) -> [u8; 4] {
    match ORDER {
        0 => [b[0], b[1], b[2], b[3]], // Rgba
        1 => [b[2], b[1], b[0], b[3]], // Bgra
        2 => [b[1], b[2], b[3], b[0]], // Argb
        _ => [b[3], b[2], b[1], b[0]], // Abgr
    }
}

#[inline(always)]
fn blend_pixel<const ORDER: u8, const PREMUL: bool>(src: [u8; 4], out: &mut [u8; 4]) {
    let color = unpack_rgba::<ORDER>(src);
    let alpha = color[3];
    if !PREMUL {
        if alpha == 0 {
            out[3] = 255;
        } else if alpha == 255 {
            *out = color;
        } else {
            let a = u32::from(alpha);
            let inv = 255 - a;
            out[0] = div255(u32::from(color[0]) * a + u32::from(out[0]) * inv + 127);
            out[1] = div255(u32::from(color[1]) * a + u32::from(out[1]) * inv + 127);
            out[2] = div255(u32::from(color[2]) * a + u32::from(out[2]) * inv + 127);
            out[3] = 255;
        }
    } else if alpha != 0 {
        if alpha == 255 {
            *out = [color[0], color[1], color[2], 255];
        } else {
            let inv = 255 - u32::from(alpha);
            out[0] = color[0].saturating_add(div255(u32::from(out[0]) * inv));
            out[1] = color[1].saturating_add(div255(u32::from(out[1]) * inv));
            out[2] = color[2].saturating_add(div255(u32::from(out[2]) * inv));
            out[3] = 255;
        }
    }
}

const OPAQUE_ALPHA_4PX: u128 =
    u128::from_ne_bytes([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]);

fn composite_unscaled_rgb<const ORDER: u8, const PREMUL: bool>(
    s: &Snapshot,
    width: usize,
    work_x: usize,
    work_y: usize,
    shown: usize,
    rgba: &mut [u8],
) {
    let output_rows = rgba.chunks_exact_mut(width * 4).skip(work_y);
    let output_span = work_x * 4..(work_x + shown) * 4;
    let src_bytes = shown * 4;
    for (row, output) in s.rows().zip(output_rows) {
        let (src_blocks, src_rem) = row[..src_bytes].as_chunks::<16>();
        let (dst_blocks, dst_rem) = output[output_span.clone()].as_chunks_mut::<16>();
        for (src16, dst16) in src_blocks.iter().zip(dst_blocks) {
            if u128::from_ne_bytes(*src16) == 0 {
                if !PREMUL {
                    let v = u128::from_ne_bytes(*dst16) | OPAQUE_ALPHA_4PX;
                    *dst16 = v.to_ne_bytes();
                }
                continue;
            }
            let (s4, _) = src16.as_chunks::<4>();
            let (d4, _) = dst16.as_chunks_mut::<4>();
            blend_pixel::<ORDER, PREMUL>(s4[0], &mut d4[0]);
            blend_pixel::<ORDER, PREMUL>(s4[1], &mut d4[1]);
            blend_pixel::<ORDER, PREMUL>(s4[2], &mut d4[2]);
            blend_pixel::<ORDER, PREMUL>(s4[3], &mut d4[3]);
        }
        let (src_tail, _) = src_rem.as_chunks::<4>();
        let (dst_tail, _) = dst_rem.as_chunks_mut::<4>();
        for (&src, dst) in src_tail.iter().zip(dst_tail) {
            blend_pixel::<ORDER, PREMUL>(src, dst);
        }
    }
}

/// One run-length OSD line as RGBA pixels, `width` of them. Records are (A, B, G, R, run - 1);
/// pixels the records do not reach (a short or zero line) are transparent, and runs past the
/// width are cut.
pub fn expand_runs(line: &[u8], width: usize) -> Vec<u8> {
    let mut out = vec![0u8; width * 4];
    let mut x = 0usize;
    for record in line.as_chunks::<5>().0 {
        if x >= width {
            break;
        }
        let [a, b, g, r, run] = *record;
        let end = (x + run as usize + 1).min(width);
        for pixel in out[x * 4..end * 4].as_chunks_mut::<4>().0 {
            *pixel = [r, g, b, a];
        }
        x = end;
    }
    out
}

/// Same nearest-neighbor pixels, alpha law and row order as live scanout.
pub fn composite_snapshot(
    s: &Snapshot,
    width: u32,
    height: u32,
    rgba: &mut [u8],
) -> Result<(), String> {
    if rgba.len() != width as usize * height as usize * 4 {
        return Err("OSD canvas extent mismatch".into());
    }
    let p = s.plane;
    let yuv = matches!(p.order, PixelOrder::YyCbCr | PixelOrder::Nv12 { .. });
    let shown_width = p.work_width.min(width) as usize;
    if yuv
        && p.plane_alpha == 255
        && p.sampling.is_none_or(|q| q[0] == 4096)
        && p.source_x == 0
        && p.work_x == 0
        && p.work_y == 0
        && p.source_width == p.work_width
        && shown_width != 0
        && shown_width.is_multiple_of(2)
    {
        // Packed 4:2:2 pairs share chroma and replace both pixels at full
        // opacity. Unscaled scanout needs neither coordinate nor blend math.
        let mut previous: Option<(&[u8], &[u8])> = None;
        for (row, output) in s.rows().zip(rgba.chunks_exact_mut(width as usize * 4)) {
            let row = &row[..shown_width * 2];
            let output = &mut output[..shown_width * 4];
            if let Some((previous_row, pixels)) = previous
                && previous_row == row
            {
                output.copy_from_slice(pixels);
            } else {
                for (pair, pixels) in row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(output.as_chunks_mut::<8>().0)
                {
                    let [left, right, cb_u8, cr_u8] = *pair;
                    let cb = i32::from(cb_u8) - 128;
                    let cr = i32::from(cr_u8) - 128;
                    let r_off = 409 * cr + 128;
                    let g_off = -100 * cb - 208 * cr + 128;
                    let b_off = 516 * cb + 128;
                    let y0 = (i32::from(left) - 16).max(0) * 298;
                    let y1 = (i32::from(right) - 16).max(0) * 298;
                    *pixels = [
                        ((y0 + r_off) >> 8).clamp(0, 255) as u8,
                        ((y0 + g_off) >> 8).clamp(0, 255) as u8,
                        ((y0 + b_off) >> 8).clamp(0, 255) as u8,
                        255,
                        ((y1 + r_off) >> 8).clamp(0, 255) as u8,
                        ((y1 + g_off) >> 8).clamp(0, 255) as u8,
                        ((y1 + b_off) >> 8).clamp(0, 255) as u8,
                        255,
                    ];
                }
            }
            previous = Some((row, output));
        }
        return Ok(());
    }
    let end = p.work_x.saturating_add(p.work_width).min(width);
    if s.pixels.is_empty() || p.work_x >= end {
        return Ok(());
    }
    // The unscaled fast path blends as `blend` does for an opaque plane; a
    // plane-wide alpha (`plane_alpha`) takes the general path below.
    if !yuv
        && p.plane_alpha == 255
        && p.sampling.is_none_or(|q| q[0] == 4096)
        && p.source_width == p.work_width
    {
        let shown = (end - p.work_x) as usize;
        let wx = p.work_x as usize;
        let wy = p.work_y as usize;
        let w = width as usize;
        match (p.order, p.alpha) {
            // Run-length rows are expanded to RGBA when they are captured.
            (PixelOrder::Rgba | PixelOrder::RunLength, Alpha::Straight) => {
                composite_unscaled_rgb::<0, false>(s, w, wx, wy, shown, rgba)
            }
            // Run-length rows are expanded to RGBA when they are captured.
            (PixelOrder::Rgba | PixelOrder::RunLength, Alpha::Premultiplied) => {
                composite_unscaled_rgb::<0, true>(s, w, wx, wy, shown, rgba)
            }
            (PixelOrder::Bgra, Alpha::Straight) => {
                composite_unscaled_rgb::<1, false>(s, w, wx, wy, shown, rgba)
            }
            (PixelOrder::Bgra, Alpha::Premultiplied) => {
                composite_unscaled_rgb::<1, true>(s, w, wx, wy, shown, rgba)
            }
            (PixelOrder::Argb, Alpha::Straight) => {
                composite_unscaled_rgb::<2, false>(s, w, wx, wy, shown, rgba)
            }
            (PixelOrder::Argb, Alpha::Premultiplied) => {
                composite_unscaled_rgb::<2, true>(s, w, wx, wy, shown, rgba)
            }
            (PixelOrder::Abgr, Alpha::Straight) => {
                composite_unscaled_rgb::<3, false>(s, w, wx, wy, shown, rgba)
            }
            (PixelOrder::Abgr, Alpha::Premultiplied) => {
                composite_unscaled_rgb::<3, true>(s, w, wx, wy, shown, rgba)
            }
            _ => unreachable!(),
        }
        return Ok(());
    }
    // Horizontal sampling is invariant across every captured row. Retain the
    // low bit of a cropped YUV column so it selects the correct luma.
    let source_phase = if yuv { p.source_x & 1 } else { 0 };
    let columns: Vec<_> = (0..end - p.work_x)
        .map(|x| {
            let sample = p
                .sampling
                .map_or_else(|| x * p.source_width / p.work_width, |q| x * q[0] / 4096);
            (sample + source_phase) as usize
        })
        .collect();
    let output_rows = rgba
        .chunks_exact_mut(width as usize * 4)
        .skip(p.work_y as usize);
    let output_span = p.work_x as usize * 4..end as usize * 4;
    for (row, output) in s.rows().zip(output_rows) {
        let (pixels, _) = output[output_span.clone()].as_chunks_mut::<4>();
        if yuv {
            for (&column, out) in columns.iter().zip(pixels) {
                let pair = (column & !1) * 2;
                let color = p
                    .order
                    .rgba(&[row[pair + (column & 1)], row[pair + 2], row[pair + 3]]);
                if p.plane_alpha == 255 {
                    *out = color;
                } else {
                    blend(out, color, Alpha::Straight, p.plane_alpha);
                }
            }
        } else {
            for (&column, out) in columns.iter().zip(pixels) {
                let offset = column * 4;
                blend(
                    out,
                    p.order.rgba(&row[offset..offset + 4]),
                    p.alpha,
                    p.plane_alpha,
                );
            }
        }
    }
    Ok(())
}
/// Over the canvas, with the plane's alpha applied on top of the pixel's
/// own. The result is opaque.
fn blend(out: &mut [u8; 4], color: [u8; 4], mode: Alpha, plane_alpha: u8) {
    let scale = |value: u8| ((u32::from(value) * u32::from(plane_alpha) + 127) / 255) as u8;
    match (mode, scale(color[3])) {
        (Alpha::Straight, 255) => *out = [color[0], color[1], color[2], 255],
        (Alpha::Straight, 0) => out[3] = 255,
        (Alpha::Straight, alpha) => {
            let a = u32::from(alpha);
            for n in 0..3 {
                out[n] =
                    ((u32::from(color[n]) * a + u32::from(out[n]) * (255 - a) + 127) / 255) as u8;
            }
            out[3] = 255;
        }
        // Premultiplied: zero alpha leaves the canvas untouched, and the
        // color is added over the attenuated background once.
        (Alpha::Premultiplied, 0) => {}
        (Alpha::Premultiplied, alpha) => {
            let a = u32::from(alpha);
            for n in 0..3 {
                let background = u32::from(out[n]) * (255 - a) / 255;
                out[n] = (u32::from(scale(color[n])) + background).min(255) as u8;
            }
            out[3] = 255;
        }
    }
}
pub fn composite(
    read: impl FnMut(u64, usize) -> Result<Vec<u8>, String>,
    plane: Plane,
    width: u32,
    height: u32,
    rgba: &mut [u8],
) -> Result<(), String> {
    composite_snapshot(&capture(read, plane, width, height)?, width, height, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_abgr_blends_only_inside_the_clipped_work_area() {
        let plane = Plane {
            address: 0,
            stride: 16,
            source_x: 1,
            source_y: 0,
            source_width: 3,
            source_height: 1,
            sampling: Some([2048, 4096]),
            work_x: 1,
            work_y: 1,
            work_width: 7,
            work_height: 1,
            order: PixelOrder::Abgr,
            alpha: Alpha::Straight,
            plane_alpha: 255,
        };
        let source = [
            [0, 0, 0, 0],
            [0, 20, 30, 40],
            [128, 50, 25, 10],
            [255, 180, 80, 20],
        ]
        .concat();
        let untouched = [20, 40, 60, 7];
        let mut canvas = untouched.repeat(7 * 3);
        composite(
            |address, size| Ok(source[address as usize..][..size].to_vec()),
            plane,
            7,
            3,
            &mut canvas,
        )
        .unwrap();
        assert_eq!(canvas[..28], untouched.repeat(7));
        assert_eq!(
            canvas[28..56],
            [
                untouched,
                [20, 40, 60, 255],
                [20, 40, 60, 255],
                [15, 32, 55, 255],
                [15, 32, 55, 255],
                [20, 80, 180, 255],
                [20, 80, 180, 255],
            ]
            .concat()
        );
        assert_eq!(canvas[56..], untouched.repeat(7));
    }

    #[test]
    fn premultiplied_osd_is_transparent_at_zero_alpha_and_blends_once() {
        let plane = Plane {
            address: 0,
            stride: 4,
            source_x: 0,
            source_y: 0,
            source_width: 1,
            source_height: 1,
            sampling: None,
            work_x: 0,
            work_y: 0,
            work_width: 1,
            work_height: 1,
            order: PixelOrder::Abgr,
            alpha: Alpha::Premultiplied,
            plane_alpha: 255,
        };
        for (source, background, expected) in [
            ([0, 3, 2, 1], [20, 100, 200, 10], [20, 100, 200, 10]),
            ([0x80, 64, 64, 64], [20, 100, 200, 255], [73, 113, 163, 255]),
            ([255, 3, 2, 1], [20, 100, 200, 255], [1, 2, 3, 255]),
            ([32, 3, 2, 255], [20, 100, 200, 255], [255, 89, 177, 255]),
        ] {
            let mut pixel = background;
            composite(|_, _| Ok(source.to_vec()), plane, 1, 1, &mut pixel).unwrap();
            assert_eq!(pixel, expected, "source ABGR: {source:?}");
        }
    }

    #[test]
    fn unscaled_opaque_yuv_matches_identity_sampling_with_clipping() {
        let rows = [
            [8, 235, 190, 64, 82, 120, 15, 218],
            [15, 16, 30, 211, 39, 70, 221, 29],
            [15, 16, 30, 211, 39, 70, 221, 29],
        ];
        let unscaled = Plane {
            address: 0,
            stride: 8,
            source_x: 0,
            source_y: 0,
            source_width: 4,
            source_height: 3,
            sampling: None,
            work_x: 0,
            work_y: 0,
            work_width: 4,
            work_height: 3,
            order: PixelOrder::YyCbCr,
            alpha: Alpha::Straight,
            plane_alpha: 255,
        };
        let read = |at: u64, bytes: usize| Ok(rows.as_flattened()[at as usize..][..bytes].to_vec());
        for (width, height) in [(2, 2), (3, 2), (4, 3), (6, 4)] {
            let mut fast = vec![64; (width * height * 4) as usize];
            let mut reference = fast.clone();
            composite(read, unscaled, width, height, &mut fast).unwrap();
            let sampled = Plane {
                // These steps select the same pixels at the fixture's size
                // while exercising the resampling path.
                sampling: Some([4097, 4096]),
                ..unscaled
            };
            composite(read, sampled, width, height, &mut reference).unwrap();
            assert_eq!(fast, reference);
        }
    }

    #[test]
    fn dense_capture_can_fall_back_to_individual_dma_rows() {
        let plane = Plane {
            address: 0,
            stride: 4,
            source_x: 0,
            source_y: 1,
            source_width: 1,
            source_height: 2,
            sampling: Some([4096, 4096]),
            work_x: 0,
            work_y: 0,
            work_width: 1,
            work_height: 2,
            order: PixelOrder::Bgra,
            alpha: Alpha::Straight,
            plane_alpha: 255,
        };
        let pixels = [0, 0, 0, 0, 15, 30, 90, 255, 45, 120, 60, 128];
        let read = |at: u64, out: &mut [u8]| {
            out.copy_from_slice(&pixels[at as usize..][..out.len()]);
            Ok(())
        };
        let mut reads = Vec::new();
        let captured = capture_into(
            |at, out| {
                reads.push((at, out.len()));
                read(at, out)
            },
            plane,
            1,
            2,
        )
        .unwrap();
        assert_eq!(reads, [(4, 8)]);
        let split = capture_into(
            |at, out| {
                if out.len() != 4 {
                    return Err("transfer crosses memory bank".into());
                }
                read(at, out)
            },
            plane,
            1,
            2,
        )
        .unwrap();
        assert!(captured == split);
        let mut rgba = [10, 20, 30, 0, 30, 40, 50, 0];
        composite_snapshot(&captured, 1, 2, &mut rgba).unwrap();
        assert_eq!(rgba, [90, 30, 15, 255, 45, 80, 47, 255]);
    }

    #[test]
    fn snapshots_compose_alike_wherever_their_rows_were_read() {
        let plane = Plane {
            address: 0,
            stride: 4,
            source_x: 0,
            source_y: 0,
            source_width: 1,
            source_height: 1,
            sampling: None,
            work_x: 0,
            work_y: 0,
            work_width: 1,
            work_height: 1,
            order: PixelOrder::Bgra,
            alpha: Alpha::Straight,
            plane_alpha: 255,
        };
        let memory = [15, 30, 90, 255, 15, 30, 90, 255, 15, 30, 91, 255];
        let at = |address| {
            let plane = Plane { address, ..plane };
            capture_into(
                |at, out| {
                    out.copy_from_slice(&memory[at as usize..][..out.len()]);
                    Ok(())
                },
                plane,
                1,
                1,
            )
            .unwrap()
        };
        assert!(at(0) != at(4));
        assert!(at(0).composes_like(&at(4)));
        assert!(!at(4).composes_like(&at(8)));
        let other_order = Snapshot {
            plane: Plane {
                order: PixelOrder::Rgba,
                ..at(0).plane
            },
            ..at(0)
        };
        assert!(!at(0).composes_like(&other_order));
    }

    #[test]
    fn plane_alpha_blends_opaque_pixels_and_scales_pixel_alpha() {
        // A white 4:2:2 pair, and a red A,B,G,R pixel with alpha 128.
        let white = [235, 235, 128, 128];
        let plane = |order, plane_alpha| Plane {
            address: 0,
            stride: 8,
            source_x: 0,
            source_y: 0,
            source_width: 2,
            source_height: 1,
            sampling: None,
            work_x: 0,
            work_y: 0,
            work_width: 2,
            work_height: 1,
            order,
            alpha: Alpha::Straight,
            plane_alpha,
        };
        let blend = |order, alpha, bytes: [u8; 4]| {
            let mut rgba = [0, 0, 0, 255].repeat(2);
            let read = |_: u64, n: usize| Ok(bytes.repeat(2)[..n].to_vec());
            composite(read, plane(order, alpha), 2, 1, &mut rgba).unwrap();
            rgba
        };
        assert_eq!(
            blend(PixelOrder::YyCbCr, 255, white)[..4],
            [255, 255, 255, 255]
        );
        assert_eq!(
            blend(PixelOrder::YyCbCr, 128, white)[..4],
            [128, 128, 128, 255]
        );
        assert_eq!(blend(PixelOrder::YyCbCr, 0, white)[..4], [0, 0, 0, 255]);
        let red = [128, 0, 0, 255];
        assert_eq!(blend(PixelOrder::Abgr, 255, red)[..4], [128, 0, 0, 255]);
        assert_eq!(blend(PixelOrder::Abgr, 128, red)[..4], [64, 0, 0, 255]);
    }

    #[test]
    fn div255_is_bit_exact_for_all_blended_numerators() {
        for n in 0u32..=65534 {
            assert_eq!(div255(n), (n / 255) as u8, "mismatch at {n}");
        }
    }
}
