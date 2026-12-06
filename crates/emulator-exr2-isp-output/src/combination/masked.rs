//! Packed-422 mask blend, as the X-E2S computes it (camera, 2026-11-30 and
//! 2026-12-03): out = (s0 * 256 + (s1 - s0) * w + 128) >> 8 per byte, where w is
//! the 8-bit mask upsampled by 2 or 4 (control bits 12-13) with bilinear
//! interpolation, across first and then down, each cut to 8 bits. A mask byte
//! of 255 so leaves 1/256 of s0. Every raster starts at its address register; a
//! pixel pair's chroma takes its first pixel's weight.
//! The right and bottom edges interpolate toward the bytes after the mask.
//! The engine works in tiles as wide as the output window, and a tile fetches
//! the mask of the input window. Where a tile's last pixels need the mask byte
//! after that, they read the one 8 before it: stock's driver gives the last
//! strip of a wide picture an input window no wider than its output.
//! A third source and a mask at full scale were not measured and refuse.
use super::{Prepared, read_rows};
use fujimod_emulator_devices::Cx;
use fujimod_emulator_imaging::exr2_isp::dma::{MAX_BYTES, Raster};

pub(super) fn prepare(cx: &Cx<'_>, word: impl Fn(u16) -> u32) -> Result<Prepared, String> {
    let control = word(4);
    let source_count = match control & !0x3000 {
        0x23 => 2,
        _ => 0,
    };
    let scale = 1usize << ((control >> 12) & 3);
    let width = (word(0x38) & 8191) as usize;
    let height = (word(0x38) >> 16 & 8191) as usize;
    let input_window = (word(0x3c) & 1023) as usize;
    let output_window = (word(0x3c) >> 16 & 1023) as usize;
    let format = word(0xd0);
    let input_alignment = 1usize << (format >> 12 & 7);
    let output_alignment = 1usize << (format >> 28 & 7);
    if source_count == 0
        || !(scale == 2 || scale == 4)
        || width == 0
        || !width.is_multiple_of(2)
        || height == 0
        || !width.is_multiple_of(scale)
        || !height.is_multiple_of(scale)
        || word(0x38) & !0x1fff1fff != 0
        || word(0x3c) & !0x03ff03ff != 0
        || output_window == 0
        || input_window < output_window
        || format & !0x70007000 != 0
        || input_alignment > 16
        || output_alignment > 16
        || word(0x20) != 0
        || word(0x24) != 0
        || word(0x40) != 0
        || word(0x4c) != 0
    {
        let registers = [
            0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40, 0x4c,
            0xd0,
        ]
        .map(|offset| (offset, word(offset)));
        return Err(format!(
            "unsupported combination mask-blend format or geometry: control={control:#x} size={:#x} windows={:#x} format={format:#x} registers={registers:x?}",
            word(0x38),
            word(0x3c)
        ));
    }
    let raster = |offset: u16, width, height, units| -> Result<Raster, String> {
        let address = word(offset);
        let pitch = word(offset + 4);
        if address & !0x3fffffff != 0 || pitch & !0x7fff != 0 {
            return Err("invalid combination mask-blend address/pitch".into());
        }
        Ok(Raster {
            address: u64::from(address),
            width,
            height,
            pitch: pitch as usize * units,
        })
    };
    let destination = raster(0x30, width, height, 2)?;
    destination.validate(width * 2)?;
    if destination.pitch % output_alignment != 0 {
        return Err("misaligned combination mask-blend destination".into());
    }
    let mut sources = Vec::new();
    let mut bytes = width * height * 2;
    for offset in [0x10, 0x18, 0x20].into_iter().take(source_count) {
        let source = raster(offset, width, height, 2)?;
        if source.pitch % input_alignment != 0
            || source != destination
                && source.active_rows_overlap(width * 2, destination, width * 2)?
        {
            return Err("misaligned or partially overlapping combination mask-blend source".into());
        }
        bytes += width * height * 2;
        if bytes > MAX_BYTES {
            return Err("combination mask-blend staging exceeds bound".into());
        }
        sources.push(read_rows(cx, source, width * 2)?);
    }
    let mask_width = width / scale;
    let mask = raster(0x28, mask_width, height / scale, 1)?;
    if mask.active_rows_overlap(mask_width, destination, width * 2)? {
        return Err("combination blend mask overlaps destination".into());
    }
    bytes += mask_width * mask.height;
    if bytes > MAX_BYTES {
        return Err("combination blend mask staging exceeds bound".into());
    }
    mask.validate(mask_width)?;
    // The last pixels of each row and the last rows interpolate toward the
    // bytes after the mask, as the camera does: read two rows past it.
    let pitch = mask.pitch;
    let span = read_rows(
        cx,
        Raster {
            width: pitch,
            height: mask.height + 2,
            ..mask
        },
        pitch,
    )?;
    let fetched = input_window.div_ceil(scale).next_multiple_of(8);
    let sample = |u: usize, v: usize| -> usize { usize::from(span[v * pitch + u]) };
    let weight = |x: usize, y: usize| -> u16 {
        let (u, fu, v, fv) = (x / scale, x % scale, y / scale, y % scale);
        let right = if x % output_window / scale + 1 == fetched {
            u - 7
        } else {
            u + 1
        };
        let across = |v| (sample(u, v) * (scale - fu) + sample(right, v) * fu) / scale;
        ((across(v) * (scale - fv) + across(v + 1) * fv) / scale) as u16
    };
    let mut pixels = vec![0; width * height * 2];
    for y in 0..height {
        for x in (0..width).step_by(2) {
            for component in 0..4 {
                let offset = y * width * 2 + (x / 2) * 4 + component;
                let w = weight(x + usize::from(component == 1), y);
                pixels[offset] = ((u16::from(sources[0][offset]) * (256 - w)
                    + u16::from(sources[1][offset]) * w
                    + 128)
                    >> 8) as u8;
            }
        }
    }
    Ok(Prepared {
        destination,
        pixels,
        bytes,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;
    use std::collections::BTreeMap;
    pub(in super::super) fn fixture() -> (TestHost, BTreeMap<u16, u32>) {
        let mut host = TestHost::new();
        for y in 0..4 {
            host.ram[0x10000 + y * 16..0x10010 + y * 16].copy_from_slice(&[
                100, 200, 0, 255, 10, 20, 30, 40, 50, 60, 70, 80, 200, 100, 255, 0,
            ]);
            host.ram[0x20000 + y * 16..0x20010 + y * 16].copy_from_slice(&[
                20, 40, 200, 0, 100, 200, 250, 10, 30, 40, 50, 60, 0, 200, 0, 255,
            ]);
        }
        host.ram[0x40000..0x40004].copy_from_slice(&[0, 64, 128, 255]);
        (
            host,
            BTreeMap::from([
                (4, 0x1023),
                (0x10, 0x10000),
                (0x14, 8),
                (0x18, 0x20000),
                (0x1c, 8),
                (0x28, 0x40000),
                (0x2c, 4),
                (0x30, 0x30000),
                (0x34, 8),
                (0x38, 0x00040008),
                (0x3c, 0x00080010),
                (0xd0, 0x30004000),
            ]),
        )
    }
    /// The X-E2S job: source k's luma 64 k + 2 x, chroma 64 k + 2 y + 1 and
    /// 64 k + 63 - 2 y, 16 pixels by 8 rows.
    fn coded_sources(host: &mut TestHost) {
        for k in 0..2 {
            for y in 0..8 {
                for x in (0..16).step_by(2) {
                    let at = 0x10000 * (k + 1) + y * 32 + x * 2;
                    host.ram[at..at + 4].copy_from_slice(&[
                        (64 * k + 2 * x) as u8,
                        (64 * k + 2 * x + 2) as u8,
                        (64 * k + 2 * y + 1) as u8,
                        (64 * k + 63 - 2 * y) as u8,
                    ]);
                }
            }
        }
    }
    fn camera_job(
        host: &mut TestHost,
        scale: usize,
        mask: impl Fn(usize, usize) -> u8,
    ) -> BTreeMap<u16, u32> {
        coded_sources(host);
        // The whole pitch and two rows past the mask, as in memory around a real mask.
        for v in 0..8 / scale + 2 {
            for u in 0..16 {
                host.ram[0x40000 + v * 16 + u] = mask(u, v);
            }
        }
        BTreeMap::from([
            (4, if scale == 2 { 0x1023 } else { 0x2023 }),
            (0x10, 0x10000),
            (0x14, 16),
            (0x18, 0x20000),
            (0x1c, 16),
            (0x28, 0x40000),
            (0x2c, 16),
            (0x30, 0x30000),
            (0x34, 16),
            (0x38, 0x00080010),
            (0x3c, 0x00100020),
            (0xd0, 0x30004000),
        ])
    }
    /// Source 1 is source 0 plus 64 in every byte, so each output byte gives its weight: out = s0 + w / 4.
    fn weights(pixels: &[u8], y: usize) -> Vec<u16> {
        (0..32)
            .map(|byte| {
                let x = byte / 4 * 2 + usize::from(byte % 4 == 1);
                let s0 = match byte % 4 {
                    0 | 1 => 2 * x,
                    2 => 2 * y + 1,
                    _ => 63 - 2 * y,
                };
                (u16::from(pixels[y * 32 + byte]) - s0 as u16) * 4
            })
            .collect()
    }
    #[test]
    fn column_masks_interpolate_as_the_camera_measured() {
        // X-E2S, column mask 8 u: at scale 2 a pair's first pixel takes 8 g and its second
        // 8 g + 4; at scale 4 the pairs step by 4 and the second pixel's 2 more round up to 4 in the output.
        // The last pair interpolates toward the byte after the mask row.
        for (scale, step) in [(2, 8), (4, 4)] {
            let mut host = TestHost::new();
            let words = camera_job(&mut host, scale, |u, _| (8 * u) as u8);
            let pixels = prepare(&host.cx(), |o| words.get(&o).copied().unwrap_or(0))
                .unwrap()
                .pixels;
            for y in 0..8 {
                let expected: Vec<u16> = (0..8u16)
                    .flat_map(|g| {
                        let w = g * step;
                        [w, w + 4, w, w]
                    })
                    .collect();
                assert_eq!(weights(&pixels, y), expected, "scale {scale} row {y}");
            }
            assert!(host.effects.is_empty());
        }
    }
    #[test]
    fn row_masks_interpolate_as_the_camera_measured() {
        // X-E2S, row mask 4 v at scale 2: row y takes 2 y, which the output shows as 4 * ceil(y / 2).
        let mut host = TestHost::new();
        let words = camera_job(&mut host, 2, |_, v| (4 * v) as u8);
        let pixels = prepare(&host.cx(), |o| words.get(&o).copied().unwrap_or(0))
            .unwrap()
            .pixels;
        for y in 0..8usize {
            let w = (4 * y.div_ceil(2)) as u16;
            assert_eq!(weights(&pixels, y), vec![w; 32], "row {y}");
        }
    }
    /// The first 204 rows of an X-E2S blend of 4896 x 1632 pixels (camera, 2026-12-03), in the two jobs the
    /// stock driver makes of it: 4800 pixels in tiles of 480, then 96. The camera gave their CRC-32.
    #[test]
    fn a_full_width_blend_gives_the_camera_checksum() {
        const WIDTH: usize = 4896;
        const ROWS: usize = 204;
        const PITCH: u32 = WIDTH as u32;
        let mut host = TestHost::new();
        host.ram.resize(0x600000, 0);
        for n in 0..WIDTH * ROWS / 2 {
            let word = n as u32;
            let base = word.wrapping_mul(0x9e3779b1);
            let picture = word.wrapping_mul(0x85ebca6b).wrapping_add(0x12345678);
            host.ram[0x100000 + n * 4..][..4].copy_from_slice(&base.to_le_bytes());
            host.ram[0x300000 + n * 4..][..4].copy_from_slice(&picture.to_le_bytes());
        }
        for v in 0..ROWS / 4 + 2 {
            for u in 0..1232 {
                host.ram[0x500000 + v * 1232 + u] = if u & 32 != 0 {
                    255
                } else {
                    (u * 5 + v * 3) as u8
                };
            }
        }
        let mut blend = |first: u32, width: u32, windows: u32| {
            let words = BTreeMap::from([
                (4, 0x2023),
                (0x10, 0x100000 + first * 2),
                (0x14, PITCH),
                (0x18, 0x300000 + first * 2),
                (0x1c, PITCH),
                (0x28, 0x500000 + first / 4),
                (0x2c, 1232),
                (0x30, 0x100000 + first * 2),
                (0x34, PITCH),
                (0x38, ((ROWS as u32) << 16) | width),
                (0x3c, windows),
                (0xd0, 0x30004000),
            ]);
            prepare(&host.cx(), |o| words.get(&o).copied().unwrap_or(0))
                .unwrap()
                .pixels
        };
        let left = blend(0, 4800, (480 << 16) | 512);
        let right = blend(4800, 96, (96 << 16) | 96);
        let mut crc = !0u32;
        for (left, right) in left.chunks(9600).zip(right.chunks(192)) {
            for byte in left.iter().chain(right) {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ ((crc & 1) * 0xedb88320);
                }
            }
        }
        assert_eq!(!crc, 872122874);
    }
    #[test]
    fn unsupported_source_count_bad_scale_and_output_mask_alias_refuse() {
        for (offset, value) in [
            (0x20, 0x50000),
            (4, 0x1033),
            (4, 0x0023),
            (4, 0x3023),
            (4, 0x1043),
            (0x30, 0x40000),
            (0x1c, 0),
            (0xd0, 0x30004100),
        ] {
            let (mut host, mut words) = fixture();
            words.insert(offset, value);
            assert!(prepare(&host.cx(), |o| words.get(&o).copied().unwrap_or(0)).is_err());
            assert!(host.effects.is_empty());
        }
    }
}
