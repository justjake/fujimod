//! X-Processor Pro hardware H.264 movie codec at 0xfffcc000 (GIC line 137).
//!
//! Models the two-segment Annex B ring-buffer stream engine proven by stock
//! X-Processor Pro firmware (`xt20-211` `0x155397c`/`0x1554e30`, `xt2-441`
//! `0x15ae53c`/`0x15af9f0`):
//! - Ring window: `+0x490` base1, `+0x494` size1, `+0x498` base2, `+0x49c` size2,
//!   `+0x4a4` config (bit 5 selects segment 0 vs 1).
//! - Geometry: `+0xe00` width, `+0xe04` height, `+0xe14` GOP.
//! - Control/status: `+0xc00` start (`0x0800` reset, `0x4000` decode session,
//!   `0x8000` encode start), `+0xc24` event enable, `+0xc28`/`+0xc2c` status,
//!   `+0xc30` write-1-to-clear ack, `+0x4fc` decode arm (`0x9000`) / done (`0x8000`).
//! - NAL output: `+0x4ac` byte offset within active segment, `+0xd88` low 16 bits
//!   and `+0xd8c` high 16 bits of the NAL bit count.

use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_image_codecs::h264::{self, Codec, Config, decode::Decoder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

pub const BASE: u64 = 0xfffc_c000;
pub const WINDOW: u64 = 0x1000;

const FRAME_SLOT_BASE: u64 = 0x400;
const WINDOW_BASE: u64 = 0x490;
const WINDOW_SIZE: u64 = 0x494;
const WINDOW_BASE2: u64 = 0x498;
const WINDOW_SIZE2: u64 = 0x49c;
const CONFIG_REG: u64 = 0x4a4;
const BIT_OFFSET: u64 = 0x4ac;
const DECODE_ARM: u64 = 0x4fc;

const START_REG: u64 = 0xc00;
const EVENT_ENABLE: u64 = 0xc24;
const STATUS: u64 = 0xc28;
const STATUS2: u64 = 0xc2c;
const ACK: u64 = 0xc30;

const BITS_LOW: u64 = 0xd88;
const BITS_HIGH: u64 = 0xd8c;

const WIDTH_REG: u64 = 0xe00;
const HEIGHT_REG: u64 = 0xe04;
const GOP_REG: u64 = 0xe14;
const DECODE_SLOT_REG: u64 = 0xfc0;

const START_RESET: u32 = 0x0800;
const START_STOP: u32 = 0x2000;
const START_DECODE: u32 = 0x4000;
const START_ENCODE: u32 = 0x8000;

const STATUS_WINDOW1_END: u32 = 1 << 9;
const STATUS_WINDOW2_END: u32 = 1 << 10;
const STATUS_DECODE_DONE: u32 = 1 << 11;
const STATUS_NAL_READY: u32 = 1 << 12;
const STATUS_STOP_DONE: u32 = 1 << 15;

const DECODE_DONE_BIT: u32 = 0x8000;
const DECODE_ARM_BIT: u32 = 0x1000;

const NAL_BURST_TICKS: u64 = 20_000;
const DECODE_TICKS: u64 = 200_000;

#[derive(Clone, Default, Serialize, Deserialize)]
struct SavedState {
    words: BTreeMap<u64, u32>,
    status: u32,
    irq: bool,
    encoding: bool,
    decoding: bool,
    frame_index: u32,
    write_segment: u8,
    write_offset: u32,
    next_frame_at: Option<u64>,
    next_nal_at: Option<u64>,
    stop_done_at: Option<u64>,
    decode_done_at: Option<u64>,
    decode_done_bit: bool,
    queued_nals: VecDeque<Vec<u8>>,
    nals_emitted: u64,
    frames_encoded: u64,
    frames_decoded: u64,
    parameter_sets: Vec<u8>,
    #[serde(default)]
    decode_read_offset: u32,
    #[serde(default)]
    decode_slot: u8,
    #[serde(default)]
    decode_width: u32,
    #[serde(default)]
    decode_height: u32,
    #[serde(default)]
    decode_last_addr: u32,
}

pub struct MovieCodec {
    base: u64,
    irq: u32,
    frame_ticks: u64,
    state: SavedState,
    codec: Option<Codec>,
    codec_config: Option<Config>,
    decoder: Option<Decoder>,
}

impl MovieCodec {
    pub fn new(base: u64, irq: u32, frame_ticks: u64) -> Result<Self, String> {
        if base & 0xfff != 0 || !(32..512).contains(&irq) || frame_ticks == 0 {
            return Err("Invalid X-Processor Pro movie codec".into());
        }
        Ok(Self {
            base,
            irq,
            frame_ticks,
            state: SavedState::default(),
            codec: None,
            codec_config: None,
            decoder: None,
        })
    }

    fn word(&self, offset: u64) -> u32 {
        self.state.words.get(&offset).copied().unwrap_or(0)
    }

    fn set_word(&mut self, offset: u64, value: u32) {
        if value == 0 {
            self.state.words.remove(&offset);
        } else {
            self.state.words.insert(offset, value);
        }
    }

    fn update_irq(&mut self, cx: &mut Cx<'_>) {
        let enable = self.word(EVENT_ENABLE);
        let active = (self.state.status & enable) != 0;
        if active != self.state.irq {
            self.state.irq = active;
            cx.set_irq(self.irq, active);
        }
    }

    fn reset_session(&mut self, cx: &mut Cx<'_>) {
        self.state.encoding = false;
        self.state.decoding = false;
        self.state.frame_index = 0;
        self.state.write_segment = 0;
        self.state.write_offset = 0;
        self.state.next_frame_at = None;
        self.state.next_nal_at = None;
        self.state.stop_done_at = None;
        self.state.decode_done_at = None;
        self.state.decode_done_bit = false;
        self.state.queued_nals.clear();
        self.state.status = 0;
        self.state.parameter_sets.clear();
        self.state.decode_read_offset = 0;
        self.state.decode_slot = 0;
        self.set_word(BIT_OFFSET, 0);
        self.set_word(DECODE_SLOT_REG, 0);
        self.codec = None;
        self.codec_config = None;
        self.decoder = None;
        self.update_irq(cx);
    }

    fn encode_config(&self) -> Config {
        let w = self.word(WIDTH_REG);
        let h = self.word(HEIGHT_REG);
        let width = if (16..=4096).contains(&w) && w.is_multiple_of(16) {
            w as usize
        } else {
            1920
        };
        let height = if (16..=2160).contains(&h) && h.is_multiple_of(16) {
            h as usize
        } else {
            1088
        };
        let g = self.word(GOP_REG);
        let gop = if (1..=300).contains(&g) { g as usize } else { 60 };
        Config {
            width,
            height,
            frames_per_second: 60,
            bitrate: 16_000_000,
            max_qp: 32,
            gop,
            level_idc: 42,
        }
    }

    fn synthesize_frame_i420(width: usize, height: usize, frame_index: u32) -> Vec<u8> {
        let y_len = width * height;
        let uv_len = (width / 2) * (height / 2);
        let mut buf = vec![128u8; y_len + uv_len * 2];
        // Simple moving color bars + luma ramp (BT.601 limited range 16..235).
        let shift = (frame_index as usize * 16) % width;
        let bar_w = (width / 8).max(1);
        let luma = [235u8, 210, 170, 145, 106, 81, 41, 16];
        let mut row = vec![16u8; width];
        for (x, px) in row.iter_mut().enumerate() {
            let sx = (x + shift) % width;
            *px = luma[(sx / bar_w).min(7)];
        }
        for y in 0..height {
            buf[y * width..(y + 1) * width].copy_from_slice(&row);
        }
        buf
    }

    fn encode_next_frame(&mut self) -> Result<(), String> {
        let config = self.encode_config();
        if self.codec.is_none() || self.codec_config != Some(config) {
            self.codec = Some(Codec::new(h264::Backend::Software, config, &[])?);
            self.codec_config = Some(config);
            self.state.parameter_sets.clear();
        }
        let planar = Self::synthesize_frame_i420(config.width, config.height, self.state.frame_index);
        let encoded = self.codec.as_mut().unwrap().encode(config, &planar)?;
        let (payload, parameters) = h264::transport_frame(&encoded, &self.state.parameter_sets)?;
        if self.state.parameter_sets.is_empty() && !parameters.is_empty() {
            self.state.parameter_sets = parameters;
        }
        // Deliver the whole frame's Annex B payload in one IRQ: the stock codec ISR
        // (0x15ae7a0..0x15ae92c) loops over SPS (7) / PPS (8) and stops at the picture
        // NAL (1 or 5), then invokes the MOV writer callback (0x15aea30).
        if !payload.is_empty() {
            self.state.queued_nals.push_back(payload);
        }
        self.state.frame_index = self.state.frame_index.wrapping_add(1);
        self.state.frames_encoded += 1;
        Ok(())
    }

    fn deliver_one_nal(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        let Some(mut nal) = self.state.queued_nals.pop_front() else {
            return Ok(());
        };
        let base1 = self.word(WINDOW_BASE);
        let size1 = self.word(WINDOW_SIZE) & 0x0fff_ffff;
        let base2 = self.word(WINDOW_BASE2);
        let size2 = self.word(WINDOW_SIZE2) & 0x0fff_ffff;
        if base1 == 0 || size1 == 0 {
            return Ok(());
        }
        // Pad NAL to 64-byte alignment as expected by the stock MOV writer copy engine.
        let aligned_len = (nal.len() + 63) & !63;
        nal.resize(aligned_len, 0);

        let (_seg_base, seg_size) = if self.state.write_segment == 0 || base2 == 0 || size2 == 0 {
            self.state.write_segment = 0;
            (base1, size1)
        } else {
            (base2, size2)
        };

        // If this NAL would cross the end of the current segment, switch segments cleanly
        // (avoids split-NAL boundary while keeping both segments valid).
        let mut boundary_bit = 0u32;
        if self.state.write_offset.saturating_add(aligned_len as u32) > seg_size {
            boundary_bit = if self.state.write_segment == 0 {
                STATUS_WINDOW1_END
            } else {
                STATUS_WINDOW2_END
            };
            self.state.write_segment = if self.state.write_segment == 0 && base2 != 0 && size2 != 0
            {
                1
            } else {
                0
            };
            self.state.write_offset = 0;
        }
        let (dest_base, _) = if self.state.write_segment == 0 {
            (base1, size1)
        } else {
            (base2, size2)
        };
        let offset = self.state.write_offset;
        let dest = u64::from(dest_base) + u64::from(offset);
        cx.ram_write(dest, &nal)
            .map_err(|e| format!("Movie codec NAL write outside RAM ({dest:#x}): {e}"))?;

        // Update segment bit (bit 5 of +0x4a4), byte offset (+0x4ac), and bit count (+0xd88/+0xd8c).
        let mut cfg = self.word(CONFIG_REG);
        if self.state.write_segment == 1 {
            cfg |= 1 << 5;
        } else {
            cfg &= !(1 << 5);
        }
        self.set_word(CONFIG_REG, cfg);
        let end_offset = offset.wrapping_add(aligned_len as u32);
        self.set_word(BIT_OFFSET, end_offset);
        let bits = (aligned_len as u64) * 8;
        self.set_word(BITS_LOW, (bits & 0xffff) as u32);
        self.set_word(BITS_HIGH, ((bits >> 16) & 0xffff) as u32);

        self.state.write_offset = end_offset;
        self.state.nals_emitted += 1;
        let _ = boundary_bit;
        self.state.status |= STATUS_NAL_READY;
        self.update_irq(cx);
        Ok(())
    }

    fn decode_next_frame(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        let base1 = self.word(WINDOW_BASE);
        let size1 = self.word(WINDOW_SIZE) & 0x0fff_ffff;
        if base1 == 0 || size1 == 0 {
            return Ok(());
        }
        let off = self.state.decode_read_offset % size1;
        let max_read = (size1 - off).min(1_048_576) as usize;
        let mut window = cx
            .ram_bytes(u64::from(base1) + u64::from(off), max_read)
            .map_err(|e| format!("Movie codec decode read failed: {e}"))?;
        if max_read < 262_144 && off > 0 {
            let wrap = (off as usize).min(262_144);
            if let Ok(tail) = cx.ram_bytes(u64::from(base1), wrap) {
                window.extend_from_slice(&tail);
            }
        }
        // Skip any alignment zero padding before the Annex B start code.
        let mut skip = 0usize;
        while skip + 3 < window.len()
            && !(window[skip] == 0
                && window[skip + 1] == 0
                && (window[skip + 2] == 1
                    || (window[skip + 2] == 0 && window[skip + 3] == 1)))
        {
            skip += 1;
        }
        if skip + 4 <= window.len()
            && let Ok((used, _is_idr)) = h264::decode::access_unit(&window[skip..])
        {
            if self.decoder.is_none() {
                self.decoder = Some(Decoder::new(&[])?);
            }
            if let Ok(pic) = self
                .decoder
                .as_mut()
                .unwrap()
                .decode(&window[skip..skip + used])
            {
                let mut slots = [0u32; 4];
                let mut slot_count = 0usize;
                for i in 0..4 {
                    let addr = self.word(FRAME_SLOT_BASE + (i as u64) * 4);
                    if addr != 0 {
                        slots[slot_count] = addr;
                        slot_count += 1;
                    }
                }
                if slot_count > 0 {
                    let slot = usize::from(self.state.decode_slot) % slot_count;
                    let dest = slots[slot];
                    let _ = cx.ram_write(u64::from(dest), &pic.i420);
                    self.set_word(DECODE_SLOT_REG, slot as u32);
                    self.state.decode_slot = self.state.decode_slot.wrapping_add(1);
                    self.state.decode_width = pic.sequence.width as u32;
                    self.state.decode_height = pic.sequence.height as u32;
                    self.state.decode_last_addr = dest;
                }
            }
            let total = (skip + used) as u32;
            let next_off = (off.wrapping_add(total)) % size1;
            self.state.decode_read_offset = next_off;
            self.set_word(BIT_OFFSET, next_off);
            let cfg = self.word(CONFIG_REG) & !(1 << 5);
            self.set_word(CONFIG_REG, cfg);
        }
        Ok(())
    }
}

impl Device for MovieCodec {
    fn name(&self) -> &'static str {
        "xpp-movie-codec"
    }

    fn read(&mut self, _cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let offset = address - self.base;
        let word = match offset & !3 {
            STATUS | STATUS2 => self.state.status,
            DECODE_ARM => {
                let mut v = self.word(DECODE_ARM) & !DECODE_DONE_BIT;
                if self.state.decode_done_bit {
                    v |= DECODE_DONE_BIT;
                }
                v
            }
            w => self.word(w),
        };
        let shift = (offset & 3) * 8;
        let mask = match size {
            1 => 0xff,
            2 => 0xffff,
            4 => 0xffff_ffff,
            _ => 0xffff_ffff,
        };
        u64::from((word >> shift) & mask)
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let offset = address - self.base;
        let word_off = offset & !3;
        let shift = (offset & 3) * 8;
        let mask = match size {
            1 => 0xffu32,
            2 => 0xffffu32,
            _ => 0xffff_ffffu32,
        };
        let old = self.word(word_off);
        let merged = (old & !(mask << shift)) | (((value as u32) & mask) << shift);
        self.set_word(word_off, merged);

        match word_off {
            START_REG => {
                if merged & START_RESET != 0 {
                    self.reset_session(cx);
                } else if merged & START_ENCODE != 0 {
                    self.state.encoding = true;
                    self.state.decoding = false;
                    self.state.next_frame_at = Some(cx.now().saturating_add(self.frame_ticks));
                } else if merged & START_DECODE != 0 {
                    self.state.decoding = true;
                    self.state.encoding = false;
                    self.state.decode_done_bit = false;
                    self.state.decode_done_at = Some(cx.now().saturating_add(DECODE_TICKS));
                } else if merged & START_STOP != 0 {
                    self.state.encoding = false;
                    self.state.next_frame_at = None;
                    self.state.next_nal_at = None;
                    self.state.queued_nals.clear();
                    self.state.stop_done_at = Some(cx.now().saturating_add(NAL_BURST_TICKS));
                }
            }
            ACK => {
                self.state.status &= !merged;
                self.update_irq(cx);
                // If more NALs are queued for this frame, schedule the next one promptly.
                if (self.state.status & STATUS_NAL_READY) == 0
                    && !self.state.queued_nals.is_empty()
                    && self.state.next_nal_at.is_none()
                {
                    self.state.next_nal_at = Some(cx.now().saturating_add(NAL_BURST_TICKS));
                }
            }
            EVENT_ENABLE => {
                self.update_irq(cx);
            }
            DECODE_ARM => {
                if merged & DECODE_ARM_BIT != 0 {
                    self.state.decode_done_bit = false;
                    self.state.decode_done_at = Some(cx.now().saturating_add(DECODE_TICKS));
                }
            }
            _ => {}
        }
    }

    fn advance(&mut self, cx: &mut Cx<'_>) {
        let now = cx.now();
        if self.state.stop_done_at.is_some_and(|at| now >= at) {
            self.state.stop_done_at = None;
            self.state.status |= STATUS_STOP_DONE;
            self.update_irq(cx);
        }
        if self.state.decode_done_at.is_some_and(|at| now >= at) {
            self.state.decode_done_at = None;
            if let Err(e) = self.decode_next_frame(cx) {
                cx.fail(e);
                return;
            }
            self.state.decode_done_bit = true;
            self.state.frames_decoded += 1;
            self.state.status |= STATUS_DECODE_DONE;
            self.update_irq(cx);
        }
        if self.state.next_nal_at.is_some_and(|at| now >= at) {
            self.state.next_nal_at = None;
            if (self.state.status & STATUS_NAL_READY) == 0 {
                if let Err(e) = self.deliver_one_nal(cx) {
                    cx.fail(e);
                    return;
                }
            }
        }
        if self.state.encoding && self.state.next_frame_at.is_some_and(|at| now >= at) {
            self.state.next_frame_at = Some(now.saturating_add(self.frame_ticks));
            if self.state.queued_nals.is_empty() {
                if let Err(e) = self.encode_next_frame() {
                    cx.fail(e);
                    return;
                }
            }
            if (self.state.status & STATUS_NAL_READY) == 0 && self.state.next_nal_at.is_none() {
                if let Err(e) = self.deliver_one_nal(cx) {
                    cx.fail(e);
                }
            }
        }
    }

    fn next_deadline(&self, _now: u64) -> Option<u64> {
        [
            self.state.next_frame_at,
            self.state.next_nal_at,
            self.state.stop_done_at,
            self.state.decode_done_at,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn save(&self) -> Value {
        json!({
            "state": self.state,
        })
    }

    fn restore(&mut self, value: &Value) -> Result<(), String> {
        let state: SavedState =
            serde_json::from_value(value["state"].clone()).map_err(|e| e.to_string())?;
        self.state = state;
        self.codec = None;
        self.codec_config = None;
        self.decoder = None;
        Ok(())
    }

    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &self.state)
    }

    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        if !saved.children().is_empty() || !saved.blobs().is_empty() {
            return Err("Movie codec checkpoint parts differ".into());
        }
        let _: SavedState = saved.decode(self.name())?;
        Ok(())
    }

    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        self.state = saved.decode(self.name())?;
        self.codec = None;
        self.codec_config = None;
        self.decoder = None;
        Ok(())
    }

    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.checkpoint()?.state())
    }
}
