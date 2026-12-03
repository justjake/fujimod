//! The XP5 OSD converter's output as the camera holds it, read from a GFX100RF 1.14 rear LCD
//! plane (2026-11-27, normal mode): line `y` of the primary plane starts at `primary + y * slot`
//! and is a list of 5-byte run records `(A, B, G, R, run - 1)` whose runs add up to the line's
//! width; the second plane holds each line's encoded length in bytes as a little-endian u16 at
//! `secondary + y * 2`. The capture had 1024-pixel lines in 4096-byte slots, which is
//! `width * 4`: the converter's primary is allocated for linear 32-bit pixels, so `width * 4` is
//! taken as the slot for every width (an assumption for widths other than 1024). A line needing
//! more records than its slot holds has not been seen; here its last record is stretched to the
//! end of the line (assumption, the hardware behaviour is unknown).

/// Bytes of one line's slot.
pub fn slot(width: u32) -> usize {
    width as usize * 4
}

/// Bytes of the second plane: one u16 length per line.
pub fn secondary_bytes(height: u32) -> usize {
    height as usize * 2
}

/// The converted planes of `pixels` (linear BGRA, `width * height` pixels): the primary's
/// slots, the second plane's lengths, and how many lines had to be shortened.
pub fn encode(width: u32, height: u32, pixels: &[u8]) -> Result<(Vec<u8>, Vec<u8>, usize), String> {
    let (w, h) = (width as usize, height as usize);
    if width == 0 || height == 0 || width > 4095 || height > 4095 {
        return Err("OSD run-length dimensions outside 1..4095".into());
    }
    if pixels.len() != w * h * 4 {
        return Err("OSD run-length input extent mismatch".into());
    }
    let slot = slot(width);
    let records = slot / 5;
    let mut primary = vec![0u8; slot * h];
    let mut secondary = vec![0u8; secondary_bytes(height)];
    let mut shortened = 0;
    for y in 0..h {
        let row = &pixels[y * w * 4..(y + 1) * w * 4];
        let line = &mut primary[y * slot..(y + 1) * slot];
        let mut n = 0usize;
        let mut x = 0usize;
        while x < w {
            let pixel = &row[x * 4..x * 4 + 4];
            let mut end = x + 1;
            while end < w && end - x < 256 && &row[end * 4..end * 4 + 4] == pixel {
                end += 1;
            }
            if n + 1 == records && end < w {
                // The last record that fits covers the rest of the line.
                shortened += 1;
                let mut rest = w - x;
                while rest > 0 && n < records {
                    let run = rest.min(256);
                    write_record(&mut line[n * 5..n * 5 + 5], pixel, run);
                    n += 1;
                    rest -= run;
                }
                break;
            }
            write_record(&mut line[n * 5..n * 5 + 5], pixel, end - x);
            n += 1;
            x = end;
        }
        secondary[y * 2..y * 2 + 2].copy_from_slice(&((n * 5) as u16).to_le_bytes());
    }
    Ok((primary, secondary, shortened))
}

/// `pixel` is B, G, R, A; the record is A, B, G, R, run - 1.
fn write_record(record: &mut [u8], pixel: &[u8], run: usize) {
    record.copy_from_slice(&[pixel[3], pixel[0], pixel[1], pixel[2], (run - 1) as u8]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_framebuffer::raster::expand_runs;

    #[test]
    fn lines_round_trip_through_records_and_lengths() {
        let (w, h) = (1024u32, 3u32);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        // Line 1: an opaque red box at 100..400 and a white dot at 900.
        for x in 100..400 {
            pixels[(1024 + x) * 4..(1024 + x) * 4 + 4].copy_from_slice(&[0, 0, 255, 255]);
        }
        pixels[(1024 + 900) * 4..(1024 + 900) * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
        let (primary, secondary, shortened) = encode(w, h, &pixels).unwrap();
        assert_eq!(shortened, 0);
        assert_eq!(primary.len(), 3 * 4096);
        // Line 0: 1024 transparent pixels = 4 runs of 256.
        assert_eq!(u16::from_le_bytes([secondary[0], secondary[1]]), 20);
        assert_eq!(&primary[..5], &[0, 0, 0, 0, 255]);
        // Line 1: 100 clear, 256 + 44 red, 500 clear (256 + 244), white, 123 clear.
        assert_eq!(u16::from_le_bytes([secondary[2], secondary[3]]), 7 * 5);
        assert_eq!(&primary[4096 + 5..4096 + 10], &[255, 0, 0, 255, 255]);
        let line = expand_runs(&primary[4096..8192], 1024);
        assert_eq!(&line[99 * 4..100 * 4], &[0, 0, 0, 0]);
        assert_eq!(&line[100 * 4..101 * 4], &[255, 0, 0, 255]);
        assert_eq!(&line[399 * 4..400 * 4], &[255, 0, 0, 255]);
        assert_eq!(&line[900 * 4..901 * 4], &[255, 255, 255, 255]);
        assert_eq!(&line[1023 * 4..], &[0, 0, 0, 0]);
    }

    #[test]
    fn a_line_of_every_other_pixel_is_shortened_to_its_slot() {
        let (w, h) = (1024u32, 1u32);
        let pixels: Vec<u8> = (0..w as usize)
            .flat_map(|x| {
                if x % 2 == 0 {
                    [255u8, 255, 255, 255]
                } else {
                    [0u8, 0, 0, 0]
                }
            })
            .collect();
        let (primary, secondary, shortened) = encode(w, h, &pixels).unwrap();
        assert_eq!(shortened, 1);
        let length = u16::from_le_bytes([secondary[0], secondary[1]]) as usize;
        assert!(length <= 4096 && length.is_multiple_of(5));
        let runs: usize = primary[..length].chunks(5).map(|r| r[4] as usize + 1).sum();
        assert_eq!(runs, 1024);
    }
}
