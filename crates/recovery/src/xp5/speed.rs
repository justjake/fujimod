//! The speed build's options (`setup_sd_speed`), turned on in a card the speed build wrote.
//!
//! The speed build of the default card loader (`fujimod-sd-card --speed-loader`) carries a block
//! `setup_sd_speed`: the magic `XH2SPD01`, version 1, flags and the packed `ffboot.bin` size. The
//! builder writes the flags as 0, so the loader reads the raw RAM image as the default build does.
//! [`apply`] sets them on the built files:
//!
//! - `lz4` (bit 0): `ffboot.bin` is an `FCZ1` file: the magic `0x315a4346`, the segment count, one
//!   32-bit compressed size per segment, then one raw LZ4 block per segment. The segments are the
//!   stretches of the image between the request's zero runs (segment n ends where run n starts;
//!   the last ends at the image length), so the loader zero-fills the runs itself. The loader
//!   reads the file to scratch DRAM at 0x3000_0000, turns on an EL3 identity map with the data
//!   cache (tables at 0x2fff_0000), unpacks each segment to its image offset, and checks the
//!   request's CRC-32 over the unpacked image as for a raw read. The FAT size of `FFBOOT.BIN` must
//!   equal the size in the block.
//! - `hs` (bit 1): CMD6 to high speed, with a CRC-checked read of sector 0 before and after and a
//!   return to the previous divider when the two differ.
//! - `sdma` (bit 2, only with `lz4`): SDMA reads into the scratch window after a one-transfer PIO
//!   self-test, with PIO for the rest of the read on any mismatch or error.
//!
//! The loader leaves its results in the block: +0x20 the high-speed result (1 on), +0x28 the SDMA
//! state. The request (length, CRC-32, zero runs) stays the unpacked image's.
use super::speed_template as template;
use crate::image::{self, File, Result, require};

const MAGIC: &[u8; 8] = b"XH2SPD01";
const FCZ1: u32 = 0x315a_4346;
/// The loader reads the packed file here.
const SCRATCH: u64 = 0x3000_0000;
/// The loader's EL3 translation tables: the unpacked image must end below them.
const TABLES: u64 = 0x2fff_0000;
/// The identity map covers the first GiB of DRAM.
const MAPPED_END: u64 = 0x4000_0000;
/// The largest packed file the loader takes.
const PACKED_MAX: u64 = 0x0e00_0000;
/// Zero runs the request holds.
const RUNS_MAX: u64 = 16;

/// Which speed options to turn on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpeedOptions {
    pub lz4: bool,
    pub high_speed: bool,
    pub sdma: bool,
}

impl SpeedOptions {
    /// `lz4`, `hs` and `sdma`, comma separated.
    pub fn parse(text: &str) -> Result<Self> {
        let mut options = Self::default();
        for name in text.split(',') {
            match name.trim() {
                "lz4" => options.lz4 = true,
                "hs" => options.high_speed = true,
                "sdma" => options.sdma = true,
                other => {
                    return Err(image::Error::Invalid(format!(
                        "Unknown XP5 speed option {other:?} (lz4, hs, sdma)"
                    )));
                }
            }
        }
        Ok(options)
    }

    fn flags(self) -> u64 {
        u64::from(self.lz4) | u64::from(self.high_speed) << 1 | u64::from(self.sdma) << 2
    }
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64> {
    bytes
        .get(at..at + 8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| image::Error::Invalid("XP5 speed loader block out of range".into()))
}

/// Turn on `options` in a card the speed build wrote with its options off: the block in
/// `marble_init.bin`, and with `lz4` the packed `ffboot.bin`.
pub fn apply(files: &mut [File], options: SpeedOptions) -> Result<()> {
    require(
        !options.sdma || options.lz4,
        "The XP5 speed loader takes sdma only with lz4",
    )?;
    let find = |files: &[File], name: &str| {
        files
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| image::Error::Invalid(format!("Missing {name}")))
    };
    let marble = find(files, "marble_init.bin")?;
    let ffboot = find(files, "ffboot.bin")?;
    let loader = &files[marble].bytes;
    let at = loader
        .windows(MAGIC.len())
        .position(|w| w == MAGIC)
        .ok_or_else(|| image::Error::Invalid("marble_init.bin holds no XP5 speed loader".into()))?;
    require(
        !loader[at + 1..].windows(MAGIC.len()).any(|w| w == MAGIC)
            && at >= template::SETUP_SD_SPEED,
        "marble_init.bin holds no single XP5 speed loader",
    )?;
    let base = at - template::SETUP_SD_SPEED;
    let speed = at;
    let request = base + template::SETUP_SD_REQUEST;
    require(
        read_u64(loader, speed + 8)? == 1
            && read_u64(loader, speed + 0x10)? == 0
            && read_u64(loader, speed + 0x18)? == 0,
        "The XP5 speed loader block is not version 1 with its options off",
    )?;
    require(
        read_u64(loader, request)? == 3,
        "The XP5 speed loader request is not the zero-run request",
    )?;
    let length = read_u64(loader, request + 8)?;
    let crc = read_u64(loader, request + 0x10)?;
    let raw = &files[ffboot].bytes;
    require(
        raw.len() as u64 == length && u64::from(crate::xp4::crc32(raw)) == crc,
        "ffboot.bin is not the image the XP5 speed loader request names",
    )?;
    let mut packed_size = 0;
    if options.lz4 {
        // The packed read runs without the card-resident setup and without a diagnostic stop.
        require(
            read_u64(loader, base + template::SETUP_SD_CARD_BOOT + 8)? == 0
                && read_u64(loader, request + 0x28)? == 0,
            "The XP5 speed loader packs only a card start without card-resident setup or stop",
        )?;
        require(
            length <= TABLES,
            "The unpacked image would reach the XP5 speed loader's translation tables",
        )?;
        let count = read_u64(loader, request + 0x30)?;
        require(count <= RUNS_MAX, "Too many XP5 zero runs")?;
        let mut segments = Vec::new();
        let mut start = 0u64;
        for n in 0..count as usize {
            let offset = read_u64(loader, request + 0x38 + 16 * n)?;
            let size = read_u64(loader, request + 0x40 + 16 * n)?;
            require(
                start <= offset && offset + size <= length,
                "XP5 zero runs out of order",
            )?;
            require(
                raw[offset as usize..(offset + size) as usize]
                    .iter()
                    .all(|b| *b == 0),
                "An XP5 zero run is not zero",
            )?;
            segments.push(start as usize..offset as usize);
            start = offset + size;
        }
        segments.push(start as usize..length as usize);
        let blocks: Vec<Vec<u8>> = segments
            .iter()
            .map(|s| lz4_block(&raw[s.clone()]))
            .collect();
        let mut packed = Vec::new();
        packed.extend_from_slice(&FCZ1.to_le_bytes());
        packed.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
        for block in &blocks {
            packed.extend_from_slice(&u32::try_from(block.len()).unwrap().to_le_bytes());
        }
        for block in &blocks {
            packed.extend_from_slice(block);
        }
        packed_size = packed.len() as u64;
        require(
            (4 * (count + 3)..=PACKED_MAX).contains(&packed_size)
                && SCRATCH + packed_size.next_multiple_of(0x200) <= MAPPED_END,
            "The packed ffboot.bin does not fit the XP5 speed loader's window",
        )?;
        for (segment, block) in segments.iter().zip(&blocks) {
            require(
                lz4_unpack(block, segment.len()).as_deref() == Some(&raw[segment.clone()]),
                "The packed ffboot.bin does not unpack to the image",
            )?;
        }
        files[ffboot] = File::new(&files[ffboot].name, packed)?;
    }
    let loader = &mut files[marble].bytes;
    loader[speed + 0x10..speed + 0x18].copy_from_slice(&options.flags().to_le_bytes());
    loader[speed + 0x18..speed + 0x20].copy_from_slice(&packed_size.to_le_bytes());
    Ok(())
}

/// One raw LZ4 block (no frame) of `data`: greedy, one candidate per 4-byte hash. The block ends
/// on literals: no match starts in the last 12 bytes and the last 5 are literals.
pub(crate) fn lz4_block(data: &[u8]) -> Vec<u8> {
    const HASH_BITS: u32 = 16;
    let mut out = Vec::with_capacity(data.len() / 2 + 16);
    if data.is_empty() {
        return out;
    }
    let length_bytes = |out: &mut Vec<u8>, mut rest: usize| {
        while rest >= 255 {
            out.push(255);
            rest -= 255;
        }
        out.push(rest as u8);
    };
    let sequence = |out: &mut Vec<u8>, literals: &[u8], matched: Option<(usize, usize)>| {
        let lit = literals.len();
        let extra = matched.map_or(0, |(_, len)| len - 4);
        out.push(((lit.min(15) as u8) << 4) | extra.min(15) as u8);
        if lit >= 15 {
            length_bytes(out, lit - 15);
        }
        out.extend_from_slice(literals);
        if let Some((offset, _)) = matched {
            out.extend_from_slice(&(offset as u16).to_le_bytes());
            if extra >= 15 {
                length_bytes(out, extra - 15);
            }
        }
    };
    let n = data.len();
    let read = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    let hash = |value: u32| (value.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize;
    let mut table = vec![u32::MAX; 1 << HASH_BITS];
    let match_limit = n.saturating_sub(12);
    let literal_tail = n.saturating_sub(5);
    let (mut anchor, mut at, mut misses) = (0, 0, 0usize);
    while at < match_limit {
        let value = read(at);
        let slot = hash(value);
        let candidate = table[slot];
        table[slot] = at as u32;
        if candidate != u32::MAX
            && at - candidate as usize <= 0xffff
            && read(candidate as usize) == value
        {
            let from = candidate as usize;
            let mut len = 4;
            while at + len < literal_tail && data[from + len] == data[at + len] {
                len += 1;
            }
            sequence(&mut out, &data[anchor..at], Some((at - from, len)));
            at += len;
            anchor = at;
            misses = 0;
        } else {
            misses += 1;
            at += 1 + (misses >> 6);
        }
    }
    sequence(&mut out, &data[anchor..], None);
    out
}

/// Unpack one block under the loader's rules: every sequence within the block and the segment,
/// offsets inside the bytes written so far, and the block ending on literals at the segment end.
pub(crate) fn lz4_unpack(block: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    if size == 0 {
        return block.is_empty().then_some(out);
    }
    let mut at = 0;
    let length = |at: &mut usize, mut value: usize| -> Option<usize> {
        loop {
            let byte = *block.get(*at)?;
            *at += 1;
            value += usize::from(byte);
            if byte != 255 {
                return Some(value);
            }
        }
    };
    loop {
        let token = *block.get(at)?;
        at += 1;
        let mut lit = usize::from(token >> 4);
        if lit == 15 {
            lit = length(&mut at, lit)?;
        }
        if block.len() - at < lit || size - out.len() < lit {
            return None;
        }
        out.extend_from_slice(&block[at..at + lit]);
        at += lit;
        if at == block.len() {
            return (out.len() == size).then_some(out);
        }
        let offset = usize::from(u16::from_le_bytes(block.get(at..at + 2)?.try_into().ok()?));
        at += 2;
        if offset == 0 || offset > out.len() {
            return None;
        }
        let mut len = usize::from(token & 15);
        if len == 15 {
            len = length(&mut at, len)?;
        }
        len += 4;
        if len > size - out.len() || at >= block.len() {
            return None;
        }
        let from = out.len() - offset;
        for n in 0..len {
            out.push(out[from + n]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lz4_blocks_unpack_under_the_loaders_rules() {
        let mut data = Vec::new();
        let mut seed = 0x1234_5678u32;
        for n in 0..200_000u32 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            // Runs, repeats and noise.
            data.push(match n % 3000 {
                0..=999 => 0x55,
                1000..=1999 => (n % 7) as u8,
                _ => (seed >> 16) as u8,
            });
        }
        for len in [0, 1, 4, 12, 13, 17, 64, 4096, data.len()] {
            let block = lz4_block(&data[..len]);
            assert_eq!(
                lz4_unpack(&block, len).as_deref(),
                Some(&data[..len]),
                "{len}"
            );
        }
        assert!(lz4_block(&data).len() < data.len() / 2);
        // A cut block and a block for the wrong size are refused.
        let block = lz4_block(&data[..4096]);
        assert!(lz4_unpack(&block[..block.len() - 1], 4096).is_none());
        assert!(lz4_unpack(&block, 4097).is_none());
    }

    #[test]
    fn speed_options_parse_and_map_to_the_loaders_flags() {
        let all = SpeedOptions::parse("lz4,hs,sdma").unwrap();
        assert_eq!(all.flags(), 7);
        assert_eq!(SpeedOptions::parse("lz4").unwrap().flags(), 1);
        assert!(SpeedOptions::parse("fast").is_err());
        let mut files = vec![];
        assert!(
            apply(
                &mut files,
                SpeedOptions {
                    sdma: true,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}
