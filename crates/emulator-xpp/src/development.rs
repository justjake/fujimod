//! Declared still development and scaling of the X-Processor Pro.
//!
//! X-T20 2.11 develops a still in two register-programmed steps (bootemu
//! write log of one JPEG shot, S2 to the end of development):
//!
//! - The development engine 0xfff98000 (GIC 130, step 0x06023320) reads the
//!   RAW at +0x08 (the read-out buffer + 16 lines), stride +0x0c in 16-bit
//!   units, and writes a picture of the size at +0x14 ((lines - 1) << 16 |
//!   (pixels - 1): 4057 x 6033) to +0x1c, stride +0x20 (0xb35a000, 0x1810).
//!   +0x18 (0x1666602) is a mode word whose fields are not decoded.
//! - The resizer 0xfffc3000 reads a packed 4:2:2 picture of the size at +0x08
//!   from +0xc0, stride +0xc4, and writes the size at +0x14 to +0xc8, stride
//!   +0xcc (strides in 16-bit units). +0x18/+0x1c are the horizontal and
//!   vertical steps in source pixels per output pixel: 2^(bits 31..16) x
//!   (bits 15..0) / 0x1000. A shot runs four jobs: the 6000x4000 crop of the
//!   development output into the main picture 0x80000000 (step 1), 6000x2000
//!   (every second line, stride 0x2ee0) to 752x250, 752x250 to 320x213 (13
//!   lines into the 320x240 preview) and 320x240 to 160x120. +0x100 reads
//!   0x11000002 in all of them. Playback magnifies the decoded picture to
//!   the display with 0x11110002, whose two extra bits are not decoded.
//!
//! The JPEG encoder then reads the main picture as packed 4:2:2 (Y0 Y1 Cb
//! Cr). [`PROFILE`] is the declared approximation of both steps, for the
//! declared sensor response of [`crate::imaging::SENSOR_PROFILE`]: each
//! output pixel takes the nearest X-Trans site of each color, the response
//! is inverted to sRGB (black [`crate::imaging::BLACK`], white
//! [`crate::imaging::WHITE`], unity white balance) and encoded as BT.601
//! full-range (JFIF) YCbCr with the pixel pair's chroma averaged. The
//! resizer averages the source pixels each output pixel covers. Lens
//! corrections, noise reduction, sharpening, film simulation, the camera's
//! white balance and tone curve, and the analysis passes (0xfff7e000,
//! 0xfffc4000) are not modeled.
//!
//! With [`FILM_PROFILE`] the development engine instead takes its color
//! from the words the firmware programmed into the still tone unit
//! 0xfffac000, and the stages that unit has no registers for from the color
//! unit 0xfff47000. Both units program the encodings of the X70 film stage
//! ([`fujimod_emulator_imaging::film`]): the still unit holds the brightness
//! table at +0x008, the 3x3 matrix at +0x204 and its three 15-word tone slots
//! at +0x21c/+0x258/+0x294, each slot one output channel (R, G, B, see
//! [`CURVE_SLOT_CHANNELS`]); it has no width, chroma or luma-band words, so
//! those stages (and the live-view curve slots +0x400/+0x43c/+0x478) stay the
//! color unit's. The color unit programs the matrix at +0x300, the brightness
//! table at +0x204, the curve copies at +0x400/+0x43c/+0x478, the Q10 chroma
//! pair at +0x504, the luma band bounds and bands at +0x540 and the curve
//! widths at +0xa58/+0xa5c. A film-simulation diff of two shots (PROVIA and
//! Velvia) changes the still unit's matrix and slots and the color unit's
//! matrix, slots, chroma and bands; a white-balance diff changes the gains at
//! +0x100/+0x104 (and their still-block copy at +0x64/+0x68). Each output
//! pixel takes the nearest site of each color as before, its black-subtracted
//! level is scaled to 14 bits and white balanced, and the film law develops it
//! to Y, Cb and Cr, each color channel through its own curve.
//!
//! White balance is relative, as for the X70's film scene: the declared scene
//! renders neutral at a declared reference of (R, G, B) gains, and the gains
//! the firmware programs into +0x100 (R bits 0-14, G bits 16-30) and +0x104
//! (B bits 0-14) act by their ratio to it, normalized to green. The still
//! block's copy at +0x64/+0x68 carries the same ratios scaled up and clamped,
//! so the color unit's words stay the source. Successive passes of one shot
//! program the same ratios at different scales.

use fujimod_emulator_imaging::film::{Film, FilmPixels};
use std::collections::BTreeMap;

/// Declared development and scaling approximation (see the module notes).
pub const PROFILE: &str = "xpp-declared-xtrans-nearest-srgb-jfif-422-v1";
/// The same, with the color of the programmed still tone and color units and
/// the color unit's white balance.
pub const FILM_PROFILE: &str = "xpp-declared-xtrans-nearest-fff47-film-relative-wb-422-v1";
/// The same with a second, memory-fed raster layout. The sensor DMA retains
/// its declared phase and the memory-fed X-Trans mosaic starts at phase zero.
pub const FILM_MEDIA_PROFILE: &str =
    "xpp-declared-xtrans-nearest-fff47-film-relative-wb-media-422-v1";

/// Q12 factors that move the programmed white balance's R and B ratios to
/// green from the declared `reference` gains to the programmed ones.
pub fn white_balance(words: &BTreeMap<u64, u32>, reference: [u32; 3]) -> Result<[u32; 3], String> {
    let word = |o: u64| words.get(&o).copied().unwrap_or(0);
    let gains = [
        word(0x100) & 0x7fff,
        word(0x100) >> 16 & 0x7fff,
        word(0x104) & 0x7fff,
    ];
    if gains.contains(&0) || reference.contains(&0) {
        return Err("Still development before the white balance was programmed".into());
    }
    Ok(relative(gains, reference))
}

/// Q12 factors that move each of `gains`' ratios to green from `reference`'s
/// to their own; neither holds a zero.
fn relative(gains: [u32; 3], reference: [u32; 3]) -> [u32; 3] {
    std::array::from_fn(|c| {
        let factor = ((u64::from(gains[c]) * u64::from(reference[1])) << 12)
            / (u64::from(gains[1]) * u64::from(reference[c]));
        factor.min(u64::from(u32::MAX)) as u32
    })
}

/// Color-unit word of each X70 film-stage word the film law reads.
fn color_offset(x70: u64) -> Option<u64> {
    match x70 {
        0x304..=0x32c | 0x400..=0x414 | 0x604 | 0x608 | 0x640..=0x654 => Some(x70 - 0x100),
        0x500 => Some(0xa58),
        0x504 => Some(0xa5c),
        0x508..=0x53c => Some(x70 - 0x108),
        _ => None,
    }
}

/// Still-tone word of each X70 film-stage word the still development reads
/// from the still tone unit 0xfffac000. The unit has no width, chroma or
/// luma-band words: those stages stay the color unit's, as does the white
/// balance (the still block's copy at 0xfffac064/0x68 is the same ratios
/// scaled up and clamped, so the color unit's words keep the declared
/// reference exact).
fn still_offset(x70: u64) -> Option<u64> {
    match x70 {
        0x304..=0x32c => Some(x70 - 0x304 + 0x008), // brightness table, 0xfffac008
        0x400..=0x414 => Some(x70 - 0x400 + 0x204), // 3x3 matrix, 0xfffac204
        _ => None,
    }
}

/// Tone-curve slot of each output channel, in R, G, B order. Slot 0 is the
/// still unit's 0xfffac21c curve, slot 1 0xfffac258, slot 2 0xfffac294; the
/// order is the only place it lives. Slot 1/2/3 = R/G/B is measured for
/// stills (a card test that halved slot 2 and quartered slot 3 moved the
/// JPEG colour centre from 106.4, 107.3, 109.0 to 126.8, 59.0, 0.7); the
/// live-view order is by eye.
pub const CURVE_SLOT_CHANNELS: [usize; 3] = [0, 1, 2];

/// A 14-bit linear level scaled by a Q12 white-balance factor.
pub fn balanced(linear: u16, factor: u32) -> u16 {
    ((u64::from(linear) * u64::from(factor)) >> 12).min(16383) as u16
}

/// The film law of the programmed units: the still tone unit's matrix, curves
/// and brightness table when `still` is given, with widths, chroma, luma bands
/// and white balance from the color unit; without it, the live-view law of the
/// color unit's words, its three slots one per channel.
pub fn film(
    still: Option<&BTreeMap<u64, u32>>,
    words: &BTreeMap<u64, u32>,
) -> Result<Film, String> {
    let live = |o: u64| words.get(&o).copied().unwrap_or(0);
    let still_word = |o: u64| still.and_then(|w| w.get(&o).copied()).unwrap_or(0);
    if (0x300..0x318).step_by(4).all(|o| live(o) == 0) {
        return Err("Still development before the color unit was programmed".into());
    }
    if still.is_some() && (0x21c..0x2cc).step_by(4).all(|o| still_word(o) == 0) {
        return Err("Still development before the still tone unit was programmed".into());
    }
    let mut film = Film::default();
    let word = |x70: u64| match still.and_then(|_| still_offset(x70)) {
        Some(o) => still_word(o),
        None => color_offset(x70).map_or(0, live),
    };
    let points = |channel: usize, i: usize| {
        let slot = CURVE_SLOT_CHANNELS[channel] as u64;
        match still {
            Some(_) => still_word(0x21c + 0x3c * slot + 4 * i as u64),
            None => live(0x400 + 0x3c * slot + 4 * i as u64),
        }
    };
    film.update_slots(|o| word(o as u64), points)?;
    Ok(film)
}

/// X-Trans 6×6 color sites: 0 red, 1 green, 2 blue.
pub const XTRANS: [[u8; 6]; 6] = [
    [0, 2, 1, 2, 0, 1],
    [1, 1, 0, 1, 1, 2],
    [1, 1, 2, 1, 1, 0],
    [2, 0, 1, 0, 2, 1],
    [1, 1, 2, 1, 1, 0],
    [1, 1, 0, 1, 1, 2],
];

/// Picture geometry: lines and pixels of a size word.
pub fn size(word: u32) -> (usize, usize) {
    ((word >> 16) as usize + 1, (word & 0xffff) as usize + 1)
}

/// Source pixels per output pixel of a step word, if it is one.
pub fn step(word: u32) -> Option<f64> {
    let (shift, fraction) = (word >> 16, word & 0xffff);
    (shift <= 8 && fraction != 0).then(|| f64::from(1u32 << shift) * f64::from(fraction) / 4096.)
}

/// (line, sample) offset of the nearest site of each color from each site
/// of the tile.
fn nearest() -> [[[(i64, i64); 3]; 6]; 6] {
    let mut offsets = [[[(0, 0); 3]; 6]; 6];
    for (y, row) in offsets.iter_mut().enumerate() {
        for (x, site) in row.iter_mut().enumerate() {
            for (color, offset) in site.iter_mut().enumerate() {
                let mut best = (i64::MAX, 0, 0);
                for dy in -3i64..=3 {
                    for dx in -3i64..=3 {
                        let (sy, sx) =
                            ((y as i64 + dy).rem_euclid(6), (x as i64 + dx).rem_euclid(6));
                        if usize::from(XTRANS[sy as usize][sx as usize]) == color {
                            best = best.min((dy * dy + dx * dx, dy, dx));
                        }
                    }
                }
                *offset = (best.1, best.2);
            }
        }
    }
    offsets
}

/// sRGB byte of each sample of the declared response.
fn inverse_response() -> Vec<u8> {
    let (black, white) = (
        f64::from(crate::imaging::BLACK),
        f64::from(crate::imaging::WHITE),
    );
    (0..=u16::MAX)
        .map(|sample| {
            let linear = ((f64::from(sample) - black) / (white - black)).clamp(0., 1.);
            let srgb = if linear <= 0.0031308 {
                linear * 12.92
            } else {
                1.055 * linear.powf(1. / 2.4) - 0.055
            };
            (srgb * 255.).round() as u8
        })
        .collect()
}

/// BT.601 full-range (JFIF) Y, Cb and Cr of an sRGB pixel.
fn ycbcr([r, g, b]: [u8; 3]) -> [i32; 3] {
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    [
        (19595 * r + 38470 * g + 7471 * b + 32768) >> 16,
        ((-11059 * r - 21709 * g + 32768 * b + 32768) >> 16) + 128,
        ((32768 * r - 27439 * g - 5329 * b + 32768) >> 16) + 128,
    ]
}

fn byte(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// X-T3 5.11 firmware color of a still development (opt-in), read from the
/// words the firmware programs into two parameter pages of the still RECC
/// engine:
///
/// - the tone page (RECC + 0x4000, 0xfff86000): a 3x3 Q10 matrix at +0x204
///   (rows 8 bytes apart, signed 13-bit halves), then three tone curves at
///   +0x224, +0x264 and +0x2a4 (31 points of 14 bits, two a word, one curve
///   per R, G, B output). The thirty segments between the points go three
///   per nibble of +0x21c / +0x220, each 2^nibble wide; only their ratios
///   count, since the 14-bit input spans their sum;
/// - the YCbCr page (RECC + 0x5000, 0xfff87000): the Q10 RGB to YCbCr matrix
///   at +0x204 (nine packed signed 13-bit halves, rows Y, Cb, Cr).
///
/// Declared, not read: the black and white levels ([`crate::imaging::BLACK`],
/// [`crate::imaging::WHITE`]), the points joined linearly, a curve's output
/// taken as its top 8 bits and the chroma offset 128. White balance is off
/// unless [`FirmwareColor::with_white_balance`] reads the tone page's
/// channel gains, the brightness gain unless
/// [`FirmwareColor::with_brightness_gain`] reads the tone page's, the 2x2
/// chroma matrix unless [`FirmwareColor::with_chroma_matrix`] reads the
/// YCbCr page's, and the luma bands unless
/// [`FirmwareColor::with_luma_bands`] reads the YCbCr page's. The pages'
/// other units (chroma modes, 3D lookup table) are not applied.
#[derive(Clone, Debug, PartialEq)]
pub struct FirmwareColor {
    matrix: [[i32; 3]; 3],
    /// One 14-bit input to byte lookup per output channel.
    curves: [Vec<u8>; 3],
    /// The YCbCr page's four luma band bounds and five (slope, Q8 gain)
    /// bands, when [`Self::with_luma_bands`] reads programmed bands.
    luma_bands: Option<([i32; 4], [(i32, i32); 5])>,
    ycbcr: [[i32; 3]; 3],
    /// Q12 factors of the tone page's channel gains relative to a declared
    /// reference, when [`Self::with_white_balance`] reads programmed gains.
    white_balance: Option<[u32; 3]>,
    /// The YCbCr page's Q10 2x2 chroma matrix (rows Cb, Cr), when
    /// [`Self::with_chroma_matrix`] reads one that is switched on.
    chroma: Option<[[i32; 2]; 2]>,
    /// The Q9 gain of each 14-bit brightness and the R, G, B brightness
    /// weights (sum 32), when [`Self::with_brightness_gain`] reads a
    /// programmed table.
    brightness: Option<(Vec<u16>, [i32; 3])>,
    /// The LUT unit's 3D table and its two framing matrices, when
    /// [`Self::with_lut3d`] reads an enabled unit.
    lut: Option<Lut3d>,
}

/// The LUT unit's words, decoded: A (YCbCr to RGB) and B (RGB to YCbCr),
/// Q10, and the 16 x 16 x 16 nodes of 12-bit (R, G, B), red fastest.
#[derive(Clone, Debug, PartialEq)]
struct Lut3d {
    to_rgb: [[i32; 3]; 3],
    to_ycbcr: [[i32; 3]; 3],
    nodes: Vec<[i32; 3]>,
}

/// The LUT unit's control page: +0x00 bit 0 enables it; the matrices A at
/// +0x04 and B at +0x1c, one row per 8 bytes (three signed 13-bit halves,
/// the fourth unused).
const LUT_ENABLE: u64 = 0x00;
const LUT_MATRICES: [u64; 2] = [0x04, 0x1c];
/// Nodes per axis, the level step between nodes (15 * 273 = 4095) and the
/// table size: 4096 nodes of 8 bytes (12-bit R, G low and high of the first
/// word, B low of the second).
pub const LUT_NODES: usize = 16;
const LUT_STEP: i64 = 273;
pub const LUT_BYTES: u64 = 8 * 4096;

const TONE_MATRIX: u64 = 0x204;
const TONE_WIDTHS: u64 = 0x21c;
const TONE_CURVES: [u64; 3] = [0x224, 0x264, 0x2a4];
/// The tone page's channel gains, R, G, B: the low and high halves of +0x088
/// and the low half of +0x08c.
const TONE_GAINS: [(u64, u32); 3] = [(0x088, 0), (0x088, 16), (0x08c, 0)];
const YCBCR_MATRIX: u64 = 0x204;
/// The tone page's brightness weights (+0x004: three 6-bit bytes, R, G, B)
/// and gain table (+0x008: 40 points of 14 bits, two a word, low first).
const TONE_WEIGHTS: u64 = 0x004;
const TONE_GAIN: u64 = 0x008;
/// The brightness span of each of the gain table's 13 cubic segments, one
/// octave each (sum 16384).
const GAIN_WIDTHS: [i64; 13] = [4, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192];

/// The YCbCr page's luma band bounds (+0x258, four bytes) and bands
/// (+0x25c..+0x26c, five words: signed 11-bit slope low, 10-bit gain high).
const LUMA_BOUNDS: u64 = 0x258;
const LUMA_BANDS: u64 = 0x25c;
/// The YCbCr page's switches (+0x200): bit 4 turns the 2x2 chroma matrix on.
const YCBCR_SWITCHES: u64 = 0x200;
const CHROMA_SWITCH: u32 = 1 << 4;
/// The YCbCr page's 2x2 chroma matrix, signed 13-bit halves: m00 low and m01
/// high at +0x238, m11 low and m10 high at +0x23c.
const CHROMA_MATRIX: [u64; 2] = [0x238, 0x23c];
const CHROMA_IDENTITY: [[i32; 2]; 2] = [[1024, 0], [0, 1024]];

fn signed13(v: u32) -> i32 {
    ((v << 19) as i32) >> 19
}

impl Lut3d {
    /// (Y, Cb, Cr), chroma centred, through A, the table and B.
    fn apply(&self, v: [i32; 3]) -> [i32; 3] {
        // Q10 matrix on 8-bit levels, kept on 12 bits (x16).
        let rgb: [i64; 3] = std::array::from_fn(|c| {
            let m = self.to_rgb[c];
            ((i64::from(m[0] * v[0] + m[1] * v[1] + m[2] * v[2]) + 32) >> 6).clamp(0, 4095)
        });
        let out = self.lookup(rgb);
        std::array::from_fn(|row| {
            let m = self.to_ycbcr[row].map(i64::from);
            // Q10 on 12-bit levels, back to 8 bits.
            ((m[0] * out[0] + m[1] * out[1] + m[2] * out[2] + 8192) >> 14) as i32
        })
    }
    /// Trilinear lookup of 12-bit (R, G, B).
    fn lookup(&self, rgb: [i64; 3]) -> [i64; 3] {
        let last = LUT_NODES as i64 - 1;
        let at = rgb.map(|v| {
            let k = (v / LUT_STEP).min(last - 1);
            (k as usize, v - k * LUT_STEP)
        });
        let mut sum = [0i64; 3];
        for corner in 0..8 {
            let mut weight = 1;
            let mut index = 0;
            // Blue is the slowest axis, red the fastest.
            for (axis, &(k, f)) in at.iter().enumerate().rev() {
                let high = corner >> axis & 1 == 1;
                weight *= if high { f } else { LUT_STEP - f };
                index = index * LUT_NODES + k + usize::from(high);
            }
            for (s, v) in sum.iter_mut().zip(self.nodes[index]) {
                *s += weight * i64::from(v);
            }
        }
        let whole = LUT_STEP * LUT_STEP * LUT_STEP;
        sum.map(|s| (s + whole / 2) / whole)
    }
}

/// Points joined linearly over segments `widths` wide, at `x / 16384`
/// (rounded).
fn joined(points: &[i64], widths: &[i64], x: i64) -> i64 {
    let mut start = 0;
    for (k, &width) in widths.iter().enumerate() {
        let span = width << 14;
        if x < start + span {
            let rise = points[k + 1] - points[k];
            return points[k] + (rise * (x - start) + span / 2).div_euclid(span);
        }
        start += span;
    }
    *points.last().unwrap()
}

/// Cubic Bezier segments `widths` wide through `points` (three a segment),
/// at `x`, the X70 film stage's table law.
fn cubic(points: &[i64], widths: &[i64], x: i64) -> i64 {
    let mut start = 0;
    for (k, &width) in widths.iter().enumerate() {
        if x < start + width {
            let t = ((x - start) << 9) / width;
            let u = 512 - t;
            let p = &points[3 * k..3 * k + 4];
            return (u * u * u * p[0]
                + 3 * u * u * t * p[1]
                + 3 * u * t * t * p[2]
                + t * t * t * p[3]
                + (1 << 26))
                >> 27;
        }
        start += width;
    }
    *points.last().unwrap()
}

impl FirmwareColor {
    /// The law of the tone page's and the YCbCr page's current words (offsets
    /// within each page). A matrix row of zeros, or a zero luma row, refuses:
    /// the pages are not programmed.
    pub fn from_words(
        tone: &BTreeMap<u64, u32>,
        ycbcr: &BTreeMap<u64, u32>,
    ) -> Result<Self, String> {
        let t = |o: u64| tone.get(&o).copied().unwrap_or(0);
        let c = |o: u64| ycbcr.get(&o).copied().unwrap_or(0);
        let matrix: [[i32; 3]; 3] = std::array::from_fn(|row| {
            let o = TONE_MATRIX + 8 * row as u64;
            [signed13(t(o)), signed13(t(o) >> 16), signed13(t(o + 4))]
        });
        let half = |i: usize| signed13(c(YCBCR_MATRIX + 4 * (i / 2) as u64) >> (16 * (i % 2)));
        let ycbcr: [[i32; 3]; 3] =
            std::array::from_fn(|row| std::array::from_fn(|col| half(3 * row + col)));
        if matrix.iter().any(|r| r == &[0; 3]) || ycbcr[0] == [0; 3] {
            return Err("the firmware color pages are not programmed".into());
        }
        let nibbles = u64::from(t(TONE_WIDTHS)) | u64::from(t(TONE_WIDTHS + 4)) << 32;
        let widths: [i64; 30] = std::array::from_fn(|i| 1 << ((nibbles >> (4 * (i / 3))) & 15));
        let domain: i64 = widths.iter().sum();
        let curves = TONE_CURVES.map(|slot| {
            let points: [i64; 31] = std::array::from_fn(|i| {
                i64::from((t(slot + 4 * (i / 2) as u64) >> (16 * (i % 2))) & 16383)
            });
            (0..16384)
                .map(|v| (joined(&points, &widths, v * domain) >> 6).clamp(0, 255) as u8)
                .collect()
        });
        Ok(Self {
            matrix,
            curves,
            luma_bands: None,
            ycbcr,
            white_balance: None,
            chroma: None,
            brightness: None,
            lut: None,
        })
    }
    /// The same law with the white balance of the tone page's channel gains
    /// (opt-in): each 14-bit linear level is first scaled by the Q12 factor
    /// that moves its gain's ratio to green from the declared `reference`
    /// gains to the programmed ones, the same relative law as [`white_balance`]
    /// for the color unit.
    ///
    /// Read: the gains, R and G in the low and high halves of +0x088, B in the
    /// low half of +0x08c. In X-T3 5.11 they are the camera's white-balance
    /// gains times one common scale (an auto white-balance shot programs
    /// 9149, 4822, 9309 for 573, 302, 583). Declared: the stage's place
    /// before the matrix, the 16-bit field width and the relative law itself
    /// (the declared scene renders neutral at the `reference` gains, so a shot
    /// that programs them develops exactly as without this stage). Gains not
    /// all programmed leave the stage out; a zero reference gain refuses.
    pub fn with_white_balance(
        mut self,
        tone: &BTreeMap<u64, u32>,
        reference: [u32; 3],
    ) -> Result<Self, String> {
        if reference.contains(&0) {
            return Err("a declared reference white-balance gain is zero".into());
        }
        let gains =
            TONE_GAINS.map(|(o, shift)| tone.get(&o).copied().unwrap_or(0) >> shift & 0xffff);
        self.white_balance = (!gains.contains(&0)).then(|| relative(gains, reference));
        Ok(self)
    }
    /// The same law with the 2x2 chroma matrix of the YCbCr page's words
    /// (opt-in): after the YCbCr matrix, the centred chroma becomes
    /// `Cb' = (m00 * Cb + m01 * Cr) / 1024` and
    /// `Cr' = (m10 * Cb + m11 * Cr) / 1024` (rounded), Y unchanged.
    ///
    /// Read (X-T3 5.11): the switch, bit 4 of +0x200, and the layout, each
    /// word holding a row's own gain low and its cross term high (the filler
    /// `0x1d75c24` builds them as clipped products of per-film gains, the
    /// setter `0x1062e9c` writes them). The monochrome films program a zero
    /// matrix, so their chroma stays neutral. Declared: the Q10 scale (the
    /// films' own gains lie around 1024), which row acts on Cb and which on
    /// Cr, the stage's place right after the YCbCr matrix and the rounding.
    /// The XP5 board's chroma matrix (`emulator-xp5-imaging`) has the same
    /// switch bit, layout, scale and law. The switch off or the identity
    /// leave the stage out. A matrix word the page does not hold reads as
    /// zero, as the monochrome films program it.
    pub fn with_chroma_matrix(mut self, ycbcr: &BTreeMap<u64, u32>) -> Self {
        let c = |o: u64| ycbcr.get(&o).copied().unwrap_or(0);
        let [a, b] = CHROMA_MATRIX.map(c);
        let m = [
            [signed13(a), signed13(a >> 16)],
            [signed13(b >> 16), signed13(b)],
        ];
        let switched = c(YCBCR_SWITCHES) & CHROMA_SWITCH != 0;
        self.chroma = (switched && m != CHROMA_IDENTITY).then_some(m);
        self
    }
    /// The same law with the brightness gain of the tone page's words
    /// (opt-in): each 14-bit linear (R, G, B) level is scaled by `g(b) / 512`
    /// before the matrix, where `b = (wR R + wG G + wB B) / 32` with the
    /// weights of +0x004 and `g` the 40-point table at +0x008, 13 cubic
    /// segments 4, 4, 8, ..., 8192 wide: the X70 film stage's brightness law
    /// ([`fujimod_emulator_imaging::film`]) on 14 bits.
    ///
    /// Read (X-T3 5.11, setter `0x1062974` from the filler `0x1d74f38`): the
    /// register format, the weights (6, 14, 12 in every film recorded, twice
    /// the X70's 3, 7, 6) and the tables, copied from per-film records that
    /// all end at 0x200. The setter programs no segment width: the axis is
    /// fixed. One octave of `b` per segment is deduced from the records (a
    /// gain that doubles comes back three points earlier, and on this axis
    /// every record keeps `b * g(b)` monotone and at most full scale, which a
    /// uniform axis does not). Declared: Q9 (0x200 = 1), the cubic segments,
    /// `b` taken from the law's own 14-bit levels (black subtracted, after
    /// the white balance), the stage's place before the matrix, and the mode
    /// at +0x000 (ignored; its off state programs 40 times 0x200, the
    /// identity). A table of zeros leaves the stage out.
    pub fn with_brightness_gain(mut self, tone: &BTreeMap<u64, u32>) -> Self {
        let t = |o: u64| tone.get(&o).copied().unwrap_or(0);
        let points: [i64; 40] = std::array::from_fn(|i| {
            i64::from((t(TONE_GAIN + 4 * (i / 2) as u64) >> (16 * (i % 2))) & 16383)
        });
        self.brightness = points.iter().any(|&p| p != 0).then(|| {
            let weights = [0, 8, 16].map(|shift| ((t(TONE_WEIGHTS) >> shift) & 63) as i32);
            let gain = (0..16384)
                .map(|b| cubic(&points, &GAIN_WIDTHS, b).clamp(0, 16383) as u16)
                .collect();
            (gain, weights)
        });
        self
    }
    /// Y, Cb, Cr of a 14-bit linear (R, G, B) level: the white balance and
    /// the brightness gain when read, the matrix, each output's curve, the
    /// YCbCr matrix, then the 2x2 chroma matrix and the luma bands when read.
    pub fn pixel(&self, linear: [u16; 3]) -> [i32; 3] {
        let mut linear = linear.map(|v| v.min(16383));
        if let Some(factors) = self.white_balance {
            linear = std::array::from_fn(|c| balanced(linear[c], factors[c]));
        }
        let mut l = linear.map(i32::from);
        if let Some((gain, w)) = &self.brightness {
            let b = ((w[0] * l[0] + w[1] * l[1] + w[2] * l[2]) >> 5).clamp(0, 16383);
            let g = i32::from(gain[b as usize]);
            l = l.map(|v| ((v * g + 256) >> 9).min(16383));
        }
        let toned: [i32; 3] = std::array::from_fn(|c| {
            let m = self.matrix[c];
            (m[0] * l[0] + m[1] * l[1] + m[2] * l[2] + 512) >> 10
        });
        let rgb: [i32; 3] =
            std::array::from_fn(|c| i32::from(self.curves[c][toned[c].clamp(0, 16383) as usize]));
        let [mut y, mut cb, mut cr]: [i32; 3] = std::array::from_fn(|row| {
            let m = self.ycbcr[row];
            (m[0] * rgb[0] + m[1] * rgb[1] + m[2] * rgb[2] + 512) >> 10
        });
        if let Some(k) = self.chroma {
            (cb, cr) = (
                (k[0][0] * cb + k[0][1] * cr + 512) >> 10,
                (k[1][0] * cb + k[1][1] * cr + 512) >> 10,
            );
        }
        if let Some(lut) = &self.lut {
            [y, cb, cr] = lut.apply([y, cb, cr]);
        }
        if let Some(f) = self.luma_gain(y) {
            cb = (cb * f + 128) >> 8;
            cr = (cr * f + 128) >> 8;
        }
        [y, cb + 128, cr + 128]
    }
    /// The same law with the 3D lookup table of the LUT unit's words
    /// (opt-in): after the 2x2 chroma matrix, (Y, Cb, Cr) goes through A to
    /// 12-bit (R, G, B), through the table, joined trilinearly, and back
    /// through B, then on to the luma bands. `control` holds the unit's
    /// control page, `table` its [`LUT_BYTES`] from offset 0.
    ///
    /// Read (X-T3 5.11, filler `0x1067ae8`/`0x1067c24`, sent by `0x1067cdc`
    /// to 0xfff98000 and 0xfff90000): the enable bit, the matrix and node
    /// formats, the node order (the Sepia table of a recorded shot: node 1
    /// is the red step, node 256 the blue one, node 0xfff white). A is the
    /// inverse of B, and B is the shot's YCbCr matrix (both chosen by the
    /// output type, not the film). The place after the chroma matrix is
    /// deduced: Sepia programs a zero chroma matrix with its switch on and
    /// keeps its tint in the table, so the table must come after it.
    /// Declared: the Q10 scale of A and B (B holds the YCbCr matrix's
    /// values, read as Q10 there), centred chroma at the input of A, 8-bit
    /// levels taken to 12 bits and back, the place before the luma bands and
    /// the rounding. The enable bit clear leaves the stage out.
    pub fn with_lut3d(mut self, control: &BTreeMap<u64, u32>, table: &BTreeMap<u64, u32>) -> Self {
        let c = |o: u64| control.get(&o).copied().unwrap_or(0);
        if c(LUT_ENABLE) & 1 == 0 {
            self.lut = None;
            return self;
        }
        let [to_rgb, to_ycbcr] = LUT_MATRICES.map(|base| {
            std::array::from_fn(|row| {
                let o = base + 8 * row as u64;
                [signed13(c(o)), signed13(c(o) >> 16), signed13(c(o + 4))]
            })
        });
        let w = |o: u64| table.get(&o).copied().unwrap_or(0);
        let nodes = (0..LUT_BYTES / 8)
            .map(|i| {
                let (a, b) = (w(8 * i), w(8 * i + 4));
                [a & 0xfff, a >> 16 & 0xfff, b & 0xfff].map(|v| v as i32)
            })
            .collect();
        self.lut = Some(Lut3d {
            to_rgb,
            to_ycbcr,
            nodes,
        });
        self
    }
    /// The same law with the luma bands of the YCbCr page's words (opt-in):
    /// centred Cb and Cr are scaled by `f / 256`, `f = gain + slope * Y / 256`
    /// of band `k`, the number of bounds (+0x258 bytes) at or below Y
    /// (0..255): a saturation that follows the luma.
    ///
    /// Read: the register format (X-T3 5.11 setter `0x1062e9c`, from the
    /// filler `0x1d760f8`; the firmware's off state is bounds 0, slopes 0 and
    /// gains 0x100, which gives `f = 256`, the identity) and the law, which is
    /// continuous at every bound of the five films recorded and is the X70
    /// film stage's luma band law at Q8 ([`fujimod_emulator_imaging::film`]).
    /// Declared: the place right after the YCbCr matrix and the rounding.
    /// Five zero gains (bands not programmed) leave the stage out.
    pub fn with_luma_bands(mut self, ycbcr: &BTreeMap<u64, u32>) -> Self {
        let c = |o: u64| ycbcr.get(&o).copied().unwrap_or(0);
        let bands: [(i32, i32); 5] = std::array::from_fn(|i| {
            let w = c(LUMA_BANDS + 4 * i as u64);
            (((w << 21) as i32) >> 21, ((w >> 16) & 1023) as i32)
        });
        self.luma_bands = bands.iter().any(|&(_, gain)| gain != 0).then(|| {
            let bounds = std::array::from_fn(|i| ((c(LUMA_BOUNDS) >> (8 * i)) & 255) as i32);
            (bounds, bands)
        });
        self
    }
    /// The Q8 chroma gain of the luma bands at luma `y`, when read.
    fn luma_gain(&self, y: i32) -> Option<i32> {
        let (bounds, bands) = self.luma_bands.as_ref()?;
        let y = y.clamp(0, 255);
        let (slope, gain) = bands[bounds.iter().filter(|&&b| b <= y).count()];
        Some(gain + ((slope * y) >> 8))
    }
}

/// Packed 4:2:2 lines (Y0 Y1 Cb Cr, `2 * width` bytes rounded up to a pair)
/// developed from `lines` lines of little-endian u16 X-Trans samples, `stride`
/// bytes apart, whose first sample is the tile site `phase` (line, sample),
/// with the declared sRGB color or, given one, the film law and its white
/// balance factors.
pub fn develop(
    raw: &[u8],
    stride: usize,
    lines: usize,
    width: usize,
    phase: (usize, usize),
    film: Option<(&Film, [u32; 3])>,
) -> Result<Vec<Vec<u8>>, String> {
    develop_with(raw, stride, lines, width, phase, film, None)
}

/// [`develop`] with the X-T3 firmware color (see [`FirmwareColor`]) in place
/// of the declared sRGB; geometry, sampling and packing are the same.
pub fn develop_firmware(
    raw: &[u8],
    stride: usize,
    lines: usize,
    width: usize,
    phase: (usize, usize),
    color: &FirmwareColor,
) -> Result<Vec<Vec<u8>>, String> {
    develop_with(raw, stride, lines, width, phase, None, Some(color))
}

fn develop_with(
    raw: &[u8],
    stride: usize,
    lines: usize,
    width: usize,
    phase: (usize, usize),
    film: Option<(&Film, [u32; 3])>,
    firmware: Option<&FirmwareColor>,
) -> Result<Vec<Vec<u8>>, String> {
    if lines < 6 || width < 6 || stride < 2 * width || raw.len() < stride * (lines - 1) + 2 * width
    {
        return Err("Unsupported still development geometry".into());
    }
    let (offsets, response) = (nearest(), inverse_response());
    let sample = |y: i64, x: i64| {
        // Extend by whole tiles so border sites keep their color.
        let y = if y < 0 {
            y + 6
        } else if y >= lines as i64 {
            y - 6
        } else {
            y
        } as usize;
        let x = if x < 0 {
            x + 6
        } else if x >= width as i64 {
            x - 6
        } else {
            x
        } as usize;
        let i = y * stride + 2 * x;
        u16::from_le_bytes([raw[i], raw[i + 1]])
    };
    let (black, white) = (
        u32::from(crate::imaging::BLACK),
        u32::from(crate::imaging::WHITE),
    );
    // White-balanced 14-bit linear level.
    let factors = film.map_or([1 << 12; 3], |(_, factors)| factors);
    let level = |c: usize, s: u16| {
        let linear = (u32::from(s).saturating_sub(black) * 16383 / (white - black)) as u16;
        balanced(linear, factors[c])
    };
    let mut pixels = film.map(|(film, _)| FilmPixels::new(film));
    let pairs = width.div_ceil(2);
    Ok((0..lines)
        .map(|y| {
            let row = &offsets[(y + phase.0) % 6];
            let mut line = Vec::with_capacity(4 * pairs);
            for pair in 0..pairs {
                let mut out = [[0; 3]; 2];
                for (i, pixel) in out.iter_mut().enumerate() {
                    let x = (2 * pair + i).min(width - 1);
                    let site = &row[(x + phase.1) % 6];
                    let rgb = [0, 1, 2].map(|c| sample(y as i64 + site[c].0, x as i64 + site[c].1));
                    let levels = [level(0, rgb[0]), level(1, rgb[1]), level(2, rgb[2])];
                    *pixel = match (pixels.as_mut(), firmware) {
                        (Some(pixels), _) => pixels.develop(levels).map(i32::from),
                        (None, Some(color)) => color.pixel(levels),
                        (None, None) => ycbcr(rgb.map(|s| response[usize::from(s)])),
                    };
                }
                if pixels.is_some() {
                    let [a, b] = out.map(|p| p.map(|v| v as u8));
                    line.extend_from_slice(&Film::pack(a, b));
                    continue;
                }
                line.extend_from_slice(&[
                    byte(out[0][0]),
                    byte(out[1][0]),
                    byte((out[0][1] + out[1][1] + 1) >> 1),
                    byte((out[0][2] + out[1][2] + 1) >> 1),
                ]);
            }
            line
        })
        .collect())
}

/// Packed 4:2:2 picture geometry of a resizer job.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    pub stride: usize,
    pub lines: usize,
    pub width: usize,
    pub out_lines: usize,
    pub out_width: usize,
    pub step_x: f64,
    pub step_y: f64,
}

/// Output lines (`2 * out_width` bytes) of a box-filtered packed 4:2:2
/// picture: each output pixel averages the source pixels its steps cover.
/// Rows start every `stride` bytes and are `2 * width` bytes long; width and
/// stride are separate registers, and X-T20 playback programs a width above
/// the stride for pictures whose width is not a multiple of 20 (a 5008-wide
/// still: width 5020 over a 5008-pixel stride; stock 4240x2384 too), so a
/// row's last pixels are read from the start of the next row.
pub fn resample(source: &[u8], s: Scale) -> Result<Vec<Vec<u8>>, String> {
    if s.width < 2
        || s.width & 1 != 0
        || s.out_width & 1 != 0
        || s.out_width == 0
        || s.lines == 0
        || s.out_lines == 0
        || s.stride == 0
        || source.len() < s.stride * (s.lines - 1) + 2 * s.width
    {
        return Err("Unsupported resizer geometry".into());
    }
    let span = |i: usize, step: f64, limit: usize| {
        let start = ((i as f64 * step) as usize).min(limit - 1);
        let end = (((i + 1) as f64 * step) as usize).clamp(start + 1, limit);
        start..end
    };
    if s.width == s.out_width && s.lines == s.out_lines && s.step_x == 1. && s.step_y == 1. {
        return Ok((0..s.lines)
            .map(|y| source[y * s.stride..y * s.stride + 2 * s.width].to_vec())
            .collect());
    }
    let columns: Vec<_> = (0..s.out_width)
        .map(|x| span(x, s.step_x, s.width))
        .collect();
    Ok((0..s.out_lines)
        .map(|y| {
            let rows = span(y, s.step_y, s.lines);
            let mut line = Vec::with_capacity(2 * s.out_width);
            for pair in columns.as_chunks::<2>().0 {
                let mut out = [[0u32; 3]; 2];
                for (pixel, xs) in out.iter_mut().zip(pair) {
                    let mut n = 0;
                    for row in rows.clone() {
                        let line = &source[row * s.stride..];
                        for x in xs.clone() {
                            let p = &line[(x / 2) * 4..(x / 2) * 4 + 4];
                            pixel[0] += u32::from(p[x & 1]);
                            pixel[1] += u32::from(p[2]);
                            pixel[2] += u32::from(p[3]);
                            n += 1;
                        }
                    }
                    for v in pixel.iter_mut() {
                        *v = (*v + n / 2) / n;
                    }
                }
                line.extend_from_slice(&[
                    out[0][0] as u8,
                    out[1][0] as u8,
                    (out[0][1] + out[1][1]).div_ceil(2) as u8,
                    (out[0][2] + out[1][2]).div_ceil(2) as u8,
                ]);
            }
            line
        })
        .collect())
}

/// Bit positions of Y0, Y1, Y2, Y3, Cb and Cr in a Y0L2 block, 10 bits
/// each (Linux drm_fourcc.h, DRM_FORMAT_Y0L2: one little-endian 64-bit word
/// per 2 x 2 pixels, Y0 9..0, Cb 19..10, Y1 29..20, A0 30, A1 31, Y2 41..32,
/// Cr 51..42, Y3 61..52, A2 62, A3 63). Which pixel each luma sample is
/// (here Y0 Y1 the upper line, Y2 Y3 the lower one) is declared.
pub const Y0L2: [u32; 6] = [0, 20, 32, 52, 10, 42];

/// Y, Cb and Cr of pixel `x` of the upper (`line` 0) or lower line of a row
/// of Y0L2 blocks.
pub fn y0l2_sample(row: &[u8], x: usize, line: usize) -> [u16; 3] {
    let at = x / 2 * 8;
    let block = u64::from_le_bytes(row[at..at + 8].try_into().expect("8 bytes"));
    let field = |bit: u32| ((block >> bit) & 0x3ff) as u16;
    [
        field(Y0L2[line * 2 + x % 2]),
        field(Y0L2[4]),
        field(Y0L2[5]),
    ]
}

/// A Y0L2 block from its four luma samples (upper line, then lower) and its
/// chroma; the alpha bits are 0.
pub fn y0l2_block(luma: [u16; 4], cb: u16, cr: u16) -> u64 {
    luma.into_iter()
        .chain([cb, cr])
        .zip(Y0L2)
        .fold(0, |block, (value, bit)| {
            block | u64::from(value & 0x3ff) << bit
        })
}

/// How a picture's lines sit in its pitch rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YcLayout {
    /// One packed 4:2:2 8-bit line (Y0 Y1 Cb Cr per pixel pair) per row.
    Lines,
    /// Two lines per row as Y0L2 blocks of 10-bit samples.
    Y0l2,
}

impl YcLayout {
    /// Picture lines per pitch row.
    pub fn lines(self) -> usize {
        match self {
            Self::Lines => 1,
            Self::Y0l2 => 2,
        }
    }
}

/// 10-bit Y, Cb and Cr of the `width` pixels of a line taken by nearest
/// neighbour from a packed 4:2:2 8-bit line of `window` pixels (as
/// [`develop`] writes them): pixel x reads pixel x * window / width and the
/// chroma of its pair; samples are widened by << 2.
pub fn scaled_line(line: &[u8], window: usize, width: usize) -> Vec<[u16; 3]> {
    (0..width)
        .map(|x| {
            let s = x * window / width;
            let p = s / 2 * 4;
            [line[p + s % 2], line[p + 2], line[p + 3]].map(|b| u16::from(b) << 2)
        })
        .collect()
}

/// One pitch row of `layout` from its upper line and, for Y0L2, its lower
/// one (10-bit samples; packed lines narrow them by >> 2). A pixel pair, or
/// a Y0L2 block, takes the chroma of its upper left pixel.
pub fn yc_row(layout: YcLayout, upper: &[[u16; 3]], lower: &[[u16; 3]]) -> Vec<u8> {
    match layout {
        YcLayout::Lines => upper
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0][0], p[1][0], p[0][1], p[0][2]].map(|v| (v >> 2) as u8))
            .collect(),
        YcLayout::Y0l2 => upper
            .as_chunks::<2>()
            .0
            .iter()
            .zip(lower.as_chunks::<2>().0)
            .flat_map(|(u, d)| {
                y0l2_block([u[0][0], u[1][0], d[0][0], d[1][0]], u[0][1], u[0][2]).to_le_bytes()
            })
            .collect(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The two color pages' words as the X-T3 5.11 firmware programmed them
    /// for the still of a bring-up capture run (offsets within each page).
    pub(crate) fn firmware_units() -> (BTreeMap<u64, u32>, BTreeMap<u64, u32>) {
        let curve = [
            0x0443_0000,
            0x058d_048c,
            0x0780_0699,
            0x0a7c_0878,
            0x0e76_0c99,
            0x155e_1244,
            0x1da3_1811,
            0x2540_21db,
            0x2b64_28aa,
            0x3009_2dad,
            0x336d_31c3,
            0x38dc_369b,
            0x3bdb_3add,
            0x3da6_3cca,
            0x3f4b_3e82,
            0x0000_3fff,
        ];
        let mut tone: BTreeMap<u64, u32> = [
            (0x200, 0x0101_0100),
            (0x204, 0x1fb8_041b),
            (0x208, 0x0000_002d),
            (0x20c, 0x0470_1fc5),
            (0x210, 0x0000_1fcb),
            (0x214, 0x1f36_0049),
            (0x218, 0x0000_0481),
            (0x21c, 0x7666_5433),
            (0x220, 0x0000_0066),
        ]
        .into();
        for slot in [0x224, 0x264, 0x2a4] {
            for (i, w) in curve.iter().enumerate() {
                tone.insert(slot + 4 * i as u64, *w);
            }
        }
        let ycbcr = [
            (0x200, 0x3000_1515),
            (0x204, 0x0259_0132),
            (0x208, 0x1f53_0075),
            (0x20c, 0x0200_1ead),
            (0x210, 0x1e53_0200),
            (0x214, 0x0000_1fad),
        ]
        .into();
        (tone, ycbcr)
    }

    #[test]
    fn the_firmware_color_units_decode_as_the_shot_programs_them() {
        let (tone, ycbcr) = firmware_units();
        let color = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        assert_eq!(
            color.matrix,
            [[1051, -72, 45], [-59, 1136, -53], [73, -202, 1153]]
        );
        assert_eq!(
            color.ycbcr,
            [[306, 601, 117], [-173, -339, 512], [512, -429, -83]]
        );
        for curve in &color.curves {
            assert_eq!(curve.len(), 16384);
            assert!(curve.windows(2).all(|w| w[0] <= w[1]));
            // Three segments 2^n wide per nibble 3 3 4 5 6 6 6 7 6 6 sum to
            // 1536: input 256 (x 24) is point 3 (1421), input 8192 (x 768)
            // point 21 (13165), as 14-bit levels' top bytes.
            assert_eq!(
                (curve[0], curve[256], curve[8192], curve[16383]),
                (0, 22, 205, 255)
            );
        }
        // Between knots the points are joined linearly: input 128 (x 12) is
        // halfway from point 1 to point 2.
        let point = |i: u64| i64::from((tone[&(0x224 + 4 * (i / 2))] >> (16 * (i % 2))) & 16383);
        assert_eq!(
            i64::from(color.curves[0][128]),
            ((point(1) + point(2) + 1) / 2) >> 6
        );
        // Rows of the matrix sum to 1024, so grey stays grey.
        assert_eq!(color.pixel([16383; 3]), [255, 128, 128]);
        assert_eq!(color.pixel([0; 3]), [0, 128, 128]);
        let grey = color.pixel([4096; 3]);
        assert_eq!(grey[1..], [128, 128]);
        // A red level reads red: Cr above, Cb below the neutral 128.
        let red = color.pixel([8192, 2048, 2048]);
        assert!(red[2] > 140 && red[1] < 128, "{red:?}");
        // Words are read, not built in: a halved red curve darkens red.
        let mut half = tone.clone();
        for i in 0..16u64 {
            let w = half[&(0x224 + 4 * i)];
            half.insert(0x224 + 4 * i, (w >> 1) & 0x7fff_7fff);
        }
        let darker = FirmwareColor::from_words(&half, &ycbcr)
            .unwrap()
            .pixel([8192, 2048, 2048]);
        assert!(darker[2] < red[2], "{darker:?} {red:?}");
        assert!(FirmwareColor::from_words(&BTreeMap::new(), &ycbcr).is_err());
        assert!(FirmwareColor::from_words(&tone, &BTreeMap::new()).is_err());
    }

    #[test]
    fn the_white_balance_is_off_by_default_exact_at_its_reference_and_relative_otherwise() {
        let (tone, ycbcr) = firmware_units();
        let plain = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        assert_eq!(plain.white_balance, None);
        let samples = [
            [0, 0, 0],
            [16383; 3],
            [4096; 3],
            [8192, 2048, 2048],
            [123, 4567, 8910],
        ];
        // The gains (R, G, B) an auto white-balance shot programs.
        let gains = |r: u32, g: u32, b: u32| {
            let mut words = tone.clone();
            words.insert(0x088, g << 16 | r);
            words.insert(0x08c, b);
            words
        };
        let reference = [9149, 4822, 9309];
        let shot = gains(9149, 4822, 9309);
        let same = plain.clone().with_white_balance(&shot, reference).unwrap();
        assert_eq!(same.white_balance, Some([4096; 3]));
        for s in samples {
            assert_eq!(same.pixel(s), plain.pixel(s));
        }
        // Gains not all programmed: the stage is left out.
        assert_eq!(
            plain.clone().with_white_balance(&tone, reference).unwrap(),
            plain
        );
        let partial = gains(9149, 4822, 0);
        assert_eq!(
            plain
                .clone()
                .with_white_balance(&partial, reference)
                .unwrap(),
            plain
        );
        assert!(
            plain
                .clone()
                .with_white_balance(&shot, [9149, 0, 9309])
                .is_err()
        );
        // Red gain doubled at the same green, blue gain halved: factors 2 and
        // 1/2 on the linear levels, before the matrix.
        let warm = gains(2 * 9149, 4822, 9309 / 2 + 1);
        let tinted = plain.clone().with_white_balance(&warm, reference).unwrap();
        // 9309 / 2 + 1 = 4655: 4655 x 4096 / 9309 = 2048 (rounded down).
        assert_eq!(tinted.white_balance, Some([8192, 4096, 2048]));
        assert_eq!(tinted.pixel([2048, 4096, 8192]), plain.pixel([4096; 3]));
        assert_ne!(tinted.pixel([4096; 3]), plain.pixel([4096; 3]));
        // A common scale of all three gains changes nothing.
        let scaled = gains(2 * 9149, 2 * 4822, 2 * 9309);
        let scaled = plain.clone().with_white_balance(&scaled, reference);
        assert_eq!(scaled.unwrap().white_balance, Some([4096; 3]));
        // Levels clip at full scale: a doubled red saturates like full red.
        assert_eq!(tinted.pixel([16383, 0, 0]), tinted.pixel([8192, 0, 0]));
        // The incandescent preset's gains (R lower, B higher) cool a grey:
        // Cb above, Cr below the neutral 128.
        let bulb = gains(5652, 4822, 13013);
        let bulb = plain.clone().with_white_balance(&bulb, reference).unwrap();
        let [_, cb, cr] = bulb.pixel([4096; 3]);
        assert!(cb > 128 && cr < 128, "{cb} {cr}");
    }

    /// The tone page's brightness words: weights 6, 14, 12 and the 40 points.
    fn brightness_words(tone: &BTreeMap<u64, u32>, points: [u32; 40]) -> BTreeMap<u64, u32> {
        let mut words = tone.clone();
        words.insert(0x004, 6 | 14 << 8 | 12 << 16);
        for i in 0..20 {
            words.insert(
                0x008 + 4 * i as u64,
                points[2 * i] | points[2 * i + 1] << 16,
            );
        }
        words
    }

    #[test]
    fn the_brightness_gain_keeps_a_neutral_table_and_follows_its_points() {
        let (tone, ycbcr) = firmware_units();
        let plain = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        assert_eq!(plain.brightness, None);
        let inputs = [
            [0; 3],
            [16383; 3],
            [4096; 3],
            [8192, 2048, 2048],
            [2048, 2048, 8192],
            [500, 900, 300],
            [16383, 9000, 12000],
        ];
        // Not programmed (a table of zeros): the stage is left out.
        assert_eq!(plain.clone().with_brightness_gain(&tone), plain);
        // The firmware's off state, 40 times 0x200: read, and no pixel
        // changes.
        let neutral = plain
            .clone()
            .with_brightness_gain(&brightness_words(&tone, [0x200; 40]));
        let (gain, weights) = neutral.brightness.as_ref().unwrap();
        assert_eq!(weights, &[6, 14, 12]);
        assert!(gain.iter().all(|&g| g == 0x200));
        for x in inputs {
            assert_eq!(neutral.pixel(x), plain.pixel(x));
        }
        // A flat 0x400 doubles every level before the matrix, up to full
        // scale.
        let double = plain
            .clone()
            .with_brightness_gain(&brightness_words(&tone, [0x400; 40]));
        assert_eq!(
            double.pixel([2048, 1024, 512]),
            plain.pixel([4096, 2048, 1024])
        );
        assert_eq!(
            double.pixel([12000, 9000, 9000]),
            plain.pixel([16383, 16383, 16383])
        );
        // One octave of b per segment: each segment starts on its first
        // point, at b = 0, 4, 8, 16, ..., 8192, and the table ends on its
        // last point.
        let ramp: [u32; 40] = std::array::from_fn(|i| 0x200 + 8 * i as u32);
        let ramped = plain
            .clone()
            .with_brightness_gain(&brightness_words(&tone, ramp));
        let (gain, _) = ramped.brightness.as_ref().unwrap();
        let mut start = 0;
        for (k, width) in GAIN_WIDTHS.into_iter().enumerate() {
            assert_eq!(u32::from(gain[start as usize]), ramp[3 * k], "segment {k}");
            start += width;
        }
        assert_eq!(start, 16384);
        assert_eq!(u32::from(gain[16383]), ramp[39]);
        // A table shaped like PROVIA's (0x366 over the first 22 points, then
        // down to 0x200): greys brighten most in the shadows, stay grey, and
        // full scale stays put.
        let provia: [u32; 40] = std::array::from_fn(|i| match i {
            0..22 => 0x366,
            _ => 0x366 - (0x366 - 0x200) * (i as u32 - 21) / 18,
        });
        let lifted = plain
            .clone()
            .with_brightness_gain(&brightness_words(&tone, provia));
        let mut last = 0;
        for v in [64u16, 256, 1024, 4096] {
            let (p, q) = (plain.pixel([v; 3]), lifted.pixel([v; 3]));
            assert!(q[0] > p[0] && q[1..] == [128, 128], "{v} {p:?} {q:?}");
            assert!(q[0] >= last, "{v}");
            last = q[0];
        }
        assert_eq!(lifted.pixel([16383; 3]), plain.pixel([16383; 3]));
    }

    #[test]
    fn a_uniform_grey_develops_neutral_through_the_firmware_color() {
        let (tone, ycbcr) = firmware_units();
        let color = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        let (black, white) = (crate::imaging::BLACK, crate::imaging::WHITE);
        let grey = black + (white - black) / 4;
        let (lines, width, stride) = (12, 12, 32);
        let mut raw = vec![0; stride * lines];
        for y in 0..lines {
            for x in 0..width {
                raw[y * stride + 2 * x..][..2].copy_from_slice(&grey.to_le_bytes());
            }
        }
        let out = develop_firmware(&raw, stride, lines, width, (2, 2), &color).unwrap();
        assert_eq!((out.len(), out[0].len()), (12, 24));
        let linear = ((u32::from(grey - black)) * 16383 / u32::from(white - black)) as u16;
        let [y, ..] = color.pixel([linear; 3]);
        for line in &out {
            for p in line.as_chunks::<4>().0 {
                assert_eq!(*p, [y as u8, y as u8, 128, 128]);
            }
        }
        // The declared path of the same RAW is untouched by the option.
        let declared = develop(&raw, stride, lines, width, (2, 2), None).unwrap();
        assert_ne!(declared, out);
        assert!(develop_firmware(&raw, stride, lines, width + 8, (2, 2), &color).is_err());
    }

    #[test]
    fn the_chroma_matrix_follows_its_switch_keeps_greys_and_luma_and_greys_monochrome() {
        let (tone, ycbcr) = firmware_units();
        let plain = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        assert_eq!(plain.chroma, None);
        let inputs = [
            [0; 3],
            [16383; 3],
            [4096; 3],
            [8192, 2048, 2048],
            [2048, 2048, 8192],
            [500, 900, 300],
            [16383, 9000, 12000],
        ];
        let halves = |lo: i32, hi: i32| (lo as u32 & 0x1fff) | (hi as u32 & 0x1fff) << 16;
        let words = |switches: u32, m: [[i32; 2]; 2]| {
            let mut words = ycbcr.clone();
            words.insert(0x200, switches);
            words.insert(0x238, halves(m[0][0], m[0][1]));
            words.insert(0x23c, halves(m[1][1], m[1][0]));
            words
        };
        // PROVIA, as X-T3 5.11 programs it for a still (switches 0x30001515,
        // bit 4 on).
        let provia = [[1109, -31], [111, 1454]];
        let on = words(0x3000_1515, provia);
        // The switch not programmed or off, or the identity: the stage is
        // left out.
        let mut unswitched = on.clone();
        unswitched.remove(&0x200);
        assert_eq!(plain.clone().with_chroma_matrix(&unswitched), plain);
        assert_eq!(
            plain
                .clone()
                .with_chroma_matrix(&words(0x3000_1505, provia)),
            plain
        );
        let identity = words(0x3000_1515, [[1024, 0], [0, 1024]]);
        assert_eq!(plain.clone().with_chroma_matrix(&identity), plain);
        // A word the page does not hold reads as zero.
        let mut half = on.clone();
        half.remove(&0x23c);
        let half = plain.clone().with_chroma_matrix(&half);
        assert_eq!(half.chroma, Some([[1109, -31], [0, 0]]));
        // Switched on: the signed halves decode, own gain low, cross term
        // high.
        let color = plain.clone().with_chroma_matrix(&on);
        assert_eq!(color.chroma, Some(provia));
        // Luma unchanged, centred chroma through the matrix; a grey stays
        // grey.
        for x in inputs {
            let p = plain.pixel(x);
            let (cb, cr) = (p[1] - 128, p[2] - 128);
            let row = |k: [i32; 2]| ((k[0] * cb + k[1] * cr + 512) >> 10) + 128;
            assert_eq!(color.pixel(x), [p[0], row([1109, -31]), row([111, 1454])]);
        }
        assert_eq!(color.pixel([4096; 3])[1..], [128, 128]);
        // PROVIA's gains above 1024 saturate: a red's Cr moves away from 128.
        let red = [8192, 2048, 2048];
        let (p, q) = (plain.pixel(red), color.pixel(red));
        assert!(q[2] > p[2] && p[2] > 128, "{p:?} {q:?}");
        // A monochrome film's zero matrix, written or not held (the switch
        // on, no matrix words): every chroma neutral, luma kept.
        let zero = plain
            .clone()
            .with_chroma_matrix(&words(0x3000_1515, [[0; 2]; 2]));
        let unheld = plain.clone().with_chroma_matrix(&ycbcr);
        assert_eq!(unheld, zero);
        for x in inputs {
            let p = plain.pixel(x);
            assert_eq!(zero.pixel(x), [p[0], 128, 128]);
        }
    }

    /// The LUT unit's control words: enable, A and B one row per 8 bytes.
    fn lut_control(enable: u32, a: [[i32; 3]; 3], b: [[i32; 3]; 3]) -> BTreeMap<u64, u32> {
        let half = |v: i32| v as u32 & 0x1fff;
        let mut words = BTreeMap::from([(0, enable)]);
        for (base, m) in [(0x04, a), (0x1c, b)] {
            for (row, r) in m.iter().enumerate() {
                let o = base + 8 * row as u64;
                words.insert(o, half(r[0]) | half(r[1]) << 16);
                words.insert(o + 4, half(r[2]));
            }
        }
        words
    }

    /// A table whose node `(r, g, b)` holds `f(r, g, b)` as 12-bit levels.
    fn lut_table(f: impl Fn(i64, i64, i64) -> [i64; 3]) -> BTreeMap<u64, u32> {
        let mut words = BTreeMap::new();
        for i in 0..4096u64 {
            let (r, g, b) = ((i % 16) as i64, (i / 16 % 16) as i64, (i / 256) as i64);
            let v = f(273 * r, 273 * g, 273 * b).map(|v| v.clamp(0, 4095) as u32);
            words.insert(8 * i, v[0] | v[1] << 16);
            words.insert(8 * i + 4, v[2]);
        }
        words
    }

    /// The Q10 inverse of a Q10 matrix.
    fn inverse(m: [[i32; 3]; 3]) -> [[i32; 3]; 3] {
        let a = m.map(|r| r.map(|v| f64::from(v) / 1024.0));
        let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
            - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
        std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let (r, c) = ([(j + 1) % 3, (j + 2) % 3], [(i + 1) % 3, (i + 2) % 3]);
                let minor = a[r[0]][c[0]] * a[r[1]][c[1]] - a[r[0]][c[1]] * a[r[1]][c[0]];
                (minor / det * 1024.0).round() as i32
            })
        })
    }

    #[test]
    fn an_identity_lut3d_between_inverse_matrices_keeps_pixels_and_a_disabled_unit_is_ignored() {
        let (tone, ycbcr) = firmware_units();
        let plain = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        let b = plain.ycbcr;
        let a = inverse(b);
        let identity = lut_table(|r, g, b| [r, g, b]);
        // Enable bit clear (another bit set): the stage is left out.
        let off = plain
            .clone()
            .with_lut3d(&lut_control(0x100, a, b), &identity);
        assert_eq!(off, plain);
        let lut = plain.clone().with_lut3d(&lut_control(1, a, b), &identity);
        let decoded = lut.lut.as_ref().unwrap();
        assert_eq!((decoded.to_rgb, decoded.to_ycbcr), (a, b));
        assert_eq!(decoded.nodes[1], [273, 0, 0]);
        assert_eq!(decoded.nodes[256], [0, 0, 273]);
        assert_eq!(decoded.nodes[4095], [4095; 3]);
        // Through A, the identity grid and B, every level comes back within
        // the rounding.
        for x in [
            [0; 3],
            [16383; 3],
            [4096; 3],
            [8192, 2048, 2048],
            [2048, 2048, 8192],
            [500, 900, 300],
            [16383, 9000, 12000],
        ] {
            let (p, q) = (plain.pixel(x), lut.pixel(x));
            assert!(
                p.iter().zip(q).all(|(p, q)| (p - q).abs() <= 1),
                "{x:?}: {p:?} {q:?}"
            );
        }
    }

    #[test]
    fn a_sepia_lut3d_after_a_zero_chroma_matrix_tints_the_greys() {
        let (tone, ycbcr) = firmware_units();
        let mut mono = ycbcr.clone();
        // A monochrome film: the 2x2 chroma matrix switched on and zero.
        mono.insert(0x200, 0x3000_1115);
        let grey = FirmwareColor::from_words(&tone, &mono)
            .unwrap()
            .with_chroma_matrix(&mono);
        let b = grey.ycbcr;
        let a = inverse(b);
        // Luminance plus a warm tint, as the firmware's Sepia table holds it.
        let sepia = lut_table(|r, g, b| {
            let l = (306 * r + 601 * g + 117 * b) >> 10;
            [l + 200, l, l - 200]
        });
        let toned = grey.clone().with_lut3d(&lut_control(1, a, b), &sepia);
        for x in [[4096; 3], [8192, 2048, 2048], [500, 900, 300]] {
            let (p, q) = (grey.pixel(x), toned.pixel(x));
            // The chroma matrix leaves a neutral grey; the table after it
            // tints it, red up and blue down.
            assert_eq!(p[1..], [128, 128]);
            assert!(q[2] > 128 && q[1] < 128, "{x:?}: {q:?}");
            assert!((p[0] - q[0]).abs() <= 4, "{x:?}: {p:?} {q:?}");
        }
    }

    #[test]
    fn the_luma_bands_keep_the_off_state_and_follow_the_provia_law() {
        let (tone, mut ycbcr) = firmware_units();
        let plain = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        assert_eq!(plain.luma_bands, None);
        let inputs = [
            [0; 3],
            [16383; 3],
            [4096; 3],
            [8192, 2048, 2048],
            [2048, 2048, 8192],
            [500, 900, 300],
            [16383, 9000, 12000],
        ];
        let band = |slope: i32, gain: u32| (slope as u32 & 0x7ff) | gain << 16;
        // Not programmed (five zero gains): the stage is left out.
        assert_eq!(plain.clone().with_luma_bands(&ycbcr), plain);
        // Off, as the firmware programs it (bounds 0, slopes 0, gains
        // 0x100): read, and no pixel changes.
        ycbcr.insert(0x258, 0);
        for i in 0..5 {
            ycbcr.insert(0x25c + 4 * i, band(0, 0x100));
        }
        let off = plain.clone().with_luma_bands(&ycbcr);
        assert!(off.luma_bands.is_some());
        for x in inputs {
            assert_eq!(off.pixel(x), plain.pixel(x));
        }
        // PROVIA, as X-T3 5.11 programs it for a still.
        ycbcr.insert(0x258, 64 | 128 << 8 | 192 << 16 | 230 << 24);
        let provia = [(128, 208), (64, 224), (0, 256), (-64, 304), (-256, 476)];
        for (i, (slope, gain)) in provia.into_iter().enumerate() {
            ycbcr.insert(0x25c + 4 * i as u64, band(slope, gain));
        }
        let provia = plain.clone().with_luma_bands(&ycbcr);
        let (bounds, _) = provia.luma_bands.unwrap();
        assert_eq!(bounds, [64, 128, 192, 230]);
        let f = |y: i32| provia.luma_gain(y).unwrap();
        // Lower saturation in the darks and the whites, none in the
        // midtones; Y outside 0..255 takes the end bands.
        assert_eq!(
            [-9, 0, 64, 128, 192, 229, 230, 255, 300].map(f),
            [208, 208, 240, 256, 256, 246, 246, 221, 221]
        );
        // Continuous at every bound, to one step.
        for b in bounds {
            assert!((f(b) - f(b - 1)).abs() <= 1, "bound {b}");
        }
        // Luma unchanged, centred chroma scaled; a grey stays grey.
        for x in inputs {
            let p = plain.pixel(x);
            let k = f(p[0]);
            let scaled = |c: i32| (((c - 128) * k + 128) >> 8) + 128;
            assert_eq!(provia.pixel(x), [p[0], scaled(p[1]), scaled(p[2])]);
        }
        assert_eq!(provia.pixel([4096; 3])[1..], [128, 128]);
        // A dark red loses saturation.
        let dark = [1024, 256, 256];
        let (p, q) = (plain.pixel(dark), provia.pixel(dark));
        assert!(p[0] < 64 && p[2] > 128, "{p:?}");
        assert!(q[2] < p[2] && q[0] == p[0], "{p:?} {q:?}");
    }

    /// drm_fourcc.h's layout: Y0 1, Cb 5, Y1 2, Y2 3, Cr 6, Y3 4.
    #[test]
    fn y0l2_blocks_hold_the_drm_fourcc_bit_positions() {
        let block = y0l2_block([1, 2, 3, 4], 5, 6);
        assert_eq!(block, 1 | 5 << 10 | 2 << 20 | 3 << 32 | 6 << 42 | 4 << 52);
        assert_eq!(y0l2_block([0x7ff; 4], 0x7ff, 0x7ff) >> 30 & 3, 0, "alpha 0");
        let row = [
            block.to_le_bytes(),
            y0l2_block([7, 8, 9, 10], 11, 12).to_le_bytes(),
        ]
        .concat();
        let samples: Vec<[u16; 3]> = (0..4)
            .flat_map(|x| [y0l2_sample(&row, x, 0), y0l2_sample(&row, x, 1)])
            .collect();
        assert_eq!(
            samples,
            [
                [1, 5, 6],
                [3, 5, 6],
                [2, 5, 6],
                [4, 5, 6],
                [7, 11, 12],
                [9, 11, 12],
                [8, 11, 12],
                [10, 11, 12]
            ]
        );
    }

    #[test]
    fn yc_rows_pack_lines_or_y0l2_blocks_from_scaled_lines() {
        // 8 pixels: luma 10 x pixel, Cb the pair, Cr 200 - the pair.
        let line: Vec<u8> = (0..4u8)
            .flat_map(|p| [20 * p, 20 * p + 10, p, 200 - p])
            .collect();
        let scaled = scaled_line(&line, 8, 6);
        let lumas: Vec<u16> = scaled.iter().map(|s| s[0] >> 2).collect();
        assert_eq!(lumas, [0, 10, 20, 40, 50, 60]);
        assert_eq!(scaled[3][1..], [2 << 2, 198 << 2]);
        let packed = yc_row(YcLayout::Lines, &scaled, &[]);
        assert_eq!(packed[..8], [0, 10, 0, 200, 20, 40, 1, 199]);
        let lower = scaled_line(&line, 8, 6);
        let tiled = yc_row(YcLayout::Y0l2, &scaled, &lower);
        assert_eq!(tiled.len(), 3 * 8);
        assert_eq!(y0l2_sample(&tiled[8..], 1, 1), [40 << 2, 1 << 2, 199 << 2]);
        assert_eq!(YcLayout::Y0l2.lines(), 2);
    }

    #[test]
    fn size_and_step_words_decode_as_the_shot_programs_them() {
        assert_eq!(size(0xfd8_1790), (4057, 6033));
        assert_eq!(size(0xf9f_176f), (4000, 6000));
        assert_eq!(step(0x1000), Some(1.));
        assert_eq!(step(0x1_1000), Some(2.));
        assert!((step(0x2_2005).unwrap() - 8.0049).abs() < 1e-3);
        assert_eq!(step(0x2_0000), None);
    }

    #[test]
    fn a_uniform_color_develops_to_its_jfif_ycbcr() {
        // Linear red 1, green 0.5, blue 0 through the declared response.
        let (black, white) = (crate::imaging::BLACK, crate::imaging::WHITE);
        let level = |c: u8| match c {
            0 => white,
            1 => black + ((0.5 * f64::from(white - black)) as u16),
            _ => black,
        };
        let (lines, width, stride) = (12, 12, 32);
        let mut raw = vec![0; stride * lines];
        for y in 0..lines {
            for x in 0..width {
                let v = level(XTRANS[(y + 2) % 6][(x + 2) % 6]);
                raw[y * stride + 2 * x..][..2].copy_from_slice(&v.to_le_bytes());
            }
        }
        let out = develop(&raw, stride, lines, width, (2, 2), None).unwrap();
        assert_eq!((out.len(), out[0].len()), (12, 24));
        let [y, cb, cr] = ycbcr([255, 188, 0]);
        for line in &out {
            for p in line.as_chunks::<4>().0 {
                assert_eq!(*p, [y as u8, y as u8, cb as u8, cr as u8]);
            }
        }
        assert!(develop(&raw, stride, lines, width + 8, (2, 2), None).is_err());
    }

    #[test]
    fn the_wrong_tile_phase_mixes_the_colors() {
        let (lines, width, stride) = (12, 12, 24);
        let mut raw = vec![0; stride * lines];
        for y in 0..lines {
            for x in 0..width {
                let v = if XTRANS[y % 6][x % 6] == 0 {
                    crate::imaging::WHITE
                } else {
                    0
                };
                raw[y * stride + 2 * x..][..2].copy_from_slice(&v.to_le_bytes());
            }
        }
        let red = develop(&raw, stride, lines, width, (0, 0), None).unwrap();
        assert!(red.iter().flatten().skip(3).step_by(4).all(|&cr| cr == 255));
        let shifted = develop(&raw, stride, lines, width, (0, 1), None).unwrap();
        assert!(
            shifted
                .iter()
                .flatten()
                .skip(3)
                .step_by(4)
                .any(|&cr| cr != 255)
        );
    }

    #[test]
    fn the_resizer_copies_at_step_one_and_averages_when_scaling() {
        let s = Scale {
            stride: 16,
            lines: 2,
            width: 4,
            out_lines: 2,
            out_width: 4,
            step_x: 1.,
            step_y: 1.,
        };
        let mut source = vec![0; 32];
        source[..8].copy_from_slice(&[10, 20, 100, 200, 30, 40, 110, 210]);
        source[16..24].copy_from_slice(&[50, 60, 120, 220, 70, 80, 130, 230]);
        let copy = resample(&source, s).unwrap();
        assert_eq!(copy, vec![source[..8].to_vec(), source[16..24].to_vec()]);
        let half = resample(
            &source,
            Scale {
                out_lines: 1,
                out_width: 2,
                step_x: 2.,
                step_y: 2.,
                ..s
            },
        )
        .unwrap();
        // Y: (10 + 20 + 50 + 60) / 4 and (30 + 40 + 70 + 80) / 4; chroma of all four pixels each.
        assert_eq!(half, vec![vec![35, 55, 115, 215]]);
        assert!(resample(&source, Scale { stride: 0, ..s }).is_err());
    }

    /// Color-unit words of an emulated X-T20 2.11 PROVIA shot (bootemu).
    pub(crate) fn provia() -> BTreeMap<u64, u32> {
        let mut words = BTreeMap::new();
        let groups: [(u64, &[u32]); 6] = [
            (
                0x204,
                &[
                    0x2fe026c, 0x362033e, 0x37c0374, 0x37e037e, 0x36a0372, 0x34e0356, 0x3240340,
                    0x3000312, 0x2d602dc, 0x2a002c8, 0x200022e,
                ],
            ),
            (
                0x300,
                &[0x1fa90409, 0x4e, 0x4831fb8, 0x1fc5, 0x1eed004c, 0x4c7],
            ),
            (
                0x400,
                &[
                    0xc50000, 0x47203bb, 0x66b056d, 0x99c076d, 0xdf50be8, 0x15971291, 0x1dc2185f,
                    0x253f21c8, 0x2b6528a9, 0x30092daf, 0x336b31c2, 0x38da36a2, 0x3cd83ade,
                    0x3fff3e9a, 0x3fff0000,
                ],
            ),
            (0x504, &[0x1fd60434, 0x6f0577]),
            (
                0x540,
                &[
                    0xe6c08040, 0xd00080, 0xe00040, 0x1000000, 0x13007c0, 0x1dc0700,
                ],
            ),
            (0xa58, &[0x65554322, 6]),
        ];
        for (start, group) in groups {
            for (i, &w) in group.iter().enumerate() {
                words.insert(start + 4 * i as u64, w);
            }
        }
        for copy in [0x43c, 0x478] {
            for i in 0..15 {
                words.insert(copy + 4 * i, words[&(0x400 + 4 * i)]);
            }
        }
        words
    }

    /// The still tone block (0x1a51edc / 0xfffac000 offsets) a PROVIA still
    /// programs: brightness table, matrix, and the three curve slots. The
    /// words are the color unit's measured copies at their still offsets.
    pub(crate) fn still() -> BTreeMap<u64, u32> {
        let live = provia();
        let mut words = BTreeMap::new();
        for i in 0..11 {
            words.insert(0x008 + 4 * i, live[&(0x204 + 4 * i)]);
        }
        for i in 0..6 {
            words.insert(0x204 + 4 * i, live[&(0x300 + 4 * i)]);
        }
        for slot in 0..3 {
            for i in 0..15 {
                words.insert(
                    0x21c + 0x3c * slot + 4 * i,
                    live[&(0x400 + 0x3c * slot + 4 * i)],
                );
            }
        }
        words
    }

    /// Halve every point of one still slot.
    fn halve_slot(words: &mut BTreeMap<u64, u32>, slot: u64) {
        for i in 0..14 {
            let w = words[&(0x21c + 0x3c * slot + 4 * i)];
            let half = ((w & 0x3fff) / 2) | ((((w >> 16) & 0x3fff) / 2) << 16);
            words.insert(0x21c + 0x3c * slot + 4 * i, half);
        }
    }

    #[test]
    fn the_color_unit_decodes_as_the_x70_film_stage() {
        let words = provia();
        assert_eq!(color_offset(0x400), Some(0x300));
        assert_eq!(color_offset(0x508), Some(0x400));
        assert_eq!(color_offset(0x500), Some(0xa58));
        assert_eq!(color_offset(0x700), None);
        let film = film(None, &words).unwrap();
        // Gray stays neutral, white is white and black is black.
        let gray = film.develop([4096; 3]);
        assert!(
            gray[1].abs_diff(128) <= 1 && gray[2].abs_diff(128) <= 1,
            "{gray:?}"
        );
        assert!(film.develop([16383; 3])[0] >= 250);
        assert!(film.develop([0; 3])[0] <= 5);
        // Red has red chroma.
        let red = film.develop([16383, 0, 0]);
        assert!(red[2] > 200 && red[1] < 128, "{red:?}");
        assert!(super::film(None, &BTreeMap::new()).is_err());
    }

    #[test]
    fn the_still_tone_unit_holds_its_own_matrix_and_three_slots() {
        assert_eq!(CURVE_SLOT_CHANNELS, [0, 1, 2]);
        let live = provia();
        let stock = still();
        let stock_film = film(Some(&stock), &live).unwrap();
        let live_film = film(None, &live).unwrap();
        let input = [6000, 3000, 2000];
        // The stock still block carries the color unit's words: equal slots
        // develop like the single-curve law.
        assert_eq!(stock_film.develop(input), live_film.develop(input));

        // A still slot moves its channel in the still film only.
        for slot in 0..3 {
            let mut slots = stock.clone();
            halve_slot(&mut slots, slot);
            let changed = film(Some(&slots), &live).unwrap();
            let (stock_color, changed_color) = (stock_film.color(input), changed.color(input));
            for channel in 0..3 {
                let of_slot = CURVE_SLOT_CHANNELS
                    .iter()
                    .position(|&s| s == slot as usize)
                    .unwrap();
                if channel == of_slot {
                    assert_ne!(changed_color[channel], stock_color[channel], "slot {slot}");
                } else {
                    assert_eq!(changed_color[channel], stock_color[channel], "slot {slot}");
                }
            }
            assert_eq!(
                film(None, &live).unwrap().develop(input),
                live_film.develop(input)
            );
        }

        // The still matrix is the still block's, the live matrix the color
        // unit's: a mismatch shows in the right unit's output only.
        let mut still_matrix = stock.clone();
        still_matrix.insert(0x204, 0x1f71040b);
        assert_ne!(
            film(Some(&still_matrix), &live).unwrap().color(input),
            stock_film.color(input)
        );
        let mut live_matrix = live.clone();
        live_matrix.insert(0x300, 0x1f71040b);
        assert_ne!(
            film(None, &live_matrix).unwrap().color(input),
            live_film.color(input)
        );
        assert_eq!(
            film(Some(&stock), &live_matrix).unwrap().color(input),
            stock_film.color(input)
        );
    }

    #[test]
    fn each_still_slot_is_the_channel_the_constant_names() {
        let live = provia();
        let stock = still();
        let mut slots = stock.clone();
        halve_slot(&mut slots, 1);
        halve_slot(&mut slots, 2);
        halve_slot(&mut slots, 2);
        let joint = film(Some(&slots), &live).unwrap();
        for (channel, &slot) in CURVE_SLOT_CHANNELS.iter().enumerate() {
            // Every slot carries this channel's curve: a single-curve film.
            let mut all = stock.clone();
            let slot = slot as u64;
            for other in 0..3 {
                for i in 0..15 {
                    let w = slots[&(0x21c + 0x3c * slot + 4 * i)];
                    all.insert(0x21c + 0x3c * other + 4 * i, w);
                }
            }
            let single = film(Some(&all), &live).unwrap();
            for input in [[1000, 2000, 3000], [6000, 3000, 2000], [16383, 8000, 4000]] {
                assert_eq!(
                    joint.color(input)[channel],
                    single.color(input)[channel],
                    "channel {channel} input {input:?}"
                );
            }
        }
    }

    #[test]
    fn the_film_law_develops_a_uniform_color() {
        let words = provia();
        let film = film(None, &words).unwrap();
        let (lines, width, stride) = (12, 12, 32);
        let mut raw = vec![0; stride * lines];
        for y in 0..lines {
            for x in 0..width {
                let v = if XTRANS[(y + 2) % 6][(x + 2) % 6] == 1 {
                    crate::imaging::WHITE
                } else {
                    crate::imaging::BLACK
                };
                raw[y * stride + 2 * x..][..2].copy_from_slice(&v.to_le_bytes());
            }
        }
        let unity = [1 << 12; 3];
        let out = develop(&raw, stride, lines, width, (2, 2), Some((&film, unity))).unwrap();
        let [y, cb, cr] = film.develop([0, 16383, 0]);
        for line in &out {
            for p in line.as_chunks::<4>().0 {
                assert_eq!(*p, [y, y, cb, cr]);
            }
        }
        assert!(cb < 128 && cr < 128);
    }

    #[test]
    fn white_balance_acts_by_its_ratio_to_the_reference() {
        let mut words = provia();
        // An AUTO pass and an incandescent pass of emulated shots (bootemu).
        words.insert(0x100, 0x12e_025b);
        words.insert(0x104, 0x227);
        let reference = [603, 302, 551];
        assert_eq!(white_balance(&words, reference).unwrap(), [4096; 3]);
        // The same ratios at twice the scale.
        assert_eq!(white_balance(&words, [1206, 604, 1102]).unwrap(), [4096; 3]);
        words.insert(0x100, 0x12e_018a);
        words.insert(0x104, 0x34c);
        let [r, g, b] = white_balance(&words, reference).unwrap();
        assert!(
            r < 4096 * 7 / 10 && g == 4096 && b > 4096 * 15 / 10,
            "{r} {g} {b}"
        );
        // Gray turns blue under the incandescent preset.
        let film = film(None, &words).unwrap();
        let gray = crate::imaging::BLACK + (crate::imaging::WHITE - crate::imaging::BLACK) / 4;
        let raw: Vec<u8> = (0..12 * 12).flat_map(|_| gray.to_le_bytes()).collect();
        let out = develop(&raw, 24, 12, 12, (0, 0), Some((&film, [r, g, b]))).unwrap();
        assert!(out[6][2] > 140 && out[6][3] < 116, "{:?}", &out[6][..4]);
        words.remove(&0x104);
        assert!(white_balance(&words, reference).is_err());
    }

    #[test]
    fn a_width_above_the_stride_reads_into_the_next_row() {
        // Playback of a 5008-wide still declares 5020 pixels over a 5008-pixel
        // stride; scaled down here: 6 pixels over a 4-pixel stride, 2 lines.
        let s = Scale {
            stride: 8,
            lines: 2,
            width: 6,
            out_lines: 2,
            out_width: 6,
            step_x: 1.,
            step_y: 1.,
        };
        let source: Vec<u8> = (0..20).collect();
        let rows = resample(&source, s).unwrap();
        assert_eq!(rows[0], (0..12).collect::<Vec<u8>>());
        assert_eq!(rows[1], (8..20).collect::<Vec<u8>>());
    }
}
