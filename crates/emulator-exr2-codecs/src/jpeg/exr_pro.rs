//! EXR Pro (X-Pro1 3.82) JPEG codec at one register page and its two DMA
//! channels at another.
//!
//! Codec page: quantization tables at +0x400 (luma), +0x500 and +0x600
//! (chroma) as 64 words in natural order, Huffman tables at +0x800/+0x880
//! (luma DC/AC) and +0xc00/+0xc80 (chroma DC/AC) as one word per byte (16
//! counts, then values), the restart interval in +0x14/+0x18, the height in
//! +0x1c/+0x20 and the width in +0x24/+0x28 (high byte, low byte). Setting
//! +0x6c bit 7 starts an encode, +0x6c bit 2 resets, +0x6c bit 8 reads busy.
//! The stream size reads as +0x2c << 16 | +0x30 << 8 | +0x34 and +0x40 bits
//! 0..3 as the error code (0, none).
//!
//! DMA page, channel n at +0x80 n: +0x04 bit 0 arms the channel (reads clear),
//! +0x08 bit 0 is its completion (write 1 to +0x0c acknowledges), +0x10 bits
//! 0..1 read idle and bit 2 reports a stop at the transfer limit, +0x20 bits
//! 12..13 are the mode (1 linear, 2 blocks), +0x24 the address and +0x28 the
//! byte count, which reads back as the bytes still to move once the channel
//! has run. Channel 0 reads the packed 4:2:2 source (Y0 Y1 Cb Cr) in blocks:
//! +0x2c + 1 lines of a block, +0x30 + 1 blocks a row, +0x34 the gap after a
//! line, +0x38 the step after a block and +0x3c the step after a row (28-bit
//! signed). Channel 1 writes the stream linearly to its address, bounded by
//! its count.
//!
//! An encode emits SOI, then the shared baseline kernel's DHT..EOI. The
//! uploaded Huffman tables must be T.81 Annex K's and both chroma quantization
//! tables equal; other configurations refuse. When the stream exceeds channel
//! 1's count the codec stops: channel 1 completes with bit 2 of its +0x10
//! set, its count reads 0, the codec reports the bytes written and channel 0
//! reports the input left in proportion to the stream not written (declared;
//! the hardware's stopping point is not measured). Timing is declared.
use fujimod_emulator_devices::exr2::irq_routes::Irq;
use fujimod_emulator_devices::{Cx, Device};
use fujimod_emulator_image_codecs::jpeg::tables::{
    AC_CHROMA_BITS, AC_CHROMA_VALUES, AC_LUMA_BITS, AC_LUMA_VALUES, DC_CHROMA_BITS,
    DC_CHROMA_VALUES, DC_LUMA_BITS, DC_LUMA_VALUES, ZIGZAG,
};
use fujimod_emulator_image_codecs::jpeg::{Codec, OUTPUT_OVERFLOW};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PAGE: u64 = 0x1000;
const CHANNEL: u32 = 0x80;
/// The codec configuration words the still path writes; others refuse.
const SAMPLING: u32 = 0x24;
const SCAN: u32 = 0x3c;
const MAX_STREAM: usize = 64 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub codec_base: u64,
    pub dma_base: u64,
    pub codec_irq: Irq,
    pub dma_irq: Irq,
    /// Ticks from a start to its completion (declared, not measured).
    pub completion_ticks: u64,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct State {
    codec: BTreeMap<u32, u32>,
    dma: BTreeMap<u32, u32>,
    /// Bytes still to move per channel, once the channel has run.
    remaining: [Option<u32>; 2],
    /// Due tick of the running encode.
    pending: Option<u64>,
    encodes: u64,
    overflows: u64,
}

pub struct ExrProJpeg {
    options: Options,
    state: State,
}

enum Page {
    Codec(u32),
    Dma(u32),
}

fn signed28(value: u32) -> i64 {
    let v = i64::from(value & 0x0fff_fff8);
    if v & 0x0800_0000 != 0 {
        v - 0x1000_0000
    } else {
        v
    }
}

impl ExrProJpeg {
    pub fn new(options: Options) -> Result<Self, String> {
        if options.completion_ticks == 0
            || options.codec_base & (PAGE - 1) != 0
            || options.dma_base & (PAGE - 1) != 0
            || options.codec_base == options.dma_base
        {
            return Err("EXR Pro JPEG requires two distinct pages and a positive delay".into());
        }
        Ok(Self {
            options,
            state: State::default(),
        })
    }

    fn page(&self, address: u64) -> Option<Page> {
        if let Some(o) = address
            .checked_sub(self.options.codec_base)
            .filter(|&o| o < PAGE)
        {
            return Some(Page::Codec((o & !3) as u32));
        }
        address
            .checked_sub(self.options.dma_base)
            .filter(|&o| o < PAGE)
            .map(|o| Page::Dma((o & !3) as u32))
    }

    fn codec(&self, offset: u32) -> u32 {
        self.state.codec.get(&offset).copied().unwrap_or(0)
    }

    fn dma(&self, channel: u32, offset: u32) -> u32 {
        self.state
            .dma
            .get(&(channel * CHANNEL + offset))
            .copied()
            .unwrap_or(0)
    }

    fn pair(&self, high: u32, low: u32) -> usize {
        ((self.codec(high) & 0xff) << 8 | self.codec(low) & 0xff) as usize
    }

    fn table(&self, base: u32, count: usize) -> Vec<u8> {
        (0..count as u32)
            .map(|i| self.codec(base + 4 * i) as u8)
            .collect()
    }

    /// Quantization tables in the shared kernel's zigzag upload order.
    fn quantizers(&self) -> Result<Vec<u8>, String> {
        let luma = self.table(0x400, 64);
        let chroma = self.table(0x500, 64);
        if self.table(0x600, 64) != chroma {
            return Err("EXR Pro JPEG models one chroma quantization table".into());
        }
        let mut fifo = vec![0; 128];
        for i in 0..64 {
            fifo[i] = luma[ZIGZAG[i]];
            fifo[64 + i] = chroma[ZIGZAG[i]];
        }
        Ok(fifo)
    }

    fn check_huffman(&self) -> Result<(), String> {
        for (base, bits, values) in [
            (0x800, &DC_LUMA_BITS, DC_LUMA_VALUES.as_slice()),
            (0x880, &AC_LUMA_BITS, AC_LUMA_VALUES.as_slice()),
            (0xc00, &DC_CHROMA_BITS, DC_CHROMA_VALUES.as_slice()),
            (0xc80, &AC_CHROMA_BITS, AC_CHROMA_VALUES.as_slice()),
        ] {
            let uploaded = self.table(base, 16 + values.len());
            if uploaded[..16] != bits[..] || uploaded[16..] != *values {
                return Err(format!(
                    "EXR Pro JPEG Huffman table at +{base:#x} is not T.81 Annex K's"
                ));
            }
        }
        Ok(())
    }

    /// The packed 4:2:2 raster channel 0's block program reads, with its
    /// width in pixels and height in lines.
    fn source(&self, cx: &Cx<'_>) -> Result<(Vec<u8>, usize, usize), String> {
        let config = self.dma(0, 0x20);
        if config >> 31 == 0 || config >> 12 & 3 != 2 || self.dma(0, 0x04) & 1 == 0 {
            return Err("EXR Pro JPEG source channel is not an armed block transfer".into());
        }
        let address = i64::from(self.dma(0, 0x24) & 0x0fff_fff8);
        let total = (self.dma(0, 0x28) & 0x0fff_fff8) as usize;
        let lines = (self.dma(0, 0x2c) & 0x1fff) as i64 + 1;
        let blocks = (self.dma(0, 0x30) & 0xfff) as i64 + 1;
        let gap = signed28(self.dma(0, 0x34));
        let step = signed28(self.dma(0, 0x38));
        let row_step = signed28(self.dma(0, 0x3c));
        // A block's last line plus the block step lands one block width on.
        let span = -(step + (lines - 1) * gap);
        if self.dma(0, 0x2c) >> 16 & 0xfff != 0 || lines < 2 || span <= 0 || span % (lines - 1) != 0
        {
            return Err("EXR Pro JPEG source block program is outside the modeled law".into());
        }
        let width = (span / (lines - 1)) as usize;
        let row = width * (blocks * lines) as usize;
        if total == 0 || !total.is_multiple_of(row) {
            return Err("EXR Pro JPEG source count is not whole block rows".into());
        }
        let rows = total / row;
        let stride = width * blocks as usize;
        let mut raster = vec![0; total];
        let mut at = address;
        for r in 0..rows {
            for b in 0..blocks as usize {
                for l in 0..lines as usize {
                    let from = u64::try_from(at)
                        .map_err(|_| "EXR Pro JPEG source address underflows".to_string())?;
                    let line = (r * lines as usize + l) * stride + b * width;
                    cx.ram_read(from, &mut raster[line..line + width])?;
                    at += width as i64;
                    if l + 1 < lines as usize {
                        at += gap;
                    }
                }
                at += if b + 1 < blocks as usize {
                    step
                } else {
                    row_step
                };
            }
        }
        Ok((raster, stride / 2, rows * lines as usize))
    }

    fn encode(&mut self, cx: &mut Cx<'_>) -> Result<(), String> {
        if self.codec(0) & 1 == 0 || self.codec(0x0c) != SAMPLING || self.codec(0x10) != SCAN {
            return Err("EXR Pro JPEG configuration is outside the still path's".into());
        }
        let config = self.dma(1, 0x20);
        if config >> 31 == 0 || config >> 12 & 3 != 1 || self.dma(1, 0x04) & 1 == 0 {
            return Err("EXR Pro JPEG output channel is not an armed linear transfer".into());
        }
        let destination = u64::from(self.dma(1, 0x24) & 0x0fff_fff8);
        let capacity = (self.dma(1, 0x28) & 0x0fff_fff8) as usize;
        let (width, height) = (self.pair(0x24, 0x28), self.pair(0x1c, 0x20));
        let restart = self.pair(0x14, 0x18) as u16;
        let (source, source_width, source_height) = self.source(cx)?;
        if (source_width, source_height) != (width, height) {
            return Err(format!(
                "EXR Pro JPEG source {source_width}x{source_height} differs from the codec's {width}x{height}"
            ));
        }
        self.check_huffman()?;
        let mut codec = Codec::default();
        codec.tables(&self.quantizers()?)?;
        let mut body = Vec::new();
        let bound = (source.len() * 2 + 4096).min(MAX_STREAM - 2);
        codec.encode(&source, width, height, restart, &mut body, bound)?;
        let mut stream = Vec::with_capacity(body.len() + 2);
        stream.extend_from_slice(&[0xff, 0xd8]);
        stream.extend_from_slice(&body);
        let written = stream.len().min(capacity);
        cx.ram_write(destination, &stream[..written])?;
        for (offset, shift) in [(0x2c, 16), (0x30, 8), (0x34, 0)] {
            self.state
                .codec
                .insert(offset, (written >> shift) as u32 & 0xff);
        }
        self.state.encodes += 1;
        if written < stream.len() {
            // Stopped at the output limit: the input consumed is taken in
            // proportion to the stream written.
            let consumed = (source.len() as u128 * written as u128 / stream.len() as u128) as usize;
            self.state.overflows += 1;
            self.state.remaining = [Some((source.len() - consumed) as u32 & !7), Some(0)];
            *self.state.dma.entry(CHANNEL + 0x10).or_insert(0) |= 4;
            *self.state.dma.entry(CHANNEL + 0x08).or_insert(0) |= 1;
            return self.options.dma_irq.raise(cx);
        }
        self.state.remaining = [Some(0), Some((capacity - written) as u32)];
        *self.state.dma.entry(0x08).or_insert(0) |= 1;
        self.options.dma_irq.raise(cx)?;
        self.options.codec_irq.raise(cx)
    }
}

impl Device for ExrProJpeg {
    fujimod_emulator_devices::checkpoint_fields!(state: State);

    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.save())
    }

    fn name(&self) -> &'static str {
        "exr-pro-jpeg"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let word = match self.page(address) {
            None => {
                cx.unmodeled();
                return 0;
            }
            Some(Page::Codec(0x6c)) => {
                self.codec(0x6c) & !0x100 | u32::from(self.state.pending.is_some()) << 8
            }
            Some(Page::Codec(0x40)) => self.codec(0x40) & !0xf,
            Some(Page::Codec(offset)) => self.codec(offset),
            Some(Page::Dma(offset)) => {
                let (channel, field) = (offset / CHANNEL, offset % CHANNEL);
                let retained = self.state.dma.get(&offset).copied().unwrap_or(0);
                match (channel, field) {
                    (0 | 1, 0x04) => retained & !1,
                    (0 | 1, 0x10) => retained & !3,
                    (0 | 1, 0x28) => self.state.remaining[channel as usize].unwrap_or(retained),
                    _ => retained,
                }
            }
        };
        let shift = (address & 3) * 8;
        let mask = if size >= 4 {
            u64::from(u32::MAX)
        } else {
            (1u64 << (u64::from(size) * 8)) - 1
        };
        (u64::from(word) >> shift) & mask
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some(page) = self.page(address) else {
            cx.unmodeled();
            return;
        };
        let shift = (address & 3) * 8;
        let mask = if size >= 4 {
            u64::from(u32::MAX)
        } else {
            ((1u64 << (u64::from(size) * 8)) - 1) << shift
        };
        let merge = |old: u32| ((u64::from(old) & !mask) | ((value << shift) & mask)) as u32;
        match page {
            Page::Codec(offset) => {
                let old = self.codec(offset);
                let new = merge(old);
                self.state.codec.insert(offset, new);
                if offset == 0x6c {
                    if new & 4 != 0 {
                        self.state.pending = None;
                    } else if new & 0x80 != 0 && old & 0x80 == 0 && self.state.pending.is_none() {
                        self.state.pending = Some(cx.now() + self.options.completion_ticks);
                    }
                }
            }
            Page::Dma(offset) => {
                let (channel, field) = (offset / CHANNEL, offset % CHANNEL);
                if channel < 2 && field == 0x0c {
                    let status = self.state.dma.entry(channel * CHANNEL + 0x08).or_insert(0);
                    *status &= !merge(0);
                    return;
                }
                let new = merge(self.state.dma.get(&offset).copied().unwrap_or(0));
                self.state.dma.insert(offset, new);
                if channel < 2 && (field == 0x28 || field == 0x04 && new & 1 != 0) {
                    self.state.remaining[channel as usize] = None;
                    if field == 0x04 {
                        *self.state.dma.entry(channel * CHANNEL + 0x10).or_insert(0) &= !4;
                    }
                }
            }
        }
    }

    fn next_deadline(&self, _now: u64) -> Option<u64> {
        self.state.pending
    }

    fn advance(&mut self, cx: &mut Cx<'_>) {
        if self.state.pending.is_none_or(|due| due > cx.now()) {
            return;
        }
        self.state.pending = None;
        if let Err(error) = self.encode(cx) {
            if error == OUTPUT_OVERFLOW {
                cx.fail("EXR Pro JPEG stream exceeds the modeled bound");
            } else {
                cx.unsupported(error);
            }
        }
    }

    fn save(&self) -> Value {
        json!({"state": self.state})
    }

    fn restore(&mut self, value: &Value) -> Result<(), String> {
        self.state = serde_json::from_value(value["state"].clone())
            .map_err(|error| format!("invalid EXR Pro JPEG state: {error}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
