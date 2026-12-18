//! Scene-derived IBUF color sums, with the stock 16x16/64-byte-row layout.
//! Unmapped statistic fields remain explore accesses; see ae-pipeline.md.
//!
//! With a sensor exposure ([`Statistics::with_sensor_scene`]) each completion measures the
//! host scene the sensor sees (the board's picture, or an 18% grey card when it shows none) through the
//! X-T5 sensor response at the exposure read at that completion
//! ([`fujimod_emulator_imaging::xtrans::Response::xt5`]): colour gains, the 1024 pedestal and
//! clipping at 16383, so the firmware's AE and AWB see their own programming. A run-definition
//! statistics scene ([`Device::set_scene`]) takes precedence.
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_imaging::exposure::ExposureHandle;
use fujimod_emulator_imaging::xtrans;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
pub enum Planes {
    Color,
    Rgb,
    Ae,
    /// Focus (contrast AF) cells, 0x2000 bytes: see [`FocusFrame`].
    FocusCells,
    /// Per-cell maximum and minimum level, 0x400 bytes: see [`FocusFrame`].
    FocusLevels,
    /// Per-cell count of clipped pixels, 0x400 bytes: see [`FocusFrame`].
    FocusSums,
    /// The four focus filters, planes 0..3 (0x1000 bytes): see [`FocusFrame`].
    FocusFilters,
    /// Two band-pass sums (u64) over each of the programmed AF areas: see
    /// [`FocusFrame::area_sums`] and [`FocusAreas`].
    FocusAreas(FocusAreas),
}

/// The AF areas of an input buffer whose focus statistics include whole-area sums (XP4).
///
/// X-S10 3.11: the AF collector 0x02472638 reads two planes of five u64 each, plane 4 at bank
/// +0x1000 and plane 5 at +0x1028 (0x02314e68), from the destination at input buffer +0x234.
/// It takes the entry its area index (0x031b334b) names, scaled, and the other four as they
/// are. During an AF-S half press the five window word pairs +0x74/+0x78 .. +0x94/+0x98 all
/// hold one cell over the AF point (x 0x5800131, y 0x1c20097: the 3 x 3 cells of +0x124 /
/// +0x128 as a single area), so the five entries are taken as the five areas' sums and the
/// two planes as two band-pass filters: plane 4 the finest band of [`FocusFrame`], plane 5 the
/// next. Which filters the hardware applies is not decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusAreas {
    /// Register offsets of the first area's x and y words.
    pub first: (u64, u64),
    /// Offset from one area's words to the next area's.
    pub stride: u64,
    /// Number of areas (entries a plane).
    pub count: usize,
    /// The units of the window words.
    pub units: FocusUnits,
}

/// How window words map to the picture: a fraction is `(word value - origin) / span`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusUnits {
    pub x: (f64, f64),
    pub y: (f64, f64),
}

impl FocusUnits {
    /// X-T5 4.31 (see [`FocusWindow`]).
    pub const XT5: Self = Self {
        x: (47., 3777.),
        y: (20.5, 304.),
    };
    /// X-S10 3.11: before an AF-S half press the input buffer grid words +0x124 / +0x128 hold
    /// 16 x 16 cells from (0x1b, 0x19), each 0xbf x 0x3e units (0x001bf0bf, 0x0019f03e), taken
    /// as the whole picture; the AF-S window then programmed over the centre AF point (+0x124
    /// 0x05802065, +0x128 0x01c42031) centres at 0.501, 0.504 of it. Calibrated, not decoded.
    pub const XP4: Self = Self {
        x: (27., 16. * 191.),
        y: (25., 16. * 62.),
    };
}

/// Samples a line and lines of the picture the focus statistics are measured on. The width
/// sets the finest blur circle the sums resolve (1 / 2048 of the picture width).
const FOCUS_WIDTH: usize = 2048;
const FOCUS_LINES: usize = 72;
/// The focus grid: 13 x 9 cells (the 117 AF areas) inside 16-cell hardware rows.
const FOCUS_COLUMNS: usize = 13;
const FOCUS_ROWS: usize = 9;
/// Sample distances of the four band-pass filters, fine to coarse.
const FOCUS_SCALES: [usize; 4] = [1, 2, 4, 8];
/// The measured lines stand for a whole live-view frame: the factor from a sum over
/// [`FOCUS_LINES`] lines to the sum over the lines of the frame (a functional value; the
/// hardware filter gains are not decoded). `XT5_FOCUS_GAIN` replaces it.
const FOCUS_GAIN: f64 = 16.;
/// Pixels a cell stands for in the clipped-pixel count (a 1944 x 1317 preview input over
/// 13 x 9 cells).
const FOCUS_CELL_PIXELS: f64 = 149. * 146.;
/// The preview input the clipped-pixel count refers to (see [`FOCUS_CELL_PIXELS`]).
const FOCUS_INPUT: (f64, f64) = (1944., 1317.);

/// A focus statistics window: `columns` x `rows` cells from (`x`, `y`), each `width` x
/// `height`, all as fractions of the picture.
///
/// X-T5 4.31: in AF-S with a single point the firmware programs a 3 x 3 grid over the AF point
/// (the collector reads the grid size from bytes 0x4a948e0..0x4a948e3: 3, 3, 3, 3). Input
/// buffer words +0x7c (x) and +0x80 (y) hold `origin << 16 | (count - 1) << 12 | cell size`
/// (+0x88/+0x8c and +0x160/+0x164 held the same values). Moving the AF point 3 points left and
/// 2 up changed only the origins (x 0x6d8 -> 0x3c0, y 0x9c -> 0x5c), and the drawn AF points
/// are 264 x units and 32 y units apart. Fitted to the drawn AF points (centre point at 0.5,
/// 0.5; the moved point at 0.290, 0.291): x fraction = (x - 47) / 3777, y fraction =
/// (y - 20.5) / 304. The units are calibrated, not decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusWindow {
    pub columns: usize,
    pub rows: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl FocusWindow {
    /// The window of the input buffer's x and y words in X-T5 units; `None` for an
    /// unprogrammed (zero) word.
    pub fn from_words(x: u32, y: u32) -> Option<Self> {
        Self::from_words_in(x, y, FocusUnits::XT5)
    }

    /// The window of the input buffer's x and y words in `units`; `None` for an unprogrammed
    /// (zero) word.
    pub fn from_words_in(x: u32, y: u32, units: FocusUnits) -> Option<Self> {
        let field = |word: u32| {
            (
                f64::from(word >> 16),
                ((word >> 12) & 0xf) as usize + 1,
                f64::from(word & 0xfff),
            )
        };
        let ((x0, columns, width), (y0, rows, height)) = (field(x), field(y));
        if x == 0 || y == 0 || width == 0. || height == 0. {
            return None;
        }
        Some(Self {
            columns,
            rows,
            x: (x0 - units.x.0) / units.x.1,
            y: (y0 - units.y.0) / units.y.1,
            width: width / units.x.1,
            height: height / units.y.1,
        })
    }
}

/// The focus (contrast AF) statistics of the X-T5 preview input buffer for one frame.
///
/// X-T5 4.31 evidence (static). The collector `0x2fec7d8` (AF statistics service, request
/// `0x2fe53e4` / message 0x15ab from the S1 AF sequence, collect `0x2fe536c`) reads, for a grid
/// of at most 13 columns x 9 rows (the 117 AF areas):
///
/// - statistics plane 0x21 (bank +0x41a0, 0x2000 bytes, output register +0x410): rows of
///   0x200 bytes, cells of 0x20 bytes, eight u32 a cell, copied to eight arrays of 117;
/// - plane 0xe (bank +0x21a0, output +0x418): rows of 0x40 bytes, one u32 a cell, split into
///   its high and low 16 bits;
/// - plane 0xf (bank +0x25a0, output +0x420): rows of 0x40 bytes, one u32 a cell.
///
/// The contrast calculation `0x2fa4e6c` uses the high half of plane 0xe as the peak level of
/// a cell (maximum over the selected areas, `0x2fa5858`) and plane 0xf as a pixel count that
/// it divides by the pixels of a cell (`0x2fa5768`, `0x2fa5998`: a fraction in 1 / 10000,
/// compared with a threshold together with the peak level: bright point sources). What the
/// eight words of a cell and the low half of plane 0xe measure is not decoded.
///
/// This model is functional: words 0..3 and 4..7 of a cell are the band-pass sums of
/// [`fujimod_emulator_imaging::focus::contrast_grid`] at four scales (fine to coarse) of the
/// host scene's linear luma at the sensor exposure, blurred by the blur circle of the virtual
/// focus ([`fujimod_emulator_imaging::focus`]); plane 0xe is the cell's maximum (high half)
/// and minimum level; plane 0xf is the count of clipped pixels of the cell. `XT5_FOCUS_AUX`
/// (bit 0: plane 0xe, bit 1: plane 0xf; default 3) leaves an auxiliary plane zero for
/// experiments. Without a host scene every value is zero (a flat grey card has no contrast).
///
/// Planes 0..3 (bank +0x0, +0x400, +0x800, +0xc00; one u32 a cell in rows of 0x40 bytes) are
/// read only by the AF service: 0x2fea380 (from the collector, bank base and the main AF
/// arrays at [request +0x10]) copies the 13 x 9 cells of planes 1, 0, 2, 3 into four arrays
/// of 117 (plane offsets from 0x2e8d624, jump table 0x33793d0), and 0x2fe36e0..0x2fe371c reads
/// the same four planes. They are taken as the four contrast filters: `filters` holds band k
/// of [`fujimod_emulator_imaging::focus::contrast_grid`] (the value of cell words k and k + 4)
/// in plane k. With these planes the stock S1 contrast scan sees the peak (scene in focus at
/// 60 % of the travel): it stops the sweep 4 frames past the peak instead of running to the
/// end of the travel.
///
/// XP4 (X-S10 3.11) uses the same layout at the same bank offsets: the AF collector's
/// 0x0246ffc0 copies planes 1, 0, 2, 3 into four arrays of 117, and the contrast evaluation
/// 0x02429dec builds its series 0..3 from them (0x024257a4); its per-area peak test 0x024249d0
/// compares series 0 and 1. Without the filter planes that test fails on flat series and the
/// scan runs to the end of the travel even when the cells peak; with them the stock AF-S scan
/// passes the peak, returns to it and reports focus.
///
/// Not modelled: the AF window. In AF-S with a single point the firmware programs a 3 x 3
/// grid (columns and rows in bytes 0x4a948e2 / 0x4a948e3, read by the collector) over the AF
/// point, so its cells are local to that window. This model always measures 13 x 9 cells over
/// the full frame, so the firmware takes the top-left 3 x 3 cells of the frame; the window
/// registers of the input buffer are not decoded.
#[derive(Clone)]
pub struct FocusFrame {
    pub cells: Vec<u8>,
    pub filters: Vec<u8>,
    pub levels: Vec<u8>,
    pub sums: Vec<u8>,
}

fn host_number(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.)
        .unwrap_or(default)
}

impl FocusFrame {
    /// The frame at board time `now` and relative exposure `exposure`. One frame serves the
    /// three outputs of the same completion, so the newest frame is kept.
    ///
    /// `scene` is the board's picture ([`fujimod_emulator_imaging::frame::scene_of`]) and
    /// `focus` where it is in focus ([`fujimod_emulator_imaging::frame::focus_of`]).
    pub fn at(
        now: u64,
        exposure: f64,
        window: Option<FocusWindow>,
        scene: Option<&std::sync::Arc<fujimod_emulator_imaging::frame::Scene>>,
        focus: Option<fujimod_emulator_imaging::focus::SceneFocus>,
    ) -> Result<Self, String> {
        use fujimod_emulator_imaging::{focus, frame};
        type Key = (u64, u64, Option<[u64; 6]>, (usize, u64));
        static KEPT: Mutex<Option<(Key, FocusFrame)>> = Mutex::new(None);
        let window_key = window.map(|w| {
            [
                w.columns as u64,
                w.rows as u64,
                w.x.to_bits(),
                w.y.to_bits(),
                w.width.to_bits(),
                w.height.to_bits(),
            ]
        });
        // Boards of one process can show different pictures at the same time.
        let key = (now, exposure.to_bits(), window_key, frame::scene_key(scene));
        if let Some((kept_key, kept)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            && *kept_key == key
        {
            return Ok(kept.clone());
        }
        let defocus = focus::sample(now, focus).unwrap_or_default();
        let made = match scene {
            None => Self::measure(&[], exposure, 0., window),
            Some(scene) => {
                let mut rgb = Vec::with_capacity(FOCUS_WIDTH * FOCUS_LINES * 3);
                frame::render_sharp_rgb_lines(scene, FOCUS_WIDTH, FOCUS_LINES, |_, line| {
                    rgb.extend_from_slice(line);
                    Ok(())
                })?;
                Self::measure(&rgb, exposure, defocus.blur * FOCUS_WIDTH as f64, window)
            }
        };
        *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, made.clone()));
        Ok(made)
    }

    /// The whole-area sums of [`Planes::FocusAreas`] at board time `now`: for each area, the
    /// finest and the next band-pass sums of a 1 x 1 [`FocusWindow`] over it (cell words 0 and
    /// 1), as two planes of one little-endian u64 an area, the second after the first. An area
    /// that is not programmed sums to zero, as does every area without a picture.
    pub fn area_sums(
        now: u64,
        exposure: f64,
        areas: &[Option<FocusWindow>],
        scene: Option<&std::sync::Arc<fujimod_emulator_imaging::frame::Scene>>,
        focus: Option<fujimod_emulator_imaging::focus::SceneFocus>,
    ) -> Result<Vec<u8>, String> {
        let mut bytes = vec![0; areas.len() * 16];
        for (index, area) in areas.iter().enumerate() {
            let Some(area) = area else { continue };
            let window = FocusWindow {
                columns: 1,
                rows: 1,
                ..*area
            };
            let frame = Self::at(now, exposure, Some(window), scene, focus)?;
            for band in 0..2 {
                let word =
                    u32::from_le_bytes(frame.cells[band * 4..band * 4 + 4].try_into().unwrap());
                let at = band * areas.len() * 8 + index * 8;
                bytes[at..at + 8].copy_from_slice(&u64::from(word).to_le_bytes());
            }
        }
        Ok(bytes)
    }

    /// The planes of an sRGB raster of [`FOCUS_WIDTH`] x [`FOCUS_LINES`] (or of no picture:
    /// all zero) at relative exposure `exposure`, defocused by a blur circle of `diameter`
    /// samples ([`fujimod_emulator_imaging::focus::defocus_kernel`]), over the 13 x 9
    /// full-frame grid or over a programmed [`FocusWindow`]. A window's cells take its columns
    /// of the defocused raster and, per cell row, lines spread over that row (the filters are
    /// horizontal); its sums are scaled to the lines of a full-frame cell.
    fn measure(rgb: &[u8], exposure: f64, diameter: f64, window: Option<FocusWindow>) -> Self {
        static OPTIONS: std::sync::OnceLock<(f64, u32)> = std::sync::OnceLock::new();
        let (gain, aux) = *OPTIONS.get_or_init(|| {
            (
                host_number("XT5_FOCUS_GAIN", FOCUS_GAIN),
                host_number("XT5_FOCUS_AUX", 3.) as u32,
            )
        });
        let mut frame = Self {
            cells: vec![0; 0x2000],
            filters: vec![0; 0x1000],
            levels: vec![0; 0x400],
            sums: vec![0; 0x400],
        };
        if rgb.len() != FOCUS_WIDTH * FOCUS_LINES * 3 {
            return frame;
        }
        let response = xtrans::Response::xt5(exposure);
        let clip = f64::from(xtrans::WHITE - xtrans::BLACK);
        // Linear luma as the green-referred sensor signal above the pedestal. The lens blurs
        // the light before the sensor clips it.
        let light: Vec<f64> = rgb
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                let luma = 0.30 * xtrans::srgb_to_linear(p[0])
                    + 0.59 * xtrans::srgb_to_linear(p[1])
                    + 0.11 * xtrans::srgb_to_linear(p[2]);
                (luma * response.exposure * response.white).max(0.)
            })
            .collect();
        let kernel = fujimod_emulator_imaging::focus::defocus_kernel(diameter);
        // The raster the cells are measured on: the whole frame, or the window's columns and
        // lines (`cell_lines` lines a cell row). Each line is defocused over the whole frame
        // width first, so detail outside a window blurs into it.
        let full_lines = FOCUS_LINES / FOCUS_ROWS;
        let line = |y: usize, from: usize, to: usize, raster: &mut Vec<f64>| {
            let at = raster.len();
            fujimod_emulator_imaging::focus::defocus_row(
                &light[y * FOCUS_WIDTH..(y + 1) * FOCUS_WIDTH],
                &kernel,
                from,
                to,
                raster,
            );
            for level in &mut raster[at..] {
                *level = level.clamp(0., clip);
            }
        };
        let (columns, rows, width, cell_lines, cell_samples, raster, scale, cell_pixels) =
            match window {
                None => {
                    let mut raster = Vec::with_capacity(FOCUS_WIDTH * FOCUS_LINES);
                    for y in 0..FOCUS_LINES {
                        line(y, 0, FOCUS_WIDTH, &mut raster);
                    }
                    (
                        FOCUS_COLUMNS,
                        FOCUS_ROWS,
                        FOCUS_WIDTH,
                        full_lines,
                        FOCUS_WIDTH / FOCUS_COLUMNS,
                        raster,
                        1.,
                        FOCUS_CELL_PIXELS,
                    )
                }
                Some(w) => {
                    let (columns, rows) = (w.columns.clamp(1, 16), w.rows.clamp(1, 16));
                    let cell_samples = ((w.width * FOCUS_WIDTH as f64).round() as usize)
                        .clamp(1, FOCUS_WIDTH / columns);
                    let width = columns * cell_samples;
                    let start = ((w.x * FOCUS_WIDTH as f64).round().max(0.) as usize)
                        .min(FOCUS_WIDTH - width);
                    let cell_lines =
                        ((w.height * FOCUS_LINES as f64).round() as usize).clamp(1, full_lines);
                    let mut raster = Vec::with_capacity(width * rows * cell_lines);
                    for row in 0..rows {
                        for j in 0..cell_lines {
                            let y = w.y
                                + (row as f64 + (j as f64 + 0.5) / cell_lines as f64) * w.height;
                            let y = ((y * FOCUS_LINES as f64).floor().max(0.) as usize)
                                .min(FOCUS_LINES - 1);
                            line(y, start, start + width, &mut raster);
                        }
                    }
                    let pixels = w.width * FOCUS_INPUT.0 * w.height * FOCUS_INPUT.1;
                    (
                        columns,
                        rows,
                        width,
                        cell_lines,
                        cell_samples,
                        raster,
                        full_lines as f64 / cell_lines as f64,
                        pixels,
                    )
                }
            };
        let bands = fujimod_emulator_imaging::focus::contrast_grid(
            &raster,
            width,
            rows * cell_lines,
            columns,
            rows,
            &FOCUS_SCALES,
            0.,
        );
        for row in 0..rows {
            for column in 0..columns {
                let cell = row * columns + column;
                for (band, sums) in bands.iter().enumerate() {
                    let value = ((sums[cell] * gain * scale).round().min(f64::from(u32::MAX))
                        as u32)
                        .to_le_bytes();
                    for word in [band, band + 4] {
                        let at = row * 0x200 + column * 0x20 + word * 4;
                        frame.cells[at..at + 4].copy_from_slice(&value);
                    }
                    let at = band * 0x400 + row * 0x40 + column * 4;
                    frame.filters[at..at + 4].copy_from_slice(&value);
                }
                let (mut low, mut high, mut clipped) = (f64::MAX, 0f64, 0usize);
                for y in row * cell_lines..(row + 1) * cell_lines {
                    let line =
                        &raster[y * width..][column * cell_samples..(column + 1) * cell_samples];
                    for level in line {
                        low = low.min(*level);
                        high = high.max(*level);
                        clipped += usize::from(*level >= clip);
                    }
                }
                let at = row * 0x40 + column * 4;
                if aux & 1 != 0 {
                    let word = (high.round() as u32) << 16 | low.round() as u32;
                    frame.levels[at..at + 4].copy_from_slice(&word.to_le_bytes());
                }
                if aux & 2 != 0 {
                    let fraction = clipped as f64 / (cell_lines * cell_samples) as f64;
                    let word = (fraction * cell_pixels).round() as u32;
                    frame.sums[at..at + 4].copy_from_slice(&word.to_le_bytes());
                }
            }
        }
        frame
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Scene {
    name: String,
    width: usize,
    height: usize,
    rgb: Vec<[u16; 3]>,
    samples_per_cell: u32,
    #[serde(default = "black_level")]
    black_level: u16,
    #[serde(default = "ae_area")]
    ae_cell_area: u32,
    #[serde(default = "signal_shift")]
    signal_shift: u8,
}
fn black_level() -> u16 {
    1024
}
fn ae_area() -> u32 {
    120 * 78
}
fn signal_shift() -> u8 {
    2
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            name: "mid-gray (linear12=2048)".into(),
            width: 1,
            height: 1,
            rgb: vec![[2048; 3]],
            samples_per_cell: 1024,
            black_level: black_level(),
            ae_cell_area: ae_area(),
            signal_shift: signal_shift(),
        }
    }
}
impl Scene {
    fn load(value: &Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("scene must be an object")?;
        if let Some(key) = object.keys().find(|key| {
            !matches!(
                key.as_str(),
                "name"
                    | "width"
                    | "height"
                    | "rgb"
                    | "luma"
                    | "samples_per_cell"
                    | "black_level"
                    | "ae_cell_area"
                    | "signal_shift"
            )
        }) {
            return Err(format!("unknown scene input {key}"));
        }
        let integer = |key: &str, fallback: usize| -> Result<usize, String> {
            value.get(key).map_or(Ok(fallback), |v| {
                v.as_i64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("scene {key} must be positive"))
            })
        };
        let width = integer("width", 1)?;
        let height = integer("height", 1)?;
        let count = width
            .checked_mul(height)
            .filter(|n| *n <= 1_048_576)
            .ok_or("scene dimensions exceed 1M pixels")?;
        let sample = |v: &Value| -> Result<u16, String> {
            v.as_i64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or("scene samples must be linear radiance (0..65535)".into())
        };
        let rgb = if let Some(values) = value.get("rgb").and_then(Value::as_array) {
            if values.len() != count * 3 {
                return Err("scene rgb requires width*height*3 samples".into());
            }
            values
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| Ok([sample(&p[0])?, sample(&p[1])?, sample(&p[2])?]))
                .collect::<Result<Vec<_>, String>>()?
        } else if let Some(values) = value.get("luma").and_then(Value::as_array) {
            if values.len() != count {
                return Err("scene luma requires width*height samples".into());
            }
            values
                .iter()
                .map(|v| Ok([sample(v)?; 3]))
                .collect::<Result<Vec<_>, String>>()?
        } else {
            vec![[sample(value.get("luma").ok_or("scene requires luma or rgb")?)?; 3]; count]
        };
        let samples_per_cell = u32::try_from(integer("samples_per_cell", 1024)?)
            .ok()
            .filter(|n| *n <= u32::MAX / 16383)
            .ok_or("scene cell sum overflows u32")?;
        Ok(Self {
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("scene")
                .to_owned(),
            width,
            height,
            rgb,
            samples_per_cell,
            black_level: value
                .get("black_level")
                .map(sample)
                .transpose()?
                .unwrap_or_else(black_level),
            ae_cell_area: u32::try_from(integer("ae_cell_area", ae_area() as usize)?)
                .ok()
                .filter(|n| *n <= 65536)
                .ok_or("scene AE cell area exceeds 65536")?,
            signal_shift: value
                .get("signal_shift")
                .map(|v| {
                    v.as_i64()
                        .and_then(|n| u8::try_from(n).ok())
                        .filter(|n| *n <= 2)
                        .ok_or("scene signal_shift must be 0..2".to_string())
                })
                .transpose()?
                .unwrap_or_else(signal_shift),
        })
    }
    /// The sensor's view of `rgb` (`width` x `height` sRGB pixels) through `response`: each
    /// pixel's signal above the pedestal per colour, unclipped (planes clip the raw value).
    fn sensor(width: usize, height: usize, rgb: &[u8], response: xtrans::Response) -> Self {
        Self {
            name: "sensor scene".into(),
            width,
            height,
            rgb: rgb
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| {
                    std::array::from_fn(|c| {
                        let level = xtrans::srgb_to_linear(p[c]);
                        let signal =
                            level * response.colour_gain[c] * response.exposure * response.white;
                        signal.round().clamp(0., f64::from(u16::MAX)) as u16
                    })
                })
                .collect(),
            signal_shift: 0,
            ..Self::default()
        }
    }
    /// [`Scene::sensor`] of the board's picture `picture` (an 18% grey card, sRGB 118, when it
    /// shows none) at `columns * 8` x `rows * 8` pixels, through `response`.
    fn host(
        columns: usize,
        rows: usize,
        response: xtrans::Response,
        picture: Option<&fujimod_emulator_imaging::frame::Scene>,
    ) -> Result<Self, String> {
        let (width, height) = (columns * 8, rows * 8);
        let Some(scene) = picture else {
            return Ok(Self::sensor(
                width,
                height,
                &vec![118; width * height * 3],
                response,
            ));
        };
        let mut rgb = Vec::with_capacity(width * height * 3);
        fujimod_emulator_imaging::frame::render_rgb_lines(scene, width, height, |_, line| {
            rgb.extend_from_slice(line);
            Ok(())
        })?;
        Ok(Self::sensor(width, height, &rgb, response))
    }
    fn planes(&self, columns: usize, rows: usize, ae: bool) -> Vec<u8> {
        let mut bytes = vec![0; 0x1000];
        // The scene spans the configured grid, not the unused 16x16 padding.
        // Equal green channels are a virtual Bayer sampling choice.
        for y in 0..rows {
            for x in 0..columns {
                // Exact area weights in integer coordinates retain small bright
                // regions that a center-point sampler would miss entirely.
                let (left, right) = (x * self.width, (x + 1) * self.width);
                let (top, bottom) = (y * self.height, (y + 1) * self.height);
                let mut weighted = [0.0; 3];
                for py in top / rows..bottom.div_ceil(rows) {
                    let dy = bottom.min((py + 1) * rows) - top.max(py * rows);
                    for px in left / columns..right.div_ceil(columns) {
                        let dx = right.min((px + 1) * columns) - left.max(px * columns);
                        for channel in 0..3 {
                            let signal = f64::from(self.rgb[py * self.width + px][channel])
                                * f64::from(1u32 << self.signal_shift);
                            let raw = (signal + f64::from(self.black_level)).clamp(0.0, 16383.0);
                            weighted[channel] += raw * (dx * dy) as f64;
                        }
                    }
                }
                for (plane, channel) in [0, 1, 2, 1].into_iter().enumerate() {
                    let samples = if ae {
                        self.ae_cell_area * [2, 5, 2, 5][plane] / 9
                    } else {
                        self.samples_per_cell
                    };
                    let raw = weighted[channel] / (self.width * self.height) as f64;
                    let sum = (raw * f64::from(samples)).round() as u32;
                    let at = plane * 0x400 + y * 64 + x * 4;
                    bytes[at..at + 4].copy_from_slice(&sum.to_le_bytes());
                }
            }
        }
        bytes
    }
}
#[derive(Serialize, Deserialize)]
struct State {
    scene: Scene,
    bytes: Vec<u8>,
    frames: u64,
    last_destination: u64,
    /// A run-definition scene was set ([`Device::set_scene`]); it replaces the sensor scene.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    explicit: bool,
}
#[derive(Clone)]
pub struct Statistics {
    state: Arc<Mutex<State>>,
    base: u64,
    bank_size: usize,
    /// The banks are ordinary guest memory (another device or the CPU may use
    /// the same SRAM for other data), so frames complete by DMA into it.
    in_memory: bool,
    /// The sensor exposure: measure the host scene through the sensor response
    /// ([`Statistics::with_sensor_scene`]).
    exposure: Option<ExposureHandle>,
    /// The sensor's daylight white balance when it isn't the X-T5 model's
    /// ([`Statistics::with_sensor_response`]).
    daylight: Option<[u16; 3]>,
    /// Samples one statistics cell sums ([`Statistics::with_sensor_response`]).
    cell_samples: Option<u32>,
    /// The sensor whose still read-out frames sum cells of another size, and that size
    /// ([`Statistics::with_still_cells`]).
    still_cells: Option<(Arc<Mutex<crate::sensor::SensorState>>, u32)>,
    /// The sensor exposure the focus planes measure the host scene through while the colour
    /// planes keep a declared scene ([`Statistics::with_focus_scene`]).
    focus_exposure: Option<ExposureHandle>,
}
impl Statistics {
    /// Statistics whose SRAM is plain guest memory rather than a device window.
    pub fn in_memory(base: u64, bank_size: usize) -> Result<Self, String> {
        Ok(Self {
            in_memory: true,
            ..Self::new(base, bank_size)?
        })
    }

    /// Whether the banks are guest memory ([`Statistics::in_memory`]): no device window serves
    /// them, so another device carries their scene input.
    pub fn is_in_memory(&self) -> bool {
        self.in_memory
    }

    pub fn new(base: u64, bank_size: usize) -> Result<Self, String> {
        if base & 31 != 0
            || !(0x1c60..=0x100000).contains(&bank_size)
            || base.checked_add(bank_size as u64 * 2).is_none()
        {
            return Err("invalid statistics SRAM wiring".into());
        }
        Ok(Self {
            state: Arc::new(Mutex::new(State {
                scene: Scene::default(),
                bytes: vec![0; bank_size * 2],
                frames: 0,
                last_destination: 0,
                explicit: false,
            })),
            base,
            bank_size,
            in_memory: false,
            exposure: None,
            daylight: None,
            cell_samples: None,
            still_cells: None,
            focus_exposure: None,
        })
    }

    /// Let the focus planes ([`Planes::FocusCells`], [`Planes::FocusLevels`],
    /// [`Planes::FocusSums`], [`Planes::FocusFilters`]) measure the host scene through the
    /// exposure `exposure` holds at each completion, also while a declared statistics scene
    /// ([`Device::set_scene`]) replaces the sensor scene of the colour planes. A declared scene
    /// is uniform, so its focus planes would otherwise be zero and a contrast scan could never
    /// find a peak. Without a host picture the focus planes stay zero, as before.
    ///
    /// XP4 live view keeps the body's declared uniform metering scene (no sensor exposure law
    /// is decoded for live view) and takes its focus planes from here.
    pub fn with_focus_scene(mut self, exposure: ExposureHandle) -> Self {
        self.focus_exposure = Some(exposure);
        self
    }

    /// Measure the host scene through the X-T5 sensor response at the exposure `exposure`
    /// holds at each completion (see the module notes).
    pub fn with_sensor_scene(mut self, exposure: ExposureHandle) -> Self {
        self.exposure = Some(exposure);
        self
    }

    /// The sensor scene of another body: its daylight white balance `daylight` (green, red,
    /// blue levels; [`xtrans::Response::daylight`]) instead of the X-T5 model's, and the samples
    /// `cell_samples` each colour cell sums, split over the X-Trans sites (2 red, 5 green and 2
    /// blue in 9), instead of [`Scene`]'s uniform count.
    ///
    /// X-T4 2.12 subtracts the pedestal from each colour cell as 1024 times such a count:
    /// 0x23d1c28 (the AWB's copy of the planes) subtracts 1024 x 168 from red and blue and
    /// 1024 x 420 from green, the counts 0x22a9fb8 splits from a 63 x 96 cell at an eighth of
    /// its samples (756). Cells summed over another count shift every cell's colour by the
    /// pedestal left in it, and the AWB then misjudges the scene.
    pub fn with_sensor_response(
        mut self,
        daylight: Option<[u16; 3]>,
        cell_samples: Option<u32>,
    ) -> Self {
        self.daylight = daylight;
        self.cell_samples = cell_samples;
        self
    }

    /// Let colour cells sum `samples` samples while `sensor` reads out a still picture
    /// ([`crate::sensor::Sensor::still_readout`]) instead of the count of
    /// [`Statistics::with_sensor_response`].
    ///
    /// X-T4 2.12 measures the still frame with cells twice as wide: at S2 it reprograms its
    /// statistics bank configuration (0x2d602a0 and 0x2d603bc, 0x11c bytes each) from 63 x 96
    /// cells (+0x10, +0x14) to 129 x 96, and its pedestal and level arithmetic then counts
    /// 129 / 63 as many samples a cell. Cells of the live count leave the still statistics
    /// at under half their level, and the capture's white balance misjudges the scene.
    pub fn with_still_cells(mut self, sensor: crate::sensor::Sensor, samples: u32) -> Self {
        self.still_cells = Some((sensor.0, samples));
        self
    }

    /// Write `bytes` to a statistics destination: the banks this device serves, otherwise guest
    /// memory.
    pub fn write_raw(&self, cx: &mut Cx<'_>, destination: u64, bytes: &[u8]) -> Result<(), String> {
        let mut s = self.state.lock().unwrap();
        if !self.in_memory
            && destination >= self.base
            && destination
                .checked_add(bytes.len() as u64)
                .is_some_and(|end| end <= self.base + (self.bank_size * 2) as u64)
        {
            let at = (destination - self.base) as usize;
            s.bytes[at..at + bytes.len()].copy_from_slice(bytes);
            Ok(())
        } else {
            cx.ram_write(destination, bytes)
        }
    }

    pub fn complete(
        &self,
        cx: &mut Cx<'_>,
        destination: u64,
        columns: usize,
        rows: usize,
        planes: Planes,
        window: Option<FocusWindow>,
    ) -> Result<(), String> {
        if destination == 0 {
            return Ok(());
        }
        let mut s = self.state.lock().unwrap();
        if !(1..=16).contains(&columns) || !(1..=16).contains(&rows) {
            return Err("statistics grid exceeds 16x16 hardware cells".into());
        }
        let ae = matches!(planes, Planes::Ae);
        let relative = match &self.exposure {
            Some(exposure) if !s.explicit => Some(
                exposure.lock().map_or(1., |e| e.relative())
                    * fujimod_emulator_imaging::frame::scene_luminance(cx),
            ),
            _ => None,
        };
        let focus_relative = relative.or_else(|| {
            self.focus_exposure.as_ref().map(|exposure| {
                exposure.lock().map_or(1., |e| e.relative())
                    * fujimod_emulator_imaging::frame::scene_luminance(cx)
            })
        });
        let focus = |frame: &dyn Fn(FocusFrame) -> Vec<u8>, size: usize| match focus_relative {
            // A declared (uniform) statistics scene has no contrast.
            None => Ok(vec![0; size]),
            Some(relative) => FocusFrame::at(
                cx.now(),
                relative,
                window,
                fujimod_emulator_imaging::frame::scene_of(cx).as_ref(),
                fujimod_emulator_imaging::frame::focus_of(cx),
            )
            .map(frame),
        };
        let mut bytes = match (planes, relative) {
            (Planes::FocusCells, _) => focus(&|f| f.cells, 0x2000)?,
            (Planes::FocusLevels, _) => focus(&|f| f.levels, 0x400)?,
            (Planes::FocusSums, _) => focus(&|f| f.sums, 0x400)?,
            (Planes::FocusFilters, _) => focus(&|f| f.filters, 0x1000)?,
            (Planes::FocusAreas(_), _) => {
                return Err("focus area sums complete through complete_areas".into());
            }
            (_, Some(relative)) => {
                let response = self.daylight.map_or_else(
                    || xtrans::Response::xt5(relative),
                    |levels| xtrans::Response::daylight(levels, relative),
                );
                let picture = fujimod_emulator_imaging::frame::scene_of(cx);
                let mut scene = Scene::host(columns, rows, response, picture.as_deref())?;
                if let Some(samples) = self.cell_samples {
                    scene.ae_cell_area = match &self.still_cells {
                        Some((sensor, still)) if sensor.lock().unwrap().still_readout => *still,
                        _ => samples,
                    };
                }
                scene.planes(columns, rows, ae || self.cell_samples.is_some())
            }
            (_, None) => s.scene.planes(columns, rows, ae),
        };
        if matches!(planes, Planes::Rgb | Planes::Ae) {
            bytes.truncate(0xc00);
        }
        if !self.in_memory
            && destination >= self.base
            && destination
                .checked_add(bytes.len() as u64)
                .is_some_and(|end| end <= self.base + (self.bank_size * 2) as u64)
        {
            let at = (destination - self.base) as usize;
            s.bytes[at..at + bytes.len()].copy_from_slice(&bytes);
        } else {
            cx.ram_write(destination, &bytes)?;
        }
        s.frames += 1;
        s.last_destination = destination;
        Ok(())
    }
}
impl Statistics {
    /// Complete the whole-area focus sums of [`Planes::FocusAreas`] for the programmed `areas`
    /// ([`FocusFrame::area_sums`]) at `destination`. Like the other focus planes they measure
    /// the host scene only with a sensor or focus exposure, and are zero otherwise.
    pub fn complete_areas(
        &self,
        cx: &mut Cx<'_>,
        destination: u64,
        areas: &[Option<FocusWindow>],
    ) -> Result<(), String> {
        if destination == 0 {
            return Ok(());
        }
        let explicit = self.state.lock().unwrap().explicit;
        let exposure = match (&self.exposure, &self.focus_exposure) {
            (Some(exposure), _) if !explicit => Some(exposure),
            (_, Some(exposure)) => Some(exposure),
            _ => None,
        };
        let bytes = match exposure {
            None => vec![0; areas.len() * 16],
            Some(exposure) => FocusFrame::area_sums(
                cx.now(),
                exposure.lock().map_or(1., |e| e.relative())
                    * fujimod_emulator_imaging::frame::scene_luminance(cx),
                areas,
                fujimod_emulator_imaging::frame::scene_of(cx).as_ref(),
                fujimod_emulator_imaging::frame::focus_of(cx),
            )?,
        };
        self.write_raw(cx, destination, &bytes)
    }
}
impl Device for Statistics {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "imaging-statistics-sram"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some(at) = address
            .checked_sub(self.base)
            .and_then(|n| usize::try_from(n).ok())
        else {
            cx.unmodeled();
            return 0;
        };
        if !matches!(size, 1 | 2 | 4 | 8)
            || at
                .checked_add(size as usize)
                .is_none_or(|end| end > self.bank_size * 2)
        {
            cx.unmodeled();
            return 0;
        }
        // Only four color planes are currently decoded. The rest of the bank holds no
        // measurement for the declared uniform scene and reads back its stored bytes (zero
        // unless a frame completion wrote them).
        let s = self.state.lock().unwrap();
        let mut bytes = [0; 8];
        bytes[..size as usize].copy_from_slice(&s.bytes[at..at + size as usize]);
        u64::from_le_bytes(bytes)
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(at) = address
            .checked_sub(self.base)
            .and_then(|n| usize::try_from(n).ok())
        else {
            cx.unmodeled();
            return;
        };
        if !matches!(size, 1 | 2 | 4 | 8)
            || at
                .checked_add(size as usize)
                .is_none_or(|end| end > self.bank_size * 2)
        {
            cx.unmodeled();
            return;
        }
        self.state.lock().unwrap().bytes[at..at + size as usize]
            .copy_from_slice(&value.to_le_bytes()[..size as usize]);
    }
    fn set_scene(&mut self, input: &Value) -> Result<bool, String> {
        let scene = Scene::load(input)?;
        let mut state = self.state.lock().unwrap();
        state.scene = scene;
        state.explicit = true;
        Ok(true)
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &*self.state.lock().unwrap())
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let state: State = saved.decode(self.name())?;
        if state.bytes.len() != self.bank_size * 2
            || state.scene.width.checked_mul(state.scene.height) != Some(state.scene.rgb.len())
        {
            return Err("statistics checkpoint dimensions disagree".into());
        }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        *self.state.lock().unwrap() = saved.decode(self.name())?;
        Ok(())
    }
    fn save(&self) -> Value {
        serde_json::to_value(&*self.state.lock().unwrap()).unwrap()
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: State = serde_json::from_value(value.clone())
            .map_err(|e| format!("statistics checkpoint: {e}"))?;
        if state.bytes.len() != self.bank_size * 2
            || state.scene.width.checked_mul(state.scene.height) != Some(state.scene.rgb.len())
        {
            return Err("statistics checkpoint dimensions disagree".into());
        }
        *self.state.lock().unwrap() = state;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(bytes: &[u8], plane: usize, x: usize, y: usize) -> u32 {
        let at = plane * 0x400 + y * 64 + x * 4;
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }
    #[test]
    fn area_average_keeps_a_small_bright_region() {
        let scene = Scene {
            width: 20,
            height: 20,
            rgb: (0..400)
                .map(|i| {
                    if i % 20 < 5 && i / 20 < 4 {
                        [4000; 3]
                    } else {
                        [0; 3]
                    }
                })
                .collect(),
            samples_per_cell: 1,
            black_level: 0,
            signal_shift: 0,
            ..Default::default()
        };
        assert_eq!(word(&scene.planes(1, 1, false), 0, 0, 0), 200);
        assert_eq!(word(&scene.planes(7, 7, false), 0, 1, 1), 1200);
        assert_eq!(word(&scene.planes(7, 7, false), 0, 6, 6), 0);
    }
    #[test]
    fn subpixel_cells_preserve_rgb_and_padding() {
        let scene = Scene {
            rgb: vec![[1, 2, 3]],
            samples_per_cell: 1024,
            black_level: 0,
            signal_shift: 0,
            ..Scene::default()
        };
        let bytes = scene.planes(7, 7, false);
        assert_eq!(
            [
                word(&bytes, 0, 6, 6),
                word(&bytes, 1, 6, 6),
                word(&bytes, 2, 6, 6),
                word(&bytes, 3, 6, 6)
            ],
            [1024, 2048, 3072, 2048]
        );
        assert_eq!(word(&bytes, 0, 7, 6), 0);
    }
    /// Another body's sensor: an X-T4 grey card measured at the firmware's count (756 samples a
    /// cell) leaves exactly the signal after the firmware subtracts 1024 x 168 / 420 / 168, in
    /// the X-T4's daylight ratios.
    #[test]
    fn firmware_counted_cells_leave_the_signal_after_the_pedestal() {
        let grey = vec![118u8; 16 * 16 * 3];
        let mut scene = Scene::sensor(
            16,
            16,
            &grey,
            xtrans::Response::daylight([302, 617, 486], 1.),
        );
        scene.ae_cell_area = 756;
        let bytes = scene.planes(16, 16, true);
        let signal = |plane: usize, count: u32| {
            f64::from(word(&bytes, plane, 3, 3) - 1024 * count) / f64::from(count)
        };
        let (r, g, b) = (signal(0, 168), signal(1, 420), signal(2, 168));
        assert!(
            (g - xtrans::srgb_to_linear(118) * xtrans::XT5_SCENE_WHITE).abs() < 1.,
            "{g}"
        );
        assert!((r / g - 302. / 617.).abs() < 2e-3, "{}", r / g);
        assert!((b / g - 302. / 486.).abs() < 2e-3, "{}", b / g);
    }
    #[test]
    fn ae_xtrans_counts_include_black_pedestal() {
        let bytes = Scene::default().planes(16, 16, true);
        assert_eq!(
            [
                word(&bytes, 0, 0, 0),
                word(&bytes, 1, 0, 0),
                word(&bytes, 2, 0, 0)
            ],
            [9216 * 2080, 9216 * 5200, 9216 * 2080]
        );
    }
    /// The sensor scene: doubling the exposure doubles the signal above the pedestal; green
    /// takes the most signal, red and blue their colour gains; bright pixels clip at 16383
    /// before the cells integrate them.
    #[test]
    fn sensor_scene_signal_follows_exposure_and_clips() {
        let grey = vec![118u8; 16 * 16 * 3];
        let cell = |exposure: f64, plane: usize| {
            let scene = Scene::sensor(16, 16, &grey, xtrans::Response::xt5(exposure));
            let samples = f64::from(scene.ae_cell_area * [2, 5, 2, 5][plane] / 9);
            f64::from(word(&scene.planes(16, 16, true), plane, 3, 3)) / samples
        };
        let (one, two) = (cell(1., 1), cell(2., 1));
        assert!(
            ((two - 1024.) / (one - 1024.) - 2.).abs() < 1e-3,
            "{one} -> {two}"
        );
        // 18% grey (sRGB 118, linear 0.181) at the reference exposure: green 0.181 x 7679.5
        // above black.
        assert!(
            (one - 1024. - xtrans::srgb_to_linear(118) * xtrans::XT5_SCENE_WHITE).abs() < 1.,
            "{one}"
        );
        assert!(cell(1., 0) < one && cell(1., 2) < one && cell(1., 0) < cell(1., 2));
        // Four stops over: green clips; red (gain 0.47) does not yet.
        assert_eq!(cell(16., 1).round(), 16383.);
        assert!(cell(16., 0) < 16383.);
        let white = vec![255u8; 16 * 16 * 3];
        let clipped = Scene::sensor(16, 16, &white, xtrans::Response::xt5(8.));
        let samples = clipped.samples_per_cell;
        assert_eq!(word(&clipped.planes(1, 1, false), 1, 0, 0), 16383 * samples);
    }
    /// While the sensor reads out a still picture, colour cells sum the still cell count; live
    /// frames keep the live count.
    #[test]
    fn still_readout_frames_sum_still_size_cells() {
        use fujimod_emulator_devices::test_host::recording::RecordingHost;
        let sensor = crate::sensor::Sensor::new(None, crate::sensor::Gates::default());
        let cells = |samples: u32| {
            Statistics::in_memory(0x1000, 0x2000)
                .unwrap()
                .with_sensor_scene(ExposureHandle::default())
                .with_sensor_response(Some([302, 617, 486]), Some(samples))
        };
        let switching = cells(756).with_still_cells(sensor.clone(), 1548);
        let planes = |statistics: &Statistics| {
            let mut host = RecordingHost {
                ram: vec![0; 0xc00],
                ram_base: 0x1000,
                ..Default::default()
            };
            statistics
                .complete(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    0x1000,
                    16,
                    16,
                    Planes::Rgb,
                    None,
                )
                .unwrap();
            host.ram
        };
        assert_eq!(planes(&switching), planes(&cells(756)));
        sensor.0.lock().unwrap().still_readout = true;
        assert_eq!(planes(&switching), planes(&cells(1548)));
        assert_ne!(planes(&cells(1548)), planes(&cells(756)));
    }
    /// A sensor-scene statistics block measures the host scene at the exposure read at each
    /// completion; a run-definition scene replaces it.
    #[test]
    fn completions_read_the_exposure_each_time() {
        use fujimod_emulator_devices::test_host::recording::RecordingHost;
        use fujimod_emulator_imaging::exposure::Exposure;
        let exposure = ExposureHandle::default();
        let statistics = Statistics::in_memory(0x1000, 0x2000)
            .unwrap()
            .with_sensor_scene(exposure.clone());
        let mut host = RecordingHost {
            ram: vec![0; 0x1000],
            ram_base: 0x1000,
            ..Default::default()
        };
        let mut green = || {
            statistics
                .complete(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    0x1000,
                    16,
                    16,
                    Planes::Ae,
                    None,
                )
                .unwrap();
            word(&host.ram, 1, 5, 5)
        };
        let one = green();
        *exposure.lock().unwrap() = Exposure {
            seconds: 1. / 125.,
            analog_gain: 2.,
        };
        let two = green();
        let pedestal = 1024 * (120 * 78 * 5 / 9);
        assert!(((two - pedestal) as f64 / (one - pedestal) as f64 - 2.).abs() < 1e-3);
        let mut device = statistics.clone();
        device
            .set_scene(&serde_json::json!({"luma": 2048}))
            .unwrap();
        assert_eq!(green(), 9216 * 5200);
    }
    #[test]
    fn clipping_precedes_area_integration() {
        let scene = Scene {
            width: 2,
            rgb: vec![[0; 3], [65535; 3]],
            samples_per_cell: 2,
            black_level: 0,
            ..Scene::default()
        };
        assert_eq!(word(&scene.planes(1, 1, false), 0, 0, 0), 16383);
    }

    /// Focus frame: vertical bars give contrast in every band and every cell, a larger blur
    /// circle gives less (the fine band falls first), exposure scales the sums, a flat picture
    /// gives none, and a declared statistics scene writes zero planes of the right sizes.
    /// The X-T5 window words of the centre AF point and of the point 3 left and 2 up decode to
    /// 3 x 3 cells around those points, and the cells measure only the picture inside them.
    #[test]
    fn focus_window_measures_the_programmed_cells() {
        let centre = FocusWindow::from_words(0x06d8_207a, 0x009c_200b).unwrap();
        assert_eq!((centre.columns, centre.rows), (3, 3));
        let middle = |w: FocusWindow| (w.x + 1.5 * w.width, w.y + 1.5 * w.height);
        let (x, y) = middle(centre);
        assert!((x - 0.5).abs() < 0.01 && (y - 0.5).abs() < 0.01, "{x} {y}");
        let moved = FocusWindow::from_words(0x03c0_207a, 0x005c_200b).unwrap();
        let (x, y) = middle(moved);
        assert!(
            (x - 0.290).abs() < 0.01 && (y - 0.291).abs() < 0.01,
            "{x} {y}"
        );
        assert_eq!(FocusWindow::from_words(0, 0x009c_200b), None);
        // Stripes only in the right half: the centre window (which spans the middle) sees them
        // in its right column, the moved window (left of the middle) sees nothing.
        let raster: Vec<u8> = (0..FOCUS_WIDTH * FOCUS_LINES)
            .flat_map(|i| {
                let x = i % FOCUS_WIDTH;
                if x > FOCUS_WIDTH / 2 + 8 && (x / 16).is_multiple_of(2) {
                    [220u8; 3]
                } else {
                    [30u8; 3]
                }
            })
            .collect();
        let word = |frame: &FocusFrame, row: usize, column: usize| {
            let at = row * 0x200 + column * 0x20;
            u32::from_le_bytes(frame.cells[at..at + 4].try_into().unwrap())
        };
        let frame = FocusFrame::measure(&raster, 1., 0., Some(centre));
        for row in 0..3 {
            assert_eq!(word(&frame, row, 0), 0, "row {row}");
            assert!(word(&frame, row, 2) > 0, "row {row}");
        }
        assert_eq!(
            word(&frame, 0, 3),
            0,
            "only the window's columns are written"
        );
        let frame = FocusFrame::measure(&raster, 1., 0., Some(moved));
        assert!(frame.cells.iter().all(|v| *v == 0) && frame.filters.iter().all(|v| *v == 0));
    }

    /// A declared statistics scene keeps the colour planes uniform; `with_focus_scene` lets the
    /// focus planes measure the board's picture all the same (XP4 live view), and without a
    /// picture they stay zero.
    #[test]
    fn the_focus_scene_measures_the_picture_under_a_declared_scene() {
        use fujimod_emulator_devices::test_host::TestHost;
        use fujimod_emulator_imaging::frame::{HostScene, Scene};
        let cells = |focus_scene: bool, picture: Option<Scene>| {
            let mut statistics = Statistics::in_memory(0x1000, 0x2000).unwrap();
            statistics
                .set_scene(&serde_json::json!({"luma": 2048}))
                .unwrap();
            if focus_scene {
                statistics = statistics.with_focus_scene(ExposureHandle::default());
            }
            let shown = HostScene::new(picture);
            let mut host = TestHost {
                ram: vec![0; 0x5000],
                scene: Some(shown.slot()),
                ..TestHost::default()
            };
            statistics
                .complete(&mut host.cx(), 0x1000, 13, 9, Planes::FocusCells, None)
                .unwrap();
            host.ram[0x1000..0x3000].to_vec()
        };
        assert!(cells(false, Some(Scene::Bars)).iter().all(|v| *v == 0));
        assert!(cells(true, None).iter().all(|v| *v == 0));
        assert!(cells(true, Some(Scene::Bars)).iter().any(|v| *v != 0));
    }

    /// Boards of one process can show different pictures at the same tick: the kept focus
    /// frame of one board's picture is never another's.
    #[test]
    fn a_focus_frame_is_kept_for_its_own_picture() {
        use fujimod_emulator_imaging::frame::Scene;
        use std::sync::Arc;
        let bars = Arc::new(Scene::Bars);
        let grey = Arc::new(Scene::Picture {
            width: 4,
            height: 4,
            rgb: vec![118; 4 * 4 * 3],
        });
        let at = |scene: Option<&Arc<Scene>>| {
            let frame = FocusFrame::at(7, 1., None, scene, None).unwrap();
            (frame.cells, frame.levels)
        };
        let shown = at(Some(&bars));
        assert_ne!(at(Some(&grey)), shown);
        assert_eq!(at(Some(&bars)), shown);
        assert_ne!(at(None), shown);
    }

    #[test]
    fn focus_frame_falls_with_the_blur_circle() {
        let bars: Vec<u8> = (0..FOCUS_WIDTH * FOCUS_LINES)
            .flat_map(|i| {
                if ((i % FOCUS_WIDTH) / 64).is_multiple_of(2) {
                    [30u8; 3]
                } else {
                    [220u8; 3]
                }
            })
            .collect();
        let cell = |frame: &FocusFrame, row: usize, column: usize, word: usize| {
            let at = row * 0x200 + column * 0x20 + word * 4;
            u64::from(u32::from_le_bytes(
                frame.cells[at..at + 4].try_into().unwrap(),
            ))
        };
        let total = |diameter: f64| -> Vec<u64> {
            let frame = FocusFrame::measure(&bars, 1., diameter, None);
            (0..4)
                .map(|word| {
                    (0..FOCUS_ROWS)
                        .map(|r| {
                            (0..FOCUS_COLUMNS)
                                .map(|c| cell(&frame, r, c, word))
                                .sum::<u64>()
                        })
                        .sum()
                })
                .collect()
        };
        let sharp = total(0.);
        assert!(
            sharp[0] > 100_000 && sharp.windows(2).all(|p| p[0] < p[1]),
            "{sharp:?}"
        );
        let (soft, softer) = (total(6.), total(40.));
        for band in 0..4 {
            assert!(
                soft[band] < sharp[band] && softer[band] < soft[band],
                "band {band}"
            );
        }
        assert!(
            soft[0] * sharp[3] < soft[3] * sharp[0],
            "the fine band falls first"
        );
        let frame = FocusFrame::measure(&bars, 1., 0., None);
        assert_eq!(
            (frame.cells.len(), frame.levels.len(), frame.sums.len()),
            (0x2000, 0x400, 0x400)
        );
        assert_eq!(frame.filters.len(), 0x1000);
        for (row, column) in [(0, 0), (4, 6), (8, 12)] {
            assert!(cell(&frame, row, column, 0) > 0, "cell {row},{column}");
            assert_eq!(cell(&frame, row, column, 1), cell(&frame, row, column, 5));
            // Plane k of the filters holds cell word k (rows of 0x40 bytes, one u32 a cell).
            for band in 0..4 {
                let at = band * 0x400 + row * 0x40 + column * 4;
                let filter = u32::from_le_bytes(frame.filters[at..at + 4].try_into().unwrap());
                assert_eq!(u64::from(filter), cell(&frame, row, column, band));
            }
            // Maximum over minimum in plane 0xe; nothing clips, so plane 0xf is zero.
            let at = row * 0x40 + column * 4;
            let levels = u32::from_le_bytes(frame.levels[at..at + 4].try_into().unwrap());
            assert!(levels >> 16 > levels & 0xffff && levels & 0xffff > 0);
            assert_eq!(
                u32::from_le_bytes(frame.sums[at..at + 4].try_into().unwrap()),
                0
            );
        }
        // Columns 13..15 and rows 9..15 of the hardware grid stay empty.
        assert_eq!(cell(&frame, 0, 13, 0), 0);
        assert!(frame.cells[9 * 0x200..].iter().all(|v| *v == 0));
        // Twice the exposure doubles the sums (no clipping at these levels).
        let bright = FocusFrame::measure(&bars, 2., 0., None);
        assert!((cell(&bright, 4, 6, 0) as f64 / cell(&frame, 4, 6, 0) as f64 - 2.).abs() < 0.01);
        // Sixteen times the exposure clips the bright bars: half of each cell's pixels.
        let clipped = FocusFrame::measure(&bars, 16., 0., None);
        let count = u32::from_le_bytes(clipped.sums[4 * 0x40 + 6 * 4..][..4].try_into().unwrap());
        assert!(
            (f64::from(count) / FOCUS_CELL_PIXELS - 0.5).abs() < 0.15,
            "{count}"
        );
        let flat = vec![118u8; FOCUS_WIDTH * FOCUS_LINES * 3];
        assert!(
            FocusFrame::measure(&flat, 1., 0., None)
                .cells
                .iter()
                .all(|v| *v == 0)
        );

        use fujimod_emulator_devices::test_host::recording::RecordingHost;
        let statistics = Statistics::in_memory(0x1000, 0x2000).unwrap();
        for (planes, size) in [
            (Planes::FocusCells, 0x2000),
            (Planes::FocusLevels, 0x400),
            (Planes::FocusSums, 0x400),
            (Planes::FocusFilters, 0x1000),
        ] {
            let mut host = RecordingHost {
                ram: vec![0x55; 0x2100],
                ram_base: 0x1000,
                ..Default::default()
            };
            statistics
                .complete(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    0x1000,
                    13,
                    9,
                    planes,
                    None,
                )
                .unwrap();
            assert!(host.ram[..size].iter().all(|v| *v == 0));
            assert!(host.ram[size..].iter().all(|v| *v == 0x55));
        }
    }
}
