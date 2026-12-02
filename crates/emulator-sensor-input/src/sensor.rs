//! Eight-byte sensor command packets fetched by programmed DMA.
//! Completion is scheduled; stock code owns its busy polls, cleanup and retries.
use fujimod_emulator_devices::bus::ReadValidity;
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_imaging::exposure::{Exposure, ExposureHandle};
use fujimod_emulator_imaging::{frame::Scene, xtrans};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Serialize, Deserialize)]
pub struct SensorState {
    pub registers: BTreeMap<u16, u8>,
    pub commands: u64,
    pub writes: u64,
    pub reads: u64,
    #[serde(default)]
    pub image: BTreeMap<u64, u32>,
    #[serde(default)]
    pub frames: [u64; 2],
    #[serde(default)]
    pub last_dma: [(u64, u32, u32); 2],
    /// RAW DMA channels that were enabled at the start of the current frame.
    #[serde(default)]
    pub armed: [bool; 2],
    /// The last picture the still channel ([`StillChannel`]) wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still_raw: Option<StillRaw>,
    /// Completed packed movie DMA buffers, most recent last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub movie_raws: Vec<StillRaw>,
    /// First DMA lane to finish an interleaved movie frame, with its completion tick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    movie_field: Option<(usize, u64, StillRaw)>,
    /// Pictures the still channel wrote before [`SensorState::still_raw`], oldest first, at
    /// most [`EARLIER_STILL_RAWS`], none overlapping a later one. A multi-frame drive mode (the
    /// X-T5 4.31 HDR writes three exposures to three buffers) develops each of them after the
    /// last one was written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_still_raws: Vec<StillRaw>,
    /// The still channel's destination was programmed and no frame has used it yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub still_programmed: bool,
    /// The still channel's second destination ([`SECOND_LANE`]) was programmed and no frame has
    /// used it yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub second_programmed: bool,
    /// The unit's run word (+0x404 bit 0) was set and no frame has started since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unit_running: bool,
    /// With an [`ExposureLaw`]: the sensor reads out a still picture (see
    /// [`ExposureLaw::still`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub still_readout: bool,
    /// With an [`ExposureLaw`]: the relative exposure ([`Exposure::relative`]) of the last live
    /// frame, which a still read-out's exposure follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_exposure: Option<f64>,
    /// With a [`FrameTiming`] or a [`GeneratorTiming`]: the tick the last frame of the timed
    /// readout ended (see [`Sensor::next_frame_end`]); none outside that readout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_frame_end: Option<u64>,
    /// With a [`GeneratorTiming`]: the timing generator's frame length and line length words
    /// (sensor command block +0x194 and +0x198), as the firmware last wrote them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<[u32; 2]>,
}
impl Default for SensorState {
    /// A sensor with no register written; [`Sensor::new`] sets its standby bits.
    fn default() -> Self {
        Self {
            registers: BTreeMap::new(),
            commands: 0,
            writes: 0,
            reads: 0,
            image: BTreeMap::new(),
            frames: [0; 2],
            last_dma: [(0, 0, 0); 2],
            armed: [false; 2],
            still_raw: None,
            movie_raws: Vec::new(),
            movie_field: None,
            earlier_still_raws: Vec::new(),
            still_programmed: false,
            second_programmed: false,
            unit_running: false,
            still_readout: false,
            live_exposure: None,
            timed_frame_end: None,
            generator: None,
        }
    }
}
impl SensorState {
    /// Make `picture` the last still channel picture; the previous one joins the earlier ones,
    /// which drop any picture it overlaps and keep the newest [`EARLIER_STILL_RAWS`].
    pub fn record_still_raw(&mut self, picture: StillRaw) {
        if let Some(previous) = self.still_raw.take() {
            self.earlier_still_raws.push(previous);
        }
        self.earlier_still_raws.retain(|r| !r.overlaps(&picture));
        let excess = self
            .earlier_still_raws
            .len()
            .saturating_sub(EARLIER_STILL_RAWS);
        self.earlier_still_raws.drain(..excess);
        self.still_raw = Some(picture);
    }
}
#[derive(Clone, Copy)]
pub struct ImageRoutes {
    pub dma: Option<[u32; 2]>,
    pub timing: [u32; 2],
    /// Each DMA channel's +0x18 word is its line stride in bytes; otherwise
    /// lines are packed (width x 2 bytes).
    pub line_stride: bool,
    /// An interrupt line pulsed at every frame start, with no enable or status
    /// word in the window (see [`Sensor::timing`]).
    pub frame_start_pulse: Option<u32>,
}
/// A RAW DMA channel that writes the still scene (opt-in, [`Sensor::with_still_channel`]).
///
/// X-T5 4.31 RAW DMA unit 3 is channel 1 of the 0xff948000 block (setters 0x1351560,
/// 0x1352834; unit 2 is channel 0). Its words, relative to the window:
///
/// * +0xc0 bit 0 enable, sampled at each frame start as for every channel.
/// * +0xc4 = start << 16 | samples a line, +0xc8 = start << 16 | lines (0x1351560 writes
///   u16 [+2] / [+6] in bits 15..0 and [+0] / [+4] in bits 30..16, counts at most 0x4000). The
///   horizontal/vertical roles follow the X-T3 channel (+0x44 samples, +0x48 lines); the start
///   fields select the crop of the sensor frame, which a scene does not have, so they are kept
///   but not applied.
/// * +0xcc bits 2..0 / +0xd0: destination address bits 34..32 / 31..0.
/// * +0xd4 bits 2..0 / +0xd8: line pitch in bytes (high / low; the high word must be 0).
/// * +0xdc bits 18..16: format code 0..5 (from the job config, 0x1352834); bits 15..0 a byte of
///   the config, not decoded. The pitch selects the sample layout: from 1.5 up to (not
///   including) 2 bytes a sample it is packed 12-bit lines, as on the live-view channels (two
///   samples in three bytes, [`fujimod_emulator_imaging::xtrans::pack12_line`]), whatever the
///   code; the log line names the code. Otherwise only the codes in `sixteen_bit_codes` are
///   modelled, as 14-bit samples in 16-bit little-endian containers; the others refuse.
///   X-T5 4.31 still capture programs code 5 with pitch 0x3d80 for 7776 samples (7872 x 2
///   bytes, an aligned 16-bit stride); after a MOVIE -> STILL mode switch it programs pitch
///   0x2d90 (11664 = 7776 x 1.5 bytes) for the same 7776 samples: packed 12-bit.
/// * +0xe0 interrupt enable, +0xe4 status (write one to clear), INTID 163. The ISR 0x1350d94
///   handles bit 1 and bit 0 alike (both run the unit's frame callback).
///
/// Arming. The channel stays enabled through live view (+0xc0 bit 0, 0x13514dc), so the
/// enable alone does not mark the still frame. A capture programs the unit through
/// 0x2c69fa4: 0x1352834 (call 0x2c6a068) writes +0xdc, +0xcc/+0xd0 and +0xd4/+0xd8, then
/// 0x13522dc (call 0x2c6a094) claims the unit, clears +0xe4 (0x1350c6c, 0xf) and, with a
/// frame callback, enables the frame interrupts in +0xe0 (0x1350f6c at 0x1352420: bits 0, 2,
/// 3, and bit 1 when +0xf4 bit 0 is set); without one it clears them (0x135238c); 0x13514dc
/// then sets the enable (0x2c6b1a8). The model therefore writes a frame only when all hold at
/// its end: the frame began enabled, +0xd0 was written since the last written frame, and
/// +0xe0 enables bit 0 or bit 1. It then writes the [`StillChannel::scene`] once, line by
/// line as X-Trans samples, site (0, 0) at the destination
/// ([`fujimod_emulator_imaging::xtrans::mosaic_line`]), sets +0xe4 bit 1 (bit 0 when +0xe0
/// enables only bit 0) and raises the line while +0xe0 enables it. Other frames write
/// nothing and set no status; the next +0xd0 write arms the channel again.
/// +0xf0 (line-count interrupt) is not modelled.
///
/// Levels. The samples follow the X-T5 sensor response
/// ([`fujimod_emulator_imaging::xtrans::Response::xt5`]): black 1024, the colour gains of the
/// X-T5 daylight white balance, and the exposure of the sensor's [`ExposureHandle`]
/// ([`Sensor::exposure`]) at the end of the frame, which the picture keeps
/// ([`StillRaw::exposure`]) so each frame of a multi-frame capture develops with its own.
/// With `optical_black`, a 16-bit frame larger than twice the margins holds the scene only
/// in its active area: the first `optical_black.0` samples of every line and the first
/// `optical_black.1` lines are optical black (1024), and the scene is rendered at the size of
/// the rest, site (0, 0) still at the destination.
/// The picture a sensor sees on its board, given a device context: normally
/// [`fujimod_emulator_imaging::frame::still_scene`], the board's picture or colour bars.
pub type ScenePicker = fn(&Cx<'_>) -> Arc<Scene>;

#[derive(Clone, Copy)]
pub struct StillChannel {
    pub channel: usize,
    /// Bit n set: format code n is 16-bit containers.
    pub sixteen_bit_codes: u8,
    /// The picture the sensor sees.
    pub scene: ScenePicker,
    /// Optical black margins (samples on the left, lines on top) of a 16-bit frame. X-T5
    /// 4.31: still capture writes 7776x5250 and RIFP develops 7752x5184 from sample 24 of line
    /// 66 (input 0xbb10d1e0 in the RAW at 0xbb00f6b0, pitch 0x3d80), so (24, 66).
    pub optical_black: (u32, u32),
}
/// Full read-outs that carry the host scene (opt-in, [`Sensor::with_scene_readout`]).
///
/// The XP4 sensor writes its still read-out through an ordinary RAW DMA channel: X-T4 2.12
/// writes 6276x4212 16-bit samples (format code 4) through channel 0 at 0x47497fd0, pitch
/// 0x31e0, while live view writes 6240x86 strips through the same channel. Without this
/// option every frame is the synthetic ramp. With it, a 16-bit frame of at least
/// `min_lines` lines holds the scene instead, as X-Trans samples with site (0, 0) at the
/// destination and `optical_black` margins (samples on the left, lines on top) at black
/// level, at the levels of the still channel ([`StillChannel`]); the frame is recorded as
/// the last still picture ([`Sensor::still_raw_at`]), so a develop engine can find it.
/// Shorter and packed 12-bit frames keep the ramp.
#[derive(Clone, Copy)]
pub struct SceneReadout {
    /// The picture the sensor sees.
    pub scene: ScenePicker,
    /// Optical black margins (samples on the left, lines on top). X-T4 2.12 develops
    /// 6256 samples a line from sample 24 of line 36 of its read-out, so (24, 36).
    pub optical_black: (u32, u32),
    /// The shortest frame (in lines) that is a still read-out.
    pub min_lines: u32,
    /// The sensor's daylight white balance (green, red, blue levels) when it isn't the X-T5
    /// model's: the colour response of [`xtrans::Response::daylight`].
    pub daylight: Option<[u16; 3]>,
}
/// Where the still channel wrote its last picture.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StillRaw {
    pub address: u64,
    pub pitch: u64,
    pub width: u32,
    pub lines: u32,
    /// Packed 12-bit lines (two samples in three bytes) instead of 16-bit containers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub packed12: bool,
    /// X-Trans tile site (line, sample) of the first sample: (0, 0) for a still channel
    /// picture; a RIFP RAW-to-RAW copy of a crop keeps the crop's site.
    #[serde(default, skip_serializing_if = "is_origin")]
    pub phase: (u8, u8),
    /// Exposure relative to the reference ([`Exposure::relative`]) the samples were taken at.
    #[serde(default = "unit_exposure")]
    pub exposure: f64,
}
fn is_origin(phase: &(u8, u8)) -> bool {
    *phase == (0, 0)
}
fn unit_exposure() -> f64 {
    1.
}
impl Default for StillRaw {
    fn default() -> Self {
        Self {
            address: 0,
            pitch: 0,
            width: 0,
            lines: 0,
            packed12: false,
            phase: (0, 0),
            exposure: 1.,
        }
    }
}
/// Still channel pictures kept besides the last one ([`SensorState::earlier_still_raws`]).
pub const EARLIER_STILL_RAWS: usize = 7;
/// The word offsets, from the channel base, of a RAW DMA channel's second destination. Its
/// words repeat the first destination's (+0x0c, +0x10, +0x14, +0x18 and the size at +0x04 /
/// +0x08) at +0x34 higher: size +0x38 / +0x3c, address +0x40 (bits 34..32) / +0x44, pitch
/// +0x48 (high, zero) / +0x4c, and its enable is bit 0 of +0x50. X-S20 3.30 burst programming
/// writes them with the first destination, then walks the first destination through the other
/// lines of an interleaved picture (four pitch-wide fields at line pitch four times the
/// packed line); roles decoded from its accessor functions and the observed writes.
struct SecondLane {
    width: u64,
    lines: u64,
    address_high: u64,
    address: u64,
    pitch: u64,
    enable: u64,
}
const SECOND_LANE: SecondLane = SecondLane {
    width: 0x38,
    lines: 0x3c,
    address_high: 0x40,
    address: 0x44,
    pitch: 0x4c,
    enable: 0x50,
};
impl StillRaw {
    /// The bytes from the first line's start to the last line's start plus one pitch.
    fn end(&self) -> u64 {
        self.address + self.pitch * u64::from(self.lines)
    }
    /// Whether a reader with line pitch `pitch` starting at `address` is inside this picture.
    pub fn contains(&self, address: u64, pitch: u64) -> bool {
        self.pitch == pitch && address >= self.address && address < self.end()
    }
    fn overlaps(&self, other: &StillRaw) -> bool {
        self.address < other.end() && other.address < self.end()
    }
}
/// The frame length of one decoded sensor readout (opt-in, [`Sensor::with_frame_timing`]).
///
/// X-T5 4.31: the S1 contrast AF switches the sensor to a fast readout (firmware readout mode
/// 0x113, sensor register 0x01 = 0x07) and plans its scan in frames of that readout: the AF
/// frame period [0x44a37d8] comes from 0x3032cfc, which takes the mode's row of the table at
/// 0x36d9fb8 (row 96: 386 lines of 432 clocks at 72 MHz = 6 us a line, 2316 us) and lengthens
/// it for the exposure (2593 us = 432 lines). The sensor's frame-length register (0x18 low,
/// 0x19 high) counts line pairs less two: 191 for the 386-line base frame, then 214 for the
/// 432-line frame. Frames of that readout therefore last (value + 2) x 2 lines of 6 us. The
/// other readouts' line lengths are not decoded; their frames keep the device's stand-in
/// period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTiming {
    /// The value of sensor register 0x01 that selects the decoded readout.
    pub readout: u8,
    /// The length of one line of that readout in ticks (nanoseconds).
    pub line_ticks: u64,
}
/// The frame length the sensor command block's timing generator programs, followed in one
/// sensor readout (opt-in, [`Sensor::with_generator_timing`]).
///
/// X-T4 2.12: each time the firmware sets a sensor mode it writes the generator's frame
/// length in lines (+0x194, bits 15..0) and its line length in sensor clocks (+0x198, bits
/// 15..0), then repeats them in a second bank at +0x1a0. The 4K 23.98P record writes 7176
/// lines of 418 clocks, movie live view 5744 lines of 418 clocks (the 29.988 frames a second
/// of the firmware's mode table at 72 MHz). Only frames of the declared readout (sensor
/// register 0x01) follow the generator, and not the still read-out, whose shutter line
/// (the 16-bit word at `shutter`) is 0 or 1: the mechanical shutter times that one. Other
/// frames keep the device's stand-in period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GeneratorTiming {
    /// The value of sensor register 0x01 that selects the timed readout.
    pub readout: u8,
    /// Sensor register of the shutter line's low byte; the next register holds the high byte.
    pub shutter: u16,
    /// Sensor clock frequency.
    pub clock_hz: u64,
    /// The device tick rate.
    pub ticks_per_second: u64,
}
/// The sensor chip's register gates, facts of the chip (the catalog's image-sensor part).
/// Each is `(register, mask)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gates {
    /// A register read packet needs these bits set; otherwise the read fails. Absent, reads
    /// are not gated.
    pub read: Option<(u16, u8)>,
    /// These bits are set at reset and hold the sensor in standby: it streams once it has been
    /// programmed and they are clear. Absent, it streams once programmed.
    pub standby: Option<(u16, u8)>,
}
#[derive(Clone)]
pub struct Sensor(
    pub Arc<Mutex<SensorState>>,
    Option<ImageRoutes>,
    Gates,
    Option<StillChannel>,
    ExposureHandle,
    Option<FrameTiming>,
    Option<ScenePicker>,
    Option<SceneReadout>,
    Option<Arc<ExposureLaw>>,
    Option<GeneratorTiming>,
    Option<u32>,
);
impl Sensor {
    pub fn new(routes: Option<ImageRoutes>, gates: Gates) -> Self {
        let mut state = SensorState::default();
        if let Some((register, mask)) = gates.standby {
            state.registers.insert(register, mask);
        }
        Self(
            Arc::new(Mutex::new(state)),
            routes,
            gates,
            None,
            ExposureHandle::default(),
            None,
            None,
            None,
            None,
            None,
            None,
        )
    }
    /// Raise `irq` as an edge at the first frame start after the unit's run word (+0x404 bit 0,
    /// [`UNIT_RUN`]) is set. Set it before the sensor is cloned into its devices.
    ///
    /// INFERRED, not read from a register: the firmware registers a callback on this line before
    /// it sets the word (X-S20 3.30 0x303f778: timer unit 0x27, logical interrupt 0x81 = INTID
    /// 168, callback 0x303f758 posts imaging event 0x159e) and a 20 s software timer that posts
    /// event 0x159f instead. Which event ends the wait, and what raises the line, was not read.
    pub fn with_unit_done_interrupt(mut self, irq: u32) -> Self {
        self.10 = Some(irq);
        self
    }
    /// The unit's run word was written.
    pub fn unit_run(&self, run: bool) {
        if self.10.is_some() {
            self.0.lock().unwrap().unit_running = run;
        }
    }
    /// Let the frame length follow the sensor command block's timing generator in one readout
    /// (see [`GeneratorTiming`]). Set it before the sensor is cloned into its devices.
    pub fn with_generator_timing(mut self, timing: GeneratorTiming) -> Self {
        self.9 = Some(timing);
        self
    }
    /// The sensor command block's timing generator words +0x180..+0x1b0 were written: with a
    /// [`GeneratorTiming`] the sensor keeps the frame length (+0x194) and line length (+0x198).
    pub fn generator_write(&self, offset: u64, value: u32) {
        if self.9.is_none() || !matches!(offset, 0x194 | 0x198) {
            return;
        }
        let mut s = self.0.lock().unwrap();
        let words = s.generator.get_or_insert([0; 2]);
        words[usize::from(offset == 0x198)] = value;
    }
    /// Let the frame length follow the sensor's registers in one decoded readout (see
    /// [`FrameTiming`]). Set it before the sensor is cloned into its devices.
    pub fn with_frame_timing(mut self, timing: FrameTiming) -> Self {
        self.5 = Some(timing);
        self
    }
    /// The length of the current frame in ticks: in the decoded readout ([`FrameTiming`]) the
    /// programmed frame length, otherwise `stand_in` (the device's configured period).
    pub fn frame_ticks(&self, stand_in: u64) -> u64 {
        let s = self.0.lock().unwrap();
        self.timed_frame_ticks(&s).unwrap_or(stand_in)
    }
    /// The programmed frame length while the decoded readout ([`FrameTiming`]) or the readout
    /// timed by the generator ([`GeneratorTiming`]) is selected.
    fn timed_frame_ticks(&self, s: &SensorState) -> Option<u64> {
        if let Some(timing) = self.9 {
            return Self::generator_frame_ticks(timing, s);
        }
        let timing = self.5?;
        // Only a readout the firmware selected: an unwritten register 0x01 selects none.
        if s.registers.get(&0x01) != Some(&timing.readout) {
            return None;
        }
        let r = |a: u16| u64::from(s.registers.get(&a).copied().unwrap_or(0));
        let pairs = r(0x18) | r(0x19) << 8;
        Some((pairs + 2) * 2 * timing.line_ticks)
    }
    fn generator_frame_ticks(timing: GeneratorTiming, s: &SensorState) -> Option<u64> {
        if s.registers.get(&0x01) != Some(&timing.readout) {
            return None;
        }
        let r = |a: u16| u16::from(s.registers.get(&a).copied().unwrap_or(0));
        if r(timing.shutter) | r(timing.shutter.wrapping_add(1)) << 8 <= 1 {
            return None;
        }
        let [lines, clocks] = s.generator?.map(|w| u128::from(w & 0xffff));
        let ticks = lines * clocks * u128::from(timing.ticks_per_second)
            / u128::from(timing.clock_hz.max(1));
        u64::try_from(ticks).ok().filter(|t| *t > 0)
    }
    /// A frame of the sensor ended at `at` (its receiver's end of frame). In a timed readout
    /// ([`FrameTiming`], [`GeneratorTiming`]) the sensor keeps the tick, so that models which process its
    /// frames can follow them ([`Sensor::next_frame_end`]); in any other readout it forgets it.
    pub fn note_frame_end(&self, at: u64) {
        let mut s = self.0.lock().unwrap();
        s.timed_frame_end = self.timed_frame_ticks(&s).map(|_| at);
    }
    /// In a timed readout ([`FrameTiming`], [`GeneratorTiming`]), after a frame of it has ended: the end of the
    /// first of its frames that ends after `after`, at the programmed frame length from the
    /// last one. `None` otherwise: the caller keeps its own stand-in clock.
    pub fn next_frame_end(&self, after: u64) -> Option<u64> {
        let s = self.0.lock().unwrap();
        let frame = self.timed_frame_ticks(&s)?;
        let last = s.timed_frame_end?;
        if after < last {
            return Some(last);
        }
        let frames = (after - last) / frame + 1;
        last.checked_add(frames.checked_mul(frame)?)
    }
    /// The exposure the sensor's programming selects ([`Command`] updates it from the gain
    /// registers, see [`exposure_of`]); shared with every clone, so other models (statistics,
    /// live view) can read it.
    pub fn exposure(&self) -> ExposureHandle {
        self.4.clone()
    }
    /// Let the exposure follow the sensor's shutter and gain registers as `law` decodes them
    /// instead of [`exposure_of`]. Set it before the sensor is cloned into its devices.
    pub fn with_exposure_law(mut self, law: ExposureLaw) -> Self {
        self.8 = Some(Arc::new(law));
        self
    }
    /// Whether the sensor reads out a still picture ([`ExposureLaw::still`]); always false
    /// without an exposure law.
    pub fn still_readout(&self) -> bool {
        self.0.lock().unwrap().still_readout
    }
    /// Set the shared exposure ([`Sensor::exposure`]) from `state`'s registers: through the
    /// exposure law when there is one (a live frame's exposure is remembered for the next
    /// still read-out, when `remember` is set), otherwise [`exposure_of`].
    fn program_exposure(&self, state: &mut SensorState, remember: bool) -> Exposure {
        let exposure = match self.8.as_deref() {
            None => exposure_of(&state.registers),
            Some(law) => {
                state.still_readout = law.still(&state.registers);
                if state.still_readout {
                    let live = state.live_exposure.unwrap_or(1.);
                    Exposure {
                        seconds: Exposure::REFERENCE.seconds * live * law.still_relative,
                        analog_gain: 1.,
                    }
                } else {
                    let exposure = law.live(&state.registers);
                    if remember {
                        state.live_exposure = Some(exposure.relative());
                    }
                    exposure
                }
            }
        };
        if let Ok(mut handle) = self.4.lock() {
            *handle = exposure;
        }
        exposure
    }
    /// The exposure relative to the reference ([`Exposure::relative`]).
    pub fn relative_exposure(&self) -> f64 {
        self.4.lock().map_or(1., |e| e.relative())
    }
    /// Record a picture another block derived from a still channel picture (a RIFP RAW-to-RAW
    /// copy), so later readers of its address develop it like a still channel picture.
    pub fn record_derived_raw(&self, picture: StillRaw) {
        self.0.lock().unwrap().record_still_raw(picture);
    }
    /// Make one RAW DMA channel the still channel (see [`StillChannel`]). Set it before the
    /// sensor is cloned into its devices.
    pub fn with_still_channel(mut self, still: StillChannel) -> Self {
        self.3 = Some(still);
        self
    }
    /// Let full 16-bit read-outs carry the host scene (see [`SceneReadout`]). Set it before
    /// the sensor is cloned into its devices.
    pub fn with_scene_readout(mut self, readout: SceneReadout) -> Self {
        self.7 = Some(readout);
        self
    }
    /// Feed the packed movie RAW DMA channels from the host scene.
    pub fn with_interleaved_raw12(mut self, scene: ScenePicker) -> Self {
        self.6 = Some(scene);
        self
    }
    /// Find the completed sensor DMA buffer that a movie develop descriptor refers to.
    pub fn movie_raw_at(&self, address: u64, pitch: u64) -> Option<StillRaw> {
        self.0
            .lock()
            .unwrap()
            .movie_raws
            .iter()
            .rev()
            .find(|r| r.contains(address, pitch))
            .copied()
    }
    /// The last picture the still channel wrote, if any.
    pub fn still_raw(&self) -> Option<StillRaw> {
        self.0.lock().unwrap().still_raw
    }
    /// The latest still channel picture (the last one, then the earlier ones) whose pitch is
    /// `pitch` and whose lines hold `address`; otherwise the last picture, as
    /// [`Sensor::still_raw`].
    pub fn still_raw_at(&self, address: u64, pitch: u64) -> Option<StillRaw> {
        let s = self.0.lock().unwrap();
        s.still_raw
            .iter()
            .chain(s.earlier_still_raws.iter().rev())
            .find(|r| r.contains(address, pitch))
            .copied()
            .or(s.still_raw)
    }
    pub fn image_reg(&self, offset: u64) -> u32 {
        self.0
            .lock()
            .unwrap()
            .image
            .get(&offset)
            .copied()
            .unwrap_or(0)
    }
    pub fn image_write(&self, cx: &mut Cx<'_>, offset: u64, value: u32) {
        let mut s = self.0.lock().unwrap();
        if matches!(offset, 0x64 | 0xe4 | 0x144) {
            let old = s.image.get(&offset).copied().unwrap_or(0);
            s.image.insert(offset, old & !(value & 15));
        } else {
            s.image.insert(offset, value);
        }
        if self
            .3
            .is_some_and(|still| offset == [0x40, 0xc0][still.channel] + 0x10)
        {
            s.still_programmed = true;
        }
        if self
            .3
            .is_some_and(|still| offset == [0x40, 0xc0][still.channel] + SECOND_LANE.address)
        {
            s.second_programmed = true;
        }
        let Some(routes) = self.1 else { return };
        if let Some(dma) = routes.dma {
            for (enable, pending, irq) in [(0x60, 0x64, dma[0]), (0xe0, 0xe4, dma[1])] {
                cx.set_irq(
                    irq,
                    s.image.get(&enable).copied().unwrap_or(0)
                        & s.image.get(&pending).copied().unwrap_or(0)
                        & 15
                        != 0,
                );
            }
        }
        let flags =
            s.image.get(&0x140).copied().unwrap_or(0) & s.image.get(&0x144).copied().unwrap_or(0);
        cx.set_irq(routes.timing[0], flags & 3 != 0);
        cx.set_irq(routes.timing[1], flags & 12 != 0);
    }
    pub fn timing(&self, cx: &mut Cx<'_>, start: bool) {
        let Some(routes) = self.1 else { return };
        let mut s = self.0.lock().unwrap();
        // Global sensor timing remains active even without a RAW DMA buffer.
        // 1604184(event1) ->IRQ166 ->1603d98 ->imgdc32c6bd8/15ae.
        let pending = s.image.get(&0x144).copied().unwrap_or(0) | if start { 3 } else { 12 };
        s.image.insert(0x144, pending);
        let enabled = s.image.get(&0x140).copied().unwrap_or(0);
        cx.set_irq(routes.timing[0], pending & enabled & 3 != 0);
        cx.set_irq(routes.timing[1], pending & enabled & 12 != 0);
        // X-T5 4.31: the third vertical-timing line (INTID 165, logical 0x77, VD
        // callback service id 2 of 0x1530748) has no bit in +0x140/+0x144 (the
        // service ISRs 0x15304a0/0x153050c ack only bits 0..2) and its callbacks
        // (0x2ffafa8, 0x3007764, 0x303c9f0) ack nothing, so it is modelled as an
        // edge at every frame start. Its source is INFERRED from the neighbouring
        // CCDTG lines 164/166, not decoded from a register.
        if start && let Some(irq) = routes.frame_start_pulse {
            cx.set_irq(irq, true);
            cx.set_irq(irq, false);
        }
        if start
            && let Some(irq) = self.10
            && std::mem::take(&mut s.unit_running)
        {
            cx.set_irq(irq, true);
            cx.set_irq(irq, false);
        }
    }
    /// Frame start: a RAW DMA channel samples its enable bit as a frame
    /// begins and transfers exactly the frames that began enabled. A channel
    /// enabled mid-frame waits for the next frame start, and one disabled
    /// mid-frame still completes the frame in progress.
    /// X-T3 5.11 basis: the still handler (imgdc state 4, on the message
    /// from the frame-start interrupt GIC 102) enables channel 0 during a
    /// frame. State 5 then expects the next frame-start message (MOVDC stop
    /// request, RAW stop request, which clears the enable) before the
    /// channel's completion message ends the still. The sampling point is
    /// inferred from that sequence, not measured.
    pub fn frame_start(&self, channel: usize) {
        if self.1.and_then(|r| r.dma).is_none() {
            return;
        }
        let mut s = self.0.lock().unwrap();
        let base = [0x40, 0xc0][channel];
        s.armed[channel] = s.image.get(&base).copied().unwrap_or(0) & 1 != 0;
    }
    /// Two compatible RAW12 lanes with destinations one half-stride apart
    /// describe alternate rows of the same frame.
    fn movie_picture(
        &self,
        s: &SensorState,
        channel: usize,
        address: u64,
        width: u32,
        lines: u32,
        stride: u64,
    ) -> Option<StillRaw> {
        let base = [0x40, 0xc0][channel];
        let peer = [0xc0, 0x40][channel];
        let reg = |o| s.image.get(&o).copied().unwrap_or(0);
        let peer_address = u64::from(reg(peer + 0x10)) | (u64::from(reg(peer + 0x0c) & 7) << 32);
        let pitch = stride / 2;
        if self.6.is_none()
            || !stride.is_multiple_of(2)
            || !width.is_multiple_of(2)
            || peer_address == 0
            || address.abs_diff(peer_address) != pitch
            || width != reg(peer + 4) & 0x7fff
            || lines != reg(peer + 8) & 0x7fff
            || stride != u64::from(reg(peer + 0x18))
            || [base, peer]
                .iter()
                .any(|b| reg(b + 0x1c) >> 16 & 7 != 5 || reg(b + 0x14) & 7 != 0)
            || pitch < xtrans::packed12_bytes(width as usize) as u64
            || pitch >= u64::from(width) * 2
        {
            return None;
        }
        Some(StillRaw {
            address: address.min(peer_address),
            pitch,
            width,
            lines: lines * 2,
            packed12: true,
            phase: (0, 0),
            exposure: self.relative_exposure(),
        })
    }
    pub fn frame(&self, cx: &mut Cx<'_>, channel: usize) -> Result<(), String> {
        let Some(routes) = self.1 else { return Ok(()) };
        let Some(dma) = routes.dma else { return Ok(()) };
        if let Some(still) = self.3.filter(|still| still.channel == channel) {
            return self.still_frame(cx, still, dma[channel]);
        }
        let mut s = self.0.lock().unwrap();
        let base = [0x40, 0xc0][channel];
        let armed = std::mem::take(&mut s.armed[channel]);
        let reg = |o| s.image.get(&o).copied().unwrap_or(0);
        if !armed {
            return Ok(());
        }
        let address = u64::from(reg(base + 0x10)) | (u64::from(reg(base + 0xc) & 7) << 32);
        let width = reg(base + 4) & 0x7fff;
        let height = reg(base + 8) & 0x7fff;
        // No framebuffer override: shape and destination come from143c828/dafc.
        if address == 0 || width == 0 || height == 0 {
            return Ok(());
        }
        let stride = if routes.line_stride {
            u64::from(reg(base + 0x18))
        } else {
            u64::from(width) * 2
        };
        // A programmed stride of exactly 1.5 bytes a sample is a packed 12-bit line (X-T5 4.31
        // movie live view: unit 3 at 7776 samples with pitch 11664). Writing 16-bit lines there
        // would overrun the guest buffer by a third, so such lines are packed instead.
        // Movie record readout uses the same packing with padded lines (6308 samples, pitch
        // 0x2520 = 9504 >= 9462 bytes), so any stride from 1.5 up to (not including) 2 bytes a
        // sample is a padded packed 12-bit line.
        let movie = self.movie_picture(&s, channel, address, width, height, stride);
        let packed12 = movie.is_some()
            || routes.line_stride
                && width % 2 == 0
                && stride * 2 >= u64::from(width) * 3
                && stride < u64::from(width) * 2;
        let line = if packed12 {
            u64::from(width) * 3 / 2
        } else {
            u64::from(width) * 2
        };
        if stride < line || (!packed12 && stride % 2 != 0) {
            return Err(format!(
                "RAW DMA line stride {stride:#x} does not hold {width} 16-bit or packed 12-bit samples"
            ));
        }
        let size = stride * u64::from(height - 1) + line;
        if size > 128 * 1024 * 1024 {
            return Err("receiver frame exceeds functional DMA limit".into());
        }
        if let Some((picture, scene)) = movie.zip(self.6) {
            let parity = usize::from(address != picture.address);
            let lut = xtrans::Response::xt5(picture.exposure).mosaic_lut();
            let mut samples = vec![0u8; width as usize * 2];
            let mut bytes = vec![0u8; line as usize];
            let scene = scene(cx);
            fujimod_emulator_imaging::frame::render_rgb_lines(
                &scene,
                width as usize,
                picture.lines as usize,
                |y, rgb| {
                    if y % 2 != parity {
                        return Ok(());
                    }
                    xtrans::mosaic_line_with(rgb, (y, 0), &mut samples, &lut);
                    xtrans::pack12_line(&samples, &mut bytes);
                    cx.ram_write(address + stride * (y / 2) as u64, &bytes)
                },
            )?;
            if s.movie_field.take() == Some((1 - channel, cx.now(), picture)) {
                s.movie_raws.retain(|r| !r.overlaps(&picture));
                if s.movie_raws.len() == EARLIER_STILL_RAWS + 1 {
                    s.movie_raws.remove(0);
                }
                s.movie_raws.push(picture);
            } else {
                s.movie_field = Some((channel, cx.now(), picture));
            }
        } else if let Some(readout) = self.7.filter(|r| !packed12 && height >= r.min_lines) {
            let exposure = self.relative_exposure();
            let scene = (readout.scene)(cx);
            let (left, top) = write_scene(
                cx,
                &scene,
                (address, stride),
                (width, height),
                false,
                readout.optical_black,
                {
                    let lit = exposure * fujimod_emulator_imaging::frame::scene_luminance(cx);
                    readout.daylight.map_or_else(
                        || xtrans::Response::xt5(lit),
                        |levels| xtrans::Response::daylight(levels, lit),
                    )
                },
            )?;
            s.record_still_raw(StillRaw {
                address,
                pitch: stride,
                width,
                lines: height,
                packed12: false,
                phase: (0, 0),
                exposure,
            });
            cx.log(&format!(
                "RAW DMA channel {channel}: scene {width}x{height} X-Trans 16-bit at {address:#x} pitch \
                 {stride:#x}, exposure {exposure:.3} x reference, optical black {left} samples / {top} lines"
            ));
        } else {
            let frame = s.frames[channel];
            let mut bytes = vec![0u8; line as usize];
            for y in 0..height {
                ramp_line(y, frame, packed12, &mut bytes);
                cx.ram_write(address + stride * u64::from(y), &bytes)?;
            }
        }
        s.frames[channel] += 1;
        s.last_dma[channel] = (address, width, height);
        let pending = base + 0x24;
        let value = s.image.get(&pending).copied().unwrap_or(0) | 1;
        s.image.insert(pending, value);
        let enabled = s.image.get(&(base + 0x20)).copied().unwrap_or(0);
        cx.set_irq(dma[channel], value & enabled & 15 != 0);
        Ok(())
    }
    /// The still channel's frame (see [`StillChannel`]).
    fn still_frame(&self, cx: &mut Cx<'_>, still: StillChannel, irq: u32) -> Result<(), String> {
        let mut s = self.0.lock().unwrap();
        let base = [0x40, 0xc0][still.channel];
        if !std::mem::take(&mut s.armed[still.channel]) || !s.still_programmed {
            return Ok(());
        }
        let reg = |o: u64| s.image.get(&(base + o)).copied().unwrap_or(0);
        let done = match reg(0x20) & 3 {
            0 => return Ok(()),
            1 => 1,
            _ => 2,
        };
        let address = u64::from(reg(0x10)) | (u64::from(reg(0x0c) & 7) << 32);
        let (width, lines) = (reg(0x04) & 0x7fff, reg(0x08) & 0x7fff);
        if address == 0 || width == 0 || lines == 0 {
            return Ok(());
        }
        let format = reg(0x1c);
        let code = format >> 16 & 7;
        let pitch = u64::from(reg(0x18));
        // As on the live-view channels: a pitch from 1.5 up to (not including) 2 bytes a sample
        // holds packed 12-bit lines.
        let packed12 =
            reg(0x14) & 7 == 0 && pitch * 2 >= u64::from(width) * 3 && pitch < u64::from(width) * 2;
        // A picture read out as interleaved fields: with the second destination enabled, a
        // pitch that holds several packed 12-bit lines is the line pitch of that many fields,
        // each field's lines every `fields` lines of the picture.
        let packed_line = fujimod_emulator_imaging::xtrans::packed12_bytes(width as usize) as u64;
        let second_address = u64::from(reg(SECOND_LANE.address))
            | (u64::from(reg(SECOND_LANE.address_high) & 7) << 32);
        let fields = (reg(SECOND_LANE.enable) & 1 != 0
            && reg(0x14) & 7 == 0
            && second_address != 0
            && packed_line != 0)
            .then(|| pitch / packed_line)
            .filter(|fields| *fields >= 2 && pitch % fields == 0 && pitch / fields >= packed_line)
            .map(|fields| fields as u32);
        let packed12 = packed12 || fields.is_some();
        if !packed12 && still.sixteen_bit_codes >> code & 1 == 0 {
            return Err(format!(
                "still RAW DMA channel {}: format code {code} (+{:#x} = {format:#x}) is not decoded; \
                 only codes {:#010b} (bit n = code n, 16-bit containers) are modelled. If code {code} is 16-bit, \
                 set XT5_STILL_RAW16={code}",
                still.channel,
                base + 0x1c,
                still.sixteen_bit_codes
            ));
        }
        let samples_bytes = width as usize * 2;
        let line = if packed12 {
            fujimod_emulator_imaging::xtrans::packed12_bytes(width as usize) as u64
        } else {
            samples_bytes as u64
        };
        if reg(0x14) & 7 != 0 || pitch < line || (!packed12 && pitch % 2 != 0) {
            return Err(format!(
                "still RAW DMA channel {}: pitch {:#x}:{pitch:#x} does not hold {width} 16-bit \
                 or packed 12-bit samples (+{:#x} = {:#x}, +{:#x} = {:#x}, format code {code})",
                still.channel,
                reg(0x14),
                base + 4,
                reg(0x04),
                base + 8,
                reg(0x08)
            ));
        }
        if pitch * u64::from(lines - 1) + line > 128 * 1024 * 1024 {
            return Err("still RAW frame exceeds functional DMA limit".into());
        }
        let second_lane = (s.second_programmed && reg(SECOND_LANE.enable) & 1 != 0).then(|| {
            (
                second_address,
                u64::from(reg(SECOND_LANE.pitch)),
                (
                    reg(SECOND_LANE.width) & 0x7fff,
                    reg(SECOND_LANE.lines) & 0x7fff,
                ),
            )
        });
        let (second_width, second_lines) = (
            reg(SECOND_LANE.width) & 0x7fff,
            reg(SECOND_LANE.lines) & 0x7fff,
        );
        let exposure = self.relative_exposure();
        let scene = (still.scene)(cx);
        let response =
            xtrans::Response::xt5(exposure * fujimod_emulator_imaging::frame::scene_luminance(cx));
        let (left, top, picture, second) = if let Some(fields) = fields {
            // Interleaved fields: the second destination is field 0 of the picture, the first
            // destination's field follows from its address (one picture line further per
            // field). The picture, at the line pitch, is what a reader develops.
            let stride = pitch / u64::from(fields);
            let field_of = |address: u64| {
                (i128::from(address) - i128::from(second_address))
                    .div_euclid(i128::from(stride))
                    .rem_euclid(i128::from(fields)) as u32
            };
            write_field(
                cx,
                &scene,
                (address, pitch),
                (width, lines),
                (fields, field_of(address)),
                response,
            )?;
            let second = s.second_programmed && second_lines != 0;
            if second {
                write_field(
                    cx,
                    &scene,
                    (second_address, pitch),
                    (second_width.min(width), second_lines),
                    (fields, 0),
                    response,
                )?;
                s.second_programmed = false;
            }
            let picture = StillRaw {
                address: second_address,
                pitch: stride,
                width,
                lines: lines * fields,
                packed12: true,
                phase: (0, 0),
                exposure,
            };
            (0, 0, picture, second)
        } else {
            let (left, top) = write_scene(
                cx,
                &scene,
                (address, pitch),
                (width, lines),
                packed12,
                still.optical_black,
                response,
            )?;
            // The second destination, when it is enabled and was programmed since it last
            // received a frame: it takes the same scene beside the first.
            let second = match second_lane {
                Some((address, pitch, (width, lines)))
                    if address != 0 && width != 0 && lines != 0 =>
                {
                    if pitch < line || (!packed12 && pitch % 2 != 0) {
                        return Err(format!(
                            "still RAW DMA channel {} second destination: pitch {pitch:#x} does \
                             not hold {width} {} samples",
                            still.channel,
                            if packed12 { "packed 12-bit" } else { "16-bit" }
                        ));
                    }
                    write_scene(
                        cx,
                        &scene,
                        (address, pitch),
                        (width, lines),
                        packed12,
                        still.optical_black,
                        response,
                    )?;
                    s.second_programmed = false;
                    true
                }
                _ => false,
            };
            let picture = StillRaw {
                address,
                pitch,
                width,
                lines,
                packed12,
                phase: (0, 0),
                exposure,
            };
            (left, top, picture, second)
        };
        s.still_programmed = false;
        s.frames[still.channel] += 1;
        s.last_dma[still.channel] = (address, width, lines);
        if s.still_raw.is_some_and(|last| {
            last.address == picture.address && last.pitch == picture.pitch && fields.is_some()
        }) {
            s.still_raw = Some(picture);
        } else {
            s.record_still_raw(picture);
        }
        let status = base + 0x24;
        // A frame that also filled the second destination reports both: bit 0 for the first
        // and bit 1 for the second (X-S20 3.30: its burst waits for one more frame completion
        // than it has first-destination frames; the ISR runs the frame callback for each bit).
        let done = if second { 3 } else { done };
        let value = s.image.get(&status).copied().unwrap_or(0) | done;
        s.image.insert(status, value);
        let enabled = s.image.get(&(base + 0x20)).copied().unwrap_or(0);
        cx.set_irq(irq, value & enabled & 15 != 0);
        cx.log(&format!(
            "still RAW DMA channel {}: scene {width}x{lines} X-Trans {} at {address:#x} pitch {pitch:#x} \
             (format code {code}), exposure {exposure:.3} x reference, optical black {left} samples / {top} lines",
            still.channel,
            if packed12 { "packed 12-bit" } else { "16-bit" }
        ));
        Ok(())
    }
    fn image_supported(&self, offset: u64) -> bool {
        self.1
            .is_some_and(|r| matches!(offset, 0x4..=0x34 | 0x140 | 0x144) || r.dma.is_some())
    }
    /// The sensor has been programmed and its standby bits ([`Gates::standby`]) are clear.
    pub fn streaming(&self) -> bool {
        let s = self.0.lock().unwrap();
        s.writes != 0
            && self.2.standby.is_none_or(|(register, mask)| {
                s.registers.get(&register).copied().unwrap_or(mask) & mask == 0
            })
    }
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    registers: BTreeMap<u64, u32>,
    response: [u32; 8],
    generation: u64,
    pending: Option<Vec<[u8; 8]>>,
    deadline: Option<u64>,
    /// Trigger channels 0x280 + n * 0x40 (n < 6): the busy-until deadline of
    /// each channel whose start bit (+4) is set.
    #[serde(default)]
    channels: BTreeMap<u64, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit_deadline: Option<u64>,
    /// Completion of the optional unit reset at +0x400.
    #[serde(default)]
    unit_reset_deadline: Option<u64>,
    #[serde(default)]
    unit_sequence_deadline: Option<u64>,
}
/// Trigger channel blocks: X-T5 4.31 programs 0x288 (0x100), 0x28c (a count),
/// 0x290/0x294 (1) and starts the channel with 0x284 = 1, then its REC task
/// polls 0x284 bit 0 (p5 0x2eb7bc0 loop through image 4 0x1356ae0) until it
/// clears before it continues the live-view start; the same for 0x2c0. The
/// blocks have the shape of the 0x200 command block. Only the start/busy bit
/// is modeled: it clears after the command latency. What the channels drive
/// on the sensor (likely trigger/sync lines) is unknown.
const CHANNEL_BASE: u64 = 0x280;
/// Write `scene` into the frame at `address` (line pitch `pitch`) as X-Trans samples with
/// site (0, 0) at `address`, at the X-T5 sensor response for `exposure`: 16-bit containers,
/// or packed 12-bit lines. A 16-bit frame larger than twice the `optical_black` margins
/// (samples on the left, lines on top) holds black there and the scene, rendered at the
/// size of the rest, in its active area. Returns the margins used.
fn write_scene(
    cx: &mut Cx<'_>,
    scene: &fujimod_emulator_imaging::frame::Scene,
    (address, pitch): (u64, u64),
    (width, lines): (u32, u32),
    packed12: bool,
    optical_black: (u32, u32),
    response: xtrans::Response,
) -> Result<(usize, usize), String> {
    let lut = response.mosaic_lut();
    let (left, top) = match optical_black {
        (left, top) if !packed12 && width > 2 * left && lines > 2 * top => {
            (left as usize, top as usize)
        }
        _ => (0, 0),
    };
    let line = if packed12 {
        fujimod_emulator_imaging::xtrans::packed12_bytes(width as usize)
    } else {
        width as usize * 2
    };
    let mut samples = vec![0u8; width as usize * 2];
    let black = xtrans::BLACK.to_le_bytes().repeat(width as usize);
    for y in 0..top {
        cx.ram_write(address + pitch * y as u64, &black)?;
    }
    samples[..2 * left].copy_from_slice(&black[..2 * left]);
    let mut packed = vec![0u8; if packed12 { line } else { 0 }];
    fujimod_emulator_imaging::frame::render_rgb_lines(
        scene,
        width as usize - left,
        lines as usize - top,
        |y, rgb| {
            let y = y + top;
            xtrans::mosaic_line_with(rgb, (y, left), &mut samples[2 * left..], &lut);
            let bytes = if packed12 {
                xtrans::pack12_line(&samples, &mut packed);
                &packed
            } else {
                &samples
            };
            cx.ram_write(address + pitch * y as u64, bytes)
        },
    )?;
    Ok((left, top))
}
/// Write the lines of `scene` that belong to one field of an interleaved packed 12-bit
/// picture: the picture has `lines * fields` lines, and field `field` holds every `fields`-th
/// one starting at `field`, written at `address` and then every `pitch` bytes.
fn write_field(
    cx: &mut Cx<'_>,
    scene: &fujimod_emulator_imaging::frame::Scene,
    (address, pitch): (u64, u64),
    (width, lines): (u32, u32),
    (fields, field): (u32, u32),
    response: xtrans::Response,
) -> Result<(), String> {
    let lut = response.mosaic_lut();
    let mut samples = vec![0u8; width as usize * 2];
    let mut packed = vec![0u8; fujimod_emulator_imaging::xtrans::packed12_bytes(width as usize)];
    fujimod_emulator_imaging::frame::render_rgb_lines(
        scene,
        width as usize,
        (lines * fields) as usize,
        |y, rgb| {
            if y % fields as usize != field as usize {
                return Ok(());
            }
            xtrans::mosaic_line_with(rgb, (y, 0), &mut samples, &lut);
            xtrans::pack12_line(&samples, &mut packed);
            cx.ram_write(address + pitch * (y / fields as usize) as u64, &packed)
        },
    )
}
/// Line `y` of frame `frame` of the explicit RAW14 moving ramp (the normal REC14 profile) into
/// `out`: sample `x` is `(31 x + 17 y + 131 frame) mod 2^14`. `out` holds the whole line: two
/// bytes a sample (16-bit little-endian containers) or, with `packed12`, three bytes for each
/// pair of samples (the ramp's top 12 bits, little-endian). Only the low 14 bits of each term
/// matter, so the line offset is reduced once and each sample is computed from its index alone
/// in 32-bit arithmetic, which the compiler vectorizes. [`Sensor::frame`] writes every movie
/// live-view line through here (7776 samples a line, every frame): about 2.5 ms a frame
/// instead of 9-12 ms with per-sample `Vec` pushes.
fn ramp_line(y: u32, frame: u64, packed12: bool, out: &mut [u8]) {
    let offset = (u64::from(y)
        .wrapping_mul(17)
        .wrapping_add(frame.wrapping_mul(131))
        & 0x3fff) as u32;
    let sample = |x: usize| (offset.wrapping_add((x as u32).wrapping_mul(31)) & 0x3fff) as u16;
    if packed12 {
        for (pair_index, pair) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (a, b) = (sample(2 * pair_index) >> 2, sample(2 * pair_index + 1) >> 2);
            pair[0] = a as u8;
            pair[1] = (a >> 8) as u8 | (b << 4) as u8;
            pair[2] = (b >> 4) as u8;
        }
    } else {
        for (x, container) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let [low, high] = sample(x).to_le_bytes();
            container[0] = low;
            container[1] = high;
        }
    }
}
const CHANNEL_STRIDE: u64 = 0x40;
const CHANNEL_COUNT: u64 = 6;
const CHANNEL_TOKEN: u64 = 1 << 62;
/// Input buffer configuration: two eight-word blocks at 0x440 and 0x460.
/// X-T5 4.31 writes each block in order through one setter (0x1354dd8 for
/// 0x440, 0x135529c for 0x460, both called from 0x2eb89e4) after a range check
/// that ends in "IBUF MAX ERROR."; matching getters (0x1355760, 0x13558ac) read
/// the eight words back with the same field masks. Word 0 holds bit 0 (enable),
/// bit 8 (mode) and a 15-bit value at bit 16; words 1..7 hold two 9-bit values
/// at bits 0 and 16. The words are stored and read back; nothing polls them and
/// what they configure is unknown. Bits outside these fields are refused.
const INPUT_BUFFER: std::ops::RangeInclusive<u64> = 0x440..=0x47c;
fn input_buffer_mask(o: u64) -> u32 {
    if o & 0x1f == 0 {
        0x7fff_0101
    } else {
        0x01ff_01ff
    }
}
/// Input buffer size words at 0x480 and 0x4c0 and their flag words at 0x484 and 0x4c4 (X100VI 1.31;
/// the same eight-word blocks' neighbors). The setters (0x143fa44, 0x143f2ac, 0x143f678) each read
/// the word once, replace bit 0 with a boolean and bits 16 to 26 with a size of at most 0x400
/// (else "IBUF MAX ERROR.") and write it back; the getter 0x143fb58 reads it once. 0x143fbec reads
/// bits 0 and 1 of the flag words; no writer of them is known. Nothing polls any of these words and
/// what they configure is unknown. The power-on values are unverified; they read 0 here.
const INPUT_BUFFER_SIZE_WORDS: [u64; 2] = [0x480, 0x4c0];
const INPUT_BUFFER_FLAG_WORDS: [u64; 2] = [0x484, 0x4c4];
/// Enable word at 0x120 (X100VI 1.31): the setter 0x143e754 writes a boolean (0 or 1, else
/// 0xffffffe2) with one plain write and the getter 0x143e7b4 reads it once and keeps bit 0; no
/// other function touches it and nothing polls it. What it enables is unknown, and the power-on
/// value is unverified; it reads 0 here.
const ENABLE_WORD: u64 = 0x120;
fn plain_word_mask(o: u64) -> Option<u32> {
    if o == ENABLE_WORD {
        Some(0x1)
    } else if INPUT_BUFFER_SIZE_WORDS.contains(&o) {
        Some(0x07ff_0001)
    } else if INPUT_BUFFER_FLAG_WORDS.contains(&o) {
        Some(0x3)
    } else {
        None
    }
}
fn channel(o: u64) -> Option<u64> {
    (CHANNEL_BASE..CHANNEL_BASE + CHANNEL_STRIDE * CHANNEL_COUNT)
        .contains(&o)
        .then(|| (o - CHANNEL_BASE) / CHANNEL_STRIDE * CHANNEL_STRIDE + CHANNEL_BASE)
}
/// Analog gain of a 12-bit gain code: 4095 / (4095 - code), the law of the X-Trans sensor
/// family (fujimod `emulator-parts-sensor` xtrans16). `None` for a code of 4095 or more.
pub fn analog_gain(code: u16) -> Option<f64> {
    (code < 4095).then(|| 4095. / f64::from(4095 - code))
}

/// The two 12-bit gain codes of the X-T5 4.31 sensor: registers 0x38 (bits 7..0) / 0x39
/// (bits 11..8) and 0x3a / 0x3b. Stock 0x3029b58 writes them in that order (codes from
/// 0x302e1dc), then 0xbb, 0x37 and flushes.
pub fn gain_codes(registers: &BTreeMap<u16, u8>) -> [u16; 2] {
    let r = |a: u16| u16::from(registers.get(&a).copied().unwrap_or(0));
    [
        r(0x38) | (r(0x39) & 0xf) << 8,
        r(0x3a) | (r(0x3b) & 0xf) << 8,
    ]
}

/// The exposure the sensor registers select. Gain: the first code of [`gain_codes`] (a code
/// of 0 is unity gain). Shutter: not decoded (candidates are registers 0x29..0x2e and the
/// live AE APEX words; see [`Command`]), so the integration time is the reference's
/// ([`Exposure::REFERENCE`]): the exposure follows the gain alone.
pub fn exposure_of(registers: &BTreeMap<u16, u8>) -> Exposure {
    let [code, _] = gain_codes(registers);
    Exposure {
        seconds: Exposure::REFERENCE.seconds,
        analog_gain: analog_gain(code).unwrap_or(1.),
    }
}

/// How a sensor's registers set its exposure (opt-in, [`Sensor::with_exposure_law`]).
///
/// X-T4 2.12: the gain code is registers 0x30 (bits 7..0) / 0x31 (bits 11..8), written as
/// 4095 / (4095 - code) ([`analog_gain`]; 0x24132a8 turns the AE's gain into the code). The
/// electronic shutter is 0x18 / 0x19: the line the exposure starts at, so a frame of `lines`
/// lines exposes `lines - shutter` of them (0x24176cc). The live frame lengths are the
/// firmware's own, per readout (0x2417958 holds them in sixteenths of a line), not the frame
/// length register 0x02 / 0x03 (4180 in live view). A frame with a shutter line of 0 or 1 is
/// the still read-out: the mechanical shutter times it, which this law doesn't decode.
#[derive(Clone, Debug, PartialEq)]
pub struct ExposureLaw {
    /// Register of the 12-bit gain code's bits 7..0; the next register holds bits 11..8.
    pub gain: u16,
    /// Register of the shutter line's low byte; the next register holds the high byte.
    pub shutter: u16,
    /// Register whose value selects the readout.
    pub readout: u16,
    /// The frame length (lines) of each readout the law knows, by the value of `readout`.
    /// Another readout keeps the reference integration time (the exposure follows the gain).
    pub readout_lines: Vec<(u8, u32)>,
    /// Exposed lines that integrate as long as [`Exposure::REFERENCE`].
    pub reference_lines: u32,
    /// A register the firmware writes when it programs the sensor; until it has, a zero shutter
    /// line isn't a still read-out.
    pub programmed: u16,
    /// A still read-out's exposure over the last live frame's.
    pub still_relative: f64,
}
impl ExposureLaw {
    fn word(registers: &BTreeMap<u16, u8>, low: u16) -> u16 {
        let r = |a: u16| u16::from(registers.get(&a).copied().unwrap_or(0));
        r(low) | r(low.wrapping_add(1)) << 8
    }
    /// Whether the registers select the still read-out: the sensor is programmed and the
    /// exposure starts at line 0 or 1.
    pub fn still(&self, registers: &BTreeMap<u16, u8>) -> bool {
        registers.contains_key(&self.programmed) && Self::word(registers, self.shutter) <= 1
    }
    /// The exposure of a live frame the registers select.
    pub fn live(&self, registers: &BTreeMap<u16, u8>) -> Exposure {
        let mode = registers.get(&self.readout).copied().unwrap_or(0);
        let seconds = self.readout_lines.iter().find(|(m, _)| *m == mode).map_or(
            Exposure::REFERENCE.seconds,
            |&(_, lines)| {
                let exposed = lines.saturating_sub(u32::from(Self::word(registers, self.shutter)));
                Exposure::REFERENCE.seconds * f64::from(exposed.max(1))
                    / f64::from(self.reference_lines.max(1))
            },
        );
        Exposure {
            seconds,
            analog_gain: analog_gain(Self::word(registers, self.gain) & 0xfff).unwrap_or(1.),
        }
    }
}

/// Guest address of the live AE APEX words (0x4b73ff0 + 0x540..+0x54c, stored by
/// 0x300df88..0x300dfb4), a shutter candidate that [`Command`] logs.
const AE_APEX: u64 = 0x4b73ff0 + 0x540;
/// Lines of `sensor exposure:` before the log goes quiet.
const EXPOSURE_LOG_LIMIT: u32 = 200;

/// X-T5 4.32 live-view shutdown writes zero to sensor unit control
/// (`0xff948400`) after its sensor command finishes, then polls bit 0.
/// A zero write stops the unit and sets its acknowledgement bit. The model
/// completes the stop in the write because the unit has no deferred stop work.
/// X-S20 3.30 makes the same request on the REC exit to power off and spins
/// without a timeout (0x2edb6dc through setter 0x135a0a4 and getter 0x135a0dc);
/// X-H2S 7.30 does at 0x3284d18 through 0x1678a00 and 0x1678a38.
const UNIT_CONTROL: u64 = 0x400;
const UNIT_STOPPED: u32 = 1;
// X-S10 3.11 writes 1 to +0x424 and +0x404 during sensor cleaning. A
// completion on GIC 104 runs its handler, which acknowledges with +0x428 = 1
// and restores +0x424 = 1 before shutdown continues. Use the declared command
// latency for completion. The sensor unit's physical work is unmeasured.
const UNIT_START: u64 = 0x404;
const UNIT_IRQ_ENABLE: u64 = 0x424;
const UNIT_IRQ_STATUS: u64 = 0x428;
const UNIT_COMPLETION: u32 = 1;
const UNIT_TOKEN: u64 = CHANNEL_TOKEN | UNIT_CONTROL;

/// Sensor unit configuration block (XP5). X-H2S 7.30 programs a config block
/// at 0x400..0x42c (writer 0x1678a00). The configuration words latch. The same
/// firmware's table blocks at 0x440..0x47c (set 0x1675eac, reset 0x1676370)
/// and per-unit control words at 0x480 (unit 2) and 0x4c0 (unit 3; bit 0
/// enable, bits 16..26 a count of at most 0x400, read-modify-written by
/// 0x167538c and read back by 0x16754a0) are the input buffer words above.
fn unit_latch(o: u64) -> bool {
    matches!(o, 0x400..=0x42c)
}

/// Sensor unit run word (XP5): bit 0 set by the setter 0x135a10c (X-S20 3.30), the last write of
/// the configuration at imaging state 0x303f778 ([`Sensor::with_unit_done_interrupt`]).
const UNIT_RUN: u64 = 0x404;
pub struct Command {
    base: u64,
    state: State,
    pub sensor: Sensor,
    latency_ticks: u64,
    unit_reset_ticks: Option<u64>,
    unit_sequence: Option<(u64, u32)>,
    retain_unmodeled: bool,
    single_read_descriptor: bool,
    unit_irq: Option<u32>,
    /// End (exclusive) of the window offsets that retain words when `retain_unmodeled` is set.
    retain_limit: u64,
    /// The last `sensor exposure:` line's content and the lines logged so far.
    exposure_log: (String, u32),
}
impl Command {
    pub fn new(base: u64, sensor: Sensor, latency_ticks: u64) -> Result<Self, String> {
        if base & 0xfff != 0 || latency_ticks == 0 {
            return Err("sensor command needs aligned base and positive latency".into());
        }
        Ok(Self {
            base,
            state: State::default(),
            sensor,
            latency_ticks,
            unit_reset_ticks: None,
            unit_sequence: None,
            retain_unmodeled: false,
            single_read_descriptor: false,
            unit_irq: None,
            retain_limit: 0x244,
            exposure_log: (String::new(), 0),
        })
    }
    /// Set the sensor's exposure ([`Sensor::exposure`]) from its registers ([`exposure_of`])
    /// and, when the gain codes, the shutter candidate registers (0x29..0x2e), the frame
    /// timing registers (0x16..0x19) or the live AE APEX words changed, log them as
    /// `sensor exposure: ...` so a run shows which candidate follows the AE.
    fn update_exposure(&mut self, cx: &mut Cx<'_>, registers: &BTreeMap<u16, u8>) {
        let exposure = {
            let mut state = self.sensor.0.lock().unwrap();
            self.sensor.program_exposure(&mut state, true)
        };
        let r = |a: u16| registers.get(&a).copied().unwrap_or(0);
        let hex = |range: std::ops::RangeInclusive<u16>| {
            range
                .map(|a| format!("{:02x}", r(a)))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let apex = cx.ram_bytes(AE_APEX, 12).map_or_else(
            |_| "unreadable".to_string(),
            |b| {
                b.iter()
                    .map(|v| format!("{v:02x}"))
                    .collect::<Vec<_>>()
                    .join("")
            },
        );
        let [first, second] = gain_codes(registers);
        let line = format!(
            "gain codes 0x38/0x39 {first:#05x} 0x3a/0x3b {second:#05x} -> analog gain {:.3}, \
             E/E_ref {:.3} (shutter not decoded; candidates 0x29..0x2e = {}, frame 0x16..0x19 = {}, \
             AE APEX [{AE_APEX:#x}..+0xc] = {apex})",
            exposure.analog_gain,
            exposure.relative(),
            hex(0x29..=0x2e),
            hex(0x16..=0x19),
        );
        if line == self.exposure_log.0 {
            return;
        }
        self.exposure_log.1 = self.exposure_log.1.saturating_add(1);
        if self.exposure_log.1 <= EXPOSURE_LOG_LIMIT {
            cx.log(&format!("sensor exposure: {line}"));
        }
        if self.exposure_log.1 == EXPOSURE_LOG_LIMIT {
            cx.log("sensor exposure: further changes are not logged");
        }
        self.exposure_log.0 = line;
    }
    /// Let words of the window that have no modeled meaning read back their last write
    /// (zero before one) instead of failing the access.
    pub fn with_retained_words(mut self) -> Self {
        self.retain_unmodeled = true;
        self
    }
    /// Like `with_retained_words`, for the words below the trigger channel blocks at 0x280, for
    /// a window that ends after them (0x400). X-T4 2.12 programs channels 0, 1, 3 and 4 with
    /// 0x40100 and a zero count during a still exposure, starts them, and polls +0x284 bit 0
    /// (reader 0x117eb6c, loop 0x22a4bb0) until it clears before it goes on; as words that keep
    /// their last write the bit never cleared and the camera never returned to live view.
    pub fn with_retained_words_and_channels(mut self) -> Self {
        self.retain_unmodeled = true;
        self.retain_limit = CHANNEL_BASE;
        self
    }
    /// Like `with_retained_words`, for every unmodeled word of the 4 KiB window. The X-T5 4.31
    /// application (0x1354f00..) writes a table of 9-bit coordinate pairs to +0x440..+0x484 and
    /// uses +0x4c0..+0x4e8; their meaning is unknown, so they only read back their last write.
    pub fn with_retained_window(mut self) -> Self {
        self.retain_unmodeled = true;
        self.retain_limit = 0x1000;
        self
    }
    /// Model +0x400 as a reset handshake: writing zero clears ready, which
    /// returns after `ticks`; writing one cancels a pending reset. X-T50 1.32
    /// uses this during sensor shutdown. Timing is a board assumption; no
    /// effects on the other configuration words or the sensor are established.
    /// Other boards retain the existing plain register unless they opt in.
    pub fn with_unit_reset(mut self, ticks: u64) -> Result<Self, String> {
        if ticks == 0 {
            return Err("sensor unit reset needs positive latency".into());
        }
        self.unit_reset_ticks = Some(ticks);
        Ok(self)
    }
    /// Finite unit operation started at +0x404. The optional virtual actuator
    /// completes after a declared latency, with status +0x42c, mask +0x428 and
    /// W1C acknowledgement +0x424. This does not synthesize a sensor image or
    /// claim to model the electrical waveform/mechanical dust removal.
    pub fn with_unit_sequence(mut self, ticks: u64, irq: u32) -> Result<Self, String> {
        if self.unit_reset_ticks.is_none() || ticks == 0 {
            return Err("sensor unit sequence needs reset and positive latency".into());
        }
        self.unit_sequence = Some((ticks, irq));
        Ok(self)
    }
    fn unit_irq(&self, cx: &mut Cx<'_>) {
        if let Some((_, irq)) = self.unit_sequence {
            cx.set_irq(irq, self.reg(0x42c) & !self.reg(0x428) & 1 != 0);
        }
    }
    fn reg(&self, o: u64) -> u32 {
        self.state.registers.get(&o).copied().unwrap_or(0)
    }
    /// Accept the single-read DMA descriptor in addition to the standard family.
    pub fn with_single_read_descriptor(mut self) -> Self {
        self.single_read_descriptor = true;
        self
    }
    pub fn with_unit_irq(mut self, line: u32) -> Self {
        self.unit_irq = Some(line);
        self
    }
    fn checkpoint_kind(&self) -> &'static str {
        if self.unit_sequence.is_some() {
            return if self.single_read_descriptor {
                "imaging-sensor-single-read-unit-sequence"
            } else {
                "imaging-sensor-unit-sequence"
            };
        }
        match (self.single_read_descriptor, self.unit_reset_ticks.is_some()) {
            (true, true) => "imaging-sensor-single-read-unit-reset",
            (true, false) => "imaging-sensor-single-read",
            (false, true) => "imaging-sensor-unit-reset",
            (false, false) => self.name(),
        }
    }
    fn cancel(&mut self) {
        self.state.generation = self.state.generation.wrapping_add(1);
        self.state.pending = None;
        self.state.deadline = None;
        self.state.registers.insert(0x204, 0);
    }
    fn submit(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        if self.state.pending.is_some() {
            return Err("sensor command submitted while busy".into());
        }
        let format = self.reg(0x208);
        let single = self.single_read_descriptor && format == 0x30401;
        if (!single && format & 0x7fffff00 != 0x10400)
            || (single && (self.reg(0x20c) != 0 || self.reg(0x210) & 7 != 0))
            || self.reg(0x21c) != 0
            || self.reg(0x214) != 0
            || self.reg(0x218) != 8
            || self.reg(0x20c) > 7
        {
            return Err("unsupported sensor command DMA descriptor".into());
        }
        let source = u64::from(self.reg(0x210)) | (u64::from(self.reg(0x20c)) << 32);
        let count = match format & 255 {
            0 => return Err("zero sensor packet count is unsupported".into()),
            n => n as usize,
        };
        let bytes = cx.ram_bytes(source, count * 8)?;
        let mut packets = Vec::with_capacity(count);
        for bytes in bytes.as_chunks::<8>().0 {
            let packet: [u8; 8] = *bytes;
            if single && (packet[0] != 0x82 || packet[3..] != [0; 5]) {
                return Err("unsupported single-read packet".into());
            }
            if !matches!(packet[0], 0x81 | 0x82) {
                return Err(format!("unsupported sensor opcode {:02x}", packet[0]));
            }
            packets.push(packet);
        }
        let duration = self
            .latency_ticks
            .checked_mul(count as u64)
            .ok_or("sensor command duration overflow")?;
        let at = cx
            .now()
            .checked_add(duration)
            .ok_or("sensor command deadline overflow")?;
        self.state.pending = Some(packets);
        self.state.registers.insert(0x204, 1);
        self.state.generation = self.state.generation.wrapping_add(1);
        self.state.deadline = Some(at);
        cx.schedule(at, self.state.generation);
        Ok(())
    }

    fn next_completion(&self) -> Option<u64> {
        self.state
            .deadline
            .into_iter()
            .chain(self.state.channels.values().copied())
            .chain(self.state.unit_deadline)
            .chain(self.state.unit_reset_deadline)
            .chain(self.state.unit_sequence_deadline)
            .min()
    }

    fn drive_unit_irq(&self, cx: &mut Cx<'_>) {
        if let Some(line) = self.unit_irq {
            cx.set_irq(
                line,
                self.reg(UNIT_IRQ_ENABLE) & self.reg(UNIT_IRQ_STATUS) & UNIT_COMPLETION != 0,
            );
        }
    }
}
impl Device for Command {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "imaging-sensor"
    }
    fn projected_value_until(&self, address: u64, size: u8) -> Option<ReadValidity> {
        let offset = address.checked_sub(self.base)?;
        if size != 4 || !(offset == 0x204 || offset == 0x400 && self.unit_reset_ticks.is_some()) {
            return None;
        }
        // An ordinary read would settle both command and channel completions.
        Some(ReadValidity {
            before: self.next_completion().unwrap_or(u64::MAX),
            countdown_expiry: None,
        })
    }
    fn read_without_advance(&self, address: u64, size: u8, now: u64) -> Option<u64> {
        let validity = self.projected_value_until(address, size)?;
        (now < validity.before).then(|| u64::from(self.reg(address - self.base)))
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let o = address.wrapping_sub(self.base);
        self.advance(cx);
        if size != 4 || o & 3 != 0 {
            cx.unmodeled();
            return 0;
        }
        match o {
            0 => u64::from(self.reg(0) | 1),
            0x4..=0x34 | 0x40..=0x94 | 0xc0..=0x114 | 0x140 | 0x144 => {
                if !self.sensor.image_supported(o) {
                    cx.unmodeled();
                    return 0;
                }
                u64::from(self.sensor.image_reg(o))
            }
            0x180..=0x1b0 | 0x200 | 0x204 | 0x208 | 0x20c | 0x210 | 0x214 | 0x218 | 0x21c => {
                u64::from(self.reg(o))
            }
            0x224..=0x240 => u64::from(self.state.response[((0x240 - o) / 4) as usize]),
            _ if INPUT_BUFFER.contains(&o) || plain_word_mask(o).is_some() => {
                u64::from(self.reg(o))
            }
            _ if channel(o).is_some() => {
                let block = channel(o).unwrap();
                if o == block + 4 {
                    u64::from(self.state.channels.contains_key(&block))
                } else {
                    u64::from(self.reg(o))
                }
            }
            _ if unit_latch(o) => u64::from(self.reg(o)),
            _ if self.retain_unmodeled && o < self.retain_limit => u64::from(self.reg(o)),
            _ => {
                cx.unmodeled();
                0
            }
        }
    }
    fn read_stable(&self, address: u64, size: u8) -> bool {
        let o = address.wrapping_sub(self.base);
        // Words backed by stored state only: the image registers are read
        // through the sensor and are not covered.
        size == 4 && o & 3 == 0 && matches!(o, 0 | 0x180..=0x1b0 | 0x200..=0x21c | 0x224..=0x240)
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let o = address.wrapping_sub(self.base);
        self.advance(cx);
        if size != 4 || o & 3 != 0 {
            cx.unmodeled();
            return;
        }
        let value = value as u32;
        match o {
            0 => {
                self.state.registers.insert(0, value | 1);
                if value & 1 == 0 {
                    self.cancel();
                }
            }
            0x200 => {
                if value > 1 {
                    cx.fail("invalid sensor command reset");
                    return;
                }
                self.cancel();
                self.state.registers.insert(o, 1);
            }
            0x204 => {
                if value == 0 {
                    self.cancel();
                } else if value == 1 {
                    if let Err(e) = self.submit(cx) {
                        cx.fail(e);
                    }
                } else {
                    cx.fail("invalid sensor command start");
                }
            }
            0x4..=0x34 | 0x40..=0x94 | 0xc0..=0x114 | 0x140 | 0x144 => {
                if !self.sensor.image_supported(o) {
                    cx.unmodeled();
                    return;
                }
                self.sensor.image_write(cx, o, value)
            }
            // The words at 0x180..0x1b0 are stored but never read by a submit,
            // so a write while a command is pending cannot change it.
            0x180..=0x1b0 => {
                self.state.registers.insert(o, value);
                self.sensor.generator_write(o, value);
            }
            0x208 | 0x20c | 0x210 | 0x214 | 0x218 | 0x21c => {
                if self.state.pending.is_some() {
                    cx.fail("reconfiguring active sensor command");
                } else {
                    self.state.registers.insert(o, value);
                }
            }
            _ if INPUT_BUFFER.contains(&o) || plain_word_mask(o).is_some() => {
                let mask = plain_word_mask(o).unwrap_or_else(|| input_buffer_mask(o));
                if value & !mask != 0 {
                    cx.fail(format!(
                        "input buffer word {o:#x} value {value:#x} sets bits outside its fields"
                    ));
                    return;
                }
                self.state.registers.insert(o, value);
            }
            _ if channel(o).is_some() => {
                let block = channel(o).unwrap();
                if o == block + 4 {
                    if value & 1 != 0 {
                        let Some(at) = cx.now().checked_add(self.latency_ticks) else {
                            cx.fail("sensor channel deadline overflow");
                            return;
                        };
                        self.state.channels.insert(block, at);
                        cx.schedule(at, CHANNEL_TOKEN | block);
                    } else {
                        self.state.channels.remove(&block);
                    }
                } else {
                    self.state.registers.insert(o, value);
                }
            }
            0x400 if self.unit_reset_ticks.is_some() => {
                if value > 1 {
                    cx.fail("invalid sensor unit reset");
                    return;
                }
                let deadline = if value == 0 {
                    let Some(at) = cx.now().checked_add(self.unit_reset_ticks.unwrap()) else {
                        cx.fail("sensor unit reset deadline overflow");
                        return;
                    };
                    cx.schedule(at, CHANNEL_TOKEN | 0x400);
                    Some(at)
                } else {
                    None
                };
                self.state.unit_reset_deadline = deadline;
                if value == 0 && self.unit_sequence.is_some() {
                    self.state.unit_sequence_deadline = None;
                    self.state
                        .registers
                        .retain(|offset, _| !(0x400..=0x42c).contains(offset));
                    self.unit_irq(cx);
                }
                self.state.registers.insert(o, value);
            }
            0x404 if self.unit_sequence.is_some() => {
                if value > 1 {
                    cx.fail("invalid sensor unit start");
                    return;
                }
                if value == 1 {
                    if self.reg(0x400) != 1 || self.state.unit_reset_deadline.is_some() {
                        cx.fail("sensor unit start before reset ready");
                        return;
                    }
                    if self.reg(0x40c) != 0 {
                        cx.fail("sensor unit continuous operation is unmodeled");
                        return;
                    }
                    let Some(at) = cx.now().checked_add(self.unit_sequence.unwrap().0) else {
                        cx.fail("sensor unit sequence deadline overflow");
                        return;
                    };
                    self.state.unit_sequence_deadline = Some(at);
                    cx.schedule(at, CHANNEL_TOKEN | 0x404);
                } else {
                    self.state.unit_sequence_deadline = None;
                }
                self.state.registers.insert(o, value);
            }
            0x408 if self.unit_sequence.is_some() => {
                if value > 1 {
                    cx.fail("invalid sensor unit stop");
                    return;
                }
                if value != 0 {
                    self.state.unit_sequence_deadline = None;
                    self.state.registers.insert(0x404, 0);
                }
                self.state.registers.insert(o, value);
            }
            0x424 | 0x428 if self.unit_sequence.is_some() => {
                if value > 1 {
                    cx.fail("invalid sensor unit interrupt control");
                    return;
                }
                if o == 0x424 {
                    self.state.registers.insert(0x42c, self.reg(0x42c) & !value);
                } else {
                    self.state.registers.insert(o, value);
                }
                self.unit_irq(cx);
            }
            0x42c if self.unit_sequence.is_some() => cx.fail("sensor unit status is read only"),
            UNIT_CONTROL if value == 0 && self.unit_reset_ticks.is_none() => {
                self.state.registers.insert(o, UNIT_STOPPED);
                if self.unit_irq.is_some() {
                    self.state.unit_deadline = None;
                    self.state.registers.remove(&UNIT_IRQ_STATUS);
                    self.drive_unit_irq(cx);
                }
            }
            UNIT_START if self.unit_irq.is_some() && value <= 1 => {
                if value == 1 {
                    let Some(at) = cx.now().checked_add(self.latency_ticks) else {
                        cx.fail("sensor unit deadline overflow");
                        return;
                    };
                    self.state.unit_deadline = Some(at);
                    cx.schedule(at, UNIT_TOKEN);
                } else {
                    self.state.unit_deadline = None;
                }
                self.state.registers.insert(o, value);
            }
            UNIT_IRQ_ENABLE if self.unit_irq.is_some() => {
                self.state.registers.insert(o, value);
                self.drive_unit_irq(cx);
            }
            UNIT_IRQ_STATUS if self.unit_irq.is_some() => {
                self.state.registers.insert(o, self.reg(o) & !value);
                self.drive_unit_irq(cx);
            }
            _ if unit_latch(o) => {
                if o == UNIT_RUN {
                    self.sensor.unit_run(value & 1 != 0);
                }
                self.state.registers.insert(o, value);
            }
            _ if self.retain_unmodeled && o < self.retain_limit => {
                self.state.registers.insert(o, value);
            }
            _ => cx.unmodeled(),
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        if token == self.state.generation || token & CHANNEL_TOKEN != 0 {
            self.advance(cx);
        }
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.next_completion()
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let now = cx.now();
        self.state.channels.retain(|_, at| *at > now);
        if self.state.unit_deadline.is_some_and(|at| at <= now) {
            self.state.unit_deadline = None;
            self.state
                .registers
                .insert(UNIT_IRQ_STATUS, UNIT_COMPLETION);
            self.drive_unit_irq(cx);
        }
        if self.state.unit_reset_deadline.is_some_and(|at| at <= now) {
            self.state.unit_reset_deadline = None;
            self.state.registers.insert(0x400, 1);
        }
        if self
            .state
            .unit_sequence_deadline
            .is_some_and(|at| at <= now)
        {
            self.state.unit_sequence_deadline = None;
            self.state.registers.insert(0x404, 0);
            self.state.registers.insert(0x42c, 1);
            self.unit_irq(cx);
        }
        if !self.state.deadline.is_some_and(|at| at <= cx.now()) {
            return;
        }
        self.state.deadline = None;
        let Some(packets) = self.state.pending.take() else {
            return;
        };
        let sensor_state = self.sensor.0.clone();
        let mut sensor = sensor_state.lock().unwrap();
        let mut wrote = false;
        for packet in packets {
            let address = u16::from_be_bytes([packet[1], packet[2]]);
            sensor.commands += 1;
            if packet[0] == 0x81 {
                sensor.registers.insert(address, packet[3]);
                sensor.writes += 1;
                wrote = true;
            } else {
                if let Some((gate, mask)) = self.sensor.2.read
                    && sensor.registers.get(&gate).copied().unwrap_or(0) & mask == 0
                {
                    cx.fail(format!(
                        "sensor read while register {gate:#x} gate is closed"
                    ));
                    return;
                }
                for (i, response) in self.state.response.iter_mut().enumerate() {
                    *response = u32::from(
                        sensor
                            .registers
                            .get(&address.wrapping_add(i as u16))
                            .copied()
                            .unwrap_or(0),
                    ) << 16;
                }
                sensor.reads += 1;
            }
        }
        self.state.registers.insert(0x204, 0);
        if wrote {
            let registers = sensor.registers.clone();
            drop(sensor);
            self.update_exposure(cx, &registers);
        }
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        let sensor = self.sensor.0.lock().unwrap();
        Checkpoint::encode(self.checkpoint_kind(), &(&self.state, &*sensor))
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let (state, _): (State, SensorState) = saved.decode(self.checkpoint_kind())?;
        if state.pending.is_some() != state.deadline.is_some() {
            return Err("sensor pending/deadline disagree".into());
        }
        if state.unit_deadline.is_some() && self.unit_irq.is_none() {
            return Err("sensor unit completion has no interrupt line".into());
        }
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        let (command, sensor): (State, SensorState) = saved.decode(self.checkpoint_kind())?;
        self.state = command;
        let mut sensor = sensor;
        self.sensor.program_exposure(&mut sensor, false);
        *self.sensor.0.lock().unwrap() = sensor;
        Ok(())
    }
    fn save(&self) -> Value {
        let mut saved = serde_json::json!({"command": self.state, "sensor": *self.sensor.0.lock().unwrap(), "command_latency_ticks": self.latency_ticks});
        if self.single_read_descriptor {
            saved["single_read_descriptor"] = Value::Bool(true);
        }
        if let Some(ticks) = self.unit_reset_ticks {
            saved["unit_reset_ticks"] = Value::from(ticks);
        }
        if let Some(sequence) = self.unit_sequence {
            saved["unit_sequence"] = serde_json::json!(sequence);
        }
        saved
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let sequence = value
            .get("unit_sequence")
            .map(|value| serde_json::from_value::<(u64, u32)>(value.clone()))
            .transpose()
            .map_err(|error| error.to_string())?;
        if self.unit_sequence != sequence {
            return Err("sensor unit sequence option differs from checkpoint".into());
        }
        if self.unit_reset_ticks != value.get("unit_reset_ticks").and_then(Value::as_u64) {
            return Err("sensor unit reset option differs from checkpoint".into());
        }
        let mode = match value.get("single_read_descriptor") {
            None => false,
            Some(Value::Bool(mode)) => *mode,
            _ => return Err("invalid sensor descriptor option".into()),
        };
        if self.single_read_descriptor != mode {
            return Err("sensor descriptor option differs from checkpoint".into());
        }
        let state: State = serde_json::from_value(value["command"].clone())
            .map_err(|e| format!("sensor command checkpoint: {e}"))?;
        let sensor = serde_json::from_value(value["sensor"].clone())
            .map_err(|e| format!("sensor checkpoint: {e}"))?;
        let latency = value["command_latency_ticks"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or("missing sensor command latency")?;
        if state.pending.is_some() != state.deadline.is_some() {
            return Err("sensor pending/deadline disagree".into());
        }
        if state.unit_deadline.is_some() && self.unit_irq.is_none() {
            return Err("sensor unit completion has no interrupt line".into());
        }
        self.state = state;
        let mut sensor: SensorState = sensor;
        self.sensor.program_exposure(&mut sensor, false);
        *self.sensor.0.lock().unwrap() = sensor;
        self.latency_ticks = latency;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    #[test]
    fn a_sensor_unit_completion_waits_for_its_deadline_and_acknowledgement() {
        let base = 0xfff6c000;
        let build = || {
            Command::new(base, Sensor::new(None, gates((0x59, 4))), 10)
                .unwrap()
                .with_unit_irq(104)
        };
        let mut unit = build();
        let mut host = RecordingHost::default();
        unit.write(
            &mut Cx::new(&mut host, 0, 0, 0),
            base + UNIT_IRQ_ENABLE,
            4,
            1,
        );
        unit.write(&mut Cx::new(&mut host, 0, 0, 0), base + UNIT_START, 4, 1);

        let mut restored = build();
        restored
            .restore_checkpoint(&unit.checkpoint().unwrap())
            .unwrap();
        host.now = 9;
        restored.event(&mut Cx::new(&mut host, 0, 0, 0), UNIT_TOKEN);
        assert_eq!(
            restored.read(&mut Cx::new(&mut host, 0, 0, 0), base + UNIT_IRQ_STATUS, 4),
            0
        );
        assert!(!host.irqs.contains(&(104, true)));

        host.now = 10;
        restored.event(&mut Cx::new(&mut host, 0, 0, 0), UNIT_TOKEN);
        assert_eq!(
            restored.read(&mut Cx::new(&mut host, 0, 0, 0), base + UNIT_IRQ_STATUS, 4),
            1
        );
        assert_eq!(host.irqs.last(), Some(&(104, true)));
        restored.write(
            &mut Cx::new(&mut host, 0, 0, 0),
            base + UNIT_IRQ_STATUS,
            4,
            1,
        );
        assert_eq!(
            restored.read(&mut Cx::new(&mut host, 0, 0, 0), base + UNIT_IRQ_STATUS, 4),
            0
        );
        assert_eq!(host.irqs.last(), Some(&(104, false)));
    }

    /// The register-0 bit-0 standby gate and a read gate on `read`.
    fn gates(read: (u16, u8)) -> super::super::sensor::Gates {
        super::super::sensor::Gates {
            read: Some(read),
            standby: Some((0, 1)),
        }
    }

    /// A declared readout 0 is not selected by a register 0x01 that was never written (its
    /// value before the firmware programs the sensor): frames keep the stand-in period.
    #[test]
    fn an_unwritten_readout_register_selects_no_declared_readout() {
        let sensor = Sensor::new(None, gates((0x59, 4))).with_frame_timing(FrameTiming {
            readout: 0,
            line_ticks: 5,
        });
        assert_eq!(sensor.frame_ticks(100), 100);
        sensor.note_frame_end(100);
        assert_eq!(sensor.next_frame_end(100), None);
        sensor.0.lock().unwrap().registers.insert(0x01, 0);
        assert_eq!(sensor.frame_ticks(100), 20);
    }

    /// With a generator timing, frames of the declared readout last the generator's lines of
    /// line clocks (low 16 bits of each word), once both are written; the still read-out
    /// (shutter line 0 or 1), another readout and an unwritten generator keep the stand-in.
    #[test]
    fn generator_timing_follows_the_programmed_lines_outside_the_still_readout() {
        let sensor = Sensor::new(None, gates((0x59, 4))).with_generator_timing(GeneratorTiming {
            readout: 0,
            shutter: 0x18,
            clock_hz: 4,
            ticks_per_second: 2,
        });
        let set = |register: u16, value: u8| {
            sensor.0.lock().unwrap().registers.insert(register, value);
        };
        set(0x01, 0);
        set(0x18, 0x40);
        assert_eq!(sensor.frame_ticks(100), 100);
        sensor.generator_write(0x194, 0x3_0010);
        sensor.generator_write(0x198, 0x7_0006);
        sensor.generator_write(0x19c, 0x1234);
        // 16 lines of 6 clocks at 4 Hz, in ticks of 2 a second.
        assert_eq!(sensor.frame_ticks(100), 48);
        sensor.note_frame_end(1_000);
        assert_eq!(sensor.next_frame_end(1_000), Some(1_048));
        set(0x18, 1);
        assert_eq!(sensor.frame_ticks(100), 100);
        set(0x19, 1);
        assert_eq!(sensor.frame_ticks(100), 48);
        set(0x01, 5);
        assert_eq!(sensor.frame_ticks(100), 100);
        sensor.note_frame_end(2_000);
        assert_eq!(sensor.next_frame_end(2_000), None);
        // Without a declared generator timing the words are not kept.
        let plain = Sensor::new(None, gates((0x59, 4)));
        plain.generator_write(0x194, 10);
        assert_eq!(plain.0.lock().unwrap().generator, None);
    }

    /// The X-T4 exposure law: a live frame exposes its readout's length less the shutter line,
    /// at the gain code's analog gain; another readout keeps the reference integration time. A
    /// shutter line of 0 or 1 once the sensor is programmed is the still read-out, exposed at
    /// a fixed fraction of the last live frame, and a restore recomputes the same exposure.
    #[test]
    fn exposure_law_follows_shutter_gain_and_the_still_readout() {
        let sensor = Sensor::new(None, Gates::default()).with_exposure_law(ExposureLaw {
            gain: 0x30,
            shutter: 0x18,
            readout: 0x48,
            readout_lines: vec![(7, 1547), (3, 1701)],
            reference_lines: 500,
            programmed: 0x02,
            still_relative: 0.15,
        });
        let program = |writes: &[(u16, u8)], remember: bool| {
            let mut state = sensor.0.lock().unwrap();
            for &(register, value) in writes {
                state.registers.insert(register, value);
            }
            let exposure = sensor.program_exposure(&mut state, remember);
            (exposure, state.still_readout)
        };
        // Not programmed yet: a zero shutter line is no still.
        assert!(!program(&[], true).1);
        // 1547 - 47 = 1500 lines, three references, at code 2048.
        let (live, still) = program(
            &[
                (0x02, 0x54),
                (0x03, 0x10),
                (0x48, 7),
                (0x18, 47),
                (0x30, 0),
                (0x31, 8),
            ],
            true,
        );
        assert!(!still);
        assert!((live.seconds / Exposure::REFERENCE.seconds - 3.).abs() < 1e-12);
        assert!((live.analog_gain - 4095. / 2047.).abs() < 1e-12);
        assert!((sensor.relative_exposure() - live.relative()).abs() < 1e-12);
        let (other, _) = program(&[(0x48, 5)], true);
        assert_eq!(other.seconds, Exposure::REFERENCE.seconds);
        program(&[(0x48, 7)], true);
        let (exposure, still) = program(&[(0x18, 1)], true);
        assert!(still && sensor.still_readout());
        assert!((exposure.relative() - live.relative() * 0.15).abs() < 1e-12);
        let mut saved = sensor.0.lock().unwrap().clone();
        *sensor.exposure().lock().unwrap() = Exposure::default();
        let restored = sensor.program_exposure(&mut saved, false);
        assert_eq!(restored, exposure);
    }

    /// Three exposures in three buffers (the X-T5 4.31 HDR): a reader finds the picture its
    /// input is in; an unknown input or another pitch gets the last picture. A new picture
    /// over an earlier buffer replaces it, and only the newest earlier pictures are kept.
    #[test]
    fn still_raw_at_finds_earlier_pictures() {
        let picture = |address| StillRaw {
            address,
            pitch: 0x3d80,
            width: 7776,
            lines: 5250,
            packed12: false,
            ..Default::default()
        };
        let sensor = Sensor::new(None, gates((0, 0)));
        for address in [0xbb00f6b0, 0x1_fb00f690, 0xb600f6a0] {
            sensor.0.lock().unwrap().record_still_raw(picture(address));
        }
        assert_eq!(
            sensor.still_raw_at(0xbb10d1e0, 0x3d80),
            Some(picture(0xbb00f6b0))
        );
        assert_eq!(
            sensor.still_raw_at(0x1_fb10d1c0, 0x3d80),
            Some(picture(0x1_fb00f690))
        );
        assert_eq!(
            sensor.still_raw_at(0xb610d1d0, 0x3d80),
            Some(picture(0xb600f6a0))
        );
        assert_eq!(
            sensor.still_raw_at(0x1_c34f5880, 0x3d60),
            Some(picture(0xb600f6a0))
        );
        assert_eq!(
            sensor.still_raw_at(0xbb10d1e0, 0x3d60),
            Some(picture(0xb600f6a0))
        );
        // A picture 0x1000 bytes into the first buffer replaces it.
        sensor
            .0
            .lock()
            .unwrap()
            .record_still_raw(picture(0xbb0106b0));
        assert_eq!(
            sensor.0.lock().unwrap().earlier_still_raws,
            vec![picture(0x1_fb00f690), picture(0xb600f6a0)]
        );
        for n in 0..10 {
            sensor
                .0
                .lock()
                .unwrap()
                .record_still_raw(picture(0x2_0000_0000 + n * 0x1000_0000));
        }
        let state = sensor.0.lock().unwrap();
        assert_eq!(state.earlier_still_raws.len(), EARLIER_STILL_RAWS);
        assert_eq!(
            state.earlier_still_raws[EARLIER_STILL_RAWS - 1],
            picture(0x2_8000_0000)
        );
    }
    /// Gain register writes set the shared exposure (gain 4095 / (4095 - code), first code);
    /// a snapshot restore recomputes it from the registers.
    #[test]
    fn gain_writes_set_the_sensor_exposure() {
        let sensor = Sensor::new(None, gates((0x59, 4)));
        let mut command = Command::new(0xff948000, sensor.clone(), 10).unwrap();
        // Code 0x800 on both pairs: 4095 / 2047 = 2.0005.
        let packets: Vec<u8> = [(0x38u16, 0x00u8), (0x39, 0x08), (0x3a, 0x00), (0x3b, 0x08)]
            .iter()
            .flat_map(|&(r, v)| [0x81, (r >> 8) as u8, r as u8, v, 0, 0, 0, 0])
            .collect();
        let mut host = RecordingHost {
            ram: packets.clone(),
            ram_base: 0x1000,
            ..Default::default()
        };
        assert_eq!(sensor.relative_exposure(), 1.);
        for (offset, value) in [
            (0x208, 0x10404),
            (0x20c, 0),
            (0x210, 0x1000),
            (0x218, 8),
            (0x204, 1),
        ] {
            command.write(
                &mut Cx::new(&mut host, 0, 0, 0),
                0xff948000 + offset,
                4,
                value,
            );
        }
        host.now = 1000;
        command.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(
            gain_codes(&sensor.0.lock().unwrap().registers),
            [0x800, 0x800]
        );
        assert!((sensor.relative_exposure() - 4095. / 2047.).abs() < 1e-9);
        assert_eq!(analog_gain(0), Some(1.));
        assert_eq!(analog_gain(4095), None);
        let saved = command.checkpoint().unwrap();
        *sensor.exposure().lock().unwrap() = Exposure::default();
        sensor.0.lock().unwrap().registers.insert(0x39, 0);
        command.restore_checkpoint(&saved).unwrap();
        assert!((sensor.relative_exposure() - 4095. / 2047.).abs() < 1e-9);
    }
    /// A 16-bit still frame holds optical black (1024) in its margins and the scene, at the
    /// active size, from the margin on; the exposure at the frame end scales the samples and
    /// stays with the picture.
    #[test]
    fn movie_raw_dma_packs_the_scene_at_the_programmed_pitch() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: Some([162, 163]),
                timing: [166, 164],
                line_stride: true,
                frame_start_pulse: None,
            }),
            gates((0x59, 4)),
        )
        .with_interleaved_raw12(bars);
        let address = 0x1_0000_0010;
        let mut host = RecordingHost {
            ram_base: address - 16,
            ram: vec![0xee; 0x400],
            ..Default::default()
        };
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        for (base, low) in [(0xc0, 16), (0x40, 44)] {
            for (offset, value) in [
                (0x04, 16),
                (0x08, 4),
                (0x0c, 1),
                (0x10, low),
                (0x18, 56),
                (0x1c, 5 << 16),
                (0x20, 1),
                (0x00, 1),
            ] {
                sensor.image_write(&mut cx, base + offset, value);
            }
        }
        sensor.frame(&mut cx, 1).unwrap();
        assert!(sensor.movie_raw_at(address, 28).is_none());
        sensor.frame_start(0);
        sensor.frame_start(1);
        sensor.frame(&mut cx, 0).unwrap();
        assert!(sensor.movie_raw_at(address, 28).is_none());
        sensor.frame(&mut cx, 1).unwrap();
        let lut = xtrans::Response::xt5(1.).mosaic_lut();
        let mut samples = [0; 4];
        let mut packed = [0; 3];
        xtrans::mosaic_line_with(&[235; 6], (0, 0), &mut samples, &lut);
        xtrans::pack12_line(&samples, &mut packed);
        assert_eq!(&host.ram[16..19], &packed);
        xtrans::mosaic_line_with(&[235; 6], (1, 0), &mut samples, &lut);
        xtrans::pack12_line(&samples, &mut packed);
        assert_eq!(&host.ram[44..47], &packed);
        assert_eq!(&host.ram[40..44], &[0xee; 4]);
        assert_eq!(&host.ram[0..16], &[0xee; 16]);
        assert_eq!(
            sensor.movie_raw_at(address + 28 + 3, 28),
            Some(StillRaw {
                address,
                pitch: 28,
                width: 16,
                lines: 8,
                packed12: true,
                ..Default::default()
            })
        );
        assert!(host.irqs.rev_find(163));
        assert!(host.irqs.rev_find(162));
    }
    #[test]
    fn the_still_channel_writes_optical_black_and_latches_the_exposure() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: Some([162, 163]),
                timing: [166, 164],
                line_stride: true,
                frame_start_pulse: None,
            }),
            gates((0x59, 4)),
        )
        .with_still_channel(StillChannel {
            channel: 1,
            sixteen_bit_codes: 1 << 5,
            scene: bars,
            optical_black: (6, 6),
        });
        let (width, lines, pitch) = (24usize, 18usize, 0x40usize);
        let mut host = RecordingHost {
            ram: vec![0x55; pitch * lines],
            ram_base: 0x2000_0000,
            ..Default::default()
        };
        let capture = |host: &mut RecordingHost| {
            for (offset, value) in [
                (0xdc, 5 << 16),
                (0xc4, width as u32),
                (0xc8, lines as u32),
                (0xcc, 0),
                (0xd0, 0x2000_0000),
                (0xd4, 0),
                (0xd8, pitch as u32),
                (0xe0, 2),
                (0xc0, 1),
            ] {
                sensor.image_write(&mut Cx::new(host, 0, 0, 0), offset, value);
            }
            sensor.frame_start(1);
            sensor.frame(&mut Cx::new(host, 0, 0, 0), 1).unwrap();
        };
        capture(&mut host);
        let sample = |host: &RecordingHost, y: usize, x: usize| {
            u16::from_le_bytes([host.ram[y * pitch + 2 * x], host.ram[y * pitch + 2 * x + 1]])
        };
        for y in 0..lines {
            for x in 0..width {
                let v = sample(&host, y, x);
                assert!(v <= xtrans::WHITE, "({x}, {y}) {v}");
                if y < 6 || x < 6 {
                    assert_eq!(v, xtrans::BLACK, "optical black ({x}, {y})");
                }
            }
        }
        // The active area starts with the scene's first pixel (white bar, sRGB 235) at site
        // (6, 6) = (0, 0): red.
        let lut = xtrans::Response::xt5(1.).mosaic_lut();
        assert_eq!(sample(&host, 6, 6), lut.0[0][235]);
        assert_eq!(sample(&host, 7, 6), lut.0[1][235]);
        assert_eq!(sensor.still_raw().unwrap().exposure, 1.);
        // Twice the exposure: twice the signal above black.
        *sensor.exposure().lock().unwrap() = Exposure {
            seconds: 1. / 125.,
            analog_gain: 2.,
        };
        let before = sample(&host, 7, 6) - xtrans::BLACK;
        capture(&mut host);
        let after = sample(&host, 7, 6) - xtrans::BLACK;
        assert!(after.abs_diff(2 * before) <= 1, "{before} -> {after}");
        assert_eq!(sensor.still_raw().unwrap().exposure, 2.);
        assert_eq!(sample(&host, 0, 0), xtrans::BLACK);
    }
    #[test]
    fn timing_input_causes_ack_without_granting_raw_dma_support() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: None,
                timing: [100, 102],
                line_stride: false,
                frame_start_pulse: None,
            }),
            gates((0x51, 8)),
        );
        let mut command = Command::new(0xfff6c000, sensor.clone(), 17).unwrap();
        let mut host = RecordingHost::default();
        command.write(&mut Cx::new(&mut host, 3, 0xabad, 0), 0xfff6c140, 4, 15);
        sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), true);
        assert!(host.irqs.iter().rev().find(|(i, _)| *i == 100).unwrap().1);
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 0, 0, 0), 0xfff6c144, 4),
            3
        );
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xfff6c144, 4, 3);
        assert!(!host.irqs.iter().rev().find(|(i, _)| *i == 100).unwrap().1);
        sensor.timing(&mut Cx::new(&mut host, 3, 0x1234, 0), false);
        assert!(host.irqs.iter().rev().find(|(i, _)| *i == 102).unwrap().1);
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 0, 0, 0), 0xfff6c144, 4),
            12
        );
        let saved = command.save();
        {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            command.write(&mut cx, 0xfff6c040, 4, 1);
            assert!(cx.is_unmodeled());
        }
        assert_eq!(command.save(), saved);
        assert!(host.ram.is_empty());
    }
    #[test]
    fn frame_start_pulse_is_an_edge_at_every_frame_start_without_enable_or_status() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: None,
                timing: [166, 164],
                line_stride: false,
                frame_start_pulse: Some(165),
            }),
            gates((0x59, 4)),
        );
        let mut host = RecordingHost::default();
        for _ in 0..2 {
            sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), true);
            sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), false);
        }
        let pulses: Vec<bool> = host
            .irqs
            .iter()
            .filter(|(line, _)| *line == 165)
            .map(|(_, level)| *level)
            .collect();
        // +0x140 is zero: the CCDTG lines stay low, the VD pulse still fires once per start.
        assert_eq!(pulses, [true, false, true, false]);
        assert!(
            host.irqs
                .iter()
                .filter(|(l, _)| *l != 165)
                .all(|(_, level)| !level)
        );
        assert_eq!(sensor.image_reg(0x144), 15);
    }
    #[test]
    fn raw_dma_transfers_exactly_the_frames_that_start_enabled() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: Some([97, 98]),
                timing: [102, 100],
                line_stride: false,
                frame_start_pulse: None,
            }),
            gates((0x59, 4)),
        );
        let mut host = RecordingHost {
            ram: vec![0x55; 0x10],
            ram_base: 0x1000,
            ..Default::default()
        };
        // A frame is under way when the channel is programmed and enabled.
        sensor.frame_start(0);
        for (offset, value) in [(0x40, 1), (0x44, 2), (0x48, 2), (0x50, 0x1000), (0x60, 1)] {
            sensor.image_write(&mut Cx::new(&mut host, 0, 0, 0), offset, value);
        }
        sensor.frame(&mut Cx::new(&mut host, 0, 0, 0), 0).unwrap();
        assert_eq!(host.ram, vec![0x55; 0x10]);
        assert_eq!(sensor.image_reg(0x64), 0);
        assert!(!host.irqs.iter().any(|(i, on)| *i == 97 && *on));
        // The next frame starts with the channel enabled; disabling it during
        // that frame stops the transfers after it, not the frame itself.
        sensor.frame_start(0);
        sensor.image_write(&mut Cx::new(&mut host, 0, 0, 0), 0x40, 0);
        sensor.frame(&mut Cx::new(&mut host, 0, 0, 0), 0).unwrap();
        assert_eq!(&host.ram[..4], &[0, 0, 31, 0]);
        assert_eq!(sensor.image_reg(0x64), 1);
        assert!(host.irqs.iter().rev().find(|(i, _)| *i == 97).unwrap().1);
        sensor.image_write(&mut Cx::new(&mut host, 0, 0, 0), 0x64, 1);
        host.ram.fill(0x55);
        sensor.frame_start(0);
        sensor.frame(&mut Cx::new(&mut host, 0, 0, 0), 0).unwrap();
        assert_eq!(host.ram, vec![0x55; 0x10]);
        assert_eq!(sensor.image_reg(0x64), 0);
    }
    /// The incremental ramp writes the same bytes as the per-sample formula it replaced.
    #[test]
    fn ramp_lines_match_the_per_sample_formula() {
        fn reference(width: u32, y: u32, frame: u64, packed12: bool) -> Vec<u8> {
            let sample =
                |x: u32| ((u64::from(x) * 31 + u64::from(y) * 17 + frame * 131) & 0x3fff) as u16;
            let mut bytes = Vec::new();
            if packed12 {
                for x in (0..width).step_by(2) {
                    let (a, b) = (sample(x) >> 2, sample(x + 1) >> 2);
                    bytes.extend_from_slice(&[
                        a as u8,
                        (a >> 8) as u8 | (b << 4) as u8,
                        (b >> 4) as u8,
                    ]);
                }
            } else {
                for x in 0..width {
                    bytes.extend_from_slice(&sample(x).to_le_bytes());
                }
            }
            bytes
        }
        for (width, y, frame) in [
            (2, 0, 0),
            (7776, 0, 0),
            (7776, 4371, 1799),
            (6308, 17, 123_456_789),
            (16386, 1, 3),
        ] {
            for packed12 in [false, true] {
                let expected = reference(width, y, frame, packed12);
                let mut line = vec![0xa5; expected.len()];
                ramp_line(y, frame, packed12, &mut line);
                assert_eq!(
                    line, expected,
                    "width {width} y {y} frame {frame} packed {packed12}"
                );
            }
        }
    }
    fn bars(_: &Cx<'_>) -> Arc<fujimod_emulator_imaging::frame::Scene> {
        Arc::new(fujimod_emulator_imaging::frame::Scene::Bars)
    }
    #[test]
    fn the_still_channel_writes_the_scene_once_per_programming_with_frame_interrupts() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: Some([162, 163]),
                timing: [166, 164],
                line_stride: false,
                frame_start_pulse: None,
            }),
            gates((0x59, 4)),
        )
        .with_still_channel(StillChannel {
            channel: 1,
            sixteen_bit_codes: 1 << 5,
            scene: bars,
            optical_black: (0, 0),
        });
        let mut host = RecordingHost {
            ram: vec![0x55; 0x200],
            ram_base: 0x1_0000_0000,
            ..Default::default()
        };
        let write = |host: &mut RecordingHost, offset, value| {
            sensor.image_write(&mut Cx::new(host, 0, 0, 0), offset, value)
        };
        let frame = |host: &mut RecordingHost| {
            sensor.frame_start(1);
            sensor.frame(&mut Cx::new(host, 0, 0, 0), 1)
        };
        // Live view: the channel is programmed and enabled, but its frame interrupts are off.
        // 16 samples x 8 lines at pitch 0x30, format code 5 (+0xc4 / +0xc8 carry start fields).
        for (offset, value) in [
            (0xdc, 5 << 16 | 0x10),
            (0xc4, 5 << 16 | 16),
            (0xc8, 7 << 16 | 8),
            (0xcc, 1),
            (0xd0, 0),
            (0xd8, 0x30),
            (0xc0, 1),
        ] {
            write(&mut host, offset, value);
        }
        for _ in 0..3 {
            frame(&mut host).unwrap();
        }
        assert_eq!(host.ram, vec![0x55; 0x200]);
        assert_eq!(sensor.image_reg(0xe4), 0);
        assert!(!host.irqs.rev_find(163));
        // The capture: 0x13522dc enables the frame interrupts (here bits 0..3).
        write(&mut host, 0xe0, 0xf);
        frame(&mut host).unwrap();
        // Bars: the first two pixels are white (235), so every site of them takes its sample
        // with the X-T5 response at the reference exposure (red and blue on line 0, green on
        // line 1).
        let lut = xtrans::Response::xt5(1.).mosaic_lut();
        let (mut white, mut white1) = ([0u8; 4], [0u8; 4]);
        xtrans::mosaic_line_with(&[235; 6], (0, 0), &mut white, &lut);
        xtrans::mosaic_line_with(&[235; 6], (1, 0), &mut white1, &lut);
        assert_ne!(white[..2], white[2..]);
        assert_eq!(white1[..2], white1[2..]);
        assert_eq!(&host.ram[..4], &white);
        assert_eq!(&host.ram[0x30..0x34], &white1);
        assert_eq!(&host.ram[0x20..0x30], &[0x55; 0x10]);
        assert_eq!(sensor.image_reg(0xe4), 2);
        assert!(host.irqs.rev_find(163));
        assert_eq!(
            sensor.still_raw(),
            Some(StillRaw {
                address: 0x1_0000_0000,
                pitch: 0x30,
                width: 16,
                lines: 8,
                packed12: false,
                ..Default::default()
            })
        );
        // The ISR clears bit 1 by writing 2. Later frames write nothing until +0xd0 is
        // programmed again.
        write(&mut host, 0xe4, 2);
        assert_eq!(sensor.image_reg(0xe4), 0);
        assert!(!host.irqs.rev_find(163));
        host.ram.fill(0x55);
        frame(&mut host).unwrap();
        assert_eq!(host.ram, vec![0x55; 0x200]);
        assert_eq!(sensor.image_reg(0xe4), 0);
        // With only bit 0 enabled, the done status is bit 0.
        write(&mut host, 0xe0, 1);
        write(&mut host, 0xd0, 0);
        frame(&mut host).unwrap();
        assert_eq!(&host.ram[..4], &white);
        assert_eq!(sensor.image_reg(0xe4), 1);
        // A pitch of 1.5 bytes a sample (0x18 for 16 samples) is packed 12-bit lines, whatever
        // the code: the top 12 bits of the 16-bit samples, two in three bytes, nothing past the
        // line.
        host.ram.fill(0x55);
        write(&mut host, 0xdc, 1 << 16);
        write(&mut host, 0xd8, 0x18);
        write(&mut host, 0xd0, 0);
        frame(&mut host).unwrap();
        let (mut packed, mut packed1) = ([0u8; 3], [0u8; 3]);
        fujimod_emulator_imaging::xtrans::pack12_line(&white, &mut packed);
        fujimod_emulator_imaging::xtrans::pack12_line(&white1, &mut packed1);
        assert_eq!(&host.ram[..3], &packed);
        assert_eq!(&host.ram[0x18..0x1b], &packed1);
        assert_eq!(&host.ram[0xc0..], &[0x55; 0x140]);
        assert_eq!(
            sensor.still_raw(),
            Some(StillRaw {
                address: 0x1_0000_0000,
                pitch: 0x18,
                width: 16,
                lines: 8,
                packed12: true,
                ..Default::default()
            })
        );
        // A pitch below 1.5 bytes a sample refuses.
        write(&mut host, 0xdc, 5 << 16);
        write(&mut host, 0xd8, 0x16);
        write(&mut host, 0xd0, 0);
        assert!(frame(&mut host).unwrap_err().contains("does not hold 16"));
        // An undecoded format code with a 16-bit pitch refuses.
        write(&mut host, 0xdc, 1 << 16);
        write(&mut host, 0xd8, 0x30);
        write(&mut host, 0xd0, 0);
        let error = frame(&mut host).unwrap_err();
        assert!(error.contains("format code 1"), "{error}");
    }
    #[test]
    fn interleaved_fields_fill_one_picture_with_the_second_destination_as_field_zero() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: Some([162, 163]),
                timing: [166, 164],
                line_stride: false,
                frame_start_pulse: None,
            }),
            gates((0x59, 4)),
        )
        .with_still_channel(StillChannel {
            channel: 1,
            sixteen_bit_codes: 1 << 5,
            scene: bars,
            optical_black: (0, 0),
        });
        // 16 samples are 24 packed bytes; picture line pitch 26, four fields, so field pitch 104.
        let mut host = RecordingHost {
            ram: vec![0x55; 0x400],
            ram_base: 0x1_0000_0000,
            ..Default::default()
        };
        let write = |host: &mut RecordingHost, offset, value| {
            sensor.image_write(&mut Cx::new(host, 0, 0, 0), offset, value)
        };
        let frame = |host: &mut RecordingHost| {
            sensor.frame_start(1);
            sensor.frame(&mut Cx::new(host, 0, 0, 0), 1)
        };
        for (offset, value) in [
            (0xdc, 5 << 16),
            (0xc4, 16),
            (0xc8, 2),
            (0xcc, 1),
            (0xd0, 0x1a),
            (0xd8, 0x68),
            (0xf8, 16),
            (0xfc, 2),
            (0x100, 1),
            (0x104, 0),
            (0x10c, 0x68),
            (0x110, 1),
            (0xe0, 0xf),
            (0xc0, 1),
        ] {
            write(&mut host, offset, value);
        }
        // Field 1 (first destination, one line past the second) and field 0 land in an
        // eight-line picture of 26-byte lines; both bits are reported.
        frame(&mut host).unwrap();
        let line = |host: &RecordingHost, y: usize| host.ram[y * 26..y * 26 + 24].to_vec();
        assert_ne!(line(&host, 0), vec![0x55; 24]);
        assert_ne!(line(&host, 1), vec![0x55; 24]);
        assert_eq!(line(&host, 2), vec![0x55; 24]);
        assert_eq!(line(&host, 3), vec![0x55; 24]);
        assert_ne!(line(&host, 4), vec![0x55; 24]);
        assert_ne!(line(&host, 5), vec![0x55; 24]);
        assert_eq!(line(&host, 6), vec![0x55; 24]);
        assert_eq!(sensor.image_reg(0xe4), 3);
        assert_eq!(
            sensor.still_raw(),
            Some(StillRaw {
                address: 0x1_0000_0000,
                pitch: 26,
                width: 16,
                lines: 8,
                packed12: true,
                ..Default::default()
            })
        );
        // Field 2 follows from the first destination's next address, with no second frame.
        write(&mut host, 0xe4, 3);
        write(&mut host, 0xd0, 0x34);
        frame(&mut host).unwrap();
        assert_ne!(line(&host, 2), vec![0x55; 24]);
        assert_eq!(sensor.image_reg(0xe4), 2);
    }
    trait RevFind {
        fn rev_find(&self, irq: u32) -> bool;
    }
    impl RevFind for Vec<(u32, bool)> {
        fn rev_find(&self, irq: u32) -> bool {
            self.iter()
                .rev()
                .find(|(i, _)| *i == irq)
                .is_some_and(|(_, on)| *on)
        }
    }
    #[test]
    fn a_scene_readout_fills_full_frames_and_records_them_while_strips_keep_the_ramp() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: Some([97, 98]),
                timing: [102, 100],
                line_stride: true,
                frame_start_pulse: None,
            }),
            gates((0x59, 4)),
        )
        .with_scene_readout(SceneReadout {
            scene: bars,
            optical_black: (6, 6),
            min_lines: 12,
            daylight: None,
        });
        let (width, pitch) = (24usize, 0x40usize);
        let mut host = RecordingHost {
            ram: vec![0x55; pitch * 18],
            ram_base: 0x1000,
            ..Default::default()
        };
        let frame = |host: &mut RecordingHost, lines: u32| {
            for (offset, value) in [
                (0x40, 1),
                (0x44, width as u32),
                (0x48, lines),
                (0x50, 0x1000),
                (0x58, pitch as u32),
                (0x60, 1),
            ] {
                sensor.image_write(&mut Cx::new(host, 0, 0, 0), offset, value);
            }
            sensor.frame_start(0);
            sensor.frame(&mut Cx::new(host, 0, 0, 0), 0).unwrap();
        };
        let sample = |host: &RecordingHost, y: usize, x: usize| {
            u16::from_le_bytes([host.ram[y * pitch + 2 * x], host.ram[y * pitch + 2 * x + 1]])
        };
        // A strip shorter than `min_lines` is the ramp, and no still picture.
        frame(&mut host, 4);
        assert_eq!(sample(&host, 0, 1), 31);
        assert!(sensor.still_raw().is_none());
        // A full frame: black margins, the scene from (6, 6) at site (0, 0), recorded.
        frame(&mut host, 18);
        let lut = xtrans::Response::xt5(1.).mosaic_lut();
        for y in 0..18 {
            for x in 0..width {
                if y < 6 || x < 6 {
                    assert_eq!(
                        sample(&host, y, x),
                        xtrans::BLACK,
                        "optical black ({x}, {y})"
                    );
                }
            }
        }
        assert_eq!(sample(&host, 6, 6), lut.0[0][235]);
        assert_eq!(sample(&host, 7, 6), lut.0[1][235]);
        let picture = sensor
            .still_raw_at(0x1000 + 7 * pitch as u64, pitch as u64)
            .unwrap();
        assert_eq!(
            (
                picture.address,
                picture.pitch,
                picture.width,
                picture.lines,
                picture.phase
            ),
            (0x1000, pitch as u64, width as u32, 18, (0, 0))
        );
        assert!(host.irqs.iter().rev().find(|(i, _)| *i == 97).unwrap().1);
    }
    #[test]
    fn raw_dma_line_stride_places_each_line_and_refuses_short_strides() {
        let sensor = Sensor::new(
            Some(ImageRoutes {
                dma: Some([97, 98]),
                timing: [102, 100],
                line_stride: true,
                frame_start_pulse: None,
            }),
            gates((0x59, 4)),
        );
        let mut host = RecordingHost {
            ram: vec![0x55; 0x40],
            ram_base: 0x1000,
            ..Default::default()
        };
        for (offset, value) in [
            (0x40, 1),
            (0x44, 4),
            (0x48, 2),
            (0x50, 0x1000),
            (0x58, 12),
            (0x60, 1),
        ] {
            sensor.image_write(&mut Cx::new(&mut host, 0, 0, 0), offset, value);
        }
        sensor.frame_start(0);
        sensor.frame(&mut Cx::new(&mut host, 0, 0, 0), 0).unwrap();
        assert_eq!(&host.ram[..8], &[0, 0, 31, 0, 62, 0, 93, 0]);
        assert_eq!(&host.ram[8..12], &[0x55; 4]);
        assert_eq!(&host.ram[12..14], &17u16.to_le_bytes());
        assert_eq!(&host.ram[20..22], &[0x55; 2]);
        assert!(host.irqs.iter().rev().find(|(i, _)| *i == 97).unwrap().1);
        // 1.5 bytes a sample: packed 12-bit, two samples in three bytes, nothing past the pitch.
        host.ram.fill(0x55);
        sensor.image_write(&mut Cx::new(&mut host, 0, 0, 0), 0x58, 6);
        sensor.frame_start(0);
        sensor.frame(&mut Cx::new(&mut host, 0, 0, 0), 0).unwrap();
        // Frame 1: samples 131, 162, 193, 224 -> 12-bit 32, 40, 48, 56.
        assert_eq!(&host.ram[..6], &[32, 0x80, 2, 48, 0x80, 3]);
        assert_eq!(&host.ram[12..14], &[0x55; 2]);
        sensor.image_write(&mut Cx::new(&mut host, 0, 0, 0), 0x58, 4);
        sensor.frame_start(0);
        assert!(sensor.frame(&mut Cx::new(&mut host, 0, 0, 0), 0).is_err());
    }
    #[test]
    fn packet_lists_read_gate_cancel_and_exact_deadline_are_program_independent() {
        fn experiment(cpu: usize, pc: u64, late: bool) -> Value {
            let sensor = Sensor::new(None, gates((0x51, 8)));
            let mut command = Command::new(0xfff6c000, sensor.clone(), 17).unwrap();
            let mut host = RecordingHost {
                ram_base: 0x1000,
                ram: vec![
                    0x81, 0, 0x51, 8, 0, 0, 0, 0, 0x81, 0, 0, 4, 0, 0, 0, 0, 0x81, 1, 0, 0xa5, 0,
                    0, 0, 0,
                ],
                ..Default::default()
            };
            for (offset, value) in [(0x208, 0x10403), (0x210, 0x1000), (0x218, 8), (0x204, 1)] {
                let mut cx = Cx::new(&mut host, cpu, pc, 0);
                command.write(&mut cx, 0xfff6c000 + offset, 4, value);
                assert!(cx.refusal().is_none());
            }
            let saved = command.save();
            assert_eq!(command.next_deadline(0), Some(51));
            host.now = 50;
            command.event(&mut Cx::new(&mut host, cpu, pc, 0), 1);
            assert_eq!(command.save(), saved);
            assert!(!sensor.streaming());
            // The transfer owns the submitted DMA packet bytes.
            host.ram.fill(0xff);
            host.now = if late { 1000 } else { 51 };
            command.event(&mut Cx::new(&mut host, cpu, pc, 0), 1);
            assert!(sensor.streaming());
            assert_eq!(sensor.0.lock().unwrap().commands, 3);
            host.ram[..8].copy_from_slice(&[0x82, 1, 0, 0, 0, 0, 0, 0]);
            for (offset, value) in [(0x208, 0x10401), (0x204, 1)] {
                command.write(
                    &mut Cx::new(&mut host, cpu, pc, 0),
                    0xfff6c000 + offset,
                    4,
                    value,
                );
            }
            host.now += 17;
            command.advance(&mut Cx::new(&mut host, cpu, pc, 0));
            assert_eq!(
                command.read(&mut Cx::new(&mut host, cpu, pc, 0), 0xfff6c240, 4),
                0xa50000
            );
            // Cancel a pending write; its old event cannot apply it.
            host.ram[..8].copy_from_slice(&[0x81, 1, 0, 0x99, 0, 0, 0, 0]);
            command.write(&mut Cx::new(&mut host, cpu, pc, 0), 0xfff6c204, 4, 1);
            command.write(&mut Cx::new(&mut host, cpu, pc, 0), 0xfff6c204, 4, 0);
            let saved = command.save();
            host.now += 17;
            command.event(&mut Cx::new(&mut host, cpu, pc, 0), 3);
            assert_eq!(command.save(), saved);
            assert_eq!(command.next_deadline(host.now), None);
            saved
        }
        let expected = experiment(0, 0, false);
        assert_eq!(experiment(3, 0xabad, true), expected);
    }
    #[test]
    fn a_sensor_without_a_read_gate_answers_a_read_with_no_register_written() {
        for (read, closed) in [(Some((0x59, 4)), true), (None, false)] {
            let sensor = Sensor::new(
                None,
                Gates {
                    read,
                    standby: Some((0, 1)),
                },
            );
            let mut command = Command::new(0xfff6c000, sensor, 17_000).unwrap();
            let mut host = RecordingHost {
                ram_base: 0x1000,
                ram: vec![0x82, 0, 0x10, 0, 0, 0, 0, 0],
                ..Default::default()
            };
            for (offset, value) in [(0x208, 0x10401), (0x210, 0x1000), (0x218, 8), (0x204, 1)] {
                command.write(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    0xfff6c000 + offset,
                    4,
                    value,
                );
            }
            host.now = 17_000;
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            command.advance(&mut cx);
            assert_eq!(cx.refusal().is_some(), closed, "read gate {read:?}");
        }
    }
    #[test]
    fn command_window_words_the_submit_never_reads_accept_writes_while_busy() {
        // X-T3 5.11: one core sets the one-bit field at +0x188 while another
        // polls the busy bit at +0x204, as an emulated SD card boot did.
        let sensor = Sensor::new(None, gates((0x59, 4)));
        let mut command = Command::new(0xfff6c000, sensor, 100_000).unwrap();
        let mut host = RecordingHost {
            ram_base: 0x1000,
            ram: vec![0x81, 0, 0x59, 4, 0, 0, 0, 0],
            ..Default::default()
        };
        let mut cx = Cx::new(&mut host, 2, 0, 0);
        for (o, v) in [(0x208, 0x10401), (0x210, 0x1000), (0x218, 8), (0x204, 1)] {
            command.write(&mut cx, 0xfff6c000 + o, 4, v);
        }
        command.write(&mut cx, 0xfff6c188, 4, 1);
        assert!(cx.refusal().is_none());
        assert_eq!(command.read(&mut cx, 0xfff6c204, 4), 1);
        command.write(&mut cx, 0xfff6c210, 4, 0x2000);
        assert!(cx.refusal().is_some());
    }
    #[test]
    fn dma_command_waits_for_guest_time_and_restores_pending_transport() {
        let sensor = Sensor::new(None, gates((0x59, 4)));
        let mut command = Command::new(0xff948000, sensor.clone(), 100_000).unwrap();
        let mut host = RecordingHost {
            ram_base: 0x1000,
            ram: vec![0x81, 0, 0x59, 4, 0, 0, 0, 0],
            ..Default::default()
        };
        {
            let mut cx = Cx::new(&mut host, 3, 0xabad, 0);
            for (o, v) in [(0x208, 0x10401), (0x210, 0x1000), (0x218, 8), (0x204, 1)] {
                command.write(&mut cx, 0xff948000 + o, 4, v);
            }
            assert!(cx.refusal().is_none());
        }
        let saved = command.save();
        let token = saved["command"]["generation"].as_u64().unwrap();
        host.now = 99_999;
        command.event(&mut Cx::new(&mut host, 0, 0, 0), token);
        assert_eq!(command.save(), saved);
        assert_eq!(sensor.0.lock().unwrap().writes, 0);
        command.restore(&saved).unwrap();
        host.now = 100_000;
        command.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(sensor.0.lock().unwrap().registers[&0x59], 4);
        assert_eq!(command.next_deadline(host.now), None);
        host.ram[0] = 0x82;
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948204, 4, 1);
        host.now = 200_000;
        command.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 0, 0, 0), 0xff948240, 4),
            4 << 16
        );
        assert_eq!(sensor.0.lock().unwrap().reads, 1);
    }
    #[test]
    fn asynchronous_single_command_start_bit_clears_on_virtual_time() {
        // X-T5 4.31: 0x2eb7678 sets format bit 31 for an asynchronous list,
        // programs the descriptor words through 0x1352510 (+0x21c first),
        // starts with +0x204 = 1 (0x1356750) and polls +0x204 bit 0
        // (0x1356788). The poll only ends when guest time passes the latency.
        let sensor = Sensor::new(None, gates((0x59, 4)));
        let mut command = Command::new(0xff948000, sensor.clone(), 1000).unwrap();
        let mut host = RecordingHost {
            ram_base: 0x1000,
            ram: vec![0x81, 0x12, 0x34, 0x5a, 0, 0, 0, 0],
            ..Default::default()
        };
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        for (o, v) in [
            (0x208, 0x8001_0401),
            (0x21c, 0),
            (0x20c, 0),
            (0x210, 0x1000),
            (0x214, 0),
            (0x218, 8),
            (0x204, 1),
        ] {
            command.write(&mut cx, 0xff948000 + o, 4, v);
        }
        assert!(cx.refusal().is_none());
        for _ in 0..3 {
            assert_eq!(command.read(&mut cx, 0xff948204, 4) & 1, 1);
        }
        assert_eq!(command.next_deadline(0), Some(1000));
        host.now = 999;
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), 0xff948204, 4),
            1
        );
        host.now = 1000;
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), 0xff948204, 4),
            0
        );
        assert_eq!(sensor.0.lock().unwrap().registers[&0x1234], 0x5a);
        // +0x220 sits below the eight response words; 0x13568a4 reads it, but
        // nothing establishes its meaning, so it stays unmodeled.
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        command.read(&mut cx, 0xff948220, 4);
        assert!(cx.is_unmodeled());
    }
    #[test]
    fn command_busy_projection_stops_at_each_due_completion() {
        let base = 0xfff6c000;
        let busy = base + 0x204;
        let mut command = Command::new(base, Sensor::new(None, gates((0x51, 8))), 17).unwrap();
        let mut host = RecordingHost {
            ram_base: 0x1000,
            ram: vec![0x81, 0, 0x51, 8, 0, 0, 0, 0, 0x81, 0, 0, 4, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(command.read_without_advance(busy, 4, 0), Some(0));
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        for (offset, value) in [
            (0x284, 1),
            (0x208, 0x10402),
            (0x210, 0x1000),
            (0x218, 8),
            (0x204, 1),
        ] {
            command.write(&mut cx, base + offset, 4, value);
            assert!(cx.refusal().is_none());
        }

        for (before, due, busy_after) in [(16, 17, 1), (33, 34, 0)] {
            let saved = command.save();
            host.now = before;
            let validity = command.projected_value_until(busy, 4).unwrap();
            assert_eq!(validity.before, due);
            assert_eq!(validity.countdown_expiry, None);
            assert_eq!(command.read_without_advance(busy, 4, before), Some(1));
            assert_eq!(command.read(&mut Cx::new(&mut host, 0, 0, 0), busy, 4), 1);
            assert_eq!(command.save(), saved);
            assert_eq!(command.read_without_advance(busy, 4, due), None);

            host.now = due;
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            assert_eq!(command.read(&mut cx, busy, 4), busy_after);
            assert!(cx.refusal().is_none());
        }
        assert_eq!(command.read_without_advance(busy, 4, 34), Some(0));
        assert_eq!(command.read_without_advance(busy, 2, 34), None);
        assert_eq!(command.read_without_advance(busy + 4, 4, 34), None);
    }
    #[test]
    fn trigger_channel_start_bit_clears_after_the_command_latency() {
        let sensor = Sensor::new(None, gates((0x51, 8)));
        let mut command = Command::new(0xfff6c000, sensor, 17).unwrap();
        let mut host = RecordingHost::default();
        let base = 0xfff6c000 + 0x2c0;
        command.write(&mut Cx::new(&mut host, 1, 0, 0), base + 8, 4, 0x100);
        command.write(&mut Cx::new(&mut host, 1, 0, 0), base + 4, 4, 1);
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), base + 4, 4),
            1
        );
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), base + 8, 4),
            0x100
        );
        let &(_, at, token) = host.events.last().unwrap();
        assert_eq!(at, 17);
        host.now = 16;
        command.event(&mut Cx::new(&mut host, 0, 0, 0), token);
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), base + 4, 4),
            1
        );
        host.now = 17;
        command.event(&mut Cx::new(&mut host, 0, 0, 0), token);
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), base + 4, 4),
            0
        );
        // Offsets past the six channel blocks stay unmodeled.
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        command.read(&mut cx, 0xfff6c000 + 0x430, 4);
        assert!(cx.is_unmodeled());
    }
    #[test]
    fn words_below_the_trigger_channels_are_retained_and_the_channels_stay_modeled() {
        let sensor = Sensor::new(None, gates((0x51, 8)));
        let mut command = Command::new(0xfff6c000, sensor, 17)
            .unwrap()
            .with_retained_words_and_channels();
        let mut host = RecordingHost::default();
        // A word between the response words and the channel blocks reads back.
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        command.write(&mut cx, 0xfff6c000 + 0x250, 4, 0x1234);
        assert!(!cx.is_unmodeled());
        assert_eq!(command.read(&mut cx, 0xfff6c000 + 0x250, 4), 0x1234);
        // X-T4 2.12 still exposure: mode 0x40100, zero count, start, poll.
        let base = 0xfff6c000 + 0x280;
        command.write(&mut Cx::new(&mut host, 1, 0, 0), base + 8, 4, 0x40100);
        command.write(&mut Cx::new(&mut host, 1, 0, 0), base + 0xc, 4, 0);
        command.write(&mut Cx::new(&mut host, 1, 0, 0), base + 4, 4, 1);
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), base + 4, 4),
            1
        );
        let &(_, at, token) = host.events.last().unwrap();
        host.now = at;
        command.event(&mut Cx::new(&mut host, 0, 0, 0), token);
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), base + 4, 4),
            0
        );
        assert_eq!(
            command.read(&mut Cx::new(&mut host, 1, 0, 0), base + 8, 4),
            0x40100
        );
    }
    #[test]
    fn input_buffer_words_store_their_fields_and_refuse_other_bits() {
        // X-T5 4.31: 0x1354dd8 writes 0x440 = 0x100101 (enable, mode 1, value
        // 0x10) then the seven 9-bit pairs; 0x1355760 reads them back.
        let sensor = Sensor::new(None, gates((0x59, 4)));
        let mut command = Command::new(0xff948000, sensor, 1000).unwrap();
        let mut host = RecordingHost::default();
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        for (o, v) in [
            (0x440, 0x0010_0101),
            (0x444, 0x01ff_0001),
            (0x45c, 0x0100_0000),
            (0x460, 0x7fff_0001),
        ] {
            command.write(&mut cx, 0xff948000 + o, 4, v);
            assert!(cx.refusal().is_none());
            assert_eq!(command.read(&mut cx, 0xff948000 + o, 4), v);
        }
        assert!(cx.refusal().is_none());
        assert_eq!(command.next_deadline(0), None);
        for (o, v) in [(0x440, 0x8000_0000), (0x440, 2), (0x444, 0x200)] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            command.write(&mut cx, 0xff948000 + o, 4, v);
            assert!(cx.refusal().is_some());
        }
        // The words around the two blocks stay unmodeled.
        for o in [0x43c, 0x488, 0x4c8, 0x4fc] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            command.read(&mut cx, 0xff948000 + o, 4);
            assert!(cx.is_unmodeled());
        }
    }
    #[test]
    fn input_buffer_size_and_flag_words_read_modify_write() {
        // X100VI 1.31: 0x143fa44 reads 0x480 or 0x4c0 and writes it back with bit 0 and bits 16 to
        // 26 replaced; 0x143fbec reads bits 0 and 1 of 0x484 and 0x4c4.
        let sensor = Sensor::new(None, gates((0x59, 4)));
        let mut command = Command::new(0xff948000, sensor, 1000).unwrap();
        let mut host = RecordingHost::default();
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        for o in [0x480, 0x484, 0x4c0, 0x4c4] {
            assert_eq!(command.read(&mut cx, 0xff948000 + o, 4), 0);
        }
        for (o, v) in [
            (0x480, 0x0400_0001),
            (0x4c0, 0x0040_0000),
            (0x484, 3),
            (0x4c4, 2),
        ] {
            command.write(&mut cx, 0xff948000 + o, 4, v);
            assert_eq!(command.read(&mut cx, 0xff948000 + o, 4), v);
        }
        assert!(cx.refusal().is_none());
        assert_eq!(command.next_deadline(0), None);
        for (o, v) in [(0x480, 0x0800_0000), (0x4c0, 2), (0x484, 4)] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            command.write(&mut cx, 0xff948000 + o, 4, v);
            assert!(cx.refusal().is_some());
        }
    }
    #[test]
    fn enable_word_at_0x120_is_a_plain_boolean_word() {
        // X100VI 1.31: 0x143e754 writes 0 or 1 once; 0x143e7b4 reads it once and keeps bit 0.
        let sensor = Sensor::new(None, gates((0x59, 4)));
        let mut command = Command::new(0xff948000, sensor, 1000).unwrap();
        let mut host = RecordingHost::default();
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        assert_eq!(command.read(&mut cx, 0xff948120, 4), 0);
        for v in [1, 0] {
            command.write(&mut cx, 0xff948120, 4, v);
            assert_eq!(command.read(&mut cx, 0xff948120, 4), v);
        }
        assert!(cx.refusal().is_none());
        assert_eq!(command.next_deadline(0), None);
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        command.write(&mut cx, 0xff948120, 4, 2);
        assert!(cx.refusal().is_some());
        for o in [0xff94811c, 0xff948124] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            command.write(&mut cx, o, 4, 0);
            assert!(cx.refusal().is_some());
        }
    }
    #[test]
    fn unit_configuration_words_latch() {
        let sensor = Sensor::new(None, gates((0x51, 8)));
        let mut command = Command::new(0xff948000, sensor, 17).unwrap();
        let mut host = RecordingHost::default();
        for (o, v) in [
            (0x400, 0),
            (0x400, 0x11),
            (0x42c, 0x22),
            (0x440, 0x0033_0001),
            (0x47c, 0x0044_0044),
            (0x480, 0x0400_0001),
            (0x4c0, 0x0010_0001),
        ] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            command.write(&mut cx, 0xff948000 + o, 4, v);
            assert!(cx.refusal().is_none() && !cx.is_unmodeled());
            assert_eq!(command.read(&mut cx, 0xff948000 + o, 4), v);
        }
        for o in [0x430, 0x4c8] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            command.read(&mut cx, 0xff948000 + o, 4);
            assert!(cx.is_unmodeled(), "{o:#x} read");
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            command.write(&mut cx, 0xff948000 + o, 4, 1);
            assert!(cx.is_unmodeled(), "{o:#x} write");
        }
    }

    #[test]
    fn unit_run_raises_the_done_interrupt_at_the_next_frame_start_once() {
        let routes = ImageRoutes {
            dma: None,
            timing: [166, 164],
            line_stride: false,
            frame_start_pulse: Some(165),
        };
        let sensor = Sensor::new(Some(routes), gates((0x51, 8))).with_unit_done_interrupt(168);
        let mut command = Command::new(0xff948000, sensor.clone(), 17).unwrap();
        let mut host = RecordingHost::default();
        let pulses = |host: &RecordingHost| -> Vec<bool> {
            host.irqs
                .iter()
                .filter(|(line, _)| *line == 168)
                .map(|(_, level)| *level)
                .collect()
        };
        // Frames without a run request raise nothing.
        sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), true);
        assert!(pulses(&host).is_empty());
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        command.write(&mut cx, 0xff948000 + UNIT_RUN, 4, 1);
        assert!(cx.refusal().is_none() && !cx.is_unmodeled());
        sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), false);
        assert!(pulses(&host).is_empty(), "only a frame start completes it");
        sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), true);
        assert_eq!(pulses(&host), [true, false]);
        sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), true);
        assert_eq!(pulses(&host), [true, false], "one edge per request");
        // A cleared run word withdraws the request.
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        command.write(&mut cx, 0xff948000 + UNIT_RUN, 4, 1);
        command.write(&mut cx, 0xff948000 + UNIT_RUN, 4, 0);
        sensor.timing(&mut Cx::new(&mut host, 0, 0, 0), true);
        assert_eq!(pulses(&host), [true, false]);
    }
    #[test]
    fn stopping_the_sensor_unit_acknowledges_before_it_can_be_reconfigured() {
        let sensor = Sensor::new(None, gates((0x51, 8)));
        let mut command = Command::new(0xff948000, sensor, 17).unwrap();
        let mut host = RecordingHost::default();
        let address = 0xff948400;
        let mut cx = Cx::new(&mut host, 1, 0, 0);
        command.write(&mut cx, address, 4, 0);
        assert!(cx.refusal().is_none());
        assert_eq!(command.read(&mut cx, address, 4), 1);
        command.write(&mut cx, address, 4, 0x10);
        assert!(cx.refusal().is_none());
        assert_eq!(command.read(&mut cx, address, 4), 0x10);
    }

    #[test]
    fn unit_reset_deadline_and_checkpoint_preserve_other_units() {
        let sensor = Sensor::new(None, gates((0x51, 8)));
        let mut command = Command::new(0xff948000, sensor.clone(), 17)
            .unwrap()
            .with_unit_reset(11)
            .unwrap();
        let mut host = RecordingHost {
            now: 100,
            ..Default::default()
        };
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.write(&mut cx, 0xff948404, 4, 0x42);
        command.write(&mut cx, 0xff948284, 4, 1);
        command.write(&mut cx, 0xff948400, 4, 0);
        assert_eq!(command.read(&mut cx, 0xff948400, 4), 0);
        assert!(cx.refusal().is_none());
        assert_eq!(command.next_deadline(100), Some(111));
        assert_eq!(command.read_without_advance(0xff948400, 4, 110), Some(0));
        assert_eq!(command.read_without_advance(0xff948400, 4, 111), None);
        let checkpoint = command.checkpoint().unwrap();
        let json = command.save();
        let mut restored = Command::new(0xff948000, sensor, 17)
            .unwrap()
            .with_unit_reset(11)
            .unwrap();
        restored.restore_checkpoint(&checkpoint).unwrap();
        host.now = 111;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        assert_eq!(restored.read(&mut cx, 0xff948400, 4), 1);
        assert_eq!(restored.read(&mut cx, 0xff948404, 4), 0x42);
        assert_eq!(restored.read(&mut cx, 0xff948284, 4), 1);
        assert_eq!(restored.next_deadline(111), Some(117));
        restored.restore(&json).unwrap();
        restored.event(&mut cx, CHANNEL_TOKEN | 0x400);
        assert_eq!(restored.read(&mut cx, 0xff948400, 4), 1);
        let mut plain = Command::new(0xff948000, restored.sensor.clone(), 17).unwrap();
        assert!(plain.restore_checkpoint(&checkpoint).is_err());
        assert!(plain.restore(&json).is_err());
    }

    #[test]
    fn unit_reset_restart_and_cancel_ignore_stale_events() {
        let sensor = Sensor::new(None, gates((0x51, 8)));
        let mut command = Command::new(0xff948000, sensor, 17)
            .unwrap()
            .with_unit_reset(11)
            .unwrap();
        let mut host = RecordingHost::default();
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948400, 4, 0);
        host.now = 5;
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948400, 4, 0);
        host.now = 11;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.event(&mut cx, CHANNEL_TOKEN | 0x400);
        assert_eq!(command.read(&mut cx, 0xff948400, 4), 0);
        assert_eq!(command.next_deadline(11), Some(16));
        command.write(&mut cx, 0xff948400, 4, 1);
        assert_eq!(command.next_deadline(11), None);
        host.now = 16;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.event(&mut cx, CHANNEL_TOKEN | 0x400);
        assert_eq!(command.read(&mut cx, 0xff948400, 4), 1);
        command.write(&mut cx, 0xff948400, 4, 2);
        assert!(cx.refusal().is_some());
        assert_eq!(command.next_deadline(16), None);
        host.now = u64::MAX;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.write(&mut cx, 0xff948400, 4, 0);
        assert!(cx.refusal().is_some());
        assert_eq!(command.next_deadline(u64::MAX), None);
    }

    #[test]
    fn finite_unit_sequence_latches_completion_until_acknowledged() {
        // X-T50 1.32: 0x33a261c installs IRQ 168, resets the unit,
        // acknowledges +0x424 and starts +0x404; 0x33a2500 masks and
        // acknowledges completion. All stimuli here are hardware accesses.
        let mut command = Command::new(0xff948000, Sensor::new(None, gates((0x51, 8))), 17)
            .unwrap()
            .with_unit_reset(2)
            .unwrap()
            .with_unit_sequence(11, 168)
            .unwrap();
        let mut host = RecordingHost::default();
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948400, 4, 0);
        host.now = 2;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.write(&mut cx, 0xff948424, 4, 1);
        command.write(&mut cx, 0xff948404, 4, 1);
        assert!(cx.refusal().is_none());
        assert_eq!(command.next_deadline(2), Some(13));
        command.write(&mut cx, 0xff948428, 4, 1);
        let snapshot = command.checkpoint().unwrap();
        host.now = 13;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.event(&mut cx, CHANNEL_TOKEN | 0x404);
        assert_eq!(command.read(&mut cx, 0xff948404, 4), 0);
        assert_eq!(command.read(&mut cx, 0xff94842c, 4), 1);
        assert!(!host.irq);
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948428, 4, 0);
        assert!(host.irq);
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948424, 4, 1);
        assert!(!host.irq);
        assert_eq!(command.reg(0x42c), 0);
        command.restore_checkpoint(&snapshot).unwrap();
        command.event(&mut Cx::new(&mut host, 0, 0, 0), CHANNEL_TOKEN | 0x404);
        assert_eq!(command.reg(0x42c), 1);
        assert!(!host.irq); // Mask survived restoration.
        let json = command.save();
        command.restore(&json).unwrap();
        assert_eq!(command.next_deadline(13), None);
    }

    #[test]
    fn unit_sequence_stop_and_reset_cancel_without_late_interrupts() {
        let mut command = Command::new(0xff948000, Sensor::new(None, gates((0x51, 8))), 17)
            .unwrap()
            .with_unit_reset(2)
            .unwrap()
            .with_unit_sequence(11, 168)
            .unwrap();
        let mut host = RecordingHost::default();
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948400, 4, 1);
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948404, 4, 1);
        host.now = 5;
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948408, 4, 1);
        host.now = 11;
        command.event(&mut Cx::new(&mut host, 0, 0, 0), CHANNEL_TOKEN | 0x404);
        assert_eq!(command.reg(0x42c), 0);
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948404, 4, 1);
        host.now = 12;
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948428, 4, 1);
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff948400, 4, 0);
        assert_eq!(command.reg(0x428), 0);
        host.now = 22;
        command.event(&mut Cx::new(&mut host, 0, 0, 0), CHANNEL_TOKEN | 0x404);
        assert_eq!(command.reg(0x400), 1);
        assert_eq!(command.reg(0x404), 0);
        assert_eq!(command.reg(0x42c), 0);
        assert!(!host.irqs.iter().any(|(_, level)| *level));
        assert_eq!(command.next_deadline(22), None);
    }

    #[test]
    fn unit_sequence_refuses_unready_continuous_and_overflowing_starts() {
        let mut command = Command::new(0xff948000, Sensor::new(None, gates((0x51, 8))), 17)
            .unwrap()
            .with_unit_reset(2)
            .unwrap()
            .with_unit_sequence(11, 168)
            .unwrap();
        let mut host = RecordingHost::default();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.write(&mut cx, 0xff948404, 4, 1);
        assert!(cx.refusal().is_some());
        assert_eq!(command.next_deadline(0), None);
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.write(&mut cx, 0xff948400, 4, 1);
        command.write(&mut cx, 0xff94840c, 4, 1);
        command.write(&mut cx, 0xff948404, 4, 1);
        assert!(cx.refusal().is_some());
        assert_eq!(command.next_deadline(0), None);
        command.write(&mut Cx::new(&mut host, 0, 0, 0), 0xff94840c, 4, 0);
        host.now = u64::MAX;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        command.write(&mut cx, 0xff948404, 4, 1);
        assert!(cx.refusal().is_some());
        assert_eq!(command.next_deadline(u64::MAX), None);
    }
}

#[cfg(test)]
mod single_descriptor_tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    fn fixture(selected: bool, packet: [u8; 8], format: u32) -> (Command, RecordingHost) {
        let sensor = Sensor::new(
            None,
            Gates {
                read: Some((0x33, 2)),
                standby: None,
            },
        );
        let command = Command::new(0x10000, sensor, 13).unwrap();
        let mut command = if selected {
            command.with_single_read_descriptor()
        } else {
            command
        };
        let host = RecordingHost {
            ram_base: 0x2000,
            ram: packet.to_vec(),
            ..Default::default()
        };
        for (offset, value) in [(0x208, format), (0x210, 0x2000), (0x218, 8)] {
            command.state.registers.insert(offset, value);
        }
        (command, host)
    }
    fn submit(command: &mut Command, host: &mut RecordingHost) -> Result<(), String> {
        command.submit(&mut Cx::new(host, 0, 0, 0))
    }
    #[test]
    fn selected_descriptor_keeps_gate_data_and_deadline() {
        for (gate_open, data) in [(false, 0x46), (true, 0x46), (true, 0xa7)] {
            let (mut command, mut host) = fixture(true, [0x82, 0, 0x12, 0, 0, 0, 0, 0], 0x30401);
            {
                let mut sensor = command.sensor.0.lock().unwrap();
                sensor.registers.insert(0x33, if gate_open { 2 } else { 0 });
                sensor.registers.insert(0x12, data);
            }
            submit(&mut command, &mut host).unwrap();
            assert_eq!(command.next_deadline(0), Some(13));
            host.now = 12;
            let before = command.save();
            command.advance(&mut Cx::new(&mut host, 0, 0, 0));
            assert_eq!(command.save(), before);
            host.now = 13;
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            command.advance(&mut cx);
            assert_eq!(cx.refusal().is_none(), gate_open);
            if gate_open {
                assert_eq!(command.read(&mut cx, 0x10240, 4), u64::from(data) << 16);
            }
        }
    }
    #[test]
    fn descriptor_and_packet_controls_preserve_standard_family() {
        let valid = [0x82, 0, 0x12, 0, 0, 0, 0, 0];
        let (mut default, mut host) = fixture(false, valid, 0x30401);
        assert!(submit(&mut default, &mut host).is_err());
        for format in [0x10401, 0x30401] {
            let (mut command, mut host) = fixture(true, valid, format);
            assert!(submit(&mut command, &mut host).is_ok());
        }
        for packet in [
            [0x81, 0, 0x12, 0, 0, 0, 0, 0],
            [0x82, 0, 0x12, 1, 0, 0, 0, 0],
        ] {
            let (mut command, mut host) = fixture(true, packet, 0x30401);
            assert!(submit(&mut command, &mut host).is_err());
            assert_eq!(command.next_deadline(0), None);
        }
        for (offset, value) in [
            (0x20c, 1),
            (0x210, 0x2001),
            (0x218, 16),
            (0x214, 1),
            (0x21c, 1),
            (0x208, 0x30402),
        ] {
            let (mut command, mut host) = fixture(true, valid, 0x30401);
            command.state.registers.insert(offset, value);
            assert!(
                submit(&mut command, &mut host).is_err(),
                "offset {offset:#x}"
            );
        }
    }
    #[test]
    fn checkpoint_options_are_bound_and_default_encoding_stays_omitted() {
        let packet = [0x82, 0, 0x12, 0, 0, 0, 0, 0];
        let (mut plain, _) = fixture(false, packet, 0x10401);
        let (mut selected, _) = fixture(true, packet, 0x30401);
        let p = plain.checkpoint().unwrap();
        let s = selected.checkpoint().unwrap();
        assert!(plain.save().get("single_read_descriptor").is_none());
        assert!(plain.restore_checkpoint(&s).is_err());
        assert!(selected.restore_checkpoint(&p).is_err());
        assert!(plain.restore(&selected.save()).is_err());
        assert!(selected.restore(&plain.save()).is_err());
        plain.restore_checkpoint(&p).unwrap();
        selected.restore_checkpoint(&s).unwrap();
    }
}
