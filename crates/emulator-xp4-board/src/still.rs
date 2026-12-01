//! Declared still-processing engines of the XP4.
//!
//! After the RAW read-out, the X-T3 5.11 still chain runs one engine per
//! step, each from its own driver. An engine here is the smallest contract
//! that lets the driver run honestly: the words the driver writes (and the
//! bits each may hold), the words it reads, the status bits the engine
//! owns, one start bit, and a completion after declared virtual time that
//! raises a level interrupt until the driver acknowledges it. Any other
//! access refuses. What each engine computes is declared per engine in
//! [`Output`]; an engine whose output is not computed leaves its
//! destination buffers untouched.
//!
//! # IIFP (0xfff6f000)
//!
//! The still step "recfIifpProcess" drives the engine through its driver:
//!
//! - Init powers the engine's clock, then the reset handshake writes +0x00
//!   with bit 31 clear and polls until bit 31 reads set, and writes
//!   +0x84 = 1.
//! - The programmer copies a 0x80-byte descriptor and writes it through one
//!   setter per field: +0x00 bits 5..4, 16, 18..17, bits 9..8 and +0x0c
//!   bits 29..16, bits 13..12, 20, 22..21, 29..24 and +0x48 bits 30..16,
//!   address pairs (low word, bits 1..0 of the high word) at +0x04/+0x08,
//!   +0x10/+0x14, +0x20..+0x2c and +0x30..+0x44, the packed fields
//!   +0x4c..+0x54, +0x58/+0x5c, +0x60..+0x6c and +0x70/+0x74, and +0x78
//!   bits 14..12, 30..28 with +0x7c.
//! - The start registers the handler on interrupt line 134, writes
//!   +0x88 = 1, then polls until +0x78 bits 8 and 24 both read
//!   set, sets +0x78 bits 15 and 31, writes the job buffer pair
//!   +0x18/+0x1c and sets +0x00 bits 31 and 0.
//! - The handler reads +0x80 (the step takes bit 5 clear as
//!   success), writes +0x84 = 1 and calls the job callback.
//! - The end clears +0x78 bits 15 and 31 and polls bits 8 and 24
//!   again, writes +0x88 = 0, then repeats the reset
//!   handshake and +0x84 = 1.
//!
//! +0x00 and +0x78 are updated read-modify-write, so the status bits they
//! read (+0x00 bit 31, +0x78 bits 8 and 24) come back in writes; the engine
//! ignores written status bits. The start bit +0x00 bit 0 never reads back,
//! so the reset handshake's read-modify-write does not start a second job.
//! +0x80 reads 0: no error bits. The role of +0x88 (written 1 before the
//! start and 0 after the end) is not decoded; the engine keeps its value.
//! In an emulated X-T3 5.11 still capture the descriptor points +0x10 at the
//! RAW active area (the read-out buffer + 36 lines of 0x31e0 bytes), +0x48
//! holds 0x18f0 (the line pitch in pixels) and +0x20..+0x40 hold five small
//! DRAM tables. What it computes is not decoded, so its output is declared
//! as not computed.
//!
//! # RESZ output (opt-in)
//!
//! [`Engine::computing`] makes a finished RESZ job scale its picture
//! ([`Output::Resize`]); every other engine has no computed output. The
//! words are the ones the X-T3 5.11 drivers program for a packed 4:2:2
//! picture (Y0 Y1 Cb Cr per pixel pair, the JPEG decoder's output) in
//! still capture and playback:
//!
//! - +0x0c and +0x18: source and output size, (lines - 1) << 16 |
//!   (pixels - 1), as [`fujimod_emulator_xpp::development::size`];
//! - +0x1c and +0x20: horizontal and vertical steps in source pixels per
//!   output pixel, 2^(bits 31..16) x (bits 15..0) / 0x1000, as
//!   [`fujimod_emulator_xpp::development::step`] (playback of a 3120 x 2080
//!   shot to 720 x 480: 0x21155 and 0x21156, 4.333);
//! - +0xc0 / +0xc4: source address (bits 33..32, bits 31..0), +0xd0 its
//!   pitch in bytes; +0xd4 / +0xd8 and +0xe4 the same for the output.
//!
//! Each output pixel takes the luma of the source pixel at the floor of its
//! scaled position, and each output pixel pair the chroma of the pair that
//! holds its first pixel. Nearest neighbour is a declared law: the drivers
//! program no interpolation kernel, so the engine's filter is fixed and
//! unknown. Not modeled: +0x10 (written 0), +0x14 (the size after the
//! pre-decimation the step's upper bits select), the second address pair
//! of each side (+0xc8 / +0xcc, +0xdc / +0xe0, written 0), +0x24 (0x1000
//! in its low 13 bits) and +0x3c (1 | 1 << 16).
//!
//! The placement (opt-in, [`Engine::lens_distortion`], [`Distortion`]) is
//! the record 0x11131d4 writes: +0x28 Q12 scales (x, y << 16), +0x2c /
//! +0x30 the source position of the output centre in 1/8 pixel of the
//! source after the step's pre-decimation, +0x34 the last source pixel and
//! line, +0x38 the radius of each axis and +0x40..+0xb8 31 Q16 radial
//! factors. Every X-T4 2.12 job measured programs the centre of its
//! source (playback of 6268 x 4160 at step 4 x 1.733: 783, 519.5), so a job
//! maps around it: output pixel (x, y) reads the source at centre + d x step
//! x scale x T(i), d its offset from the output centre ((w - 1) / 2,
//! (h - 1) / 2). The full-size store of a RAW conversion (6256 x 4176 to
//! 6240 x 4160) thereby crops 6 pixels and 8 lines from the top left, as
//! the camera's JPEG does. X-T4 2.12 programs a table that is not the
//! identity only for that store, and only for a lens that needs it (XF50mm
//! F2: up to 0.93%; XF56mm F1.2: the identity); preview and playback jobs,
//! and every X-T3 job measured, keep the identity. T is interpolated
//! linearly at i = (dx / rx)^2 + (dy / ry)^2, with rx and ry 1.25 x the
//! +0x38 halves: the index law and that factor are fitted to RAW
//! conversions against the camera's own JPEGs, not decoded. A job without
//! a centre (+0x2c and +0x30 both 0) scales from the top left. The sample
//! is nearest, as above.
//!
//! The format word +0x08 holds 0x100 in every job above.
//!
//! The 4K movie programs +0x08 = 0x133: source (bits 1..0) and output
//! (bits 5..4) format 3, two picture lines per pitch row. 0x1dad1e0 accepts
//! only formats 0 and 3, and doubles the line length for 3 (<< 2 instead
//! of << 1). A format 3 side is read or written as
//! Y0L2 rows ([`fujimod_emulator_xpp::development::Y0L2`]): RECC's 4K output
//! (see below) and the Mali-V61 encoder's 10-bit frame, format 0x121, one
//! plane (driver 0x109a248). 2636 source lines then fill 1318 rows at
//! pitch 0x9000 and 2160 output lines exactly the 1080 rows of the encoder
//! ring at pitch 0x5600. An odd output height repeats its last line; a
//! Y0L2 block takes the chroma of its upper left pixel.
//!
//! A format 1 source is 10-bit 4:2:2 lines: the firmware's line length
//! 0x11563bc gives 8n/3 bytes for n pixels of format 0x80402 (RESZ code 1,
//! 0x1e74404) and its alignment 0x1e891e0 six pixels, so six pixels fill
//! 16 bytes, four little-endian words of three 10-bit samples. The order of
//! the samples in those words is not read; it is declared as the usual
//! one, Cb0 Y0 Cr0, Y1 Cb2 Y2, Cr2 Y3 Cb4, Y4 Cr4 Y5 at bits 0, 10 and 20.
//! A line takes ceil(width / 6) x 16 bytes. Format 1 outputs and format 2
//! on either side refuse.
//!
//! # RECC output (opt-in)
//!
//! [`Engine::developing`] makes a finished RECC pass write its picture
//! ([`Output::Develop`]) from a RAW the wiring declares ([`Raw`]: where the
//! sensor writes it, its pitch and the X-Trans site of its first sample).
//! X-T3 5.11 programs three passes a still (0x1dc3490):
//!
//! - mode +0x08 = 0x620000, twice: channel 1 reads 16-bit RAW samples at
//!   +0x0c (bits 33..32 at +0x10), pitch +0x14, from line +0x1c >> 16;
//!   +0x18 is the band, lines << 16 | samples (2088 x 6256). Channel 4
//!   writes the packed 4:2:2 picture at +0x70 (+0x74), pitch +0x80, from
//!   line +0x54 >> 16. The two passes are the halves of one picture (lines
//!   0 and 2088), written 64 lines and 128 pixels into the picture buffer.
//! - mode +0x08 = 0x620001: output select 1 (bits 2..0, 0x1dc2f74), which
//!   a still with a RAW file programs. The select comes from the step code
//!   (0x1e8ffa0: codes 0 and 1); one such step is the defect correction,
//!   whose output may sit just before the RAW (in place). The driver
//!   (0x1dc2980) clears the enable (bit 24) of +0x8c, keeps +0x88 and
//!   +0x90, and moves +0x70 (+0x74) back by +0x80 x (+0x1c >> 16) +
//!   2 x (+0x1c bits 15..0), the source window's start. The model writes
//!   the band's 16-bit RAW samples unchanged (no defect is corrected), each
//!   at its source line, so line `j` of the band lands at +0x70 +
//!   (+0x1c >> 16 + j) x +0x80. A later band that reads that output takes
//!   the X-Trans site of the samples' source line and column, until the
//!   copy pass. Declared: the samples' identity and that placement. An
//!   output start (+0x54) other than 0, or an output pitch (+0x80) other
//!   than the source pitch (+0x14), refuses.
//!   Selects 2 and 3 on a band refuse.
//! - mode +0x08 = 0x621000: a band of RAW conversion from the playback menu,
//!   programmed as a 0x620000 band but from a RAW read back from a RAF file
//!   (recfCreateReccParam 0x1e89358: input format field +0x08 bits 13..12 =
//!   1, from the file RAW's layout flag 0x200000; 0 and 1 are both 16-bit
//!   samples at the same pitch). The model develops it as a 0x620000 band.
//!   That RAW is not in the declared sensor RAW, so its X-Trans site comes
//!   from [`Engine::file_raw`]: the site of the sample at +0x0c, line
//!   +0x1c >> 16 adding to it as in the sensor RAW. Declared: that the two
//!   layouts hold the same samples, and the site. Without a declared site, the
//!   band refuses. Input formats 2 and 3 (packed 12 and 10 bits) refuse.
//! - mode +0x08 = 2: channel 2 reads +0x3c (+0x40), pitch +0x4c, size +0x50
//!   (lines << 16 | pixels, 4176 x 6256), and channel 4 writes it at the
//!   start of the buffer.
//!
//! - mode +0x08 = 0x422000, the 4K movie (service 0x1293, recfReccProcess
//!   0x1e901d0), two bands a frame: channel 1 reads the RAW at +0x0c
//!   (+0x10), pitch +0x14 (0x3600), from line +0x1c >> 16 (332, then
//!   2084), +0x20 samples a line (6272: 6252 rounded up to 32). Channel 4
//!   writes +0x50 >> 16 lines (1316, then 1320) of +0x58 pixels (4704) at
//!   +0x70 (+0x74), pitch +0x80, from line +0x54 >> 16 (0, then 1314): the
//!   firmware scales by 3/4 both ways (0x1e717e0). +0x6c bits 1..0 is the
//!   output code (0x1dc2f74, from the output format; 0x11563bc gives its
//!   bytes a pixel): 3 = 0x80802, 10-bit 4:2:0 in line pairs at twice the
//!   descriptor's pitch (0x1e89358 doubles it for that code alone), written
//!   as Y0L2 rows; 0 = 0x100402, packed 4:2:2 8-bit lines. Codes 1 and 2
//!   refuse.
//! - mode +0x08 = 0x642000, the 4K movie at 59.94p (CROP 1.18x on screen):
//!   the same two bands a frame, from a source window that starts at a
//!   column. Seen in an X-T3 5.11 run: +0x1c = 606 << 16 | 416, then
//!   2094 << 16 | 416, +0x20 = 5440 samples a line, +0x50 >> 16 = 1116
//!   lines of +0x58 = 4080 pixels (3/4 again), +0x54 >> 16 = 0, then 1116,
//!   pitch +0x14 = 0x3600, code 3. Channel 1 reads from +0x0c (+0x10) +
//!   (+0x1c >> 16) x +0x14 + 2 x (+0x1c bits 15..0). Read in 0x1e89358,
//!   not probed: the column is a difference of two words of the readout
//!   geometry table (0x1e6d350), a crop of the sensor readout; +0x08 bits
//!   16..21 are [ctx+0x344] | [ctx+0x348] << 3, 4 | 4 << 3 here where the
//!   still has 2 | 4 << 3. What that field changes in the engine is not
//!   read: the model develops the band as a 0x422000 one. The frames
//!   alternate between buffers (+0x0c 0x40000000, 0x80000000, 0x4370e000,
//!   ...), 4176 lines of 0x3600 apart in a bank: [`Raw::frame_buffers`]
//!   declares a set of such buffers, each starting with a frame's first
//!   sample at the declared site.
//!
//! A band is developed by [`fujimod_emulator_xpp::development::develop`]
//! (its declared X-Trans nearest-site sRGB law) from the site its source
//! address has in the declared RAW; the copy pass copies its lines as they
//! are. In the movie mode, picture line `j` of a band takes RAW line
//! `j * 6272 / 4704` from the band's first one and pixel `x` sample
//! `x * 6272 / 4704` (nearest neighbour), so the lines two bands share come
//! out the same. The movie's RAW is read as 16-bit samples, as the still's;
//! the firmware programs it 12-bit packed (source format 0x40101), which is
//! not modeled. What the engine computes beyond that (noise reduction,
//! sharpening, and the copy pass's own processing, lens distortion
//! correction among it) is not modeled. A pass in another mode, with an
//! output column start (bits 15..0 of +0x54), with a source column start
//! (bits 15..0 of +0x1c) outside a movie band, with a movie window that
//! runs past its source pitch, or whose source is not in the declared RAW
//! at its pitch refuses.
//!
//! # RECC color pages
//!
//! RECC owns five parameter pages besides its control page ([`Contract::pages`]):
//! RECC + 0x1000..+0x3000 (0xfff83000 to 0xfff85000, the register-load pages)
//! and RECC + 0x4000/+0x5000 (0xfff86000, the tone page, and 0xfff87000, the
//! YCbCr page). The X-T3 5.11 still capture programs them before the band
//! passes. Every word of a parameter page takes any value and reads it back:
//! which words the setters write, and how wide each is, is not declared, so no
//! write there refuses.
//!
//! [`Engine::firmware_color`] (opt-in, on a developing RECC) develops the
//! still bands (mode 0x620000) with the color these two pages hold when the
//! pass ends, [`fujimod_emulator_xpp::development::FirmwareColor`]: the tone
//! page's matrix and three curves, then the YCbCr page's matrix. A band
//! pass whose pages hold no matrix refuses, and so does a movie band (mode
//! 0x422000): which color the firmware programs for the movie is not
//! modeled. [`Engine::firmware_white_balance`] (opt-in, on top) first scales
//! each channel by the tone page's channel gains (+0x088, +0x08c) relative
//! to declared reference gains, [`Engine::firmware_chroma_matrix`] (opt-in,
//! on top) passes the chroma through the 2x2 chroma matrix the YCbCr page
//! switches on (+0x200 bit 4, +0x238, +0x23c), and
//! [`Engine::firmware_luma_bands`] (opt-in, on top) scales the chroma by the
//! YCbCr page's luma bands (+0x258..+0x26c), and [`Engine::firmware_lut`]
//! (opt-in, on top) passes the pixel through the 3D lookup table of RECC's
//! table pages (0xfff90000 nodes, 0xfff98000 switch) when its switch is on,
//! all read when the pass ends
//! ([`FirmwareColor::with_white_balance`],
//! [`FirmwareColor::with_chroma_matrix`],
//! [`FirmwareColor::with_luma_bands`], [`FirmwareColor::with_lut`]).
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_xpp::development::{
    FirmwareColor, YcLayout, develop, develop_firmware, scaled_line, size, step, y0l2_sample,
    yc_row,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// One engine's register page.
pub const WINDOW: u64 = 0x1000;
/// RECC's 3D lookup table: its nodes from RECC + 0xe000 (0xfff90000, eight
/// pages) and its control page at RECC + 0x16000 (0xfff98000).
const LUT_NODES: u64 = 0xe000;
const LUT_CONTROL: u64 = 0x16000;
/// The shared stage's page, RECC + 0x8000 (0xfff8a000).
const SHARED_PAGE: u64 = 0x8000;
/// RECC's lens shading page (0xfff85000), one of its own pages.
const SHADING_PAGE: u64 = 0x3000;

/// Which declared engine a wiring names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The IIFP engine.
    Iifp,
    /// The control page of the RECC engine.
    Recc,
    /// The RESZ resizer.
    Resz,
    /// The RESZL resizer.
    Reszl,
    /// The MIX engine.
    Mix,
    /// The RETCH engine.
    Retch,
}

/// What an engine's job writes when it finishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// The job writes nothing: its destination buffers keep their contents.
    NotComputed,
    /// RESZ: the job scales a packed 4:2:2 picture (see the module notes).
    Resize,
    /// RECC: a pass develops its band from the declared RAW or copies the
    /// picture into place (see the module notes).
    Develop(Raw),
}

/// The sensor RAW a developing RECC reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Raw {
    /// Address of the RAW's first sample.
    pub address: u64,
    /// Line pitch in bytes.
    pub pitch: u64,
    /// X-Trans site (line, sample) of the first sample in
    /// [`fujimod_emulator_xpp::development::XTRANS`].
    pub site: (u8, u8),
    /// Movie bands only (opt-in): the RAW is a set of frame buffers, each
    /// starting with a frame's first sample at `site`. A band reads the
    /// buffer its +0x0c (+0x10) names, at `address` or above, and takes its
    /// site from its window in that buffer. Absent, a band's site is its
    /// source's place in the one RAW at `address`.
    #[serde(default)]
    pub frame_buffers: bool,
}

/// The words a driver uses.
pub struct Contract {
    pub name: &'static str,
    /// Words the driver writes and the bits it may set in each.
    pub writable: Vec<(u64, u32)>,
    /// Words the driver reads.
    pub readable: Vec<u64>,
    /// Status bits that always read set (reset done).
    pub ready: Vec<(u64, u32)>,
    /// Status bits that read set while no job is in flight.
    pub idle: Vec<(u64, u32)>,
    /// The bit whose write starts a job; it never reads back.
    pub start: (u64, u32),
    /// The bit whose write acknowledges a finished job, which holds its
    /// level interrupt until then; without one the job pulses an edge.
    pub acknowledge: Option<(u64, u32)>,
    /// An interrupt flag block in place of the acknowledge bit.
    pub flags: Option<Flags>,
    /// Parameter pages beyond the register page: their offsets from the
    /// engine's base, whole [`WINDOW`]s, whose every word takes any value
    /// and reads it back.
    pub pages: Vec<u64>,
    pub output: Output,
}

/// An interrupt flag block: a finished job sets `done` in the raw word and
/// in the pending word, whose written bits clear; the level interrupt is
/// high while the pending word and the enable word share a bit.
#[derive(Clone, Copy, Debug)]
pub struct Flags {
    pub raw: u64,
    pub pending: u64,
    pub enable: u64,
    pub done: u32,
}

impl Contract {
    /// Whether `offset` falls in one of the parameter pages.
    fn paged(&self, offset: u64) -> bool {
        self.pages
            .iter()
            .any(|&page| (page..page + WINDOW).contains(&offset))
    }
    fn mask(&self, offset: u64) -> Option<u32> {
        if self.paged(offset) {
            return Some(u32::MAX);
        }
        self.writable
            .iter()
            .find(|&&(o, _)| o == offset)
            .map(|&(_, m)| m)
    }
    fn reads(&self, offset: u64) -> bool {
        self.paged(offset) || self.readable.contains(&offset)
    }
    /// Status bits of `offset` the engine owns.
    fn status(&self, offset: u64) -> u32 {
        self.ready
            .iter()
            .chain(&self.idle)
            .filter(|&&(o, _)| o == offset)
            .fold(0, |bits, &(_, m)| bits | m)
    }
    fn check(&self) -> Result<(), String> {
        let mut offsets: Vec<u64> = self.writable.iter().map(|&(o, _)| o).collect();
        let count = offsets.len();
        offsets.sort_unstable();
        offsets.dedup();
        let bit = |&(o, m): &(u64, u32)| self.readable.contains(&o) && m != 0;
        let valid = offsets.len() == count
            && self.pages.is_sorted_by(|a, b| a < b)
            && self
                .pages
                .iter()
                .all(|&page| page >= WINDOW && page.is_multiple_of(WINDOW))
            && offsets
                .iter()
                .chain(&self.readable)
                .all(|o| o & 3 == 0 && *o < WINDOW)
            && self.ready.iter().chain(&self.idle).all(bit)
            && self
                .mask(self.start.0)
                .is_some_and(|m| m & self.start.1 != 0)
            && self.start.1.count_ones() == 1
            && self.status(self.start.0) & self.start.1 == 0
            && self.acknowledge.is_none_or(|(o, bit)| {
                self.mask(o).is_some_and(|m| m & bit != 0) && bit.count_ones() == 1
            })
            && self.flags.is_none_or(|f| {
                self.acknowledge.is_none()
                    && [f.raw, f.pending].iter().all(|o| self.readable.contains(o))
                    && self.mask(f.pending).is_some_and(|m| m & f.done != 0)
                    && self.mask(f.enable).is_some_and(|m| m & f.done != 0)
                    && self.mask(f.raw).is_none()
                    && f.done != 0
            });
        if valid {
            Ok(())
        } else {
            Err(format!("Invalid {} register contract", self.name))
        }
    }
}

/// The contract of one declared engine.
pub fn contract(kind: Kind) -> Contract {
    match kind {
        Kind::Iifp => {
            let address = u32::MAX;
            let high = 0x3;
            Contract {
                name: "xp4-still-iifp",
                writable: vec![
                    // Bits 0 (start), 5..4, 9..8, 13..12, 18..16, 22..20,
                    // 29..24 and 31.
                    (0x00, 0xbf77_3331),
                    (0x04, address),
                    (0x08, high),
                    (0x0c, 0x3fff_0000),
                    (0x10, address),
                    (0x14, high),
                    (0x18, address),
                    (0x1c, high),
                    (0x20, address),
                    (0x24, high),
                    (0x28, address),
                    (0x2c, high),
                    (0x30, address),
                    (0x34, high),
                    (0x38, address),
                    (0x3c, high),
                    (0x40, address),
                    (0x44, high),
                    (0x48, 0x7fff_0000),
                    (0x4c, 0x3fff_3fff),
                    (0x50, 0x3fff_3fff),
                    (0x54, 0x0fff_0fff),
                    (0x58, 0x7fff_7fff),
                    (0x5c, 0x7fff_7fff),
                    (0x60, 0x3fff_3fff),
                    (0x64, 0x03ff_03ff),
                    (0x68, 0x3fff_3fff),
                    (0x6c, 0x3fff_0000),
                    (0x70, 0x7f7f_0000),
                    (0x74, 0x3fff_3fff),
                    // Bits 14..12 and 30..28, 15 and 31, and the idle bits 8
                    // and 24 the read-modify-write echoes.
                    (0x78, 0xf100_f100),
                    (0x7c, u32::MAX),
                    (0x84, 1),
                    (0x88, 1),
                ],
                readable: vec![0x00, 0x78, 0x80],
                ready: vec![(0x00, 1 << 31)],
                idle: vec![(0x78, 1 << 8 | 1 << 24)],
                start: (0x00, 1),
                acknowledge: Some((0x84, 1)),
                flags: None,
                pages: vec![],
                output: Output::NotComputed,
            }
        }
        Kind::Recc => {
            let address = u32::MAX;
            let high = 0x3;
            let pair9 = 0x01ff_01ff;
            let pair14 = 0x3fff_3fff;
            // Bits 15..0, 18..16 and the channel enable 24.
            let channel = 0x0107_ffff;
            let writable = vec![
                (0x00, 0),
                (0x04, 1),
                (0x08, 0x007f_3117),
                (0x0c, address),
                (0x10, high),
                (0x14, 0x7fff),
                (0x18, pair14),
                (0x1c, pair14),
                (0x20, 0x3fff),
                (0x24, 0x3fff_07ff),
                (0x28, pair9),
                (0x2c, pair9),
                (0x30, high),
                (0x34, pair9),
                (0x38, high),
                (0x3c, address),
                (0x40, high),
                (0x44, address),
                (0x48, high),
                (0x4c, 0xffff),
                (0x50, pair14),
                (0x54, pair14),
                (0x58, 0x3fff),
                (0x5c, 0x3fff_07ff),
                (0x60, pair9),
                (0x64, pair9),
                (0x68, 0x1ff),
                (0x6c, 0x0001_0003),
                (0x70, address),
                (0x74, high),
                (0x78, address),
                (0x7c, high),
                (0x80, 0xffff),
                (0x84, pair9),
                (0x88, channel),
                (0x8c, channel),
                (0x90, channel),
            ];
            // The driver reads back every word through +0x94.
            let readable = (0..=0x94).step_by(4).collect();
            Contract {
                name: "xp4-still-recc",
                writable,
                readable,
                ready: vec![(0x00, 1)],
                idle: vec![(0x94, 0x111)],
                start: (0x04, 1),
                // Nothing acknowledges a pass, so each pass pulses an edge. The
                // firmware configures the interrupt in mode 3 like the countdown
                // timer interrupts; that mode 3 is an edge is inferred, not measured.
                acknowledge: None,
                flags: None,
                // The three parameter pages (0xfff83000..0xfff85000), the tone
                // page (0xfff86000) and the YCbCr page (0xfff87000), see the
                // module notes.
                pages: vec![0x1000, 0x2000, 0x3000, 0x4000, 0x5000],
                output: Output::NotComputed,
            }
        }
        Kind::Resz => {
            let address = u32::MAX;
            let high = 0x3;
            let mut writable = vec![
                (0x000, 0),
                (0x004, 1),
                // One setter per word.
                (0x008, 0x0011_0133),
                (0x00c, 0x3fff_3fff),
                (0x010, 0x3fff_3fff),
                (0x014, 0x3fff_3fff),
                (0x018, 0x3fff_3fff),
                (0x01c, 0x0007_ffff),
                (0x020, 0x0007_ffff),
                (0x024, 0x0001_1fff),
                (0x028, 0x1fff_1fff),
                (0x02c, 0x1_ffff),
                (0x030, 0x1_ffff),
                (0x034, 0x7fff_7fff),
                (0x038, 0x7fff_7fff),
                (0x03c, 0x003f_000f),
            ];
            // Thirty filter coefficients +0x40..+0xb8 (17 bits each).
            writable.extend((0x040..=0x0b8).step_by(4).map(|o| (o, 0x1_ffff)));
            writable.extend([
                // Address pairs (high word bits 1..0, low word) and the
                // pitches between them.
                (0x0c0, high),
                (0x0c4, address),
                (0x0c8, high),
                (0x0cc, address),
                (0x0d0, 0x3_ffff),
                (0x0d4, high),
                (0x0d8, address),
                (0x0dc, high),
                (0x0e0, address),
                (0x0e4, 0x3_ffff),
                (0x0e8, high),
                (0x0ec, address),
                (0x0f0, high),
                (0x0f4, address),
                (0x0f8, 0xffff),
                (0x0fc, 0x3ff),
                // Channel words: bits 15..0, 18..16, 21..20 (+0x104),
                // 24 and the enable 28.
                (0x100, 0x1107_ffff),
                (0x104, 0x1137_ffff),
                (0x108, 0x1003_000f),
                (0x10c, 1),
                (0x114, 0x1111_0007),
                (0x118, 0x3fff_3fff),
            ]);
            // The driver's register dump reads every word; the status
            // +0x10c and the error word +0x110 (bits 12 and 20).
            let mut readable: Vec<u64> = writable.iter().map(|&(o, _)| o).collect();
            readable.push(0x110);
            Contract {
                name: "xp4-still-resz",
                writable,
                readable,
                ready: vec![(0x000, 1)],
                // The stop waits for +0x10c to read exactly 0x01000100.
                idle: vec![(0x10c, 0x0100_0100)],
                start: (0x004, 1),
                acknowledge: Some((0x10c, 1)),
                flags: None,
                pages: vec![],
                output: Output::NotComputed,
            }
        }
        Kind::Reszl => {
            let address = u32::MAX;
            let high = 0x3;
            let mut writable = vec![
                (0x000, 0),
                (0x004, 1),
                // One setter per word.
                (0x008, 0x111),
                (0x00c, 0x3fff_3fff),
                (0x010, 0x3fff_3fff),
                (0x014, 0x3fff_3fff),
                (0x018, 0x3fff_3fff),
                (0x01c, 0x0003_ffff),
                (0x020, 0x0003_ffff),
                (0x024, 0x0001_1fff),
                (0x028, 0x1fff_1fff),
                (0x02c, 0x1_ffff),
                (0x030, 0x1_ffff),
                (0x034, 0x7fff_7fff),
                (0x038, 0x7fff_7fff),
                (0x03c, 0x003f_000f),
            ];
            writable.extend((0x040..=0x0b8).step_by(4).map(|o| (o, 0x1_ffff)));
            writable.extend([
                // Address pairs and pitches.
                (0x0c0, high),
                (0x0c4, address),
                (0x0c8, 0x3_ffff),
                (0x0cc, high),
                (0x0d0, address),
                (0x0d4, 0x3_ffff),
                (0x0d8, 0x1ff),
                (0x0dc, 0x1107_ffff),
                (0x0e0, 0x1137_ffff),
                (0x0e4, 1),
                (0x100, 0x1111_0007),
                (0x104, 0x3fff),
            ]);
            // The driver's dump reads the words back; +0x0e4 status and
            // +0x0e8 error word.
            let mut readable: Vec<u64> = writable.iter().map(|&(o, _)| o).collect();
            readable.push(0x0e8);
            Contract {
                name: "xp4-still-reszl",
                writable,
                readable,
                ready: vec![(0x000, 1)],
                // The stop waits for +0x0e4 to read exactly 0x01000100.
                idle: vec![(0x0e4, 0x0100_0100)],
                start: (0x004, 1),
                acknowledge: Some((0x0e4, 1)),
                flags: None,
                pages: vec![],
                output: Output::NotComputed,
            }
        }
        Kind::Mix => {
            let address = u32::MAX;
            let width = 0x7fff;
            // The driver has one setter per word.
            let writable = vec![
                // The reset writes 0 and waits for bit 0.
                (0x000, 1),
                // Start.
                (0x004, 1),
                (0x008, 0xc577),
                (0x010, address),
                (0x014, width),
                (0x018, address),
                (0x01c, width),
                (0x020, address),
                (0x024, width),
                (0x028, address),
                (0x02c, width),
                (0x030, address),
                (0x034, width),
                (0x038, address),
                (0x03c, address),
                (0x040, width),
                (0x044, 0x3fff_3fff),
                (0x048, 0x3ff),
                (0x054, 0x03ff_03ff),
                (0x058, 0x03ff_03ff),
                (0x060, u32::MAX),
                (0x064, 0x001f_ffff),
                (0x068, 0x7fff_3fff),
                (0x06c, 0x7fff_3fff),
                (0x070, 0x7fff_3fff),
                (0x074, 0x7fff_3fff),
                (0x078, 0x007f_ffff),
                (0x07c, 0x03ff_07ff),
                (0x080, 0x0f03),
                (0x090, 0x71ff_71ff),
                (0x094, 0x70ff),
                // The handler writes 1.
                (0x09c, 1),
            ];
            Contract {
                name: "xp4-still-mix",
                writable,
                readable: vec![0x000, 0x098],
                ready: vec![(0x000, 1)],
                // The driver waits for bits 18 and 2.
                idle: vec![(0x098, 1 << 18 | 1 << 2)],
                start: (0x004, 1),
                acknowledge: Some((0x09c, 1)),
                flags: None,
                pages: vec![],
                output: Output::NotComputed,
            }
        }
        Kind::Retch => {
            let address = u32::MAX;
            let high = 0x3;
            // The six interrupt flags 12, 9, 8, 5, 4 and 0.
            let interrupts = 0x1331;
            // The driver has one setter per word.
            let writable = vec![
                // The reset writes 0 and waits for bit 0.
                (0x000, 1),
                // Start.
                (0x004, 1),
                (0x008, 0x0303_0003),
                (0x010, address),
                (0x014, high),
                (0x018, address),
                (0x01c, high),
                (0x020, 0xffff),
                (0x024, 0x3fff_3fff),
                (0x030, address),
                (0x034, high),
                (0x038, address),
                (0x03c, high),
                (0x040, 0xffff),
                (0x044, 0x3fff_3fff),
                (0x048, 0x3fff_3fff),
                (0x050, 1),
                (0x054, address),
                (0x058, high),
                (0x05c, 0x7_ffff),
                (0x060, 0x7_ffff),
                (0x064, 0x000f_03ff),
                (0x068, 0x7fff_ffff),
                (0x06c, 0x7_ffff),
                (0x070, 0x7_ffff),
                (0x074, 0x000f_03ff),
                (0x078, 0x7fff_ffff),
                (0x07c, 0x3fff_3fff),
                (0x080, 0x3fff_3fff),
                // Channel words: bits 2..0, 19..4 and the enable 28.
                (0x090, 0x100f_fff7),
                (0x094, 0x100f_fff7),
                (0x0a4, interrupts),
                (0x0a8, interrupts),
            ];
            Contract {
                name: "xp4-still-retch",
                writable,
                readable: vec![0x000, 0x008, 0x050, 0x098, 0x0a0, 0x0a4],
                ready: vec![(0x000, 1)],
                // The driver's start and stop wait for bits 16 and 0.
                idle: vec![(0x098, 0x0001_0001)],
                start: (0x004, 1),
                acknowledge: None,
                // The start enables flags 12, 9, 8 and 0 (+0xa8); the handler
                // writes all six to the pending word +0xa4, reads the raw word
                // +0xa0 and writes it back to +0xa4. Which flag reports a
                // finished job is not decoded: flag 0 is declared.
                flags: Some(Flags {
                    raw: 0x0a0,
                    pending: 0x0a4,
                    enable: 0x0a8,
                    done: 1,
                }),
                pages: vec![],
                output: Output::NotComputed,
            }
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    words: BTreeMap<u64, u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    due: Option<u64>,
    #[serde(default)]
    finished: bool,
    #[serde(default)]
    jobs: u64,
    /// Raw and pending flags of an interrupt flag block.
    #[serde(default)]
    raw: u32,
    #[serde(default)]
    pending: u32,
    /// The RAW written in place by output select 1 passes since the last
    /// copy: `[start, end, shift]`, where the sample at `address` in
    /// `start..end` is the RAW sample at `address + shift`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    corrected: Option<[u64; 3]>,
}

/// Y, Cb and Cr of pixel `x` of a format 1 line: 10-bit 4:2:2, six pixels
/// in four little-endian words of three 10-bit samples (bits 0, 10, 20),
/// in the declared order Cb0 Y0 Cr0, Y1 Cb2 Y2, Cr2 Y3 Cb4, Y4 Cr4 Y5; a
/// pixel takes its pair's chroma.
fn packed10_sample(line: &[u8], x: usize) -> [u16; 3] {
    let group = &line[x / 6 * 16..][..16];
    let at = |i: usize| {
        let word = u32::from_le_bytes(group[i / 3 * 4..][..4].try_into().expect("4 bytes"));
        (word >> (10 * (i % 3)) & 0x3ff) as u16
    };
    let (i, pair) = (x % 6, x % 6 / 2);
    [at(2 * i + 1), at(4 * pair), at(4 * pair + 2)]
}

pub struct Engine {
    kind: Kind,
    base: u64,
    irq: u32,
    ticks: u64,
    contract: Contract,
    /// The X-Trans site of the first sample of a RAW read back from a RAF
    /// file (mode 0x621000).
    file_site: Option<(u8, u8)>,
    /// RECC develops its still bands with the color its pages hold.
    firmware_color: bool,
    /// ... and with the tone page's white balance relative to these declared
    /// reference (R, G, B) gains.
    firmware_white_balance: Option<[u32; 3]>,
    /// ... and with the YCbCr page's luma bands.
    firmware_luma_bands: bool,
    /// ... and with the YCbCr page's 2x2 chroma matrix.
    firmware_chroma_matrix: bool,
    /// ... and with the 3D lookup table of its table pages.
    firmware_lut: bool,
    firmware_tone_gain: bool,
    firmware_shared_stage: bool,
    firmware_absolute_gains: bool,
    /// ... and with the lens shading correction of its 0x3000 page.
    firmware_lens_shading: bool,
    /// ... and with the YCbCr page's hue window.
    firmware_hue_window: bool,
    /// RESZ maps around its centre and corrects the lens distortion its
    /// radial table holds.
    lens_distortion: bool,
    /// RECC develops from the picture this sensor recorded instead of a
    /// declared RAW ([`Engine::developing_from_sensor`]).
    sensor: Option<fujimod_emulator_sensor_input::sensor::Sensor>,
    state: State,
}

/// The placement a computing RESZ job reads its source with when it maps
/// around its programmed centre: the camera's crop and, when its radial
/// table is not the identity, the lens distortion correction (see the
/// module notes).
#[derive(Clone, Debug, PartialEq)]
pub struct Distortion {
    /// Q12 scales (+0x28: x, y << 16).
    scale: (f64, f64),
    /// The source position of the output centre (+0x2c, +0x30: 1/8 pixel
    /// of the source after the step's pre-decimation).
    centre: (f64, f64),
    /// The last source pixel and line it reads (+0x34: x, y << 16; 0 for
    /// the source's own).
    limit: (usize, usize),
    /// The output radius of each axis at which the table index reaches 1
    /// (+0x38: x, y << 16, times [`Distortion::RADIUS`]).
    radius: (f64, f64),
    /// The 31 radial factors, Q16 (+0x40..+0xb8).
    table: [f64; 31],
}

impl Distortion {
    /// Output pixels per unit of +0x38: fitted to RAW conversions with one
    /// lens (XF50mm F2), not decoded.
    pub const RADIUS: f64 = 1.25;

    /// The placement the words hold, `None` when the job programs no centre
    /// (+0x2c and +0x30 are 0).
    pub fn from_words(word: impl Fn(u64) -> u32) -> Option<Self> {
        let (cx, cy) = (word(0x2c), word(0x30));
        if cx == 0 && cy == 0 {
            return None;
        }
        let q16 = |v: u32| {
            if v == 0 {
                1.
            } else {
                f64::from(v & 0x1_ffff) / 65536.
            }
        };
        let table: [f64; 31] = std::array::from_fn(|i| q16(word(0x40 + 4 * i as u64)));
        let halves = |w: u32| (w & 0xffff, w >> 16);
        let scales = word(0x28);
        let (sx, sy) = halves(if scales == 0 { 0x1000_1000 } else { scales });
        let (rx, ry) = halves(word(0x38) & 0x7fff_7fff);
        let (lx, ly) = halves(word(0x34) & 0x7fff_7fff);
        // The centre is in the pre-decimated source: 2^(step bits 31..16).
        let decimation = |w: u32| f64::from(1u32 << (w >> 16).min(8));
        Some(Self {
            scale: (f64::from(sx) / 4096., f64::from(sy) / 4096.),
            centre: (
                f64::from(cx) / 8. * decimation(word(0x1c)),
                f64::from(cy) / 8. * decimation(word(0x20)),
            ),
            limit: (lx as usize, ly as usize),
            radius: (
                f64::from(rx.max(1)) * Self::RADIUS,
                f64::from(ry.max(1)) * Self::RADIUS,
            ),
            table,
        })
    }

    /// The radial factor at table index `i` (linear between entries, the
    /// last entry beyond the table).
    fn factor(&self, i: f64) -> f64 {
        if self.table.iter().all(|&t| t == 1.) {
            return 1.;
        }
        let i = i.clamp(0., 30.);
        let k = (i as usize).min(29);
        let f = i - k as f64;
        self.table[k] * (1. - f) + self.table[k + 1] * f
    }

    /// The source pixel output pixel `at` reads in an `out` picture: its
    /// offset from the output centre, scaled by the step, the Q12 scale and
    /// the radial factor at index (dx / rx)^2 + (dy / ry)^2, from the source
    /// centre; nearest, clamped to the limit and the source.
    pub fn source(
        &self,
        at: (usize, usize),
        out: (usize, usize),
        step: (f64, f64),
        source: (usize, usize),
    ) -> (usize, usize) {
        let dx = at.0 as f64 - (out.0 as f64 - 1.) / 2.;
        let dy = at.1 as f64 - (out.1 as f64 - 1.) / 2.;
        let g = self.factor((dx / self.radius.0).powi(2) + (dy / self.radius.1).powi(2));
        let place = |c: f64, d: f64, step: f64, scale: f64, limit: usize, size: usize| {
            let v = (c + d * step * scale * g + 0.5).floor().max(0.) as usize;
            let limit = if limit == 0 { size - 1 } else { limit };
            v.min(limit).min(size - 1)
        };
        (
            place(
                self.centre.0,
                dx,
                step.0,
                self.scale.0,
                self.limit.0,
                source.0,
            ),
            place(
                self.centre.1,
                dy,
                step.1,
                self.scale.1,
                self.limit.1,
                source.1,
            ),
        )
    }
}

impl Engine {
    pub fn new(kind: Kind, base: u64, irq: u32, ticks: u64) -> Result<Self, String> {
        let contract = contract(kind);
        contract.check()?;
        if base & (WINDOW - 1) != 0 || !(32..512).contains(&irq) || ticks == 0 {
            return Err(format!("Invalid {} wiring", contract.name));
        }
        Ok(Self {
            kind,
            base,
            irq,
            ticks,
            contract,
            file_site: None,
            firmware_color: false,
            firmware_white_balance: None,
            firmware_luma_bands: false,
            firmware_chroma_matrix: false,
            firmware_lut: false,
            firmware_tone_gain: false,
            firmware_shared_stage: false,
            firmware_absolute_gains: false,
            firmware_lens_shading: false,
            firmware_hue_window: false,
            lens_distortion: false,
            sensor: None,
            state: State::default(),
        })
    }
    /// The engine also computes its declared output (opt-in). Only RESZ has
    /// one, [`Output::Resize`].
    pub fn computing(mut self) -> Result<Self, String> {
        self.contract.output = match self.kind {
            Kind::Resz => Output::Resize,
            Kind::Recc => {
                return Err(format!(
                    "{} develops from a declared RAW",
                    self.contract.name
                ));
            }
            _ => return Err(format!("{} has no computed output", self.contract.name)),
        };
        Ok(self)
    }
    /// RECC develops its passes from `raw` (opt-in, see the module notes).
    pub fn developing(mut self, raw: Raw) -> Result<Self, String> {
        let name = self.contract.name;
        if self.kind != Kind::Recc {
            return Err(format!("{name} does not develop"));
        }
        if raw.site.0 > 5 || raw.site.1 > 5 || raw.pitch < 12 || !raw.pitch.is_multiple_of(2) {
            return Err(format!("Invalid {name} RAW"));
        }
        self.contract.output = Output::Develop(raw);
        Ok(self)
    }
    /// RECC develops its still passes from the still picture `sensor` last
    /// recorded that holds a pass's source (opt-in; the sensor's scene
    /// read-out, `fujimod_emulator_sensor_input::sensor::SceneReadout`): its
    /// address, pitch and X-Trans site replace a declared [`Raw`], so the
    /// wiring names no firmware buffer. A source in no recorded picture, and
    /// a movie band, refuse.
    pub fn developing_from_sensor(
        self,
        sensor: fujimod_emulator_sensor_input::sensor::Sensor,
    ) -> Result<Self, String> {
        let mut engine = self.developing(Raw {
            address: 0,
            pitch: 12,
            site: (0, 0),
            frame_buffers: false,
        })?;
        engine.sensor = Some(sensor);
        Ok(engine)
    }
    /// A developing RECC also develops the bands of a RAW read back from a RAF
    /// file (mode 0x621000), whose first sample at +0x0c is at the declared
    /// X-Trans `site` (opt-in, see the module notes).
    pub fn file_raw(mut self, site: (u8, u8)) -> Result<Self, String> {
        let name = self.contract.name;
        if !matches!(self.contract.output, Output::Develop(_)) {
            return Err(format!("{name} file RAW needs a declared RAW"));
        }
        if site.0 > 5 || site.1 > 5 {
            return Err(format!("Invalid {name} file RAW site"));
        }
        self.file_site = Some(site);
        Ok(self)
    }
    /// A developing RECC develops its still bands with the color of its two
    /// pages (opt-in, see the module notes).
    pub fn firmware_color(mut self) -> Result<Self, String> {
        if !matches!(self.contract.output, Output::Develop(_)) {
            return Err(format!(
                "{} firmware color needs a declared RAW",
                self.contract.name
            ));
        }
        self.firmware_color = true;
        Ok(self)
    }
    /// A firmware-color RECC also applies the white balance of its tone
    /// page's channel gains, relative to the declared `reference` (R, G, B)
    /// gains at which the declared scene renders neutral (opt-in, see the
    /// module notes).
    pub fn firmware_white_balance(mut self, reference: [u32; 3]) -> Result<Self, String> {
        let name = self.contract.name;
        if !self.firmware_color {
            return Err(format!("{name} white balance needs the firmware color"));
        }
        if reference.contains(&0) {
            return Err(format!("{name} reference white-balance gain is zero"));
        }
        self.firmware_white_balance = Some(reference);
        Ok(self)
    }
    /// A firmware-color RECC also scales the chroma of its still bands by
    /// the luma bands of its YCbCr page (opt-in, see the module notes).
    pub fn firmware_luma_bands(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} luma bands need the firmware color",
                self.contract.name
            ));
        }
        self.firmware_luma_bands = true;
        Ok(self)
    }
    /// A firmware-color RECC also passes the chroma of its still bands through
    /// the 2x2 chroma matrix of its YCbCr page, when the page switches it on
    /// (opt-in, see the module notes).
    pub fn firmware_chroma_matrix(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} chroma matrix needs the firmware color",
                self.contract.name
            ));
        }
        self.firmware_chroma_matrix = true;
        Ok(self)
    }
    /// A firmware-color RECC also owns the 3D lookup table's pages, RECC +
    /// 0xe000..+0x16000 (0xfff90000, the nodes) and +0x16000 (0xfff98000, its
    /// switch and conversion words), and passes its still bands through the
    /// table when the switch is on (opt-in, see the module notes).
    pub fn firmware_lut(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} 3D lookup table needs the firmware color",
                self.contract.name
            ));
        }
        self.contract
            .pages
            .extend((LUT_NODES..=LUT_CONTROL).step_by(WINDOW as usize));
        self.firmware_lut = true;
        Ok(self)
    }
    /// A firmware-color RECC applies the tone page's channel gains as the
    /// absolute factors they are instead of relative to a reference (opt-in).
    pub fn firmware_absolute_gains(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} absolute gains need the firmware color",
                self.contract.name
            ));
        }
        self.firmware_absolute_gains = true;
        Ok(self)
    }
    /// A firmware-color RECC also boosts its still bands' chroma inside the
    /// hue window of its YCbCr page, when the page switches it on (opt-in,
    /// see [`fujimod_emulator_xpp::development::FirmwareColor::with_hue_window`]).
    pub fn firmware_hue_window(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} hue window needs the firmware color",
                self.contract.name
            ));
        }
        self.firmware_hue_window = true;
        Ok(self)
    }
    /// A computing RESZ maps each job around the centre the firmware
    /// programs and corrects the lens distortion of its radial table
    /// (opt-in, see the module notes, [`Distortion`]). Jobs without a
    /// centre scale from the top left as before.
    pub fn lens_distortion(mut self) -> Result<Self, String> {
        if !matches!(self.contract.output, Output::Resize) {
            return Err(format!(
                "{} lens distortion needs a computing RESZ",
                self.contract.name
            ));
        }
        self.lens_distortion = true;
        Ok(self)
    }
    /// A firmware-color RECC also corrects its still bands' lens shading with
    /// the radial gain of its shading page, RECC + 0x3000 (0xfff85000), at
    /// each pixel's output position (opt-in, see
    /// [`fujimod_emulator_xpp::development::LensShading`]).
    pub fn firmware_lens_shading(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} lens shading needs the firmware color",
                self.contract.name
            ));
        }
        self.firmware_lens_shading = true;
        Ok(self)
    }
    /// A firmware-color RECC also applies the tone page's gain by brightness
    /// (tone40) before the matrix (opt-in, see the module notes).
    pub fn firmware_tone_gain(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} gain by brightness needs the firmware color",
                self.contract.name
            ));
        }
        self.firmware_tone_gain = true;
        Ok(self)
    }
    /// A firmware-color RECC also owns the shared stage's page, RECC + 0x8000
    /// (0xfff8a000), and passes its still bands through that stage last
    /// (opt-in, see the module notes).
    pub fn firmware_shared_stage(mut self) -> Result<Self, String> {
        if !self.firmware_color {
            return Err(format!(
                "{} shared stage needs the firmware color",
                self.contract.name
            ));
        }
        self.contract.pages.push(SHARED_PAGE);
        self.contract.pages.sort_unstable();
        self.contract.pages.dedup();
        self.firmware_shared_stage = true;
        Ok(self)
    }
    /// The words of the parameter page at `page`, by their offset in it.
    fn page_words(&self, page: u64) -> BTreeMap<u64, u32> {
        self.state
            .words
            .range(page..page + WINDOW)
            .map(|(&o, &v)| (o - page, v))
            .collect()
    }
    /// Where the RAW sample read at `address` came from: in the RAW an
    /// output select 1 pass wrote in place, its source; elsewhere, itself.
    fn origin(&self, address: u64) -> u64 {
        match self.state.corrected {
            Some([start, end, shift]) if (start..end).contains(&address) => {
                address.wrapping_add(shift)
            }
            _ => address,
        }
    }
    /// The X-Trans site of a pass's first RAW sample.
    fn site(&self, raw: Raw, source: u64, pitch: u64) -> Result<(usize, usize), String> {
        let name = self.contract.name;
        let raw = match &self.sensor {
            None => raw,
            Some(sensor) => {
                let origin = self.origin(source);
                let picture = sensor
                    .still_raw_at(origin, pitch)
                    .filter(|p| p.contains(origin, pitch) && !p.packed12)
                    .ok_or_else(|| {
                        format!("{name} source {source:#x} is in no 16-bit sensor still picture")
                    })?;
                Raw {
                    address: picture.address,
                    pitch: picture.pitch,
                    site: picture.phase,
                    frame_buffers: false,
                }
            }
        };
        let offset = self
            .origin(source)
            .checked_sub(raw.address)
            .filter(|_| pitch == raw.pitch)
            .ok_or_else(|| format!("{name} source {source:#x} is not in the declared RAW"))?;
        Ok((
            (usize::from(raw.site.0) + (offset / pitch) as usize) % 6,
            (usize::from(raw.site.1) + (offset % pitch / 2) as usize) % 6,
        ))
    }
    /// One band of the 4K movie (mode 0x422000 or 0x642000, see the module
    /// notes).
    fn movie_band(&self, cx: &mut Cx<'_>, raw: Raw) -> Result<(), String> {
        let name = self.contract.name;
        if self.sensor.is_some() {
            return Err(format!(
                "{name} develops movie bands only from a declared RAW"
            ));
        }
        if self.firmware_color {
            return Err(format!(
                "{name} firmware color of a movie band is not modeled"
            ));
        }
        let word = |o| u64::from(self.word(o));
        let address = |high, low| (word(high) & 3) << 32 | word(low);
        let layout = match word(0x6c) & 3 {
            0 => YcLayout::Lines,
            3 => YcLayout::Y0l2,
            code => return Err(format!("{name} output code {code} is not modeled")),
        };
        let per_row = layout.lines() as u64;
        let (spitch, pitch) = (word(0x14), word(0x80));
        let (window, width) = (word(0x20), word(0x58));
        let (lines, first) = (word(0x50) >> 16, word(0x54) >> 16);
        let (line0, column) = (word(0x1c) >> 16, word(0x1c) & 0xffff);
        if window < 6
            || !window.is_multiple_of(2)
            || width < 2
            || !width.is_multiple_of(2)
            || width > window
            || lines == 0
            || !lines.is_multiple_of(per_row)
            || !first.is_multiple_of(per_row)
            || pitch < 2 * width * per_row
            || 2 * (column + window) > spitch
        {
            return Err(format!(
                "{name} band {window} -> {width} x {lines} from line {first}, pitch {pitch}, \
                 source column {column} of pitch {spitch}"
            ));
        }
        let buffer = address(0x10, 0x0c);
        let source = buffer + line0 * spitch + 2 * column;
        let phase = if raw.frame_buffers {
            if buffer < raw.address || spitch != raw.pitch {
                return Err(format!(
                    "{name} buffer {buffer:#x} is not a declared RAW frame buffer"
                ));
            }
            (
                (usize::from(raw.site.0) + line0 as usize) % 6,
                (usize::from(raw.site.1) + column as usize) % 6,
            )
        } else {
            self.site(raw, source, spitch)?
        };
        // RAW line of band line j: the same step down as across.
        let raw_line = |j: u64| (j * window / width) as usize;
        let count = raw_line(lines - 1) as u64 + 1;
        let bytes = cx.ram_bytes(source, (spitch * (count - 1) + 2 * window) as usize)?;
        let developed = develop(
            &bytes,
            spitch as usize,
            count as usize,
            window as usize,
            phase,
            None,
        )?;
        let line = |j: u64| scaled_line(&developed[raw_line(j)], window as usize, width as usize);
        let output = address(0x74, 0x70) + first / per_row * pitch;
        for row in 0..lines / per_row {
            let j = row * per_row;
            let lower = match layout {
                YcLayout::Y0l2 => line(j + 1),
                YcLayout::Lines => Vec::new(),
            };
            cx.ram_write(output + row * pitch, &yc_row(layout, &line(j), &lower))?;
        }
        Ok(())
    }
    /// One RECC pass: a band developed from the RAW, or the copy into place.
    fn pass(&mut self, cx: &mut Cx<'_>, raw: Raw) -> Result<(), String> {
        let name = self.contract.name;
        let word = |o| u64::from(self.word(o));
        let address = |high, low| (word(high) & 3) << 32 | word(low);
        // A movie band may start its source window at a column (the 4K crop);
        // every other pass, and every output, starts at column 0.
        let movie = matches!(self.word(0x008), 0x0042_2000 | 0x0064_2000);
        if (word(0x1c) & 0xffff != 0 && !movie) || word(0x54) & 0xffff != 0 {
            return Err(format!("{name} pass starts at a column"));
        }
        // The RAW region a select 1 pass rewrites, and what the copy clears.
        let mut corrected = self.state.corrected;
        let (first, rows) = match self.word(0x008) {
            mode @ (0x0062_0000 | 0x0062_1000) => {
                let (pitch, band) = (word(0x14), word(0x18));
                let (lines, width) = (band >> 16, band & 0xffff);
                let start = word(0x1c) >> 16;
                let source = address(0x10, 0x0c) + start * pitch;
                let phase = if mode == 0x0062_1000 {
                    // A RAW read back from a file: its site from the first
                    // sample at +0x0c, not from the sensor's RAW.
                    let (line, sample) = self.file_site.ok_or_else(|| {
                        format!("{name} band from a file RAW needs its declared site")
                    })?;
                    (
                        (usize::from(line) + start as usize) % 6,
                        usize::from(sample),
                    )
                } else {
                    self.site(raw, source, pitch)?
                };
                let length = pitch * lines.saturating_sub(1) + 2 * width;
                let bytes = cx.ram_bytes(source, length as usize)?;
                let (pitch, lines, width) = (pitch as usize, lines as usize, width as usize);
                let rows = if self.firmware_color {
                    let (tone, ycbcr) = (self.page_words(0x4000), self.page_words(0x5000));
                    let mut color = FirmwareColor::from_words(&tone, &ycbcr)
                        .map_err(|e| format!("{name}: {e}"))?;
                    if let Some(reference) = self.firmware_white_balance {
                        color = color
                            .with_white_balance(&tone, reference)
                            .map_err(|e| format!("{name}: {e}"))?;
                    }
                    if self.firmware_absolute_gains {
                        color = color.with_absolute_white_balance(&tone);
                    }
                    if self.firmware_lens_shading {
                        color = color
                            .with_lens_shading(
                                &self.page_words(SHADING_PAGE),
                                (word(0x54) >> 16) as usize,
                            )
                            .map_err(|e| format!("{name}: {e}"))?;
                    }
                    if self.firmware_chroma_matrix {
                        color = color.with_chroma_matrix(&ycbcr);
                    }
                    if self.firmware_luma_bands {
                        color = color.with_luma_bands(&ycbcr);
                    }
                    if self.firmware_hue_window {
                        color = color
                            .with_hue_window(&ycbcr)
                            .map_err(|e| format!("{name}: {e}"))?;
                    }
                    if self.firmware_tone_gain {
                        color = color.with_tone_gain(&tone);
                    }
                    if self.firmware_lut {
                        let nodes = self
                            .state
                            .words
                            .range(LUT_NODES..LUT_CONTROL)
                            .map(|(&o, &v)| (o - LUT_NODES, v))
                            .collect();
                        color = color
                            .with_lut(&nodes, &self.page_words(LUT_CONTROL))
                            .map_err(|e| format!("{name}: {e}"))?;
                    }
                    if self.firmware_shared_stage {
                        color = color.with_shared_stage(&self.page_words(SHARED_PAGE));
                    }
                    develop_firmware(&bytes, pitch, lines, width, phase, &color)?
                } else {
                    develop(&bytes, pitch, lines, width, phase, None)?
                };
                (word(0x54) >> 16, rows)
            }
            // Output select 1, the defect pass (see the module notes): the
            // band's RAW samples, unchanged, at the source window's lines.
            0x0062_0001 => {
                let (pitch, band) = (word(0x14), word(0x18));
                let (lines, width) = (band >> 16, band & 0xffff);
                if word(0x54) != 0
                    || lines == 0
                    || width == 0
                    || pitch < 2 * width
                    || word(0x80) != pitch
                {
                    return Err(format!(
                        "{name} select 1 band {width}x{lines} pitch {pitch} -> {}, output line {}",
                        word(0x80),
                        word(0x54) >> 16
                    ));
                }
                let start = word(0x1c) >> 16;
                let source = address(0x10, 0x0c) + start * pitch;
                self.site(raw, source, pitch)?;
                let output = address(0x74, 0x70) + start * pitch;
                let (end, shift) = (
                    output + lines * pitch,
                    self.origin(source).wrapping_sub(output),
                );
                corrected = Some(match corrected {
                    // The next band of the same step: one region.
                    Some([a, b, s]) if s == shift && a <= end && output <= b => {
                        [a.min(output), b.max(end), shift]
                    }
                    _ => [output, end, shift],
                });
                let bytes = cx.ram_bytes(source, (pitch * (lines - 1) + 2 * width) as usize)?;
                let rows = bytes
                    .chunks(pitch as usize)
                    .map(|row| row[..2 * width as usize].to_vec())
                    .collect();
                (start, rows)
            }
            2 => {
                corrected = None;
                let (pitch, picture) = (word(0x4c), word(0x50));
                let (lines, width) = (picture >> 16, picture & 0xffff);
                if lines == 0 || width == 0 || pitch < 2 * width {
                    return Err(format!("{name} copy {width}x{lines} pitch {pitch}"));
                }
                let bytes = cx.ram_bytes(
                    address(0x40, 0x3c),
                    (pitch * (lines - 1) + 2 * width) as usize,
                )?;
                let rows = bytes
                    .chunks(pitch as usize)
                    .map(|row| row[..2 * width as usize].to_vec())
                    .collect();
                (0, rows)
            }
            0x0042_2000 | 0x0064_2000 => return self.movie_band(cx, raw),
            mode => return Err(format!("{name} mode {mode:#x} is not modeled")),
        };
        let pitch = word(0x80);
        let output = address(0x74, 0x70) + first * pitch;
        for (y, row) in rows.iter().enumerate() {
            if row.len() as u64 > pitch {
                return Err(format!("{name} picture line wider than pitch {pitch}"));
            }
            cx.ram_write(output + y as u64 * pitch, row)?;
        }
        self.state.corrected = corrected;
        Ok(())
    }
    /// Scales the programmed picture (nearest neighbour), packed 4:2:2 lines
    /// or Y0L2 rows on either side.
    fn resize(&self, cx: &mut Cx<'_>) -> Result<(), String> {
        let name = self.contract.name;
        let format = self.word(0x008);
        let layout = |code| match code {
            0 => Some(YcLayout::Lines),
            3 => Some(YcLayout::Y0l2),
            _ => None,
        };
        // A format 1 source is 10-bit 4:2:2 lines, six pixels in 16 bytes.
        let packed10 = format & 3 == 1;
        let input = if packed10 {
            Some(YcLayout::Lines)
        } else {
            layout(format & 3)
        };
        let (Some(input), Some(layout_out)) = (input, layout(format >> 4 & 3)) else {
            return Err(format!("{name} format {format:#x} is not modeled"));
        };
        let ((sh, sw), (oh, ow)) = (size(self.word(0x00c)), size(self.word(0x018)));
        let (Some(hx), Some(hy)) = (step(self.word(0x01c)), step(self.word(0x020))) else {
            return Err(format!("{name} has no step"));
        };
        let address = |high, low| u64::from(self.word(high) & 3) << 32 | u64::from(self.word(low));
        let (source, spitch) = (address(0x0c0, 0x0c4), self.word(0x0d0) as usize);
        let (output, opitch) = (address(0x0d4, 0x0d8), self.word(0x0e4) as usize);
        let sline = if packed10 {
            sw.div_ceil(6) * 16
        } else {
            sw * 2 * input.lines()
        };
        let oline = ow * 2 * layout_out.lines();
        // An 8-bit 4:2:2 source line may run past its pitch into the next
        // row's first bytes: X-T4 2.12 playback programs 644 pixels a line
        // from rows 640 pixels apart (pitch 1280) for its 904x600 view, and
        // the camera shows that view. The engine reads what is there.
        let overlapping = !packed10 && matches!(input, YcLayout::Lines);
        if sw % 2 != 0
            || ow % 2 != 0
            || spitch == 0
            || (sline > spitch && !overlapping)
            || oline > opitch
        {
            return Err(format!(
                "{name} {sw}x{sh} pitch {spitch} -> {ow}x{oh} pitch {opitch}"
            ));
        }
        let rows = sh.div_ceil(input.lines());
        let pixels = cx.ram_bytes(source, spitch * (rows - 1) + sline)?;
        // 10-bit Y, Cb and Cr of a source pixel; a packed pixel takes its
        // pair's chroma.
        let sample = |x: usize, y: usize| match input {
            _ if packed10 => packed10_sample(&pixels[y * spitch..], x),
            YcLayout::Y0l2 => y0l2_sample(&pixels[y / 2 * spitch..], x, y % 2),
            YcLayout::Lines => {
                let row = &pixels[y * spitch + x / 2 * 4..];
                [row[x % 2], row[2], row[3]].map(|b| u16::from(b) << 2)
            }
        };
        // The steps are dyadic, so the products are exact.
        let at = |i: usize, step: f64, limit: usize| ((i as f64 * step) as usize).min(limit - 1);
        let distortion = self
            .lens_distortion
            .then(|| Distortion::from_words(|o| self.word(o)))
            .flatten();
        let line = |y: usize| -> Vec<[u16; 3]> {
            let y = y.min(oh - 1);
            match &distortion {
                Some(d) => (0..ow)
                    .map(|x| {
                        let (sx, sy) = d.source((x, y), (ow, oh), (hx, hy), (sw, sh));
                        sample(sx, sy)
                    })
                    .collect(),
                None => {
                    let sy = at(y, hy, sh);
                    (0..ow).map(|x| sample(at(x, hx, sw), sy)).collect()
                }
            }
        };
        for row in 0..oh.div_ceil(layout_out.lines()) {
            let y = row * layout_out.lines();
            let lower = match layout_out {
                YcLayout::Y0l2 => line(y + 1),
                YcLayout::Lines => Vec::new(),
            };
            cx.ram_write(
                output + (row * opitch) as u64,
                &yc_row(layout_out, &line(y), &lower),
            )?;
        }
        Ok(())
    }
    /// The register page, then each parameter page.
    pub fn windows(&self) -> Vec<(u64, u64)> {
        std::iter::once(0)
            .chain(self.contract.pages.iter().copied())
            .map(|page| (self.base + page, self.base + page + WINDOW))
            .collect()
    }
    fn word(&self, offset: u64) -> u32 {
        self.state.words.get(&offset).copied().unwrap_or(0)
    }
    fn offset(&self, address: u64, size: u8) -> Option<u64> {
        let offset = address.wrapping_sub(self.base);
        (size == 4 && offset & 3 == 0 && (offset < WINDOW || self.contract.paged(offset)))
            .then_some(offset)
    }
    fn flag_level(&self, cx: &mut Cx<'_>, f: Flags) {
        let level = self.state.pending & self.word(f.enable) != 0;
        cx.set_irq(self.irq, level);
    }
    fn check(&self, state: &State) -> Result<(), String> {
        let declared = |o: &u64, v: &u32| {
            self.contract.mask(*o).is_some_and(|m| {
                v & !m == 0
                    && v & self.contract.status(*o) == 0
                    && !(*o == self.contract.start.0 && v & self.contract.start.1 != 0)
            })
        };
        if state.words.iter().any(|(o, v)| *v == 0 || !declared(o, v))
            || (state.due.is_some() && state.finished)
            || self
                .contract
                .flags
                .map_or(state.raw | state.pending != 0, |f| {
                    (state.raw | state.pending) & !f.done != 0
                })
        {
            return Err(format!("Invalid {} checkpoint", self.contract.name));
        }
        Ok(())
    }
}

impl Device for Engine {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        self.contract.name
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some(offset) = self
            .offset(address, size)
            .filter(|&o| self.contract.reads(o))
        else {
            cx.unmodeled();
            return 0;
        };
        let busy = self.state.due.is_some();
        let status = self
            .contract
            .ready
            .iter()
            .chain(self.contract.idle.iter().filter(|_| !busy))
            .filter(|&&(o, _)| o == offset)
            .fold(0, |bits, &(_, m)| bits | m);
        let done = match self.contract.acknowledge {
            Some((o, bit)) if o == offset && self.state.finished => bit,
            _ => 0,
        };
        match self.contract.flags {
            Some(f) if f.raw == offset => return u64::from(self.state.raw),
            Some(f) if f.pending == offset => return u64::from(self.state.pending),
            _ => {}
        }
        u64::from(self.word(offset) | status | done)
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let (Some(offset), Ok(value)) = (self.offset(address, size), u32::try_from(value)) else {
            return cx.unmodeled();
        };
        let Some(mask) = self.contract.mask(offset) else {
            return cx.unmodeled();
        };
        if value & !mask != 0 {
            return cx.fail(format!(
                "{} +{offset:#x} write {value:#x} sets bits outside {mask:#x}",
                self.contract.name
            ));
        }
        let (start_word, start) = self.contract.start;
        if offset == start_word && value & start != 0 {
            if self.state.due.is_some() || self.state.finished {
                return cx.fail(format!(
                    "{} started while a job is unacknowledged",
                    self.contract.name
                ));
            }
            let Some(due) = cx.now().checked_add(self.ticks) else {
                return cx.fail(format!("{} deadline overflow", self.contract.name));
            };
            self.state.due = Some(due);
            if let Some(f) = self.contract.flags {
                self.state.raw &= !f.done;
            }
        }
        if let Some(f) = self.contract.flags
            && offset == f.pending
        {
            self.state.pending &= !value;
            self.flag_level(cx, f);
            return;
        }
        let mut kept = value & !self.contract.status(offset);
        if offset == start_word {
            kept &= !start;
        }
        if let Some((ack_word, ack)) = self.contract.acknowledge
            && offset == ack_word
        {
            kept &= !ack;
            if value & ack != 0 && self.state.finished {
                self.state.finished = false;
                cx.set_irq(self.irq, false);
            }
        }
        if kept == 0 {
            self.state.words.remove(&offset);
        } else {
            self.state.words.insert(offset, kept);
        }
        if let Some(f) = self.contract.flags
            && offset == f.enable
        {
            self.flag_level(cx, f);
        }
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if !self.state.due.is_some_and(|at| at <= cx.now()) {
            return;
        }
        self.state.due = None;
        match self.contract.output {
            Output::NotComputed => {}
            Output::Resize => {
                if let Err(error) = self.resize(cx) {
                    return cx.fail(error);
                }
            }
            Output::Develop(raw) => {
                if let Err(error) = self.pass(cx, raw) {
                    return cx.fail(error);
                }
            }
        }
        self.state.jobs += 1;
        if let Some(f) = self.contract.flags {
            self.state.raw |= f.done;
            self.state.pending |= f.done;
            return self.flag_level(cx, f);
        }
        cx.set_irq(self.irq, true);
        if self.contract.acknowledge.is_some() {
            self.state.finished = true;
        } else {
            cx.set_irq(self.irq, false);
        }
    }
    fn next_deadline(&self, _now: u64) -> Option<u64> {
        self.state.due
    }
    fn save(&self) -> Value {
        serde_json::to_value(&self.state).unwrap_or(Value::Null)
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        self.check(&state)?;
        self.state = state;
        Ok(())
    }
    fujimod_emulator_devices::checkpoint_state!(state: State, Self::check);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    const BASE: u64 = 0xfff6f000;
    const IRQ: u32 = 134;

    fn engine() -> Engine {
        Engine::new(Kind::Iifp, BASE, IRQ, 100).unwrap()
    }
    fn write(e: &mut Engine, h: &mut RecordingHost, offset: u64, value: u32) {
        let mut cx = Cx::new(h, 0, 0, 0);
        e.write(&mut cx, BASE + offset, 4, value.into());
        assert!(cx.refusal().is_none(), "+{offset:#x} {value:#x}");
    }
    fn read(e: &mut Engine, h: &mut RecordingHost, offset: u64) -> u32 {
        let mut cx = Cx::new(h, 0, 0, 0);
        let value = e.read(&mut cx, BASE + offset, 4) as u32;
        assert!(cx.refusal().is_none(), "+{offset:#x}");
        value
    }
    fn refuses_write(offset: u64, value: u32) -> bool {
        let mut e = engine();
        let mut h = RecordingHost::default();
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.write(&mut cx, BASE + offset, 4, value.into());
        cx.refusal().is_some()
    }
    fn advance(e: &mut Engine, h: &mut RecordingHost, now: u64) {
        h.now = now;
        let mut cx = Cx::new(h, 0, 0, 0);
        e.advance(&mut cx);
        assert!(cx.refusal().is_none());
    }
    /// The reset handshake then +0x84 = 1.
    fn reset(e: &mut Engine, h: &mut RecordingHost) {
        let control = read(e, h, 0x00);
        write(e, h, 0x00, control & 0x7fff_ffff);
        assert_ne!(read(e, h, 0x00) & 1 << 31, 0);
        write(e, h, 0x84, 1);
    }

    #[test]
    fn the_driver_sequence_runs_one_job_and_interrupts_until_acknowledged() {
        let mut e = engine();
        let mut h = RecordingHost::default();
        reset(&mut e, &mut h);
        // The programmer's read-modify-write setters and the addresses of an
        // emulated X-T3 5.11 still capture.
        let control = read(&mut e, &mut h, 0x00);
        write(&mut e, &mut h, 0x00, control | 2 << 4 | 1 << 16);
        write(&mut e, &mut h, 0x10, 0x4744_9380);
        write(&mut e, &mut h, 0x48, 0x18f0 << 16);
        write(&mut e, &mut h, 0x88, 1);
        // The start: idle, enable both channels, job buffer, start.
        assert_eq!(read(&mut e, &mut h, 0x78) & 0x0100_0100, 0x0100_0100);
        let channels = read(&mut e, &mut h, 0x78);
        write(&mut e, &mut h, 0x78, channels | 0x8000_8000);
        write(&mut e, &mut h, 0x18, 0x4000_0000);
        let control = read(&mut e, &mut h, 0x00);
        write(&mut e, &mut h, 0x00, control | 0x8000_0001);
        assert_eq!(e.next_deadline(0), Some(100));
        assert_eq!(read(&mut e, &mut h, 0x78) & 0x0100_0100, 0);
        advance(&mut e, &mut h, 99);
        assert!(h.irqs.is_empty());
        advance(&mut e, &mut h, 100);
        assert_eq!(h.irqs.last(), Some(&(IRQ, true)));
        // The handler: result, acknowledge.
        assert_eq!(read(&mut e, &mut h, 0x80) & 1 << 5, 0);
        write(&mut e, &mut h, 0x84, 1);
        assert_eq!(h.irqs.last(), Some(&(IRQ, false)));
        // The end; the start bit never reads back, so the reset's
        // read-modify-write starts nothing.
        let channels = read(&mut e, &mut h, 0x78);
        write(&mut e, &mut h, 0x78, channels & 0x7fff_7fff);
        assert_eq!(read(&mut e, &mut h, 0x78) & 0x0100_0100, 0x0100_0100);
        write(&mut e, &mut h, 0x88, 0);
        assert_eq!(read(&mut e, &mut h, 0x00) & 1, 0);
        reset(&mut e, &mut h);
        assert_eq!(e.next_deadline(0), None);
        assert_eq!(read(&mut e, &mut h, 0x00), 0x8000_0000 | 2 << 4 | 1 << 16);
        let saved = e.save();
        let mut other = engine();
        other.restore(&saved).unwrap();
        assert_eq!(
            read(&mut other, &mut h, 0x00),
            0x8000_0000 | 2 << 4 | 1 << 16
        );
    }

    #[test]
    fn undeclared_words_and_bits_refuse() {
        assert!(refuses_write(0x8c, 0));
        assert!(refuses_write(0x80, 0));
        assert!(refuses_write(0x00, 1 << 30));
        assert!(refuses_write(0x08, 4));
        assert!(refuses_write(0x84, 2));
        assert!(!refuses_write(0x7c, u32::MAX));
        let mut e = engine();
        let mut h = RecordingHost::default();
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.read(&mut cx, BASE + 0x04, 4);
        assert!(cx.refusal().is_some());
    }

    #[test]
    fn the_recc_control_page_pulses_an_edge_per_pass() {
        const RECC: u64 = 0xfff82000;
        let mut e = Engine::new(Kind::Recc, RECC, 129, 50).unwrap();
        let mut h = RecordingHost::default();
        let w = |e: &mut Engine, h: &mut RecordingHost, o: u64, v: u32| {
            let mut cx = Cx::new(h, 0, 0, 0);
            e.write(&mut cx, RECC + o, 4, v.into());
            assert!(cx.refusal().is_none(), "+{o:#x} {v:#x}");
        };
        let r = |e: &mut Engine, h: &mut RecordingHost, o: u64| {
            let mut cx = Cx::new(h, 0, 0, 0);
            let v = e.read(&mut cx, RECC + o, 4) as u32;
            assert!(cx.refusal().is_none(), "+{o:#x}");
            v
        };
        // The three channel enables clear, +0x94 reads idle.
        for o in [0x88, 0x8c, 0x90] {
            let v = r(&mut e, &mut h, o);
            w(&mut e, &mut h, o, v & 0xfeff_ffff);
        }
        assert_eq!(!r(&mut e, &mut h, 0x94) & 0x111, 0);
        // Addresses, enables, the reset wait, start.
        w(&mut e, &mut h, 0x0c, 0x4744_9380);
        w(&mut e, &mut h, 0x3c, 0x5000_0000);
        w(&mut e, &mut h, 0x88, 1 << 24 | 0x1234);
        w(&mut e, &mut h, 0x00, 0);
        assert_eq!(r(&mut e, &mut h, 0x00) & 1, 1);
        for pass in 1..=2u64 {
            w(&mut e, &mut h, 0x04, 1);
            assert_eq!(r(&mut e, &mut h, 0x94) & 0x111, 0);
            assert_eq!(r(&mut e, &mut h, 0x04), 0);
            h.now = 50 * pass + 10 * (pass - 1);
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            e.advance(&mut cx);
            assert!(cx.refusal().is_none());
            assert_eq!(&h.irqs[h.irqs.len() - 2..], &[(129, true), (129, false)]);
            h.now += 10;
        }
        assert_eq!(r(&mut e, &mut h, 0x88), 1 << 24 | 0x1234);
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.write(&mut cx, RECC, 4, 1);
        assert!(cx.refusal().is_some());
    }

    /// The resizers' status word: done bit 0 reads set until the handler
    /// writes 1, and the stop waits for it to read exactly 0x01000100.
    #[test]
    fn the_resizers_report_done_until_acknowledged_then_idle() {
        for (kind, base, status, irq) in [
            (Kind::Resz, 0xfff7e000u64, 0x10cu64, 132u32),
            (Kind::Reszl, 0xfff7f000, 0x0e4, 133),
        ] {
            let mut e = Engine::new(kind, base, irq, 20).unwrap();
            let mut h = RecordingHost::default();
            let access = |e: &mut Engine, h: &mut RecordingHost, o: u64, v: Option<u32>| {
                let mut cx = Cx::new(h, 0, 0, 0);
                let r = match v {
                    Some(v) => {
                        e.write(&mut cx, base + o, 4, v.into());
                        0
                    }
                    None => e.read(&mut cx, base + o, 4) as u32,
                };
                assert!(cx.refusal().is_none(), "{kind:?} +{o:#x}");
                r
            };
            access(&mut e, &mut h, status, Some(1));
            access(&mut e, &mut h, 0x000, Some(0));
            assert_eq!(access(&mut e, &mut h, 0x000, None) & 1, 1);
            let start = access(&mut e, &mut h, 0x004, None);
            access(&mut e, &mut h, 0x004, Some(start | 1));
            assert_eq!(access(&mut e, &mut h, status, None), 0);
            h.now = 20;
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            e.advance(&mut cx);
            assert_eq!(h.irqs.last(), Some(&(irq, true)));
            assert_eq!(access(&mut e, &mut h, status, None), 0x0100_0101);
            access(&mut e, &mut h, status, Some(1));
            assert_eq!(h.irqs.last(), Some(&(irq, false)));
            assert_eq!(access(&mut e, &mut h, status, None), 0x0100_0100);
        }
    }

    #[test]
    fn every_declared_contract_is_valid() {
        for kind in [
            Kind::Iifp,
            Kind::Recc,
            Kind::Resz,
            Kind::Reszl,
            Kind::Mix,
            Kind::Retch,
        ] {
            Engine::new(kind, 0xfff0_0000, 100, 1).unwrap();
        }
    }

    /// RETCH: the handler clears the pending flags.
    #[test]
    fn a_flag_block_interrupts_while_an_enabled_flag_is_pending() {
        const RETCH: u64 = 0xfffa3000;
        let mut e = Engine::new(Kind::Retch, RETCH, 142, 40).unwrap();
        let mut h = RecordingHost::default();
        let access = |e: &mut Engine, h: &mut RecordingHost, o: u64, v: Option<u32>| {
            let mut cx = Cx::new(h, 0, 0, 0);
            let r = match v {
                Some(v) => {
                    e.write(&mut cx, RETCH + o, 4, v.into());
                    0
                }
                None => e.read(&mut cx, RETCH + o, 4) as u32,
            };
            assert!(cx.refusal().is_none(), "+{o:#x}");
            r
        };
        access(&mut e, &mut h, 0x0a8, Some(0x1301));
        assert_eq!(access(&mut e, &mut h, 0x098, None) & 0x10001, 0x10001);
        access(&mut e, &mut h, 0x090, Some(1 << 28 | 0x10));
        access(&mut e, &mut h, 0x004, Some(1));
        assert_eq!(access(&mut e, &mut h, 0x098, None) & 0x10001, 0);
        h.now = 40;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.advance(&mut cx);
        assert_eq!(h.irqs.last(), Some(&(142, true)));
        access(&mut e, &mut h, 0x0a4, Some(0x1331));
        assert_eq!(h.irqs.last(), Some(&(142, false)));
        assert_eq!(access(&mut e, &mut h, 0x0a0, None), 1);
        assert_eq!(access(&mut e, &mut h, 0x0a4, None), 0);
        // A finished job with its flag disabled holds the line low.
        access(&mut e, &mut h, 0x0a8, Some(0x1300));
        access(&mut e, &mut h, 0x004, Some(1));
        h.now = 80;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.advance(&mut cx);
        assert_eq!(h.irqs.last(), Some(&(142, false)));
        assert_eq!(access(&mut e, &mut h, 0x0a4, None), 1);
    }

    #[test]
    fn a_second_start_before_the_acknowledge_refuses() {
        let mut e = engine();
        let mut h = RecordingHost::default();
        write(&mut e, &mut h, 0x00, 1);
        advance(&mut e, &mut h, 100);
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.write(&mut cx, BASE, 4, 1);
        assert!(cx.refusal().is_some());
    }

    const RESZ: u64 = 0xfff7e000;
    const RESZ_IRQ: u32 = 132;

    /// A packed 4:2:2 picture: luma x + 3y, Cb the pixel pair, Cr the line.
    fn picture(w: usize, h: usize, pitch: usize) -> Vec<u8> {
        let mut bytes = vec![0; pitch * h];
        for y in 0..h {
            for x in 0..w {
                bytes[y * pitch + x / 2 * 4 + x % 2] = (x + 3 * y) as u8;
            }
            for pair in 0..w / 2 {
                bytes[y * pitch + pair * 4 + 2] = pair as u8;
                bytes[y * pitch + pair * 4 + 3] = y as u8;
            }
        }
        bytes
    }
    /// Programs one RESZ job, starts it and lets it finish; returns the
    /// engine's refusal, if any.
    fn resize_job(e: &mut Engine, h: &mut RecordingHost, words: &[(u64, u32)]) -> Option<String> {
        for &(o, v) in words.iter().chain(&[(0x004, 1)]) {
            let mut cx = Cx::new(h, 0, 0, 0);
            e.write(&mut cx, RESZ + o, 4, v.into());
            assert!(cx.refusal().is_none(), "+{o:#x} {v:#x}");
        }
        h.now += 20;
        let mut cx = Cx::new(h, 0, 0, 0);
        e.advance(&mut cx);
        cx.take_refusal()
    }
    /// The words of a job: sizes, steps, source and output address and pitch.
    fn job(
        sizes: (u32, u32),
        steps: (u32, u32),
        source: (u32, u32),
        output: (u32, u32),
    ) -> Vec<(u64, u32)> {
        vec![
            (0x008, 0x100),
            (0x00c, sizes.0),
            (0x018, sizes.1),
            (0x01c, steps.0),
            (0x020, steps.1),
            (0x0c4, source.0),
            (0x0d0, source.1),
            (0x0d8, output.0),
            (0x0e4, output.1),
        ]
    }
    /// The source pixel an output index reads: floor(i x step), the step
    /// 2^(bits 31..16) x (bits 15..0) / 0x1000.
    fn source_index(i: usize, step: u32) -> usize {
        ((i * (step as usize & 0xffff)) << (step >> 16)) >> 12
    }

    /// The step words of an emulated X-T3 5.11 playback (3120 x 2080 to
    /// 720 x 480) on a smaller picture: each output pixel takes the luma of
    /// its floor source pixel and the chroma of that pixel's pair.
    #[test]
    fn a_computing_resizer_scales_by_the_programmed_steps() {
        let (sw, sh, spitch, ow, oh, opitch) = (64, 40, 136, 14, 9, 32);
        let (hx, hy) = (0x21155, 0x21156);
        let mut h = RecordingHost {
            ram: vec![0xee; 0x4000],
            ..Default::default()
        };
        h.ram[..spitch * sh].copy_from_slice(&picture(sw, sh, spitch));
        let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
            .unwrap()
            .computing()
            .unwrap();
        let words = job(
            (
                (sh as u32 - 1) << 16 | (sw as u32 - 1),
                (oh as u32 - 1) << 16 | (ow as u32 - 1),
            ),
            (hx, hy),
            (0, spitch as u32),
            (0x2000, opitch as u32),
        );
        assert_eq!(resize_job(&mut e, &mut h, &words), None);
        assert_eq!(h.irqs.last(), Some(&(RESZ_IRQ, true)));
        for y in 0..oh {
            let line = &h.ram[0x2000 + y * opitch..][..opitch];
            let sy = source_index(y, hy);
            for x in 0..ow {
                let sx = source_index(x, hx);
                assert_eq!(usize::from(line[x / 2 * 4 + x % 2]), sx + 3 * sy, "{x} {y}");
            }
            for pair in 0..ow / 2 {
                let chroma = &line[pair * 4 + 2..pair * 4 + 4];
                assert_eq!(chroma, [(source_index(pair * 2, hx) / 2) as u8, sy as u8]);
            }
            // The pitch's padding is left alone.
            assert!(line[ow * 2..].iter().all(|&b| b == 0xee));
        }
        // Step 4.333 from the last output pixel stays inside the source.
        assert!(source_index(ow - 1, hx) < sw && source_index(oh - 1, hy) < sh);
    }

    /// With the lens distortion on, a job with a radial table reads each
    /// output pixel from its centre offset scaled by the table's factor, and
    /// a job with the identity table copies as before.
    #[test]
    fn a_radial_table_resize_corrects_the_lens_distortion() {
        let (w, h, pitch) = (32, 16, 64);
        let run = |table: bool| {
            let mut host = RecordingHost {
                ram: vec![0; 0x4000],
                ..Default::default()
            };
            host.ram[..pitch * h].copy_from_slice(&picture(w, h, pitch));
            let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
                .unwrap()
                .computing()
                .unwrap()
                .lens_distortion()
                .unwrap();
            let size = ((h as u32 - 1) << 16) | (w as u32 - 1);
            let mut words = job((size, size), (0x1000, 0x1000), (0, 64), (0x2000, 64));
            // The source centre (15.5, 7.5) in 1/8 pixel, the last pixel and
            // line, radius 8 (10 pixels) on both axes.
            words.extend([(0x028, 0x1000_1000), (0x02c, 124), (0x030, 60)]);
            words.extend([(0x034, 15 << 16 | 31), (0x038, 8 << 16 | 8)]);
            // Factor 1 + i / 32 at index i.
            words.extend((0..31u32).map(|i| {
                let factor = if table { 0x10000 + i * 0x800 } else { 0x10000 };
                (0x40 + 4 * u64::from(i), factor)
            }));
            assert_eq!(resize_job(&mut e, &mut host, &words), None);
            let luma = |x: usize, y: usize| host.ram[0x2000 + y * pitch + x / 2 * 4 + x % 2];
            (0..h)
                .map(|y| (0..w).map(|x| luma(x, y)).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        let plain = run(false);
        for (y, line) in plain.iter().enumerate() {
            for (x, &v) in line.iter().enumerate() {
                assert_eq!(usize::from(v), x + 3 * y);
            }
        }
        let corrected = run(true);
        // (4, 2): offset (-11.5, -5.5), index 1.625, factor 1.0508: source
        // (3.42, 1.72) rounds to (3, 2).
        assert_eq!(corrected[2][4], 3 + 3 * 2);
        // The centre reads itself and the corner clamps to the source.
        assert_eq!(corrected[8][16], 16 + 3 * 8);
        assert_eq!(corrected[0][0], 0);
        assert_eq!(corrected[15][31], 31 + 3 * 15);
        assert_ne!(corrected, plain);
    }

    /// With the placement on, a job maps around its programmed centre: a
    /// copy into a smaller output crops around it, and a halving step's
    /// centre is in the halved source.
    #[test]
    fn a_centred_resize_crops_around_its_programmed_centre() {
        let (w, h, pitch) = (32, 16, 64);
        let run = |out: (usize, usize), step: u32, centre: (u32, u32)| {
            let mut host = RecordingHost {
                ram: vec![0; 0x4000],
                ..Default::default()
            };
            host.ram[..pitch * h].copy_from_slice(&picture(w, h, pitch));
            let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
                .unwrap()
                .computing()
                .unwrap()
                .lens_distortion()
                .unwrap();
            let size = |w: usize, h: usize| ((h as u32 - 1) << 16) | (w as u32 - 1);
            let mut words = job(
                (size(w, h), size(out.0, out.1)),
                (step, step),
                (0, 64),
                (0x2000, 64),
            );
            words.extend([(0x02c, centre.0), (0x030, centre.1)]);
            assert_eq!(resize_job(&mut e, &mut host, &words), None);
            let luma = |x: usize, y: usize| host.ram[0x2000 + y * pitch + x / 2 * 4 + x % 2];
            (0..out.1)
                .map(|y| (0..out.0).map(|x| luma(x, y)).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        // 32 x 16 to 26 x 10 around the source centre (15.5, 7.5): the
        // output starts at source pixel 3, line 3.
        let crop = run((26, 10), 0x1000, (124, 60));
        for (y, line) in crop.iter().enumerate() {
            for (x, &v) in line.iter().enumerate() {
                assert_eq!(usize::from(v), (x + 3) + 3 * (y + 3), "{x} {y}");
            }
        }
        // Halving to 16 x 8 around the centre (7.5, 3.5) of the halved
        // source, (15, 7) in the source: output pixel (x, y) reads (2x, 2y).
        let half = run((16, 8), 0x11000, (60, 28));
        for (y, line) in half.iter().enumerate() {
            for (x, &v) in line.iter().enumerate() {
                assert_eq!(usize::from(v), 2 * x + 3 * 2 * y, "{x} {y}");
            }
        }
    }

    /// A still capture's halving step (0x11000) and a playback copy (0x1000)
    /// into a wider output at an offset.
    #[test]
    fn halving_and_copy_steps_place_the_lines_at_the_output_pitch() {
        let (sw, sh, spitch) = (16, 8, 32);
        let mut h = RecordingHost {
            ram: vec![0; 0x4000],
            ..Default::default()
        };
        h.ram[..spitch * sh].copy_from_slice(&picture(sw, sh, spitch));
        let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
            .unwrap()
            .computing()
            .unwrap();
        let half = job(
            (0x0007_000f, 0x0003_0007),
            (0x11000, 0x11000),
            (0, 32),
            (0x1000, 16),
        );
        assert_eq!(resize_job(&mut e, &mut h, &half), None);
        for y in 0..4 {
            let line = &h.ram[0x1000 + y * 16..][..16];
            let luma: Vec<u8> = (0..8).map(|x| line[x / 2 * 4 + x % 2]).collect();
            let expected: Vec<u8> = (0..8).map(|x| (2 * x + 6 * y) as u8).collect();
            assert_eq!(luma, expected, "line {y}");
        }
        // Acknowledge, then copy 1:1 to +24 bytes in a 96-byte pitch.
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.write(&mut cx, RESZ + 0x10c, 4, 1);
        let copy = job(
            (0x0007_000f, 0x0007_000f),
            (0x1000, 0x1000),
            (0, 32),
            (0x2018, 96),
        );
        assert_eq!(resize_job(&mut e, &mut h, &copy), None);
        let source = picture(sw, sh, spitch);
        for y in 0..sh {
            assert_eq!(h.ram[0x2018 + y * 96..][..32], source[y * spitch..][..32]);
        }
        assert!(h.ram[0x2000..0x2018].iter().all(|&b| b == 0));
    }

    #[test]
    fn only_a_computing_resizer_writes_its_output() {
        let words = job(
            (0x0001_0003, 0x0001_0003),
            (0x1000, 0x1000),
            (0, 8),
            (0x100, 8),
        );
        let mut h = RecordingHost {
            ram: vec![0x55; 0x200],
            ..Default::default()
        };
        let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20).unwrap();
        assert_eq!(resize_job(&mut e, &mut h, &words), None);
        assert!(h.ram[0x100..0x110].iter().all(|&b| b == 0x55));
        for kind in [Kind::Iifp, Kind::Reszl, Kind::Mix, Kind::Retch] {
            let error = Engine::new(kind, RESZ, RESZ_IRQ, 20)
                .unwrap()
                .computing()
                .err();
            assert!(
                error.is_some_and(|e| e.contains("no computed output")),
                "{kind:?}"
            );
        }
    }

    /// An 8-bit 4:2:2 source line longer than its pitch reads on into the
    /// next row, as X-T4 2.12 playback programs it (644 pixels from rows of
    /// 640). At step 1 the output rows are the source bytes from each row
    /// start.
    #[test]
    fn a_source_line_past_its_pitch_reads_into_the_next_row() {
        let words = job(
            (0x0001_0003, 0x0001_0003),
            (0x1000, 0x1000),
            (0, 6),
            (0x100, 8),
        );
        let mut h = RecordingHost {
            ram: (0..0x200).map(|i| (i * 7 + 1) as u8).collect(),
            ..Default::default()
        };
        let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
            .unwrap()
            .computing()
            .unwrap();
        assert_eq!(resize_job(&mut e, &mut h, &words), None);
        let source: Vec<u8> = (0..14).map(|i| (i * 7 + 1) as u8).collect();
        assert_eq!(h.ram[0x100..0x108], source[0..8]);
        assert_eq!(h.ram[0x108..0x110], source[6..14]);
    }

    /// Format 2 (+0x08 bits 1..0 or 5..4), a format 1 output, odd widths,
    /// an output pitch shorter than a line and a zero step refuse when the
    /// job ends.
    #[test]
    fn a_job_outside_the_modeled_layout_refuses() {
        let base = job(
            (0x0001_0003, 0x0001_0003),
            (0x1000, 0x1000),
            (0, 8),
            (0x100, 8),
        );
        let with = |o: u64, v: u32| {
            let mut words = base.clone();
            words.retain(|&(w, _)| w != o);
            words.push((o, v));
            words
        };
        for (words, expected) in [
            (with(0x008, 0x102), "format 0x102 is not modeled"),
            (with(0x008, 0x110), "format 0x110 is not modeled"),
            (with(0x008, 0x120), "format 0x120 is not modeled"),
            (with(0x00c, 0x0001_0002), "3x2"),
            (with(0x0e4, 6), "pitch 6"),
            (with(0x01c, 0x1_0000), "no step"),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x200],
                ..Default::default()
            };
            let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
                .unwrap()
                .computing()
                .unwrap();
            let refusal = resize_job(&mut e, &mut h, &words);
            assert!(
                refusal.as_deref().is_some_and(|r| r.contains(expected)),
                "{expected}: {refusal:?}"
            );
        }
    }

    const RECC: u64 = 0xfff82000;
    const RECC_IRQ: u32 = 129;
    /// The declared RAW: 16 lines of 32 samples, first sample at site (5, 1).
    const RAW: Raw = Raw {
        address: 0,
        pitch: 64,
        site: (5, 1),
        frame_buffers: false,
    };

    fn raw_samples() -> Vec<u8> {
        (0..16 * 32)
            .flat_map(|i: u32| {
                (((i.wrapping_mul(2654435761) >> 18) % 12000 + 1024) as u16).to_le_bytes()
            })
            .collect()
    }
    fn developing_recc() -> Engine {
        Engine::new(Kind::Recc, RECC, RECC_IRQ, 20)
            .unwrap()
            .developing(RAW)
            .unwrap()
    }
    /// Programs one RECC pass, starts it and lets it finish; returns the
    /// engine's refusal, if any.
    fn recc_pass(e: &mut Engine, h: &mut RecordingHost, words: &[(u64, u32)]) -> Option<String> {
        for &(o, v) in words.iter().chain(&[(0x04, 1)]) {
            let mut cx = Cx::new(h, 0, 0, 0);
            e.write(&mut cx, RECC + o, 4, v.into());
            assert!(cx.refusal().is_none(), "+{o:#x} {v:#x}");
        }
        h.now += 20;
        let mut cx = Cx::new(h, 0, 0, 0);
        e.advance(&mut cx);
        cx.take_refusal()
    }
    /// A band pass: 6 lines of 12 samples from RAW + 1 line + 2 samples,
    /// starting at band line `line`, into the picture 2 lines and 4 pixels
    /// into the buffer at 0x1000 (pitch 48).
    fn band(line: u32) -> Vec<(u64, u32)> {
        vec![
            (0x08, 0x0062_0000),
            (0x0c, 64 + 4),
            (0x14, 64),
            (0x18, 6 << 16 | 12),
            (0x1c, line << 16),
            (0x54, line << 16),
            (0x70, 0x1000 + 2 * 48 + 8),
            (0x80, 48),
        ]
    }

    /// The still's three passes: two bands developed from their X-Trans
    /// sites, then the copy of the picture to the start of the buffer.
    #[test]
    fn a_developing_recc_writes_its_bands_then_copies_the_picture_into_place() {
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        h.ram[..16 * 64].copy_from_slice(&raw_samples());
        let mut e = developing_recc();
        assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
        assert_eq!(
            h.irqs[h.irqs.len() - 2..],
            [(RECC_IRQ, true), (RECC_IRQ, false)]
        );
        assert_eq!(recc_pass(&mut e, &mut h, &band(6)), None);
        // Sites: line (5 + 1) % 6 = 0, sample (1 + 2) % 6 = 3, and the second
        // band 6 lines on, the same site. Each band develops on its own.
        let raw = raw_samples();
        let mut expected = develop(&raw[64 + 4..], 64, 6, 12, (0, 3), None).unwrap();
        expected.extend(develop(&raw[7 * 64 + 4..], 64, 6, 12, (0, 3), None).unwrap());
        for (y, row) in expected.iter().enumerate() {
            let at = 0x1000 + (2 + y) * 48 + 8;
            assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
        }
        let copy = [
            (0x08, 2),
            (0x1c, 0),
            (0x54, 0),
            (0x3c, 0x1000 + 2 * 48 + 8),
            (0x4c, 48),
            (0x50, 12 << 16 | 12),
            (0x70, 0x1000),
        ];
        assert_eq!(recc_pass(&mut e, &mut h, &copy), None);
        for (y, row) in expected.iter().enumerate() {
            assert_eq!(h.ram[0x1000 + y * 48..][..24], row[..], "picture line {y}");
        }
    }

    /// Output select 1 (mode 0x620001): two bands. As the driver does, each
    /// pass's buffer (0x1000 advanced by the lines before it) is moved back
    /// by the band's source start, so both program +0x70 = 0x1000. Each
    /// band's RAW samples land unchanged at their source lines, and nothing
    /// else is written. An output start line refuses.
    #[test]
    fn output_select_1_writes_the_band_raw_samples_at_their_lines() {
        let mut h = RecordingHost {
            ram: vec![0x55; 0x2000],
            ..Default::default()
        };
        h.ram[..16 * 64].copy_from_slice(&raw_samples());
        let mut e = developing_recc();
        let select = |line: u32| {
            vec![
                (0x08, 0x0062_0001),
                (0x0c, 64 + 4),
                (0x14, 64),
                (0x18, 6 << 16 | 12),
                (0x1c, line << 16),
                (0x54, 0),
                (0x70, 0x1000),
                (0x80, 64),
            ]
        };
        for line in [0, 6] {
            assert_eq!(
                recc_pass(&mut e, &mut h, &select(line)),
                None,
                "line {line}"
            );
        }
        let raw = raw_samples();
        for y in 0..12 {
            let at = 0x1000 + y * 64;
            assert_eq!(h.ram[at..at + 24], raw[64 + 4 + y * 64..][..24], "line {y}");
            assert!(h.ram[at + 24..at + 64].iter().all(|&b| b == 0x55));
        }
        assert!(h.ram[0x1000 + 12 * 64..].iter().all(|&b| b == 0x55));
        for (word, value, message) in [
            (0x54, 2 << 16, "output line 2"),
            (0x80, 48, "pitch 64 -> 48"),
        ] {
            let mut words = select(0);
            words.push((word, value));
            let refusal = recc_pass(&mut e, &mut h, &words);
            assert!(
                refusal.as_deref().is_some_and(|r| r.contains(message)),
                "{refusal:?}"
            );
        }
    }

    /// A band read from the RAW a select 1 pass wrote elsewhere takes the
    /// X-Trans site of the samples' source, not of the address it reads;
    /// after the copy, the address is the RAW again.
    #[test]
    fn a_band_from_the_select_1_output_takes_its_source_site() {
        let mut h = RecordingHost {
            ram: vec![0x55; 0x2000],
            ..Default::default()
        };
        h.ram[..16 * 64].copy_from_slice(&raw_samples());
        let mut e = developing_recc();
        let select = [
            (0x08, 0x0062_0001),
            (0x0c, 4),
            (0x14, 64),
            (0x18, 7 << 16 | 12),
            (0x1c, 0),
            (0x54, 0),
            (0x70, 0x1000),
            (0x80, 64),
        ];
        assert_eq!(recc_pass(&mut e, &mut h, &select), None);
        // Line 1 of the select 1 output: RAW line 1, sample 2.
        let band = [
            (0x08, 0x0062_0000),
            (0x0c, 0x1000 + 64),
            (0x14, 64),
            (0x18, 6 << 16 | 12),
            (0x1c, 0),
            (0x54, 0),
            (0x70, 0x1800),
            (0x80, 48),
        ];
        let developed = |site| develop(&h.ram[0x1040..], 64, 6, 12, site, None).unwrap();
        // Source site (5 + 1, 1 + 2); the address alone, 0x1040 into the
        // RAW, would give (5 + 65, 1 + 0).
        let (source, address) = (developed((0, 3)), developed((4, 1)));
        assert_ne!(source, address);
        assert_eq!(recc_pass(&mut e, &mut h, &band), None);
        for (y, row) in source.iter().enumerate() {
            assert_eq!(h.ram[0x1800 + y * 48..][..24], row[..], "line {y}");
        }
        let copy = [
            (0x08, 2),
            (0x3c, 0x1800),
            (0x4c, 48),
            (0x50, 1 << 16 | 12),
            (0x70, 0x1f00),
        ];
        assert_eq!(recc_pass(&mut e, &mut h, &copy), None);
        assert_eq!(recc_pass(&mut e, &mut h, &band), None);
        for (y, row) in address.iter().enumerate() {
            assert_eq!(h.ram[0x1800 + y * 48..][..24], row[..], "line {y}");
        }
    }

    #[test]
    fn only_a_developing_recc_writes_and_only_from_the_declared_raw() {
        let mut h = RecordingHost {
            ram: vec![0x55; 0x2000],
            ..Default::default()
        };
        let mut e = Engine::new(Kind::Recc, RECC, RECC_IRQ, 20).unwrap();
        assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
        assert!(h.ram[0x1000..].iter().all(|&b| b == 0x55));
        let error = Engine::new(Kind::Recc, RECC, RECC_IRQ, 20)
            .unwrap()
            .computing()
            .err();
        assert!(error.is_some_and(|e| e.contains("declared RAW")));
        for kind in [Kind::Iifp, Kind::Resz, Kind::Reszl, Kind::Mix, Kind::Retch] {
            let error = Engine::new(kind, RECC, RECC_IRQ, 20)
                .unwrap()
                .developing(RAW)
                .err();
            assert!(
                error.is_some_and(|e| e.contains("does not develop")),
                "{kind:?}"
            );
        }
        for raw in [
            Raw {
                site: (6, 0),
                ..RAW
            },
            Raw {
                site: (0, 6),
                ..RAW
            },
            Raw { pitch: 63, ..RAW },
        ] {
            let error = Engine::new(Kind::Recc, RECC, RECC_IRQ, 20)
                .unwrap()
                .developing(raw)
                .err();
            assert!(error.is_some_and(|e| e.contains("Invalid")), "{raw:?}");
        }
    }

    /// Developing from the sensor: a band takes its site from the still
    /// picture the sensor recorded around its source, exactly as from the same
    /// RAW declared; with no recorded picture, or outside it, it refuses.
    #[test]
    fn a_recc_developing_from_the_sensor_finds_the_picture_it_recorded() {
        use fujimod_emulator_sensor_input::sensor::{Gates, Sensor, StillRaw};
        let fresh = || {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw_samples());
            h
        };
        let mut declared = fresh();
        assert_eq!(
            recc_pass(&mut developing_recc(), &mut declared, &band(0)),
            None
        );
        let sensor = Sensor::new(None, Gates::default());
        let engine = || {
            Engine::new(Kind::Recc, RECC, RECC_IRQ, 20)
                .unwrap()
                .developing_from_sensor(sensor.clone())
                .unwrap()
        };
        let mut h = fresh();
        let error = recc_pass(&mut engine(), &mut h, &band(0));
        assert!(error.is_some_and(|e| e.contains("no 16-bit sensor still picture")));
        sensor.record_derived_raw(StillRaw {
            address: 0,
            pitch: 64,
            width: 32,
            lines: 16,
            phase: (5, 1),
            ..Default::default()
        });
        let mut h = fresh();
        let mut e = engine();
        assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
        assert_eq!(h.ram[0x1000..], declared.ram[0x1000..]);
        // A source past the picture's last line refuses.
        let mut outside = band(0);
        outside[1] = (0x0c, 16 * 64 + 4);
        let error = recc_pass(&mut engine(), &mut fresh(), &outside);
        assert!(error.is_some_and(|e| e.contains("no 16-bit sensor still picture")));
        assert!(
            Engine::new(Kind::Resz, RECC, RECC_IRQ, 20)
                .unwrap()
                .developing_from_sensor(sensor.clone())
                .is_err()
        );
    }

    /// RAW conversion (mode 0x621000): bands of a RAW read back from a file,
    /// outside the declared RAW, developed from the declared file site, the
    /// band's first line adding to it.
    #[test]
    fn a_file_raw_band_develops_from_its_declared_site() {
        let raw = raw_samples();
        let file = |line: u32| {
            let mut words = band(line);
            words.retain(|&(o, _)| o != 0x08 && o != 0x0c);
            words.extend([(0x08, 0x0062_1000), (0x0c, 0x1400 + 64 + 4)]);
            words
        };
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        h.ram[0x1400..0x1400 + 16 * 64].copy_from_slice(&raw);
        let mut e = developing_recc().file_raw((5, 3)).unwrap();
        assert_eq!(recc_pass(&mut e, &mut h, &file(1)), None);
        // Site: line (5 + 1) % 6 = 0, sample 3, from file line 1 + 1.
        let expected = develop(&raw[2 * 64 + 4..], 64, 6, 12, (0, 3), None).unwrap();
        for (y, row) in expected.iter().enumerate() {
            let at = 0x1000 + (3 + y) * 48 + 8;
            assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
        }
        // No declared file site, or a packed input format: the band refuses.
        let mut e = developing_recc();
        let refusal = recc_pass(&mut e, &mut h, &file(0));
        assert!(
            refusal
                .as_ref()
                .is_some_and(|r| r.contains("needs its declared site")),
            "{refusal:?}"
        );
        for mode in [0x0062_2000u32, 0x0062_3000] {
            let mut words = file(0);
            words.push((0x08, mode));
            let mut e = developing_recc().file_raw((5, 3)).unwrap();
            let refusal = recc_pass(&mut e, &mut h, &words);
            assert!(
                refusal
                    .as_ref()
                    .is_some_and(|r| r.contains(&format!("mode {mode:#x}"))),
                "{refusal:?}"
            );
        }
        let error = Engine::new(Kind::Recc, RECC, RECC_IRQ, 20)
            .unwrap()
            .file_raw((0, 0))
            .err();
        assert!(error.is_some_and(|e| e.contains("needs a declared RAW")));
        for site in [(6, 0), (0, 6)] {
            let error = developing_recc().file_raw(site).err();
            assert!(error.is_some_and(|e| e.contains("Invalid")), "{site:?}");
        }
    }

    /// Another mode, a column start, a source outside the RAW or at another
    /// pitch, and a band too small to develop refuse when the pass ends.
    #[test]
    fn a_pass_outside_the_modeled_modes_refuses() {
        let with = |o: u64, v: u32| {
            let mut words = band(0);
            words.retain(|&(w, _)| w != o);
            words.push((o, v));
            words
        };
        for (words, expected) in [
            (with(0x08, 0x0040_2000), "mode 0x402000"),
            (with(0x08, 0x0062_0002), "mode 0x620002"),
            (with(0x08, 0x0062_0003), "mode 0x620003"),
            (with(0x1c, 4), "column"),
            (with(0x14, 66), "not in the declared RAW"),
            (with(0x18, 4 << 16 | 12), "Unsupported"),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            let mut e = developing_recc();
            let refusal = recc_pass(&mut e, &mut h, &words);
            assert!(
                refusal.as_deref().is_some_and(|r| r.contains(expected)),
                "{expected}: {refusal:?}"
            );
        }
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        let mut e = Engine::new(Kind::Recc, RECC, RECC_IRQ, 20)
            .unwrap()
            .developing(Raw {
                address: 0x100,
                ..RAW
            })
            .unwrap();
        let refusal = recc_pass(&mut e, &mut h, &band(0));
        assert!(refusal.is_some_and(|r| r.contains("not in the declared RAW")));
    }

    /// An 8 x 4 picture as two Y0L2 rows (pitch 64): luma 10y + x + 1, the
    /// block's chroma 100 + block and 200 + row.
    fn y0l2_picture() -> Vec<u8> {
        let mut bytes = vec![0; 2 * 64];
        for row in 0..2 {
            for block in 0..4 {
                let luma = |x: usize, y: usize| (10 * y + x + 1) as u16;
                let (x, y) = (block * 2, row * 2);
                let word = fujimod_emulator_xpp::development::y0l2_block(
                    [
                        luma(x, y),
                        luma(x + 1, y),
                        luma(x, y + 1),
                        luma(x + 1, y + 1),
                    ],
                    100 + block as u16,
                    200 + row as u16,
                );
                bytes[row * 64 + block * 8..][..8].copy_from_slice(&word.to_le_bytes());
            }
        }
        bytes
    }

    /// Format 3 sides: a Y0L2 copy, Y0L2 to packed lines and back, and an
    /// odd output height that repeats its last line.
    #[test]
    fn format_3_reads_and_writes_y0l2_rows() {
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        h.ram[..128].copy_from_slice(&y0l2_picture());
        let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
            .unwrap()
            .computing()
            .unwrap();
        let mut run =
            |h: &mut RecordingHost, format: u32, sizes: (u32, u32), source: u32, output: u32| {
                let mut words = job(sizes, (0x1000, 0x1000), (source, 64), (output, 64));
                words[0] = (0x008, format);
                let refusal = resize_job(&mut e, h, &words);
                let mut cx = Cx::new(h, 0, 0, 0);
                e.write(&mut cx, RESZ + 0x10c, 4, 1);
                refusal
            };
        // 0x133: the copy keeps every block.
        assert_eq!(
            run(&mut h, 0x133, (0x0003_0007, 0x0003_0007), 0, 0x400),
            None
        );
        assert_eq!(h.ram[0x400..0x400 + 32], h.ram[..32]);
        assert_eq!(h.ram[0x440..0x440 + 32], h.ram[64..96]);
        // 0x103: Y0L2 in, packed lines out, samples narrowed by >> 2.
        assert_eq!(
            run(&mut h, 0x103, (0x0003_0007, 0x0003_0007), 0, 0x800),
            None
        );
        for y in 0..4 {
            let line = &h.ram[0x800 + y * 64..][..16];
            for x in 0..8 {
                assert_eq!(
                    u16::from(line[x / 2 * 4 + x % 2]),
                    (10 * y + x + 1) as u16 >> 2
                );
            }
            assert_eq!(line[2..4], [(100 >> 2) as u8, ((200 + y / 2) >> 2) as u8]);
        }
        // 0x130: those lines back to Y0L2, widened by << 2.
        assert_eq!(
            run(&mut h, 0x130, (0x0003_0007, 0x0003_0007), 0x800, 0xc00),
            None
        );
        let lower = y0l2_sample(&h.ram[0xc00 + 64..], 3, 1);
        // Pixel (3, 3): luma 34, block 1, row 1.
        assert_eq!(lower, [(34 >> 2) << 2, (101 >> 2) << 2, (201 >> 2) << 2]);
        // An odd height: 3 lines in two rows, the last row's lower line
        // repeating line 2.
        assert_eq!(
            run(&mut h, 0x133, (0x0003_0007, 0x0002_0007), 0, 0x1000),
            None
        );
        for x in 0..8 {
            let row = &h.ram[0x1000 + 64..];
            assert_eq!(y0l2_sample(row, x, 1)[0], y0l2_sample(row, x, 0)[0]);
            assert_eq!(y0l2_sample(row, x, 1)[0], (20 + x + 1) as u16);
        }
    }

    /// A 12 x 2 picture of 10-bit 4:2:2 lines (format 1, pitch 32: two
    /// groups of six pixels a line): luma 100y + 37x + 3, Cb 600 + pair,
    /// Cr 800 + line.
    fn packed10_picture() -> Vec<u8> {
        let mut bytes = vec![0; 2 * 32];
        for y in 0..2 {
            for group in 0..2 {
                let luma = |i: usize| (100 * y + 37 * (group * 6 + i) + 3) as u32;
                let cb = |pair: usize| (600 + group * 3 + pair) as u32;
                let cr = 800 + y as u32;
                let samples = [
                    cb(0),
                    luma(0),
                    cr,
                    luma(1),
                    cb(1),
                    luma(2),
                    cr,
                    luma(3),
                    cb(2),
                    luma(4),
                    cr,
                    luma(5),
                ];
                for (k, word) in samples.chunks(3).enumerate() {
                    let word = word[0] | word[1] << 10 | word[2] << 20;
                    bytes[y * 32 + group * 16 + k * 4..][..4].copy_from_slice(&word.to_le_bytes());
                }
            }
        }
        bytes
    }

    /// A format 1 source: to packed 8-bit lines (0x101, samples >> 2) and
    /// to Y0L2 (0x131, the 10 bits kept); a pitch shorter than its
    /// ceil(width / 6) x 16 bytes refuses.
    #[test]
    fn format_1_reads_10_bit_4_2_2_lines() {
        let mut h = RecordingHost {
            ram: vec![0; 0x1000],
            ..Default::default()
        };
        h.ram[..64].copy_from_slice(&packed10_picture());
        let mut e = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20)
            .unwrap()
            .computing()
            .unwrap();
        let mut run = |h: &mut RecordingHost, format: u32, spitch: u32, output: u32| {
            let mut words = job(
                (0x0001_000b, 0x0001_000b),
                (0x1000, 0x1000),
                (0, spitch),
                (output, 64),
            );
            words[0] = (0x008, format);
            let refusal = resize_job(&mut e, h, &words);
            let mut cx = Cx::new(h, 0, 0, 0);
            e.write(&mut cx, RESZ + 0x10c, 4, 1);
            refusal
        };
        let luma = |x: usize, y: usize| (100 * y + 37 * x + 3) as u16;
        // 0x101: packed lines, each sample narrowed by >> 2.
        assert_eq!(run(&mut h, 0x101, 32, 0x400), None);
        for y in 0..2 {
            let line = &h.ram[0x400 + y * 64..][..24];
            for x in 0..12 {
                assert_eq!(u16::from(line[x / 2 * 4 + x % 2]), luma(x, y) >> 2);
            }
            for pair in 0..6 {
                assert_eq!(
                    line[pair * 4 + 2..][..2],
                    [((600 + pair) >> 2) as u8, ((800 + y) >> 2) as u8]
                );
            }
        }
        // 0x131: one Y0L2 row, every luma and the blocks' chroma kept.
        assert_eq!(run(&mut h, 0x131, 32, 0x800), None);
        for x in 0..12 {
            for y in 0..2 {
                let [l, cb, cr] = y0l2_sample(&h.ram[0x800..], x, y);
                assert_eq!(l, luma(x, y));
                assert_eq!((cb, cr), (600 + x as u16 / 2, 800));
            }
        }
        // 12 pixels need 32 bytes a line.
        let refusal = run(&mut h, 0x101, 24, 0xc00);
        assert!(
            refusal.as_deref().is_some_and(|r| r.contains("pitch 24")),
            "{refusal:?}"
        );
    }

    /// A 4K movie band: 6 lines of 6 pixels from 8 RAW samples a line (the
    /// 3/4 scale), developed from the band's site.
    fn movie_band(code: u32, pitch: u32) -> Vec<(u64, u32)> {
        vec![
            (0x08, 0x0042_2000),
            (0x0c, 64 + 4),
            (0x14, 64),
            (0x1c, 0),
            (0x20, 8),
            (0x50, 6 << 16),
            (0x54, 0),
            (0x58, 6),
            (0x6c, code),
            (0x70, 0x1000),
            (0x80, pitch),
        ]
    }

    #[test]
    fn a_movie_band_writes_y0l2_rows_or_lines_scaled_by_three_quarters() {
        let raw = raw_samples();
        // Band line j reads RAW line j * 8 / 6: 7 lines from site (0, 3).
        let developed = develop(&raw[64 + 4..], 64, 7, 8, (0, 3), None).unwrap();
        let luma = |j: usize, x: usize| {
            let s = x * 8 / 6;
            developed[j * 8 / 6][s / 2 * 4 + s % 2]
        };
        for code in [3, 0] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            let mut e = developing_recc();
            assert_eq!(recc_pass(&mut e, &mut h, &movie_band(code, 32)), None);
            for j in 0..6 {
                for x in 0..6 {
                    let written = if code == 3 {
                        y0l2_sample(&h.ram[0x1000 + j / 2 * 32..], x, j % 2)[0] >> 2
                    } else {
                        u16::from(h.ram[0x1000 + j * 32 + x / 2 * 4 + x % 2])
                    };
                    assert_eq!(
                        written,
                        u16::from(luma(j, x)),
                        "code {code} line {j} pixel {x}"
                    );
                }
            }
            // Y0L2: 3 rows of 3 blocks; lines: 6 rows of 12 bytes.
            let end = if code == 3 {
                0x1000 + 2 * 32 + 24
            } else {
                0x1000 + 5 * 32 + 12
            };
            assert!(h.ram[end..0x1000 + 6 * 32].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn a_movie_band_refuses_unmodeled_codes_and_rows() {
        let with = |words: Vec<(u64, u32)>, o: u64, v: u32| {
            let mut words = words;
            words.retain(|&(w, _)| w != o);
            words.push((o, v));
            words
        };
        for (words, expected) in [
            (movie_band(1, 32), "output code 1"),
            (movie_band(2, 32), "output code 2"),
            (movie_band(3, 16), "pitch 16"),
            (with(movie_band(3, 32), 0x54, 1 << 16), "from line 1"),
            (with(movie_band(3, 32), 0x50, 5 << 16), "x 5"),
            (with(movie_band(3, 32), 0x58, 10), "8 -> 10"),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw_samples());
            let mut e = developing_recc();
            let refusal = recc_pass(&mut e, &mut h, &words);
            assert!(
                refusal.as_deref().is_some_and(|r| r.contains(expected)),
                "{expected}: {refusal:?}"
            );
        }
    }

    /// The 4K crop band (mode 0x642000): its source window starts 2 samples
    /// in, so the band develops from RAW + 1 line + 4 samples, site (0, 5).
    #[test]
    fn a_movie_band_reads_its_source_window_from_a_column() {
        let raw = raw_samples();
        let developed = develop(&raw[64 + 8..], 64, 7, 8, (0, 5), None).unwrap();
        let luma = |j: usize, x: usize| {
            let s = x * 8 / 6;
            developed[j * 8 / 6][s / 2 * 4 + s % 2]
        };
        let mut words = movie_band(3, 32);
        words.retain(|&(o, _)| !matches!(o, 0x08 | 0x0c | 0x1c));
        words.extend([
            (0x08, 0x0064_2000),
            (0x0c, 64 + 4 - 64),
            (0x1c, 1 << 16 | 2),
        ]);
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        h.ram[..16 * 64].copy_from_slice(&raw);
        let mut e = developing_recc();
        assert_eq!(recc_pass(&mut e, &mut h, &words), None);
        for j in 0..6 {
            for x in 0..6 {
                let written = y0l2_sample(&h.ram[0x1000 + j / 2 * 32..], x, j % 2)[0] >> 2;
                assert_eq!(written, u16::from(luma(j, x)), "line {j} pixel {x}");
            }
        }
        // A window past the source pitch refuses; a still band at a column
        // still does.
        words.retain(|&(o, _)| o != 0x1c);
        words.push((0x1c, 1 << 16 | 25));
        let refusal = recc_pass(&mut developing_recc(), &mut h, &words);
        assert!(
            refusal
                .as_deref()
                .is_some_and(|r| r.contains("source column 25 of pitch 64")),
            "{refusal:?}"
        );
        let mut still = band(0);
        still.retain(|&(o, _)| o != 0x1c);
        still.push((0x1c, 2));
        let refusal = recc_pass(&mut developing_recc(), &mut h, &still);
        assert!(
            refusal
                .as_deref()
                .is_some_and(|r| r.contains("starts at a column")),
            "{refusal:?}"
        );
    }

    /// Frame buffers: a band takes its site from its window in the buffer
    /// it reads, wherever that buffer is above the declared address.
    #[test]
    fn a_movie_band_in_a_frame_buffer_takes_its_site_from_its_window() {
        let raw = raw_samples();
        // Buffer at 0x400, window line 1, column 2: site (5 + 1, 1 + 2).
        let developed = develop(&raw[64 + 4..], 64, 7, 8, (0, 3), None).unwrap();
        let mut words = movie_band(3, 32);
        words.retain(|&(o, _)| !matches!(o, 0x08 | 0x0c | 0x1c));
        words.extend([(0x08, 0x0064_2000), (0x0c, 0x400), (0x1c, 1 << 16 | 2)]);
        let frames = || {
            Engine::new(Kind::Recc, RECC, RECC_IRQ, 20)
                .unwrap()
                .developing(Raw {
                    address: 0x400,
                    frame_buffers: true,
                    ..RAW
                })
                .unwrap()
        };
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        h.ram[0x400..0x400 + 16 * 64].copy_from_slice(&raw);
        assert_eq!(recc_pass(&mut frames(), &mut h, &words), None);
        for j in 0..6 {
            for x in 0..6 {
                let s = x * 8 / 6;
                let expected = developed[j * 8 / 6][s / 2 * 4 + s % 2];
                let written = y0l2_sample(&h.ram[0x1000 + j / 2 * 32..], x, j % 2)[0] >> 2;
                assert_eq!(written, u16::from(expected), "line {j} pixel {x}");
            }
        }
        // A buffer below the declared address, or at another pitch, refuses.
        for (o, v) in [(0x0c, 0x3c0), (0x14, 66)] {
            let mut words = words.clone();
            words.retain(|&(w, _)| w != o);
            words.push((o, v));
            let refusal = recc_pass(&mut frames(), &mut h, &words);
            assert!(
                refusal
                    .as_deref()
                    .is_some_and(|r| r.contains("is not a declared RAW frame buffer")),
                "+{o:#x}: {refusal:?}"
            );
        }
    }

    /// The tone and YCbCr pages' words of a bring-up still (offsets within
    /// each page): matrices, the curve widths and one curve for all three
    /// outputs.
    fn color_pages() -> (Vec<(u64, u32)>, Vec<(u64, u32)>) {
        let curve: [u32; 16] = [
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
        let mut tone = vec![
            (0x204, 0x1fb8_041b),
            (0x208, 0x0000_002d),
            (0x20c, 0x0470_1fc5),
            (0x210, 0x0000_1fcb),
            (0x214, 0x1f36_0049),
            (0x218, 0x0000_0481),
            (0x21c, 0x7666_5433),
            (0x220, 0x0000_0066),
        ];
        for slot in [0x224, 0x264, 0x2a4] {
            tone.extend(
                curve
                    .iter()
                    .enumerate()
                    .map(|(i, &w)| (slot + 4 * i as u64, w)),
            );
        }
        let ycbcr = vec![
            (0x204, 0x0259_0132),
            (0x208, 0x1f53_0075),
            (0x20c, 0x0200_1ead),
            (0x210, 0x1e53_0200),
            (0x214, 0x0000_1fad),
        ];
        (tone, ycbcr)
    }
    fn program_color_pages(e: &mut Engine, h: &mut RecordingHost) {
        let (tone, ycbcr) = color_pages();
        for (page, words) in [(0x4000, tone), (0x5000, ycbcr)] {
            for (o, v) in words {
                let mut cx = Cx::new(h, 0, 0, 0);
                e.write(&mut cx, RECC + page + o, 4, v.into());
                assert!(cx.refusal().is_none(), "+{:#x}", page + o);
            }
        }
    }
    fn firmware_color_recc() -> Engine {
        developing_recc().firmware_color().unwrap()
    }

    /// RECC's control page and five parameter pages: any word, any value, read
    /// back and kept by a checkpoint.
    #[test]
    fn recc_owns_its_control_page_and_five_parameter_pages() {
        let mut e = Engine::new(Kind::Recc, RECC, RECC_IRQ, 20).unwrap();
        assert_eq!(
            e.windows(),
            [
                (RECC, RECC + 0x1000),
                (RECC + 0x1000, RECC + 0x2000),
                (RECC + 0x2000, RECC + 0x3000),
                (RECC + 0x3000, RECC + 0x4000),
                (RECC + 0x4000, RECC + 0x5000),
                (RECC + 0x5000, RECC + 0x6000)
            ]
        );
        let resz = Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20).unwrap();
        assert_eq!(resz.windows(), [(RESZ, RESZ + 0x1000)]);
        let mut h = RecordingHost::default();
        for (o, v) in [
            (0x1000, 0x0102_0304),
            (0x4000, u32::MAX),
            (0x4204, 0x1fb8_041b),
            (0x5ffc, 0x1234_5678),
        ] {
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            e.write(&mut cx, RECC + o, 4, v.into());
            assert_eq!(e.read(&mut cx, RECC + o, 4), u64::from(v));
            assert!(cx.refusal().is_none(), "+{o:#x}");
        }
        let mut other = Engine::new(Kind::Recc, RECC, RECC_IRQ, 20).unwrap();
        other.restore(&e.save()).unwrap();
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        assert_eq!(other.read(&mut cx, RECC + 0x5ffc, 4), 0x1234_5678);
        for o in [0x6000, 0x8000] {
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            e.read(&mut cx, RECC + o, 4);
            assert!(cx.refusal().is_some(), "+{o:#x}");
        }
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        e.write(&mut cx, RECC + 0x4206, 2, 1);
        assert!(cx.refusal().is_some());
    }

    /// With the option, a band develops with the color its pages hold when
    /// the pass ends; without, the same pages leave the declared law.
    #[test]
    fn a_firmware_color_recc_develops_its_bands_with_its_pages() {
        let raw = raw_samples();
        let (tone, ycbcr) = color_pages();
        let color = FirmwareColor::from_words(
            &tone.iter().copied().collect(),
            &ycbcr.iter().copied().collect(),
        )
        .unwrap();
        let expected = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        let declared = develop(&raw[64 + 4..], 64, 6, 12, (0, 3), None).unwrap();
        assert_ne!(expected, declared);
        for (mut e, rows) in [
            (firmware_color_recc(), &expected),
            (developing_recc(), &declared),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            program_color_pages(&mut e, &mut h);
            assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
            for (y, row) in rows.iter().enumerate() {
                let at = 0x1000 + (2 + y) * 48 + 8;
                assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
            }
        }
        // Read when the pass ends: a cleared matrix row refuses the next band.
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        h.ram[..16 * 64].copy_from_slice(&raw);
        let mut e = firmware_color_recc();
        program_color_pages(&mut e, &mut h);
        for o in [0x4204, 0x4208] {
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            e.write(&mut cx, RECC + o, 4, 0);
        }
        let refusal = recc_pass(&mut e, &mut h, &band(0));
        assert!(
            refusal
                .as_deref()
                .is_some_and(|r| r.contains("not programmed")),
            "{refusal:?}"
        );
    }

    /// With the white balance, a band develops with the channel gains its
    /// tone page holds when the pass ends, relative to the declared ones.
    #[test]
    fn a_white_balanced_recc_develops_its_bands_with_its_programmed_gains() {
        let raw = raw_samples();
        let (tone, ycbcr) = color_pages();
        let reference = [9149, 4822, 9309];
        // An incandescent preset's gains: red lower, blue higher.
        let gains = [(0x088, 4822 << 16 | 5652), (0x08c, 13013)];
        let mut programmed: BTreeMap<u64, u32> = tone.iter().copied().collect();
        programmed.extend(gains);
        let color =
            FirmwareColor::from_words(&programmed, &ycbcr.iter().copied().collect()).unwrap();
        let plain = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        let color = color.with_white_balance(&programmed, reference).unwrap();
        let balanced = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        assert_ne!(balanced, plain);
        let balancing = || {
            firmware_color_recc()
                .firmware_white_balance(reference)
                .unwrap()
        };
        // Gains programmed: the balanced band. Gains absent, or the option
        // absent: the plain firmware color.
        for (mut e, written, rows) in [
            (balancing(), true, &balanced),
            (balancing(), false, &plain),
            (firmware_color_recc(), true, &plain),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            program_color_pages(&mut e, &mut h);
            if written {
                for (o, v) in gains {
                    let mut cx = Cx::new(&mut h, 0, 0, 0);
                    e.write(&mut cx, RECC + 0x4000 + o, 4, v.into());
                }
            }
            assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
            for (y, row) in rows.iter().enumerate() {
                let at = 0x1000 + (2 + y) * 48 + 8;
                assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
            }
        }
        // The option needs the firmware color and a nonzero reference.
        let error = developing_recc().firmware_white_balance(reference).err();
        assert!(error.is_some_and(|e| e.contains("needs the firmware color")));
        let error = firmware_color_recc()
            .firmware_white_balance([9149, 0, 9309])
            .err();
        assert!(error.is_some_and(|e| e.contains("is zero")));
    }

    /// The lookup table's control page as X-T4 2.12 programs it for Eterna
    /// Bleach Bypass (the JFIF conversions), with switch word `switch`.
    fn lut_control(switch: u32) -> BTreeMap<u64, u32> {
        BTreeMap::from([
            (0x00, switch),
            (0x04, 0x400),
            (0x08, 0x59c),
            (0x0c, 0x1ea0_0400),
            (0x10, 0x1d25),
            (0x14, 0x0717_0400),
            (0x1c, 0x0259_0132),
            (0x20, 0x75),
            (0x24, 0x1ead_1f53),
            (0x28, 0x200),
            (0x2c, 0x1e53_0200),
            (0x30, 0x1fad),
        ])
    }

    /// With the 3D lookup table, RECC owns the table pages and a band
    /// develops through the table they hold when the pass ends, only while
    /// its switch is on.
    #[test]
    fn a_recc_with_the_lut_develops_its_bands_through_the_table_it_holds() {
        let raw = raw_samples();
        let (tone, ycbcr) = color_pages();
        let tone: BTreeMap<u64, u32> = tone.iter().copied().collect();
        let ycbcr: BTreeMap<u64, u32> = ycbcr.iter().copied().collect();
        // A table that swaps red and blue, node r + 16 g + 256 b.
        let nodes: BTreeMap<u64, u32> = (0..4096u32)
            .flat_map(|n| {
                let (r, g, b) = (n % 16 * 273, n / 16 % 16 * 273, n / 256 * 273);
                [(8 * u64::from(n), b | g << 16), (8 * u64::from(n) + 4, r)]
            })
            .collect();
        let color = FirmwareColor::from_words(&tone, &ycbcr).unwrap();
        let plain = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        let switched = lut_control(1);
        let color = color.with_lut(&nodes, &switched).unwrap();
        let swapped = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        assert_ne!(swapped, plain);
        let with_lut = || firmware_color_recc().firmware_lut().unwrap();
        assert!(
            with_lut()
                .windows()
                .contains(&(RECC + 0xe000, RECC + 0xf000))
        );
        assert!(
            with_lut()
                .windows()
                .contains(&(RECC + 0x16000, RECC + 0x17000))
        );
        assert!(
            !firmware_color_recc()
                .windows()
                .contains(&(RECC + 0xe000, RECC + 0xf000))
        );
        // Switch on: the swapped band. Switch off, or the option absent: the
        // plain firmware color.
        for (mut e, switch, rows) in [(with_lut(), 1, &swapped), (with_lut(), 0, &plain)] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            program_color_pages(&mut e, &mut h);
            for (&o, &v) in &nodes {
                let mut cx = Cx::new(&mut h, 0, 0, 0);
                e.write(&mut cx, RECC + 0xe000 + o, 4, v.into());
            }
            for (o, v) in lut_control(switch) {
                let mut cx = Cx::new(&mut h, 0, 0, 0);
                e.write(&mut cx, RECC + 0x16000 + o, 4, v.into());
            }
            assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
            for (y, row) in rows.iter().enumerate() {
                let at = 0x1000 + (2 + y) * 48 + 8;
                assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
            }
        }
        // The option needs the firmware color.
        let error = developing_recc().firmware_lut().err();
        assert!(error.is_some_and(|e| e.contains("needs the firmware color")));
    }

    /// With the luma bands, a band develops with the bands its YCbCr page
    /// holds when the pass ends.
    #[test]
    fn a_luma_banded_recc_develops_its_bands_with_its_programmed_bands() {
        let raw = raw_samples();
        let (tone, ycbcr) = color_pages();
        // PROVIA's bounds and bands (slope low, gain high).
        let bands = [
            (0x258, 64 | 128 << 8 | 192 << 16 | 230 << 24),
            (0x25c, 208 << 16 | 128),
            (0x260, 224 << 16 | 64),
            (0x264, 256 << 16),
            (0x268, 304 << 16 | (-64_i32 as u32 & 0x7ff)),
            (0x26c, 476 << 16 | (-256_i32 as u32 & 0x7ff)),
        ];
        let mut programmed: BTreeMap<u64, u32> = ycbcr.iter().copied().collect();
        programmed.extend(bands);
        let color =
            FirmwareColor::from_words(&tone.iter().copied().collect(), &programmed).unwrap();
        let plain = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        let color = color.with_luma_bands(&programmed);
        let banded = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        assert_ne!(banded, plain);
        let banding = || firmware_color_recc().firmware_luma_bands().unwrap();
        // Bands programmed: the banded band. Bands absent, or the option
        // absent: the plain firmware color.
        for (mut e, written, rows) in [
            (banding(), true, &banded),
            (banding(), false, &plain),
            (firmware_color_recc(), true, &plain),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            program_color_pages(&mut e, &mut h);
            if written {
                for (o, v) in bands {
                    let mut cx = Cx::new(&mut h, 0, 0, 0);
                    e.write(&mut cx, RECC + 0x5000 + o, 4, v.into());
                }
            }
            assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
            for (y, row) in rows.iter().enumerate() {
                let at = 0x1000 + (2 + y) * 48 + 8;
                assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
            }
        }
        // The option needs the firmware color.
        let error = developing_recc().firmware_luma_bands().err();
        assert!(error.is_some_and(|e| e.contains("need the firmware color")));
    }

    /// With the chroma matrix, a band develops with the 2x2 chroma matrix its
    /// YCbCr page holds and switches on when the pass ends.
    #[test]
    fn a_chroma_matrix_recc_develops_its_bands_with_its_programmed_matrix() {
        let raw = raw_samples();
        let (tone, ycbcr) = color_pages();
        // PROVIA's switches (bit 4 on) and matrix (own gain low, cross term
        // high).
        let halves = |lo: i32, hi: i32| (lo as u32 & 0x1fff) | (hi as u32 & 0x1fff) << 16;
        let matrix = [
            (0x200, 0x3000_1515),
            (0x238, halves(1109, -31)),
            (0x23c, halves(1454, 111)),
        ];
        let mut programmed: BTreeMap<u64, u32> = ycbcr.iter().copied().collect();
        programmed.extend(matrix);
        let color =
            FirmwareColor::from_words(&tone.iter().copied().collect(), &programmed).unwrap();
        let plain = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        let color = color.with_chroma_matrix(&programmed);
        let mixed = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        assert_ne!(mixed, plain);
        // A monochrome film's switches and zero matrix: the engine keeps no
        // zero word, and the band develops with neutral chroma.
        let mono = [(0x200, 0x3000_1515), (0x238, 0), (0x23c, 0)];
        let mut zero: BTreeMap<u64, u32> = ycbcr.iter().copied().collect();
        zero.extend(mono);
        let color = FirmwareColor::from_words(&tone.iter().copied().collect(), &zero)
            .unwrap()
            .with_chroma_matrix(&zero);
        let grey = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        for row in &grey {
            let (pixels, _) = row.as_chunks::<4>();
            assert!(pixels.iter().all(|p| p[2] == 128 && p[3] == 128));
        }
        let mixing = || firmware_color_recc().firmware_chroma_matrix().unwrap();
        // Matrix programmed: the mixed band; a zero one: the grey band. No
        // switch, or the option absent: the plain firmware color.
        for (mut e, written, rows) in [
            (mixing(), &matrix[..], &mixed),
            (mixing(), &mono[..], &grey),
            (mixing(), &[][..], &plain),
            (firmware_color_recc(), &matrix[..], &plain),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            program_color_pages(&mut e, &mut h);
            for &(o, v) in written {
                let mut cx = Cx::new(&mut h, 0, 0, 0);
                e.write(&mut cx, RECC + 0x5000 + o, 4, v.into());
            }
            assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
            for (y, row) in rows.iter().enumerate() {
                let at = 0x1000 + (2 + y) * 48 + 8;
                assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
            }
        }
        // The option needs the firmware color.
        let error = developing_recc().firmware_chroma_matrix().err();
        assert!(error.is_some_and(|e| e.contains("needs the firmware color")));
    }

    /// The shading page's radial gain, at each pixel's output line: a band
    /// starting at output line 3 develops as the law with that first line.
    #[test]
    fn a_lens_shading_recc_brightens_its_bands_by_output_position() {
        let raw = raw_samples();
        let (tone, ycbcr) = color_pages();
        let color = FirmwareColor::from_words(
            &tone.iter().copied().collect(),
            &ycbcr.iter().copied().collect(),
        )
        .unwrap();
        let mut page = vec![(0x000u64, 0xc0u32), (0x090, 0), (0x094, 0x0202_1fff)];
        page.extend((0..14).map(|i| {
            (
                0x098 + 4 * i,
                if i == 0 {
                    0x800 << 16 | 0x3000
                } else {
                    0x3000_3000
                },
            )
        }));
        let shaded = color
            .clone()
            .with_lens_shading(&page.iter().copied().collect(), 3)
            .unwrap();
        let plain = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        let expected = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &shaded).unwrap();
        assert_ne!(expected, plain);
        let mut band = band(0);
        band.retain(|&(o, _)| o != 0x54);
        band.push((0x54, 3 << 16));
        for (mut e, rows) in [
            (
                firmware_color_recc().firmware_lens_shading().unwrap(),
                &expected,
            ),
            (firmware_color_recc(), &plain),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            program_color_pages(&mut e, &mut h);
            for &(o, v) in &page {
                let mut cx = Cx::new(&mut h, 0, 0, 0);
                e.write(&mut cx, RECC + 0x3000 + o, 4, v.into());
            }
            assert_eq!(recc_pass(&mut e, &mut h, &band), None);
            for (y, row) in rows.iter().enumerate() {
                let at = 0x1000 + (2 + 3 + y) * 48 + 8;
                assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
            }
        }
        let error = developing_recc().firmware_lens_shading().err();
        assert!(error.is_some_and(|e| e.contains("needs the firmware color")));
    }

    /// The YCbCr page's hue window, switched on: a window around +Cr with
    /// no width boosts every band pixel with Cr above 128 by 1.25.
    #[test]
    fn a_hue_window_recc_boosts_its_bands_inside_the_programmed_window() {
        let raw = raw_samples();
        let (tone, ycbcr) = color_pages();
        let mut programmed: BTreeMap<u64, u32> = ycbcr.iter().copied().collect();
        let switches = programmed.get(&0x200).copied().unwrap_or(0) | 1 << 14;
        let window = [
            (0x200, switches),
            (0x300, 0x200),
            (0x304, 0x0200_0000),
            (0x30c, 64),
            (0x318, 0x0100_0100),
            (0x31c, 0x0100_0100),
            (0x32c, 0x100),
            (0x334, 0x0050_0010),
        ];
        programmed.extend(window);
        let color =
            FirmwareColor::from_words(&tone.iter().copied().collect(), &programmed).unwrap();
        let plain = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        let color = color.with_hue_window(&programmed).unwrap();
        let boosted = develop_firmware(&raw[64 + 4..], 64, 6, 12, (0, 3), &color).unwrap();
        assert_ne!(boosted, plain);
        // Luma unchanged; the reds (pairs whose mean Cr is above 128) only
        // move further from grey.
        for (p, q) in plain.iter().zip(&boosted) {
            let (p, _) = p.as_chunks::<4>();
            let (q, _) = q.as_chunks::<4>();
            for (p, q) in p.iter().zip(q) {
                assert_eq!(p[..2], q[..2]);
                if p[3] > 128 {
                    assert!(q[3] >= p[3], "{p:?} {q:?}");
                }
            }
        }
        // Switched on: the boosted band; the option absent: the plain one.
        for (mut e, rows) in [
            (
                firmware_color_recc().firmware_hue_window().unwrap(),
                &boosted,
            ),
            (firmware_color_recc(), &plain),
        ] {
            let mut h = RecordingHost {
                ram: vec![0; 0x2000],
                ..Default::default()
            };
            h.ram[..16 * 64].copy_from_slice(&raw);
            program_color_pages(&mut e, &mut h);
            for &(o, v) in &window {
                let mut cx = Cx::new(&mut h, 0, 0, 0);
                e.write(&mut cx, RECC + 0x5000 + o, 4, v.into());
            }
            assert_eq!(recc_pass(&mut e, &mut h, &band(0)), None);
            for (y, row) in rows.iter().enumerate() {
                let at = 0x1000 + (2 + y) * 48 + 8;
                assert_eq!(h.ram[at..at + 24], row[..], "band line {y}");
            }
        }
        let error = developing_recc().firmware_hue_window().err();
        assert!(error.is_some_and(|e| e.contains("needs the firmware color")));
    }

    #[test]
    fn the_firmware_color_needs_a_developing_recc_and_refuses_movie_bands() {
        for e in [
            Engine::new(Kind::Recc, RECC, RECC_IRQ, 20).unwrap(),
            Engine::new(Kind::Resz, RESZ, RESZ_IRQ, 20).unwrap(),
        ] {
            let error = e.firmware_color().err();
            assert!(error.is_some_and(|e| e.contains("needs a declared RAW")));
        }
        let mut h = RecordingHost {
            ram: vec![0; 0x2000],
            ..Default::default()
        };
        h.ram[..16 * 64].copy_from_slice(&raw_samples());
        let mut e = firmware_color_recc();
        program_color_pages(&mut e, &mut h);
        let refusal = recc_pass(&mut e, &mut h, &movie_band(3, 32));
        assert!(
            refusal
                .as_deref()
                .is_some_and(|r| r.contains("movie band is not modeled")),
            "{refusal:?}"
        );
    }
}
