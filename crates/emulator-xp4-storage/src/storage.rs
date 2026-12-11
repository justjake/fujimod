//! XP4 serial-flash controller and request-paced DMA. Controller, attached
//! flash bytes, DMA and IRQ routing are separate inputs.
use fujimod_emulator_devices::{Cx, Device, Record, Value as Field};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
mod checkpoint;
mod frozen;
pub use frozen::{ExecutableRange, ExecutableView, ImmutablePrefix, ImmutableView};

pub const CONTROLLER: u64 = 0xfffd8000;
pub const DMA: u64 = 0xfffe0000;
pub const FLASH: u64 = 0xf0000000;
pub const FLASH_SIZE: u64 = 0x08000000;
/// Fixed DMA addresses at or above this one are peripheral FIFOs (X-T3 5.11:
/// serial audio port 0, receive 0xfff4f000 and transmit 0xfff4f004).
pub const PERIPHERAL_FIFOS: u64 = 0xfff00000;

/// Declared audio channels of the storage DMA (absent by default: every
/// channel keeps the plain timing and refusals).
///
/// On a listed channel:
/// - a fixed side at or above [`PERIPHERAL_FIFOS`] is an audio FIFO with
///   nothing attached: a receive block delivers silence and a transmit block
///   leaves the chip. The far end sets the pace: a block of `n` bytes lasts
///   `n * ticks_per_second / bytes_per_second` ticks, and while it runs the
///   incremented address reads where the transfer has got to, in whole
///   transfer units;
/// - `+0x24` may link the next descriptor (bits 31..4 its address, bit 0
///   set; bits 1..3 must be clear): when a block completes, the channel
///   loads `+0x10..+0x24` from the six words there and keeps running;
/// - with `irq_at_end`, a linked block completes without raising the channel
///   IRQ or `+0x30` bit 0; only the end of the list does.
///
/// X-T3 5.11 records movie sound through channel 4, from 0xfff4f000 into a
/// self-linked ring of 5 760-byte blocks (720 frames of 8 bytes at 48 kHz,
/// 384 000 bytes/s), while channel 8 sends a ring to serial audio port 1
/// (0xfff78004); playback sends through channel 7 to 0xfff4f004. Its audio task finds each block end by polling the position
/// (monitors 0x111be60 / 0x111bb74, wait 0x111bf78); a channel IRQ means
/// "list finished": its callbacks (0x111a3a8, 0x111a370) make the driver
/// stop the channel (0x111c818, 0x111c320).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioPacing {
    pub channels: Vec<usize>,
    pub bytes_per_second: u64,
    pub ticks_per_second: u64,
    #[serde(default)]
    pub irq_at_end: bool,
    /// Known test signal on a receive FIFO instead of silence (absent by
    /// default): see [`TestMicrophone`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone: Option<TestMicrophone>,
}

/// Known test signal a receive FIFO delivers instead of silence on a declared
/// audio channel (absent by default), the sound counterpart of a test sensor
/// pattern.
///
/// X-T3 5.11 programs serial audio port 0 for 24-bit samples in 32-bit slots
/// (0x1078104: `+0x0c` = 0x400 | 31 << 5 | 23, 0x10783a0), two slots a frame,
/// and DMA channel 4 reads its receive FIFO 0xfff4f000 in 4-byte units
/// (0x111a724, 0x111ae44); the audio converter 0xfffa8000 then packs the
/// 32-bit slots into the 24-bit samples of the movie (0x111a4bc).
///
/// Frame `n`, counted from the first frame the FIFO delivers, carries for each
/// slot in order `((start + step * n) mod 2^(32 - shift)) << shift`,
/// little-endian. Which slot is the left channel, and where the port puts
/// 24-bit data in its slot, are declared, not measured: with `shift` 8 the
/// value is left-justified, the layout the declared converter law expects.
/// A block that is not made of whole frames of 4-byte units is refused.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestMicrophone {
    /// Receive FIFO (X-T3 5.11: 0xfff4f000).
    pub fifo: u64,
    /// `[start, step]` of each 4-byte slot of a frame, in FIFO order (1 to 8).
    pub slots: Vec<[u32; 2]>,
    /// Left shift of each value in its slot (below 32).
    pub shift: u32,
}
impl TestMicrophone {
    /// `frames` frames from frame `first` on.
    pub fn frames(&self, first: u64, frames: u64) -> Vec<u8> {
        let mask = (1u64 << (32 - self.shift)) - 1;
        (first..first + frames)
            .flat_map(|n| {
                self.slots.iter().flat_map(move |&[start, step]| {
                    let value =
                        u64::from(start).wrapping_add(u64::from(step).wrapping_mul(n)) & mask;
                    ((value as u32) << self.shift).to_le_bytes()
                })
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub struct Geometry {
    pub erase_bytes: usize,
    pub page_bytes: usize,
    pub erase_ticks: u64,
    pub page_ticks: u64,
}
enum Mutation {
    Erase { address: u64, size: usize },
    Program { address: u64, bytes: Vec<u8> },
}

/// A declared controller state in which CPU reads of the mapped aperture
/// reach the array.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MappedReadState {
    /// Control register (+0x00) bits this state requires: (mask, value).
    pub control: (u32, u32),
    /// Clock register (+0x04) value.
    pub clock: u32,
    /// Mode register (+0x14) value.
    pub mode: u32,
    /// Sample-point register (+0x10) values that capture array data; any
    /// other sample point reads the gate's miss pattern.
    pub samples: Vec<u32>,
    /// Whether the state needs the pad function register set.
    pub pad: bool,
}

/// Declared controller and pad states under which CPU reads of the mapped
/// aperture return array bytes. Every field is a board input: the valid
/// states and sample windows of a real part are hypotheses supplied by the
/// caller, not facts of this model. A read in no declared state fails the
/// run.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MappedReadGate {
    pub states: Vec<MappedReadState>,
    /// Byte every aperture byte reads as at a sample point outside the
    /// state's samples.
    pub miss_byte: u8,
    /// One-word pad function register this controller owns, and the
    /// (mask, value) its 16 masked bits must hold. Writes carry their mask in
    /// the upper 16 bits.
    pub pad: (u64, u32, u32),
}
impl MappedReadGate {
    pub fn validate(&self) -> Result<(), String> {
        if self.states.is_empty()
            || self.states.iter().any(|s| s.control.1 & !s.control.0 != 0)
            || self.pad.0 & 3 != 0
            || (CONTROLLER..CONTROLLER + 0x100).contains(&self.pad.0)
            || (FLASH..FLASH + FLASH_SIZE).contains(&self.pad.0)
            || self.pad.1 > 0xffff
            || self.pad.2 & !self.pad.1 != 0
        {
            return Err("Invalid XP4 mapped-read gate".into());
        }
        Ok(())
    }
}

/// Explicit erased initial contents outside the supplied byte asset.
/// Offsets and lengths are relative to the array, not CPU addresses.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasedRange {
    pub offset: u64,
    pub length: u64,
}

/// An array-relative extent that an experiment declares writable.
/// Offsets and lengths are relative to the array, not CPU addresses. Each
/// admitted erase or program extent must lie wholly inside one range; ranges
/// are an admission rule, not a model of physical block-protection bits.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteRange {
    pub offset: u64,
    pub length: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadBacking {
    bytes: usize,
    sha256: [u8; 32],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    erased_ranges: Vec<ErasedRange>,
}

// Byte-granular coverage is bounded by the physical aperture, including in the
// worst case of alternating programmed and unprogrammed bytes. It is allocated
// only when a program completes. Erase clears coverage but not the event count.
#[derive(Default)]
struct ProgramCoverage {
    count: u64,
    bits: Vec<u8>,
    first: usize,
    end: usize,
}
impl ProgramCoverage {
    fn mark(&mut self, start: usize, end: usize, programmed: bool) {
        if self.bits.is_empty() {
            if !programmed {
                return;
            }
            self.bits = vec![0; FLASH_SIZE as usize / 8];
            self.first = start / 8;
        }
        self.first = self.first.min(start / 8);
        self.end = self.end.max(end.div_ceil(8));
        let (from, to) = (start / 8, end.div_ceil(8));
        for (offset, slot) in self.bits[from..to].iter_mut().enumerate() {
            let byte = from + offset;
            let lo = start.saturating_sub(byte * 8).min(8);
            let hi = end.saturating_sub(byte * 8).min(8);
            let mask = ((0xffu16 << lo) & (0xffu16 >> (8 - hi))) as u8;
            if programmed {
                *slot |= mask;
            } else {
                *slot &= !mask;
            }
        }
    }
    fn ranges(&self) -> Vec<(usize, usize)> {
        let mut result = Vec::new();
        let mut start = None;
        for (offset, &byte) in self.bits[self.first..self.end].iter().enumerate() {
            let index = self.first + offset;
            if byte == 0 {
                if let Some(begin) = start.take() {
                    result.push((begin, index * 8));
                }
            } else if byte == 0xff {
                start.get_or_insert(index * 8);
            } else {
                for bit in 0..8 {
                    let offset = index * 8 + bit;
                    if byte & (1 << bit) != 0 {
                        start.get_or_insert(offset);
                    } else if let Some(begin) = start.take() {
                        result.push((begin, offset));
                    }
                }
            }
        }
        if let Some(begin) = start {
            result.push((begin, self.end * 8));
        }
        result
    }
}

/// External NOR contents and identity, supplied by the board. Uninitialized
/// bytes are erased unless strict external read backing is selected.
/// No firmware structures or executable signatures enter it.
pub struct Nor {
    bytes: frozen::Source,
    prefix: Option<ImmutablePrefix>,
    executable: Option<ExecutableView>,
    write_protect: bool,
    write_ranges: Vec<WriteRange>,
    read_backing: Option<ReadBacking>,
    pub jedec: u32,
    pub write_enable: bool,
    geometry: Geometry,
    overlay: BTreeMap<usize, Vec<u8>>,
    pending: Option<(u64, Mutation)>,
    program_coverage: ProgramCoverage,
    /// Counts completed erases and programs and changes of the controller's mapped-read state (control, clock, sample,
    /// mode and pad words): a consumer of copies derived from mapped reads compares it to know they are stale.
    epoch: Arc<AtomicU64>,
}
impl Nor {
    pub fn epoch(&self) -> Arc<AtomicU64> {
        self.epoch.clone()
    }
    pub fn new(bytes: Vec<u8>, jedec: u32, geometry: Geometry) -> Result<Self, String> {
        if bytes.len() as u64 > FLASH_SIZE
            || jedec > 0xffffff
            || !geometry.erase_bytes.is_power_of_two()
            || !geometry.page_bytes.is_power_of_two()
            || geometry.page_bytes > geometry.erase_bytes
            || geometry.page_bytes > 4096
            || geometry.erase_bytes as u64 > FLASH_SIZE
            || geometry.erase_ticks == 0
            || geometry.page_ticks == 0
        {
            return Err("Invalid XP4 NOR input".into());
        }
        Ok(Self {
            bytes: frozen::Source::new(bytes)?,
            prefix: None,
            executable: None,
            write_protect: false,
            write_ranges: Vec::new(),
            read_backing: None,
            jedec,
            write_enable: false,
            geometry,
            overlay: BTreeMap::new(),
            pending: None,
            program_coverage: ProgramCoverage::default(),
            epoch: Arc::new(AtomicU64::new(0)),
        })
    }
    pub fn with_immutable_prefix(mut self, prefix: ImmutablePrefix) -> Result<Self, String> {
        if self.executable.is_some()
            || prefix.bytes() > self.bytes.len()
            || !prefix.bytes().is_multiple_of(self.geometry.page_bytes)
        {
            return Err("Immutable NOR prefix exceeds source or page boundary".into());
        }
        if self
            .write_ranges
            .iter()
            .any(|range| range.offset < prefix.bytes() as u64)
        {
            return Err("NOR write range intersects immutable prefix".into());
        }
        self.prefix = Some(prefix);
        Ok(self)
    }
    /// Opt in to a read/execute window bounded by supplied initial bytes.
    pub fn with_executable_range(mut self, range: ExecutableRange) -> Result<Self, String> {
        let range = ExecutableRange::new(range.offset, range.bytes)?;
        let end = range.offset + range.bytes;
        if self.prefix.is_some()
            || end > self.bytes.len()
            || !range.offset.is_multiple_of(self.geometry.page_bytes)
            || !range.bytes.is_multiple_of(self.geometry.page_bytes)
        {
            return Err("Executable NOR range exceeds source or page boundary".into());
        }
        self.executable = Some(ExecutableView::new(
            range.offset,
            self.bytes.as_slice()[range.offset..end].to_vec(),
        )?);
        Ok(self)
    }
    pub fn executable_view(&self) -> Option<ExecutableView> {
        self.executable.clone()
    }
    fn sync_executable(&self, address: u64, size: usize) {
        if let Some(view) = &self.executable {
            let start = ((address - FLASH) as usize).max(view.offset());
            let end = ((address - FLASH) as usize)
                .saturating_add(size)
                .min(view.offset() + view.len());
            if start < end {
                view.replace(
                    start - view.offset(),
                    &self.read(FLASH + start as u64, end - start).unwrap(),
                );
            }
        }
    }
    pub fn immutable_view(&self) -> Option<ImmutableView> {
        self.prefix
            .map(|prefix| ImmutableView::new(self.bytes.clone(), prefix.bytes()))
    }
    /// Declares a run in which the whole array is immutable: every
    /// write-enable, erase and program request fails the run when issued.
    /// Contradicts declared write ranges in either order: `with_write_ranges`
    /// refuses after this, and `try_port_from_nor` refuses the reverse order.
    pub fn with_write_protect(mut self) -> Self {
        self.write_protect = true;
        self
    }
    /// Refuse external array reads outside the supplied bytes. The range and
    /// source identity remain fixed for this instance, including after writes.
    /// This is independent of write protection and the aperture's capacity.
    pub fn with_strict_backing(mut self) -> Self {
        self.read_backing = Some(ReadBacking {
            bytes: self.bytes.len(),
            sha256: Sha256::digest(self.bytes.as_slice()).into(),
            erased_ranges: vec![],
        });
        self
    }
    /// Add explicitly erased initial input ranges to strict read coverage.
    /// Gaps remain inaccessible. Writes do not expand these fixed ranges.
    pub fn with_erased_ranges(mut self, mut ranges: Vec<ErasedRange>) -> Result<Self, String> {
        let backing = self
            .read_backing
            .as_mut()
            .ok_or("Erased NOR ranges require strict read backing")?;
        ranges.sort_by_key(|range| range.offset);
        let mut previous_end = backing.bytes as u64;
        for range in &ranges {
            let end = range
                .offset
                .checked_add(range.length)
                .ok_or("Erased NOR range overflows")?;
            if range.length == 0 || range.offset < previous_end || end > FLASH_SIZE {
                return Err("Invalid, overlapping or out-of-aperture erased NOR range".into());
            }
            previous_end = end;
        }
        backing.erased_ranges = ranges;
        Ok(self)
    }
    /// Admit mutations only inside the declared array extents. Each
    /// erase/program extent must lie wholly inside one range; the underlying
    /// source bytes, hash and immutable prefix remain unchanged, and admitted
    /// mutations use the existing disposable overlay. This is a synthetic
    /// experiment admission rule, not a physical protection-bit model.
    ///
    /// Requires strict read backing, so every admitted extent is already
    /// covered by supplied bytes or explicitly erased ranges. Contradicts
    /// whole-array write protection.
    pub fn with_write_ranges(mut self, mut ranges: Vec<WriteRange>) -> Result<Self, String> {
        if self.write_protect {
            return Err(WRITE_POLICY_CONTRADICTION.into());
        }
        if ranges.is_empty() {
            return Err("NOR write ranges must not be empty".into());
        }
        if self.read_backing.is_none() {
            return Err("NOR write ranges require explicit strict read backing".into());
        }
        let page = self.geometry.page_bytes as u64;
        ranges.sort_by_key(|range| range.offset);
        let mut previous_end = 0u64;
        for range in &ranges {
            let end = range
                .offset
                .checked_add(range.length)
                .ok_or("NOR write range overflows")?;
            if range.length == 0
                || !range.offset.is_multiple_of(page)
                || !range.length.is_multiple_of(page)
                || end > FLASH_SIZE
                || range.offset < previous_end
            {
                return Err("Invalid, overlapping or out-of-aperture NOR write range".into());
            }
            if self
                .prefix
                .is_some_and(|prefix| range.offset < prefix.bytes() as u64)
            {
                return Err("NOR write range intersects immutable prefix".into());
            }
            self.check_read_backing(FLASH + range.offset, range.length as usize)?;
            previous_end = end;
        }
        self.write_ranges = ranges;
        Ok(self)
    }
    fn check_read_backing(&self, address: u64, size: usize) -> Result<(), String> {
        let Some(backing) = &self.read_backing else {
            return Ok(());
        };
        let offset = address
            .checked_sub(FLASH)
            .ok_or("NOR address below aperture")?;
        if let Some(end) = offset.checked_add(size as u64) {
            let mut covered = if offset <= backing.bytes as u64 {
                Some(backing.bytes as u64)
            } else {
                None
            };
            for range in &backing.erased_ranges {
                if covered.is_some_and(|at| end <= at) {
                    return Ok(());
                }
                let range_end = range.offset + range.length; // Constructor validated.
                if covered.is_some_and(|at| range.offset <= at)
                    || covered.is_none() && range.offset <= offset && offset <= range_end
                {
                    covered = Some(range_end);
                }
            }
            if covered.is_some_and(|at| end <= at) {
                return Ok(());
            }
        }
        Err(format!(
            "NOR read outside supplied backing: offset={offset:#x} size={size:#x} backed_bytes={:#x}",
            backing.bytes
        ))
    }
    fn read_array(&self, address: u64, size: usize) -> Result<Vec<u8>, String> {
        self.check_read_backing(address, size)?;
        self.read(address, size)
    }
    /// Commands that only read the array, identity or status. Every other
    /// supported opcode can enable or perform a mutation.
    fn read_only_command(command: u8) -> bool {
        matches!(command, 0x9f | 0x05 | 0x04 | 0x03 | 0x13 | 0x0b | 0x0c)
    }
    fn check_protected_command(&self, command: u32) -> Result<(), String> {
        let opcode = (command >> 24) as u8;
        if self.write_protect && !Self::read_only_command(opcode) {
            return Err(format!(
                "Write-type NOR command {opcode:#x} on a write-protected array"
            ));
        }
        if !self.write_ranges.is_empty()
            && !Self::read_only_command(opcode)
            && !matches!(opcode, 0x06 | 0xdc | 0x21)
        {
            return Err(format!(
                "NOR command {opcode:#x} is not a declared write-range mutation"
            ));
        }
        Ok(())
    }
    fn check_mutation(&self, address: u64, size: usize) -> Result<(), String> {
        if self.write_protect
            && size != 0
            && address < FLASH + FLASH_SIZE
            && address
                .checked_add(size as u64)
                .is_none_or(|end| end > FLASH)
        {
            return Err("NOR mutation on a write-protected array".into());
        }
        if self.prefix.is_some_and(|p| {
            size != 0
                && address < FLASH + p.bytes() as u64
                && address
                    .checked_add(size as u64)
                    .is_none_or(|end| end > FLASH)
        }) {
            return Err("Mutation intersects immutable NOR prefix".into());
        }
        if !self.write_ranges.is_empty() && size != 0 {
            let end = address
                .checked_add(size as u64)
                .ok_or("NOR mutation extent overflows")?;
            if address < FLASH + FLASH_SIZE && end > FLASH {
                let offset = address
                    .checked_sub(FLASH)
                    .ok_or("NOR mutation crosses the array aperture")?;
                let admitted = self.write_ranges.iter().any(|range| {
                    offset >= range.offset && end - FLASH <= range.offset + range.length
                });
                if !admitted {
                    return Err(format!(
                        "NOR mutation outside declared write ranges: offset={offset:#x} size={size:#x}"
                    ));
                }
            }
        }
        Ok(())
    }
    fn check_command(&self, command: u32, address: u32) -> Result<(), String> {
        // Without a prefix or write ranges there is no extent policy to apply.
        if self.prefix.is_none() && self.write_ranges.is_empty() {
            return Ok(());
        }
        let size = match (command >> 24) as u8 {
            0xdc => self.geometry.erase_bytes,
            0x21 => 4096,
            _ => return Ok(()),
        };
        let offset = u64::from(address)
            .checked_sub(FLASH)
            .filter(|a| *a < FLASH_SIZE)
            .ok_or("NOR erase outside aperture")?;
        let address = FLASH + offset / size as u64 * size as u64;
        address
            .checked_add(size as u64)
            .filter(|end| *end <= FLASH + FLASH_SIZE)
            .ok_or("NOR erase outside aperture")?;
        self.check_mutation(address, size)
    }
    // Internal mutation assembly still needs complete pages, including erased
    // bytes outside a partially supplied final page. External CPU/DMA reads
    // use read_array; writes never enlarge that fixed input coverage.
    fn read(&self, address: u64, size: usize) -> Result<Vec<u8>, String> {
        let offset = address
            .checked_sub(FLASH)
            .ok_or("NOR address below aperture")?;
        if offset
            .checked_add(size as u64)
            .is_none_or(|end| end > FLASH_SIZE)
        {
            return Err("NOR extent outside aperture".into());
        }
        let mut out = vec![0xff; size];
        let start = offset as usize;
        if start < self.bytes.len() {
            let n = size.min(self.bytes.len() - start);
            out[..n].copy_from_slice(&self.bytes.as_slice()[start..start + n]);
        }
        let page = self.geometry.page_bytes;
        for (&index, bytes) in self
            .overlay
            .range(start / page..=(start + size.saturating_sub(1)) / page)
        {
            let lo = start.max(index * page);
            let hi = (start + size).min((index + 1) * page);
            if lo < hi {
                out[lo - start..hi - start]
                    .copy_from_slice(&bytes[lo - index * page..hi - index * page]);
            }
        }
        Ok(out)
    }
    fn status(&self) -> u32 {
        u32::from(self.pending.is_some()) | (u32::from(self.write_enable) << 1)
    }
    fn begin(&mut self, now: u64, mutation: Mutation) -> Result<(), String> {
        if self.pending.is_some() || !self.write_enable {
            return Err("NOR mutation while busy or write-disabled".into());
        }
        let (address, size, ticks) = match &mutation {
            Mutation::Erase { address, size } => (*address, *size, self.geometry.erase_ticks),
            Mutation::Program { address, bytes } => {
                if (address.wrapping_sub(FLASH) as usize % self.geometry.page_bytes) + bytes.len()
                    > self.geometry.page_bytes
                {
                    return Err("NOR program crosses a declared page boundary".into());
                }
                (*address, bytes.len(), self.geometry.page_ticks)
            }
        };
        self.check_mutation(address, size)?;
        self.read(address, size)?;
        if size == 0 {
            return Err("Empty NOR mutation".into());
        }
        let deadline = now
            .checked_add(ticks)
            .ok_or("NOR mutation deadline overflow")?;
        self.write_enable = false;
        self.pending = Some((deadline, mutation));
        Ok(())
    }
    fn complete(&mut self, cx: &mut Cx<'_>) {
        if !self.pending.as_ref().is_some_and(|p| p.0 <= cx.now()) {
            return;
        }
        let mutation = &self.pending.as_ref().unwrap().1;
        let (address, size) = match mutation {
            Mutation::Erase { address, size } => (*address, *size),
            Mutation::Program { address, bytes } => (*address, bytes.len()),
        };
        if let Err(e) = self.check_mutation(address, size) {
            cx.fail(e);
            return;
        }
        let (at, op) = self.pending.take().unwrap();
        let (address, size, name) = match op {
            Mutation::Erase { address, size } => {
                let start = (address - FLASH) as usize;
                let page = self.geometry.page_bytes;
                for index in start / page..(start + size) / page {
                    self.overlay.remove(&index);
                    if self
                        .bytes
                        .as_slice()
                        .get(index * page..((index + 1) * page).min(self.bytes.len()))
                        .is_some_and(|b| b.iter().any(|&v| v != 255))
                    {
                        self.overlay.insert(index, vec![255; page]);
                    }
                }
                self.program_coverage.mark(start, start + size, false);
                (address, size, "XP4 NOR erase complete")
            }
            Mutation::Program { address, bytes } => {
                let mut page = self
                    .read(
                        FLASH
                            + ((address - FLASH) / self.geometry.page_bytes as u64)
                                * self.geometry.page_bytes as u64,
                        self.geometry.page_bytes,
                    )
                    .unwrap();
                let start = (address - FLASH) as usize % self.geometry.page_bytes;
                for (old, new) in page[start..start + bytes.len()].iter_mut().zip(&bytes) {
                    *old &= *new;
                }
                self.overlay
                    .insert((address - FLASH) as usize / self.geometry.page_bytes, page);
                let offset = (address - FLASH) as usize;
                self.program_coverage
                    .mark(offset, offset + bytes.len(), true);
                self.program_coverage.count = self.program_coverage.count.saturating_add(1);
                (address, bytes.len(), "XP4 NOR program complete")
            }
        };
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.sync_executable(address, size);
        cx.record(Record::new(
            name,
            [
                ("address", Field::int(address)),
                ("size", Field::int(size as u64)),
                ("tick", Field::int(at)),
            ],
        ));
    }
    fn snapshot(&self) -> Value {
        let pending = self.pending.as_ref().map(|(at, m)| match m {
            Mutation::Erase { address, size } => {
                json!({"at":at,"erase_address":address,"size":size})
            }
            Mutation::Program { address, bytes } => {
                json!({"at":at,"program_address":address,"bytes":bytes})
            }
        });
        let mut state = json!({"jedec":self.jedec,"write_enable":self.write_enable,"pending":pending,
            "erase_bytes":self.geometry.erase_bytes,"page_bytes":self.geometry.page_bytes,
            "erase_ticks":self.geometry.erase_ticks,"page_ticks":self.geometry.page_ticks,
            "overlay":self.overlay,"program_count":self.program_coverage.count,
            "programmed_ranges":self.program_coverage.ranges(),
            "immutable_prefix":self.prefix.map(|p| p.bytes()),
            "write_protect":self.write_protect,"write_ranges":self.write_ranges,
            "read_backing":self.read_backing});
        if let Some(view) = &self.executable {
            state["executable_range"] = json!({"offset":view.offset(), "bytes":view.len()});
        }
        state
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    address: u64,
    size: usize,
    accepted: bool,
    accepted_at: u64,
    write: bool,
}
pub struct Port {
    nor: Nor,
    request: Option<Request>,
    program_data: Option<(u64, Vec<u8>)>,
}
pub type Shared = Arc<Mutex<Port>>;
pub fn port_from_nor(nor: Nor) -> Shared {
    Arc::new(Mutex::new(Port {
        nor,
        request: None,
        program_data: None,
    }))
}
const WRITE_POLICY_CONTRADICTION: &str = "NOR write ranges contradict whole-array write protection";
/// `port_from_nor` after validating the declared write policies together, so
/// whole-array write protection and write ranges refuse each other with the
/// same error whichever was declared first.
pub fn try_port_from_nor(nor: Nor) -> Result<Shared, String> {
    if nor.write_protect && !nor.write_ranges.is_empty() {
        return Err(WRITE_POLICY_CONTRADICTION.into());
    }
    Ok(port_from_nor(nor))
}
impl Port {
    pub fn immutable_view(&self) -> Option<ImmutableView> {
        self.nor.immutable_view()
    }
    /// The array's and the controller's mapped-read epoch (see `Nor::epoch`).
    pub fn epoch(&self) -> Arc<AtomicU64> {
        self.nor.epoch()
    }
}
pub fn port(bytes: Vec<u8>, jedec: u32, geometry: Geometry) -> Result<Shared, String> {
    Ok(Arc::new(Mutex::new(Port {
        nor: Nor::new(bytes, jedec, geometry)?,
        request: None,
        program_data: None,
    })))
}

pub struct SerialFlashController {
    port: Shared,
    regs: [u32; 64],
    due: Option<(u64, u64)>,
    operations: u64,
    irq: u32,
    irq_level: bool,
    gate: Option<MappedReadGate>,
    pad: u32,
    mapped_misses: u64,
    epoch: Arc<AtomicU64>,
}
impl SerialFlashController {
    pub fn new(port: Shared, irq: u32) -> Self {
        let epoch = port.lock().unwrap().epoch();
        Self {
            epoch,
            port,
            regs: [0; 64],
            due: None,
            operations: 0,
            irq,
            irq_level: false,
            gate: None,
            pad: 0,
            mapped_misses: 0,
        }
    }
    /// Gates mapped aperture reads on the declared controller and pad state;
    /// the controller then also owns the gate's pad register word.
    pub fn with_mapped_read_gate(mut self, gate: MappedReadGate) -> Result<Self, String> {
        gate.validate()?;
        self.gate = Some(gate);
        Ok(self)
    }
    /// Begin an observation epoch only when no earlier mutation can complete later.
    pub fn reset_nor_program_coverage(&self) -> Result<(), String> {
        let mut port = self.port.lock().map_err(|_| "NOR port lock poisoned")?;
        if self.due.is_some()
            || port.nor.pending.is_some()
            || port.program_data.is_some()
            || port.request.as_ref().is_some_and(|request| request.write)
        {
            return Err(
                "Cannot reset NOR observation while a command or program is pending".into(),
            );
        }
        port.nor.program_coverage = ProgramCoverage::default();
        Ok(())
    }
    /// Export completed, explicitly backed array contents for a fresh boot.
    pub fn nor_medium(&self) -> Result<Vec<u8>, String> {
        let port = self.port.lock().map_err(|_| "NOR port lock poisoned")?;
        if self.due.is_some()
            || port.nor.pending.is_some()
            || port.program_data.is_some()
            || port.request.as_ref().is_some_and(|request| request.write)
        {
            return Err("Cannot export NOR while a command or program is pending".into());
        }
        let nor = &port.nor;
        let mut end = nor.bytes.len();
        if let Some(backing) = &nor.read_backing {
            for range in &backing.erased_ranges {
                if range.offset != end as u64 {
                    break;
                }
                end = (range.offset + range.length) as usize;
            }
        }
        if nor.overlay.iter().any(|(&page, bytes)| {
            let start = page * nor.geometry.page_bytes;
            start >= end
                || (start + bytes.len() > end
                    && bytes[end - start..].iter().any(|&byte| byte != 0xff))
        }) {
            return Err("NOR changes extend beyond contiguous backed media".into());
        }
        nor.read(FLASH, end)
    }
    /// Pad register word owned by the mapped-read gate, if any.
    pub fn pad_register(&self) -> Option<u64> {
        self.gate.as_ref().map(|g| g.pad.0)
    }
    /// Whether a mapped read in the current state returns array data
    /// (`Ok(true)`), the declared miss pattern (`Ok(false)`) or is refused.
    fn mapped_read_state(&self) -> Result<bool, String> {
        let Some(gate) = &self.gate else {
            return Ok(true);
        };
        let (control, clock, sample, mode) =
            (self.regs[0], self.regs[1], self.regs[4], self.regs[5]);
        let pad = self.pad & gate.pad.1 == gate.pad.2;
        let mut states = gate
            .states
            .iter()
            .filter(|s| {
                control & s.control.0 == s.control.1
                    && s.clock == clock
                    && s.mode == mode
                    && (pad || !s.pad)
            })
            .peekable();
        if states.peek().is_none() {
            return Err(format!(
                "Mapped NOR read in no declared controller state: control {control:#x}, clock {clock:#x}, \
                 mode {mode:#x}, sample {sample:#x}, pad register {:#x} = {:#x}",
                gate.pad.0, self.pad
            ));
        }
        Ok(states.any(|s| s.samples.contains(&sample)))
    }
    fn drive_irq(&mut self, cx: &mut Cx<'_>, level: bool) {
        if level != self.irq_level {
            self.irq_level = level;
            cx.set_irq(self.irq, level);
        }
    }
    fn known(o: usize) -> bool {
        matches!(
            o,
            0 | 4
                | 8
                | 0xc
                | 0x10
                | 0x14
                | 0x18
                | 0x1c
                | 0x20
                | 0x38
                | 0x40
                | 0x44
                | 0x60
                | 0x64
                | 0x68
                | 0x6c
                | 0x70
                | 0x74
                | 0x78
                | 0x7c
                | 0x80
                | 0x90
                | 0x94
                | 0x98
                | 0x9c
                | 0xa0
                | 0xa4
                | 0xa8
                | 0xb4
                | 0xb8
                | 0xbc
                | 0xe0
                | 0xf0
        )
    }
    fn access(
        &mut self,
        cx: &mut Cx<'_>,
        address: u64,
        size: u8,
        write: bool,
        value: u32,
    ) -> Result<u64, String> {
        if (FLASH..FLASH + FLASH_SIZE).contains(&address) {
            if write {
                return Err("CPU store to NOR aperture without a program command".into());
            }
            // A declared sampling miss is not permission to read outside the
            // attached input. Check coverage before counting or returning it.
            self.port
                .lock()
                .unwrap()
                .nor
                .check_read_backing(address, size as usize)?;
            if !self.mapped_read_state()? {
                self.mapped_misses += 1;
                let miss = self.gate.as_ref().unwrap().miss_byte;
                return Ok((0..size).fold(0, |v, n| v | u64::from(miss) << (8 * n)));
            }
            let bytes = self
                .port
                .lock()
                .unwrap()
                .nor
                .read_array(address, size as usize)?;
            return Ok(bytes
                .iter()
                .enumerate()
                .fold(0, |v, (n, b)| v | u64::from(*b) << (8 * n)));
        }
        if self.pad_register() == Some(address) {
            if size != 4 {
                return Err("Pad register access is not a word".into());
            }
            if write {
                let mask = value >> 16;
                let pad = (self.pad & !mask) | (value & mask);
                if pad != self.pad {
                    self.epoch.fetch_add(1, Ordering::SeqCst);
                }
                self.pad = pad;
            }
            return Ok(u64::from(self.pad));
        }
        let o = address.wrapping_sub(CONTROLLER) as usize;
        if size != 4 || o & 3 != 0 || !Self::known(o) {
            cx.unmodeled();
            return Ok(0);
        }
        if !write {
            return Ok(self.regs[o / 4] as u64);
        }
        // Control bit 31 is the command-done status, not part of the state a mapped read is taken in.
        let read_state = [
            self.regs[0] & !0x8000_0000,
            self.regs[1],
            self.regs[4],
            self.regs[5],
        ];
        if (o == 0x90 || o == 0x94)
            && ((o == 0x90 && value & 1 != 0) || self.due.is_some_and(|(_, token)| token == 1))
        {
            self.port.lock().unwrap().nor.check_command(
                if o == 0x90 {
                    value
                } else {
                    self.regs[0x90 / 4]
                },
                if o == 0x94 {
                    value
                } else {
                    self.regs[0x94 / 4]
                },
            )?;
        }
        match o {
            0 => self.regs[0] = (value & !0x80000000) | (self.regs[0] & 0x80000000),
            0xb4 => {
                // Functional initialization sequence inferred from X-T30 2.01
                // 01070144 / loader 00006ea8 and X-T3 5.11 01075e8c.
                // Eight ticks is acceptance timing, not measured hardware timing.
                if self.due.is_some_and(|(_, token)| ![5, 6].contains(&token)) {
                    return Err("Serial-flash initialization during an active command".into());
                }
                let configuration = value & !0x007f007f == 0xc0000000
                    && matches!((value >> 16) & 0x7f, 0x1f | 0x3f);
                match value {
                    // Alternate setup in 01070bb0 / X-T3 01076840. Preserve
                    // its prior passive storage behavior; no status inference.
                    0x80200020 if self.due.is_none() => {}
                    0 => {
                        self.due = None;
                        self.regs[0xbc / 4] &= !0x8001;
                    }
                    0x40000000 if self.due.is_none() => {
                        self.regs[0xbc / 4] &= !0x8001;
                        self.due = Some((cx.now() + 8, 5));
                        cx.schedule(cx.now() + 8, 5);
                    }
                    _ if configuration
                        && self.due.is_none()
                        && self.regs[0xbc / 4] & 0x8000 != 0 =>
                    {
                        self.regs[0xbc / 4] &= !1;
                        self.due = Some((cx.now() + 8, 6));
                        cx.schedule(cx.now() + 8, 6);
                    }
                    _ => cx.unmodeled(),
                }
                self.regs[o / 4] = value;
            }
            0x40 | 0xa0 => return Err("Write to serial-flash receive/status register".into()),
            0x90 if value & 1 != 0 => {
                if self.due.is_some() {
                    return Err("Serial-flash command while busy".into());
                }
                let command = (value >> 24) as u8;
                if !matches!(
                    command,
                    0x9f | 0x05 | 0x06 | 0x04 | 0x03 | 0x13 | 0x0b | 0x0c | 0xdc | 0x21
                ) {
                    return Err(format!("Unsupported XP4 flash command {command:#x}"));
                }
                self.port
                    .lock()
                    .unwrap()
                    .nor
                    .check_protected_command(value)?;
                if command != 0x05 && self.port.lock().unwrap().nor.pending.is_some() {
                    return Err("NOR command while array is busy".into());
                }
                self.regs[o / 4] = value | 2;
                self.regs[0] &= !0x80000000;
                self.regs[0x40 / 4] = 0;
                self.due = Some((cx.now() + 8, 1));
                cx.schedule(cx.now() + 8, 1);
            }
            0x60 if value & 0x20 != 0 => {
                self.regs[o / 4] &= !0x20;
            }
            0x60 if value & 1 != 0 => {
                if self.due.is_some() || self.port.lock().unwrap().request.is_some() {
                    return Err("Serial-flash read while busy".into());
                }
                let command = self.regs[0x20 / 4];
                if !matches!(command, 0x606 | 0x707) {
                    return Err(format!("Unsupported XP4 mapped-read command {command:#x}"));
                }
                let address = u64::from(self.regs[0x68 / 4]);
                let size = self.regs[0x6c / 4] as usize;
                if self.port.lock().unwrap().nor.pending.is_some() {
                    return Err("Mapped NOR read while busy".into());
                }
                self.port.lock().unwrap().nor.read_array(address, size)?;
                self.port.lock().unwrap().request = Some(Request {
                    address,
                    size,
                    accepted: false,
                    accepted_at: 0,
                    write: false,
                });
                self.regs[o / 4] = value & !0x20;
                self.due = Some((cx.now() + 8, 2));
                cx.schedule(cx.now() + 8, 2);
            }
            0x70 if value & 0x20 != 0 => self.regs[o / 4] &= !0x20,
            0x70 if value & 1 != 0 => {
                if self.due.is_some() || self.regs[0x20 / 4] != 0x202 {
                    return Err("Unsupported or busy XP4 program request".into());
                }
                if self.port.lock().unwrap().nor.write_protect {
                    return Err("NOR stream program on a write-protected array".into());
                }
                let address = u64::from(self.regs[0x78 / 4]);
                let size = self.regs[0x7c / 4] as usize;
                let mut port = self.port.lock().unwrap();
                if port.nor.pending.is_some() || !port.nor.write_enable || port.request.is_some() {
                    return Err("NOR stream program while busy or write-disabled".into());
                }
                port.nor.check_mutation(address, size)?;
                port.nor.read(address, size)?;
                port.request = Some(Request {
                    address,
                    size,
                    accepted: false,
                    accepted_at: 0,
                    write: true,
                });
                self.regs[o / 4] = value & !0x20;
                self.due = Some((cx.now() + 8, 4));
                cx.schedule(cx.now() + 8, 4);
            }
            _ => self.regs[o / 4] = value,
        }
        if read_state
            != [
                self.regs[0] & !0x8000_0000,
                self.regs[1],
                self.regs[4],
                self.regs[5],
            ]
        {
            self.epoch.fetch_add(1, Ordering::SeqCst);
        }
        // +44 rearms future completions; enabling it must not replay an old
        // completed command. Disabling it acknowledges the live IRQ latch.
        if self.regs[0x44 / 4] & 0x4000 == 0 || self.regs[0x40 / 4] & 0x4000 == 0 {
            self.drive_irq(cx, false);
        }
        Ok(0)
    }
}
impl fujimod_emulator_devices::capability::ExecuteInPlace for SerialFlashController {
    fn epoch(&self) -> u64 {
        self.port
            .lock()
            .map_or(u64::MAX, |port| port.epoch().load(Ordering::SeqCst))
    }
}
impl Device for SerialFlashController {
    fn flash_store(
        &self,
    ) -> Option<&(dyn fujimod_emulator_devices::capability::FlashStore + 'static)> {
        Some(self)
    }
    fn flash_store_mut(
        &mut self,
    ) -> Option<&mut (dyn fujimod_emulator_devices::capability::FlashStore + 'static)> {
        Some(self)
    }
    fn future_deadline_is_stable(&self) -> bool {
        // Pending program data is ready immediately. NOR operations retain their ticks.
        true
    }
    fn name(&self) -> &'static str {
        "xp4-serial-flash"
    }
    fn execute_in_place(
        &self,
    ) -> Option<&(dyn fujimod_emulator_devices::capability::ExecuteInPlace + 'static)> {
        Some(self)
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        match self.access(cx, address, size, false, 0) {
            Ok(v) => v,
            Err(e) => {
                cx.fail(e);
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if let Err(e) = self.access(cx, address, size, true, value as u32) {
            cx.fail(e);
        }
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        let port = self.port.lock().unwrap();
        self.due
            .map(|x| x.0)
            .into_iter()
            .chain(port.nor.pending.as_ref().map(|p| p.0))
            .chain(port.program_data.as_ref().map(|_| now))
            .min()
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let mut port = self.port.lock().unwrap();
        port.nor.complete(cx);
        if port.program_data.is_some()
            && let Some(request) = &port.request
            && let Err(e) = port.nor.check_mutation(request.address, request.size)
        {
            cx.fail(e);
            return;
        }
        if let Some((arrived, bytes)) = port.program_data.take() {
            let Some(request) = port
                .request
                .take()
                .filter(|r| r.write && r.accepted && r.size == bytes.len())
            else {
                cx.fail("Program FIFO has no matching controller request");
                return;
            };
            if let Err(e) = port.nor.begin(
                arrived,
                Mutation::Program {
                    address: request.address,
                    bytes,
                },
            ) {
                cx.fail(e);
            }
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        if !self.due.is_some_and(|(at, t)| at <= cx.now() && t == token) {
            return;
        }
        if token == 1
            && let Err(e) = self
                .port
                .lock()
                .unwrap()
                .nor
                .check_command(self.regs[0x90 / 4], self.regs[0x94 / 4])
        {
            cx.fail(e);
            return;
        }
        let accepted_at = self.due.unwrap().0;
        self.due = None;
        if token == 5 || token == 6 {
            self.regs[0xbc / 4] |= if token == 5 { 0x8000 } else { 1 };
            return; // No NOR command, DMA request or completion interrupt.
        }
        self.operations += 1;
        if token == 1 {
            let mut port = self.port.lock().unwrap();
            self.regs[0xa0 / 4] = match (self.regs[0x90 / 4] >> 24) as u8 {
                0x9f => {
                    let count = ((self.regs[0x90 / 4] >> 20) & 7) + 1;
                    if count > 3 {
                        cx.fail("XP4 JEDEC read exceeds three identity bytes");
                        return;
                    }
                    port.nor.jedec & (u32::MAX >> (32 - count * 8))
                }
                0x05 => port.nor.status(),
                0x06 => {
                    port.nor.write_enable = true;
                    0
                }
                0x04 => {
                    port.nor.write_enable = false;
                    0
                }
                command @ (0xdc | 0x21) => {
                    let control = self.regs[0x90 / 4];
                    if control & 0xb0000 != 0xb0000 {
                        cx.fail("NOR erase requires the four-byte address phase");
                        return;
                    }
                    let size = if command == 0xdc {
                        port.nor.geometry.erase_bytes
                    } else {
                        4096
                    };
                    let address = FLASH
                        + u64::from(self.regs[0x94 / 4]).wrapping_sub(FLASH) / size as u64
                            * size as u64;
                    if let Err(e) = port
                        .nor
                        .begin(accepted_at, Mutation::Erase { address, size })
                    {
                        cx.fail(e);
                        return;
                    }
                    0
                }
                _ => {
                    cx.fail("XP4 PIO flash data-address protocol is not modeled");
                    return;
                }
            };
            self.regs[0x90 / 4] &= !3;
            self.regs[0] |= 0x80000000;
            self.regs[0x40 / 4] |= 0x4000;
        } else if let Some(request) = &mut self.port.lock().unwrap().request {
            request.accepted = true;
            request.accepted_at = accepted_at;
            let o = if token == 4 { 0x70 } else { 0x60 };
            self.regs[o / 4] = (self.regs[o / 4] & !1) | 0x20;
        }
        if token == 1 {
            self.drive_irq(cx, self.regs[0x44 / 4] & 0x4000 != 0);
        }
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        self.capture_portable()
    }
    fn validate_checkpoint(
        &self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_portable(data)
    }
    fn restore_checkpoint(
        &mut self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.restore_portable(data)
    }
    fn save(&self) -> Value {
        let port = self.port.lock().unwrap();
        json!({"registers":self.regs.to_vec(),"next":self.due,"operations":self.operations,
            "jedec":port.nor.jedec,"nor":port.nor.snapshot(),"stream":port.request,
            "program_fifo":port.program_data,"irq":self.irq,"irq_level":self.irq_level,
            "mapped_read_gate":self.gate,"pad":self.pad,"mapped_misses":self.mapped_misses})
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        self.restore_state(value)
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    #[serde(rename = "registers")]
    regs: [u32; 14],
    #[serde(rename = "next")]
    due: Option<u64>,
    submitted: bool,
    completed: u64,
    submitted_at: u64,
}
impl Channel {
    /// The fixed side (`+0x1c` or `+0x20` bit 2) is a peripheral FIFO.
    fn fifo(&self) -> bool {
        let fixed = |config: usize, address: usize| {
            self.regs[config / 4] & 4 != 0 && u64::from(self.regs[address / 4]) >= PERIPHERAL_FIFOS
        };
        fixed(0x1c, 0x14) || fixed(0x20, 0x18)
    }
}
/// A running full-duplex exchange through a declared synchronous serial
/// controller (see [`crate::serial_link`]).
///
/// Observed register behavior: with the controller's transmit and receive
/// requests enabled (its `+0x24` = 3), a driver starts a receive channel whose
/// fixed source is the controller's data register (`+0x1c` = 4, `+0x20` = 0),
/// then a transmit channel of the same length whose fixed destination is it
/// (`+0x1c` = 0, `+0x20` = 4), one byte per unit. It detects completion only
/// through the receive channel's IRQ, then stops both channels.
///
/// The exchange starts when the transmit channel starts (nothing shifts
/// before a master transmits) and lasts one controller word time per word,
/// with no setup charge: the controller's clock paces it, as a declared
/// audio FIFO paces its block. When the last word has shifted, every
/// transmitted word (read from RAM then) has gone through the controller's
/// input peer at its own shift tick, the received words are written to the
/// receive buffer, and both channels complete as a finished block does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SpiExchange {
    receive: usize,
    transmit: usize,
    /// Tick the transmit channel started.
    start: u64,
    words: u64,
    /// Bytes per transfer: one word.
    width: u64,
    bits: u32,
    word_ticks: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    timed: bool,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    progress: u64,
}
fn is_false(value: &bool) -> bool {
    !*value
}
fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}
impl SpiExchange {
    /// Tick at which the last word has shifted.
    fn end(&self) -> Option<u64> {
        self.words
            .checked_mul(self.word_ticks)
            .and_then(|ticks| self.start.checked_add(ticks))
    }
}
pub struct DmaController {
    panel: Option<crate::dotlcd::Shared>,
    receiver: Option<crate::tx_receiver::SharedReceiver>,
    /// Declared synchronous serial controllers by data register.
    serial: Option<crate::serial_link::SerialLinks>,
    /// Running exchanges by data register.
    spi: BTreeMap<u64, SpiExchange>,
    port: Option<Shared>,
    standalone_admitted: bool,
    channels: [Channel; 16],
    routes: [u32; 16],
    mux: BTreeMap<u64, u32>,
    mux_changed: [u64; 16],
    /// Per-channel request words at `0xfff4a800 + n*8` (+0 control, +4 selector).
    request: BTreeMap<u64, u32>,
    audio: Option<AudioPacing>,
    /// Declared storage channels that follow a linked descriptor list (see
    /// [`DmaController::with_linked`]).
    linked: Vec<usize>,
    /// Frames the test microphone has delivered (see [`TestMicrophone`]).
    microphone_frames: u64,
}
impl DmaController {
    pub fn new(port: Shared, routes: [u32; 16]) -> Self {
        Self {
            panel: None,
            receiver: None,
            serial: None,
            spi: BTreeMap::new(),
            port: Some(port),
            standalone_admitted: false,
            channels: Default::default(),
            routes,
            mux: BTreeMap::new(),
            mux_changed: [0; 16],
            request: BTreeMap::new(),
            audio: None,
            linked: Vec::new(),
            microphone_frames: 0,
        }
    }
    /// Declares the audio channels (see [`AudioPacing`]); `None` keeps every
    /// channel unchanged.
    pub fn with_audio(mut self, audio: Option<AudioPacing>) -> Result<Self, String> {
        if let Some(a) = &audio {
            let unique: std::collections::BTreeSet<_> = a.channels.iter().collect();
            if self.port.is_none()
                || a.channels.is_empty()
                || unique.len() != a.channels.len()
                || a.channels.iter().any(|&n| n >= 16)
                || a.bytes_per_second == 0
                || a.ticks_per_second == 0
            {
                return Err("Invalid XP4 DMA audio channels".into());
            }
            if let Some(m) = &a.microphone
                && (m.fifo < PERIPHERAL_FIFOS
                    || m.fifo & 3 != 0
                    || m.slots.is_empty()
                    || m.slots.len() > 8
                    || m.shift >= 32)
            {
                return Err("Invalid XP4 DMA test microphone".into());
            }
        }
        self.audio = audio;
        Ok(self)
    }
    /// Declares storage channels that follow a linked descriptor list, as an
    /// audio channel does (`+0x24` bits 31..4 the next descriptor's address,
    /// bit 0 set, bits 1..3 clear; at the end of each block the channel loads
    /// `+0x10..+0x24` from the six words there and keeps running). Only the
    /// end of the list raises the channel IRQ and `+0x30` bit 0. An empty list
    /// keeps every channel unchanged; an audio channel already links.
    ///
    /// X-T3 5.11 RAW conversion copies a RAW frame line by line through
    /// channel 1 (GIC 208): one descriptor a line of `0x31e0` bytes, each
    /// `0x20` bytes after the last, then develops the copy.
    pub fn with_linked(mut self, channels: Vec<usize>) -> Result<Self, String> {
        let unique: std::collections::BTreeSet<_> = channels.iter().collect();
        if unique.len() != channels.len()
            || channels.iter().any(|&n| n >= 16 || self.audio(n).is_some())
        {
            return Err("Invalid XP4 DMA linked channels".into());
        }
        self.linked = channels;
        Ok(self)
    }
    fn microphone(&self) -> Option<&TestMicrophone> {
        self.audio.as_ref().and_then(|a| a.microphone.as_ref())
    }
    /// Receive block of paced channel `n` from the test microphone FIFO, in
    /// whole frames of 4-byte units; `None` when channel `n` does not read it.
    fn microphone_block(&mut self, n: usize) -> Result<Option<Vec<u8>>, String> {
        let Some(m) = self.microphone().filter(|_| self.paced(n)) else {
            return Ok(None);
        };
        let c = &self.channels[n];
        if c.regs[0x1c / 4] & 4 == 0 || u64::from(c.regs[0x14 / 4]) != m.fifo {
            return Ok(None);
        }
        let size = u64::from(c.regs[0x10 / 4]) + 1;
        let frame = 4 * m.slots.len() as u64;
        if (c.regs[0x1c / 4] >> 16) & 3 != 2 || !size.is_multiple_of(frame) {
            return Err("XP4 DMA test microphone block is not whole 4-byte frames".into());
        }
        let data = m.frames(self.microphone_frames, size / frame);
        self.microphone_frames += size / frame;
        Ok(Some(data))
    }
    fn audio(&self, n: usize) -> Option<&AudioPacing> {
        self.audio.as_ref().filter(|a| a.channels.contains(&n))
    }
    /// Channel `n` is a declared audio channel with a peripheral FIFO side.
    fn paced(&self, n: usize) -> bool {
        self.audio(n).is_some() && self.channels[n].fifo()
    }
    /// Ticks a paced block of `bytes` lasts on channel `n`.
    fn paced_ticks(&self, n: usize, bytes: u64) -> Option<u64> {
        let a = self.audio(n)?;
        u64::try_from(
            u128::from(bytes) * u128::from(a.ticks_per_second) / u128::from(a.bytes_per_second),
        )
        .ok()
    }
    /// Bytes a running paced block of channel `n` has moved at `now`, in
    /// whole transfer units of its incremented side (`config` = that side's
    /// configuration word).
    fn paced_moved(&self, n: usize, now: u64, config: usize) -> u32 {
        let (Some(a), c) = (self.audio(n), &self.channels[n]) else {
            return 0;
        };
        let bytes = u64::from(c.regs[0x10 / 4]) + 1;
        let elapsed = now.saturating_sub(c.submitted_at);
        let moved =
            u128::from(elapsed) * u128::from(a.bytes_per_second) / u128::from(a.ticks_per_second);
        let moved = moved.min(u128::from(bytes)) as u64;
        let width = 1u64 << ((c.regs[config / 4] >> 16) & 3);
        (moved - moved % width) as u32
    }
    pub const STANDALONE_RESET: &str = "experimental-zero-registers-v1";
    pub const STANDALONE_TIMING: &str = "functional-16-setup-16-bytes-v1";
    pub fn standalone(routes: [u32; 16], reset: &str, timing: &str) -> Result<Self, String> {
        let unique: std::collections::BTreeSet<_> = routes.iter().copied().collect();
        if reset != Self::STANDALONE_RESET
            || timing != Self::STANDALONE_TIMING
            || unique.len() != 16
            || routes.iter().any(|irq| !(32..512).contains(irq))
        {
            return Err("Invalid explicit standalone XP4 DMA profiles or IRQ routes".into());
        }
        Ok(Self {
            panel: None,
            receiver: None,
            serial: None,
            spi: BTreeMap::new(),
            port: None,
            standalone_admitted: false,
            channels: Default::default(),
            routes,
            mux: BTreeMap::new(),
            mux_changed: [0; 16],
            request: BTreeMap::new(),
            audio: None,
            linked: Vec::new(),
            microphone_frames: 0,
        })
    }
    pub fn with_panel(mut self, panel: crate::dotlcd::Shared) -> Self {
        self.panel = Some(panel);
        self
    }
    pub fn with_receiver(mut self, receiver: crate::tx_receiver::SharedReceiver) -> Self {
        self.receiver = Some(receiver);
        self
    }
    /// Connects the declared synchronous serial controllers (see
    /// [`SpiExchange`]). Channels whose fixed side is none of their data
    /// registers keep every other behavior.
    pub fn with_serial_links(mut self, links: crate::serial_link::SerialLinks) -> Self {
        self.serial = Some(links);
        self
    }
    /// The declared serial controller channel `c` moves words through: its
    /// data register, and whether the channel transmits (fixed destination)
    /// rather than receives (fixed source).
    fn spi_side_of(&self, c: &Channel) -> Option<(u64, bool)> {
        let links = self.serial.as_ref()?;
        let (src, dst) = (u64::from(c.regs[0x14 / 4]), u64::from(c.regs[0x18 / 4]));
        if c.regs[0x20 / 4] & 4 != 0 && links.contains(dst) {
            Some((dst, true))
        } else if c.regs[0x1c / 4] & 4 != 0 && links.contains(src) {
            Some((src, false))
        } else {
            None
        }
    }
    /// Data register of the running exchange channel `n` belongs to.
    fn spi_exchange_of(&self, n: usize) -> Option<u64> {
        self.spi
            .iter()
            .find(|(_, x)| x.receive == n || x.transmit == n)
            .map(|(&register, _)| register)
    }
    /// A submitted receive channel on `register` other than `n`.
    fn spi_receiver(&self, register: u64, n: usize) -> Option<usize> {
        (0..16).find(|&m| {
            m != n
                && self.channels[m].submitted
                && self.spi_side_of(&self.channels[m]) == Some((register, false))
        })
    }
    /// Bytes per transfer of a serial controller channel, when its source and
    /// destination configuration (`+0x1c`, `+0x20`: fixed flag bit 2, unit
    /// minus one in bits 8..15, log2 width in bits 16..17) move one transfer
    /// per unit, with the same width on both sides and the fixed flag on the
    /// data register side only.
    fn spi_width(c: &Channel, transmit: bool) -> Option<u64> {
        let width = (c.regs[0x1c / 4] >> 16) & 3;
        let (source, destination) = if transmit { (0, 4) } else { (4, 0) };
        (c.regs[0x1c / 4] == width << 16 | source && c.regs[0x20 / 4] == width << 16 | destination)
            .then_some(1 << width)
    }
    /// Request line routed to channel `n` (`0xfff4a500 + (n / 2) * 4`, lane
    /// `n % 2`), recorded but not required for serial controller exchanges.
    fn request_line(&self, n: usize) -> u64 {
        let mux = *self
            .mux
            .get(&(0xfff4a500 + (n / 2) as u64 * 4))
            .unwrap_or(&0);
        u64::from((mux >> ((n % 2) * 8)) & 63)
    }
    /// Starts channel `n`, whose fixed side is the data register `register` of
    /// a declared serial controller (see [`SpiExchange`]).
    fn start_spi(
        &mut self,
        cx: &mut Cx<'_>,
        n: usize,
        (register, transmit): (u64, bool),
        value: u32,
    ) -> Result<(), String> {
        let c = &self.channels[n];
        if c.submitted {
            return Err("XP4 DMA channel start while busy".into());
        }
        if self.audio(n).is_some() {
            return Err("XP4 SPI DMA on a declared audio channel is not modeled".into());
        }
        if c.regs[0x24 / 4] != 0 {
            return Err("XP4 SPI DMA cannot link a next descriptor (+0x24 must be 0)".into());
        }
        let Some(width) = Self::spi_width(c, transmit) else {
            return Err(
                "XP4 SPI DMA must move one word per unit, fixed on the data register side only"
                    .into(),
            );
        };
        let peer = self
            .serial
            .as_ref()
            .and_then(|links| links.get(register))
            .ok_or("XP4 SPI DMA controller is not declared")?;
        let (bit, direction) = if transmit {
            (1, "transmit")
        } else {
            (2, "receive")
        };
        if peer.requests()? & bit == 0 {
            return Err(format!(
                "XP4 SPI DMA {direction} request is not enabled at {:#x} (+0x24 bit {})",
                register - 8,
                bit >> 1
            ));
        }
        peer.check_idle()?;
        let now = cx.now();
        if !transmit {
            if self.spi_receiver(register, n).is_some() {
                return Err("XP4 SPI DMA already has a receive channel on this controller".into());
            }
            // Nothing shifts until a transmit channel feeds the controller.
            let c = &mut self.channels[n];
            c.regs[0x28 / 4] = value;
            c.regs[0x30 / 4] = 0x10000;
            c.submitted = true;
            c.submitted_at = now;
            return Ok(());
        }
        let Some(receive) = self.spi_receiver(register, n) else {
            return Err("XP4 SPI DMA transmit needs a running receive channel on the same controller (transmit-only or transmit-first exchanges are not modeled)".into());
        };
        let rx = &self.channels[receive];
        if rx.regs[0x10 / 4] != c.regs[0x10 / 4] {
            return Err("XP4 SPI DMA transmit and receive lengths differ".into());
        }
        if Self::spi_width(rx, false) != Some(width) {
            return Err("XP4 SPI DMA transmit and receive transfer widths differ".into());
        }
        let bytes = u64::from(c.regs[0x10 / 4]) + 1;
        let timed = peer.timed()?;
        let exchange = peer.begin(now, bytes, width)?;
        let x = SpiExchange {
            receive,
            transmit: n,
            start: now,
            words: bytes / width,
            width,
            bits: exchange.bits,
            word_ticks: exchange.word_ticks,
            timed,
            progress: 0,
        };
        if x.end() != Some(exchange.end) || u64::from(exchange.bits.div_ceil(8)) != width {
            let _ = peer.finish(now, exchange.end);
            return Err("XP4 SPI DMA exchange timing differs from the controller's".into());
        }
        for m in [n, receive] {
            let due = if x.timed {
                now + x.word_ticks
            } else {
                exchange.end
            };
            self.channels[m].due = Some(due);
            cx.schedule(due, m as u64);
        }
        let c = &mut self.channels[n];
        c.regs[0x28 / 4] = value;
        c.regs[0x30 / 4] = 0x10000;
        c.submitted = true;
        c.submitted_at = now;
        self.spi.insert(register, x);
        cx.record(Record::new(
            "XP4 SPI DMA exchange start",
            [
                ("data_register", Field::int(register)),
                ("receive_channel", Field::int(receive as u64)),
                ("transmit_channel", Field::int(n as u64)),
                ("receive_request", Field::int(self.request_line(receive))),
                ("transmit_request", Field::int(self.request_line(n))),
                ("bytes", Field::int(bytes)),
                ("word_ticks", Field::int(exchange.word_ticks)),
                ("tick", Field::int(now)),
                ("end", Field::int(exchange.end)),
            ],
        ));
        Ok(())
    }
    /// Shift and record one word; callers decide when RX becomes visible.
    fn shift_spi_word(
        cx: &mut Cx<'_>,
        peer: &dyn crate::serial_link::SerialPeer,
        register: u64,
        bits: u32,
        tx: &[u8],
        tick: u64,
    ) -> Result<[u8; 2], String> {
        let value = tx.iter().rev().fold(0u16, |v, &b| v << 8 | u16::from(b));
        let received = peer.shift(value, tick)?;
        cx.record(Record::new(
            "XP4 SPI DMA word",
            [
                ("data_register", Field::int(register)),
                ("tx", Field::int(value)),
                ("rx", Field::int(received)),
                ("bits", Field::int(bits)),
                ("tick", Field::int(tick)),
            ],
        ));
        Ok(received.to_le_bytes())
    }
    /// The last word of the exchange through `register` has shifted.
    fn complete_spi(&mut self, cx: &mut Cx<'_>, register: u64) -> Result<(), String> {
        let x = *self
            .spi
            .get(&register)
            .ok_or("XP4 SPI DMA exchange is missing")?;
        let end = x.end().ok_or("XP4 DMA deadline overflow")?;
        let peer = self
            .serial
            .as_ref()
            .and_then(|links| links.get(register))
            .ok_or("XP4 SPI DMA controller is not declared")?;
        let width = x.width as usize;
        let size = x.words as usize * width;
        if x.timed {
            peer.verify(crate::serial_link::TransferProgress {
                start: x.start,
                end,
                width: x.width,
                words: x.words,
                completed: x.progress,
            })?;
            let tick = x.start + (x.progress + 1) * x.word_ticks;
            if cx.now() != tick {
                return Err("XP4 SPI DMA missed timed word".into());
            }
            let offset = x.progress * x.width;
            let tx = cx.ram_bytes(
                u64::from(self.channels[x.transmit].regs[0x14 / 4]) + offset,
                width,
            )?;
            let received = Self::shift_spi_word(cx, peer.as_ref(), register, x.bits, &tx, tick)?;
            if peer.supply_is_off()? {
                cx.power_off()?;
                return Ok(());
            }
            cx.ram_write(
                u64::from(self.channels[x.receive].regs[0x18 / 4]) + offset,
                &received[..width],
            )?;
            let next = x.progress + 1;
            self.spi.get_mut(&register).unwrap().progress = next;
            if next < x.words {
                let due = tick + x.word_ticks;
                for n in [x.transmit, x.receive] {
                    self.channels[n].due = Some(due);
                    cx.schedule(due, n as u64);
                }
                return Ok(());
            }
            peer.finish(x.start, end)?;
        } else {
            let tx = cx.ram_bytes(u64::from(self.channels[x.transmit].regs[0x14 / 4]), size)?;
            let mut rx = Vec::with_capacity(size);
            for (index, word) in tx.chunks_exact(width).enumerate() {
                let tick = x.start + (index as u64 + 1) * x.word_ticks;
                let received =
                    Self::shift_spi_word(cx, peer.as_ref(), register, x.bits, word, tick)?;
                rx.extend_from_slice(&received[..width]);
            }
            cx.ram_write(u64::from(self.channels[x.receive].regs[0x18 / 4]), &rx)?;
            peer.finish(x.start, end)?;
        }
        self.spi.remove(&register);
        for n in [x.transmit, x.receive] {
            let c = &mut self.channels[n];
            let (src, dst) = (u64::from(c.regs[0x14 / 4]), u64::from(c.regs[0x18 / 4]));
            if c.regs[0x1c / 4] & 4 == 0 {
                c.regs[0x14 / 4] = c.regs[0x14 / 4].wrapping_add(size as u32);
            }
            if c.regs[0x20 / 4] & 4 == 0 {
                c.regs[0x18 / 4] = c.regs[0x18 / 4].wrapping_add(size as u32);
            }
            c.regs[0x30 / 4] = 1;
            c.regs[0x28 / 4] &= !0x10000000;
            c.submitted = false;
            c.due = None;
            c.completed += 1;
            cx.set_irq(self.routes[n], true);
            cx.record(Record::new(
                "XP4 DMA complete",
                [
                    ("channel", Field::int(n as u64)),
                    ("source", Field::int(src)),
                    ("destination", Field::int(dst)),
                    ("size", Field::int(size as u64)),
                    ("irq", Field::int(self.routes[n])),
                    ("tick", Field::int(end)),
                ],
            ));
        }
        Ok(())
    }
    fn admit(&mut self, cx: &mut Cx<'_>) {
        if self.port.is_some() || self.standalone_admitted {
            return;
        }
        cx.record(Record::new("XP4 standalone DMA experimental assumptions; no serial-flash peer", [
            ("reset_profile", Field::constant(Self::STANDALONE_RESET)),
            ("timing_profile", Field::constant(Self::STANDALONE_TIMING)),
            ("law", Field::constant("Declared zero registers and 16+ceil(bytes/16) ticks; not measured hardware reset/timing")),
        ]));
        self.standalone_admitted = true;
    }
    fn needs_flash(c: &Channel) -> bool {
        let count = u64::from(c.regs[0x10 / 4]) + 1;
        let extent = |configuration: u32| {
            if configuration & 4 != 0 {
                1u64 << ((configuration >> 16) & 3)
            } else {
                count
            }
        };
        let intersects = |address: u32, size: u64| {
            let address = u64::from(address);
            address < FLASH + FLASH_SIZE && address + size > FLASH
        };
        intersects(c.regs[0x14 / 4], extent(c.regs[0x1c / 4]))
            || intersects(c.regs[0x18 / 4], extent(c.regs[0x20 / 4]))
    }
    fn standalone_deadline(c: &Channel) -> Option<u64> {
        c.submitted_at
            .checked_add(16)?
            .checked_add((u64::from(c.regs[0x10 / 4]) + 1).div_ceil(16))
    }
    fn ready_time(&self, n: usize) -> Option<u64> {
        let c = &self.channels[n];
        if !c.submitted || c.due.is_some() {
            return None;
        }
        // A serial controller channel waits for its exchange, which sets
        // both deadlines when it starts.
        if self.spi_side_of(c).is_some() {
            return None;
        }
        let src = u64::from(c.regs[0x14 / 4]);
        let dst = u64::from(c.regs[0x18 / 4]);
        let write = (FLASH..FLASH + FLASH_SIZE).contains(&dst);
        if dst == crate::dotlcd::FIFO
            && let Some(panel) = &self.panel
        {
            let panel = panel.lock().unwrap();
            let mux = self
                .mux
                .get(&(0xfff4a500 + (n / 2) as u64 * 4))
                .copied()
                .unwrap_or(0);
            let request = (mux >> ((n % 2) * 8)) & 63;
            return (request == 21 && panel.armed)
                .then_some(c.submitted_at.max(panel.armed_at).max(self.mux_changed[n]));
        }
        if !(FLASH..FLASH + FLASH_SIZE).contains(&src) && !write {
            if c.regs[0x20 / 4] & 4 != 0
                && !self.paced(n)
                && let Some(receiver) = &self.receiver
            {
                let mux = *self
                    .mux
                    .get(&(0xfff4a500 + (n / 2) as u64 * 4))
                    .unwrap_or(&0);
                let request = ((mux >> ((n % 2) * 8)) & 63) as u8;
                return receiver
                    .lock()
                    .ok()?
                    .ready_at(dst as u32, request, c.regs[4] as usize + 1)
                    .map(|at| at.max(c.submitted_at).max(self.mux_changed[n]));
            }
            return Some(c.submitted_at);
        }
        let mux = *self
            .mux
            .get(&(0xfff4a500 + (n / 2) as u64 * 4))
            .unwrap_or(&0);
        if (mux >> ((n % 2) * 8)) & 63 != if write { 43 } else { 42 } {
            return None;
        }
        if self.port.is_none() {
            return Some(c.submitted_at);
        }
        self.port
            .as_ref()?
            .lock()
            .unwrap()
            .request
            .as_ref()
            .filter(|r| {
                r.accepted
                    && r.write == write
                    && r.address == if write { dst } else { src }
                    && r.size == c.regs[0x10 / 4] as usize + 1
            })
            .map(|r| c.submitted_at.max(r.accepted_at).max(self.mux_changed[n]))
    }
    fn access(
        &mut self,
        cx: &mut Cx<'_>,
        address: u64,
        size: u8,
        write: bool,
        value: u32,
    ) -> Result<u64, String> {
        if size != 4 || address & 3 != 0 {
            cx.unmodeled();
            return Ok(0);
        }
        if (0xfff4a500..0xfff4a520).contains(&address) {
            if write {
                if value & !0x01013f3f != 0 {
                    cx.unmodeled();
                    return Ok(0);
                }
                self.admit(cx);
                let word = self.mux.entry(address).or_default();
                // 107bb3c writes both selector fields but strobes only the
                // selected channel's lane. The unstrobed neighbor stays live.
                let first = ((address - 0xfff4a500) / 4 * 2) as usize;
                for (lane, (strobe, shift)) in
                    [(0x10000, 0), (0x1000000, 8)].into_iter().enumerate()
                {
                    if value & strobe != 0 {
                        if (*word ^ value) & (63 << shift) != 0 {
                            self.mux_changed[first + lane] = cx.now();
                        }
                        *word = (*word & !(63 << shift)) | (value & (63 << shift));
                    }
                }
            }
            if !write {
                self.admit(cx);
            }
            return Ok(u64::from(*self.mux.get(&address).unwrap_or(&0)));
        }
        if (0xfff4a800..0xfff4a880).contains(&address) {
            if write {
                self.request.insert(address, value);
            }
            return Ok(u64::from(*self.request.get(&address).unwrap_or(&0)));
        }
        let rel = address.wrapping_sub(DMA);
        let n = (rel / 0x1000) as usize;
        let o = (rel % 0x1000) as usize;
        if n >= 16
            || !matches!(
                o,
                0 | 0x10 | 0x14 | 0x18 | 0x1c | 0x20 | 0x24 | 0x28 | 0x2c | 0x30 | 0x34
            )
        {
            cx.unmodeled();
            return Ok(0);
        }
        if self.port.is_none() && write && o == 0x28 && value & 0x10000001 == 0x10000001 {
            let c = &self.channels[n];
            if Self::needs_flash(c) {
                return Err(
                    "Standalone XP4 DMA has no serial-flash peer for this descriptor".into(),
                );
            }
            let count = u64::from(c.regs[0x10 / 4]) + 1;
            if c.submitted
                || count > FLASH_SIZE
                || c.regs[0x24 / 4] != 0
                || cx
                    .now()
                    .checked_add(16)
                    .and_then(|at| at.checked_add(count.div_ceil(16)))
                    .is_none()
            {
                return Err("Invalid or overflowing standalone XP4 DMA submission".into());
            }
        }
        if write
            && o == 0x28
            && value & 0x10000001 == 0x10000001
            && let Some(port) = &self.port
        {
            let c = &self.channels[n];
            port.lock()
                .unwrap()
                .nor
                .check_mutation(u64::from(c.regs[0x18 / 4]), c.regs[0x10 / 4] as usize + 1)?;
        }
        self.admit(cx);
        if write
            && matches!(o, 0x28 | 0x30)
            && let Some(side) = self.spi_side_of(&self.channels[n])
        {
            if o == 0x28 && value & 0x10000001 == 0x10000001 {
                return self.start_spi(cx, n, side, value).map(|()| 0);
            }
            if self.spi_exchange_of(n).is_some() {
                return Err(if o == 0x28 {
                    "XP4 SPI DMA channel stopped during its exchange"
                } else {
                    "XP4 SPI DMA channel status written during its exchange"
                }
                .into());
            }
            // A waiting receive channel may be stopped (+0x28), not acknowledged.
            if o == 0x30 && self.channels[n].submitted {
                return Err(
                    "XP4 SPI DMA channel status written while it waits for its exchange".into(),
                );
            }
        }
        // An audio or declared linked channel follows its list.
        let links = self.audio(n).is_some() || self.linked.contains(&n);
        if !write && matches!(o, 0x14 | 0x18) && self.channels[n].submitted && self.paced(n) {
            // A paced block moves continuously: its incremented address reads
            // where the transfer has got to (X-T3 5.11 0x107b63c reads +0x30,
            // +0x14 and +0x18 while core 3 polls the movie audio ring).
            let config = if o == 0x14 { 0x1c } else { 0x20 };
            let c = &self.channels[n];
            if c.regs[config / 4] & 4 == 0 {
                let moved = self.paced_moved(n, cx.now(), config);
                return Ok(u64::from(c.regs[o / 4].wrapping_add(moved)));
            }
        }
        let c = &mut self.channels[n];
        if !write {
            return Ok(c.regs[o / 4] as u64);
        }
        match o {
            0x28 => {
                c.regs[o / 4] = value;
                if value & 0x10000001 == 0x10000001 {
                    if c.submitted {
                        return Err("XP4 DMA channel start while busy".into());
                    }
                    let count = u64::from(c.regs[0x10 / 4]) + 1;
                    // An audio or declared linked channel may link its next
                    // descriptor: +0x24 bits 31..4 address, bit 0 linked
                    // (0x107ba50 writes (x << 4) | 1); bits 1..3 are not
                    // modeled.
                    let next = c.regs[0x24 / 4];
                    if count > FLASH_SIZE || if links { next & 0xe != 0 } else { next != 0 } {
                        return Err(format!(
                            "Unsupported XP4 DMA extent/repeat: channel {n}, {count} bytes, \
                             next {next:#x}, from {:#x} to {:#x}, config {:#x}/{:#x}",
                            c.regs[0x14 / 4],
                            c.regs[0x18 / 4],
                            c.regs[0x1c / 4],
                            c.regs[0x20 / 4]
                        ));
                    }
                    c.regs[0x30 / 4] = 0x10000;
                    c.submitted = true;
                    c.submitted_at = cx.now();
                } else if value & 0x10000000 == 0 {
                    if u64::from(c.regs[0x18 / 4]) == crate::dotlcd::FIFO
                        && let Some(panel) = &self.panel
                    {
                        panel.lock().unwrap().cancel(c.submitted)?;
                    }
                    c.submitted = false;
                    c.due = None;
                    c.regs[0x30 / 4] &= !0x10000;
                }
            }
            0x30 => {
                // A running linked channel acknowledges one block and
                // keeps running.
                c.regs[o / 4] = if links && c.submitted { 0x10000 } else { 0 };
                cx.set_irq(self.routes[n], false);
            }
            _ => {
                if c.submitted {
                    return Err("XP4 DMA reconfiguration while active".into());
                }
                c.regs[o / 4] = value;
            }
        }
        Ok(0)
    }
    fn complete(&mut self, cx: &mut Cx<'_>, n: usize) -> Result<(), String> {
        let microphone = self.microphone_block(n)?;
        let audio = self.audio(n).map(|a| a.irq_at_end);
        let listed = self.linked.contains(&n);
        let paced = self.paced(n);
        let c = &mut self.channels[n];
        let src = u64::from(c.regs[0x14 / 4]);
        let dst = u64::from(c.regs[0x18 / 4]);
        let size = c.regs[0x10 / 4] as usize + 1;
        if let Some(port) = &self.port {
            port.lock().unwrap().nor.check_mutation(dst, size)?;
        }
        let completed_at = c.due.unwrap();
        let program = (FLASH..FLASH + FLASH_SIZE).contains(&dst);
        // A declared audio FIFO with nothing attached: a receive block is
        // silence, a transmit block leaves the chip.
        let silence = paced && c.regs[0x1c / 4] & 4 != 0 && src >= PERIPHERAL_FIFOS;
        let sink = paced && c.regs[0x20 / 4] & 4 != 0 && dst >= PERIPHERAL_FIFOS;
        if sink && !size.is_multiple_of(1usize << ((c.regs[0x20 / 4] >> 16) & 3)) {
            return Err("XP4 DMA count is not a multiple of transfer width".into());
        }
        let panel = self.panel.as_ref().filter(|_| dst == crate::dotlcd::FIFO);
        if panel.is_some_and(|p| size != p.lock().unwrap().transfer_bytes())
            || panel.is_some()
                && (c.regs[0x1c / 4] != 0x20000
                    || c.regs[0x20 / 4] != 0x20004
                    || (FLASH..FLASH + FLASH_SIZE).contains(&src))
        {
            return Err("Unsupported dot-LCD DMA geometry".into());
        }
        if c.regs[0x20 / 4] & 4 != 0
            && !program
            && !sink
            && panel.is_none()
            && self.receiver.is_none()
        {
            return Err("XP4 fixed-destination DMA is not modeled".into());
        }
        // A declared linked channel's head block narrower than its source
        // width moves nothing and loads its list (X-T4 2.12 RAW CONVERSION
        // starts with a one-byte, fixed-source, 8-byte-wide head whose next
        // descriptor repeats its source).
        let head =
            listed && c.regs[0x24 / 4] & 1 != 0 && size < 1usize << ((c.regs[0x1c / 4] >> 16) & 3);
        let data = if head {
            Vec::new()
        } else if (FLASH..FLASH + FLASH_SIZE).contains(&src) {
            let port = self
                .port
                .as_ref()
                .ok_or("Standalone DMA cannot read serial flash")?
                .lock()
                .unwrap();
            let r = port
                .request
                .as_ref()
                .ok_or("DMA without serial-flash request")?;
            if !r.accepted || r.write || r.address != src || r.size != size {
                return Err("DMA differs from serial-flash request".into());
            }
            port.nor.read_array(src, size)?
        } else if c.regs[0x1c / 4] & 4 != 0 {
            let width = 1usize << ((c.regs[0x1c / 4] >> 16) & 3);
            if !size.is_multiple_of(width) {
                return Err("XP4 DMA count is not a multiple of transfer width".into());
            }
            if let Some(data) = microphone {
                data
            } else if silence {
                vec![0; size]
            } else {
                let mut sample = [0; 8];
                let sample = &mut sample[..width];
                cx.ram_read(src, sample)?;
                sample.repeat(size / width)
            }
        } else {
            cx.ram_bytes(src, size)?
        };
        if let Some(panel) = panel {
            panel.lock().unwrap().accept(&data, src, completed_at)?;
        } else if sink {
            // The samples leave the chip.
        } else if !program && c.regs[0x20 / 4] & 4 != 0 {
            if c.regs[0x1c / 4] != 0x20000 || c.regs[0x20 / 4] != 0x20004 || !size.is_multiple_of(4)
            {
                return Err("Unsupported transmit word geometry".into());
            }
            let mux = *self
                .mux
                .get(&(0xfff4a500 + (n / 2) as u64 * 4))
                .unwrap_or(&0);
            let request = ((mux >> ((n % 2) * 8)) & 63) as u8;
            self.receiver
                .as_ref()
                .ok_or("Missing transmit receiver")?
                .lock()
                .map_err(|_| "Transmit receiver lock poisoned")?
                .accept(completed_at, dst as u32, request, &data)?;
            for (index, word) in data.as_chunks::<4>().0.iter().enumerate() {
                cx.record(Record::new(
                    "XP4 discovery transmit receiver accepted word",
                    [
                        ("destination", Field::int(dst)),
                        ("request", Field::int(u64::from(request))),
                        ("index", Field::int(index as u64)),
                        ("value", Field::int(u64::from(u32::from_le_bytes(*word)))),
                    ],
                ));
            }
        } else if program {
            let mut port = self
                .port
                .as_ref()
                .ok_or("Standalone DMA cannot program serial flash")?
                .lock()
                .unwrap();
            if c.regs[0x20 / 4] & 4 == 0
                || port.program_data.is_some()
                || !port
                    .request
                    .as_ref()
                    .is_some_and(|r| r.write && r.accepted && r.address == dst && r.size == size)
            {
                return Err("DMA differs from the program FIFO request".into());
            }
            port.program_data = Some((completed_at, data));
        } else {
            cx.ram_write(dst, &data)?;
        }
        if (FLASH..FLASH + FLASH_SIZE).contains(&src) {
            self.port
                .as_ref()
                .ok_or("Standalone DMA has no serial-flash request")?
                .lock()
                .unwrap()
                .request = None;
        }
        if c.regs[0x1c / 4] & 4 == 0 {
            c.regs[0x14 / 4] = c.regs[0x14 / 4].wrapping_add(size as u32);
        }
        if c.regs[0x20 / 4] & 4 == 0 {
            c.regs[0x18 / 4] = c.regs[0x18 / 4].wrapping_add(size as u32);
        }
        let next = c.regs[0x24 / 4];
        let linked = (audio.is_some() || listed) && next & 1 != 0;
        let quiet = linked && (audio == Some(true) || listed);
        if linked {
            // Linked list (0x107c028): the next descriptor holds the new
            // +0x10..+0x24 (size - 1, source, destination, source and
            // destination configuration, next); the channel keeps running.
            let words = cx.ram_bytes(u64::from(next & !0xf), 24)?;
            let word = |i: usize| u32::from_le_bytes(words[i * 4..i * 4 + 4].try_into().unwrap());
            if word(5) & 0xe != 0 || u64::from(word(0)) + 1 > FLASH_SIZE {
                return Err("Unsupported XP4 DMA linked descriptor".into());
            }
            for i in 0..6 {
                c.regs[0x10 / 4 + i] = word(i);
            }
            c.regs[0x30 / 4] = if quiet { 0x10000 } else { 0x10001 };
            c.submitted_at = completed_at;
        } else {
            c.regs[0x30 / 4] = 1;
            c.regs[0x28 / 4] &= !0x10000000;
            c.submitted = false;
        }
        c.due = None;
        c.completed += 1;
        // 107bb3c selects 0x01100001 for software request 44 and
        // 0x00201011/0x00200011 for peripheral requests. Bit4 is absent
        // from software fills, whose callbacks use the same physical IRQ.
        // Completion status remains asserted until the guest ACKs +30.
        if !quiet {
            cx.set_irq(self.routes[n], true);
        }
        cx.record(Record::new(
            "XP4 DMA complete",
            [
                ("channel", Field::int(n as u64)),
                ("source", Field::int(src)),
                ("destination", Field::int(dst)),
                ("size", Field::int(size as u64)),
                ("irq", Field::int(self.routes[n])),
                ("tick", Field::int(completed_at)),
            ],
        ));
        Ok(())
    }
}
impl Device for DmaController {
    fn name(&self) -> &'static str {
        "xp4-dma"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        match self.access(cx, address, size, false, 0) {
            Ok(v) => v,
            Err(e) => {
                cx.fail(e);
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if self.port.is_none() && value > u32::MAX as u64 {
            cx.fail("Standalone XP4 DMA requires a 32-bit value");
            return;
        }
        if let Err(e) = self.access(cx, address, size, true, value as u32) {
            cx.fail(e);
        }
    }
    fn future_deadline_is_stable(&self) -> bool {
        // Ready channels cause an immediate deadline. Other deadlines are
        // recorded completion ticks or absent until an input changes.
        true
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        (0..16)
            .filter_map(|n| {
                self.channels[n]
                    .due
                    .or_else(|| self.ready_time(n).map(|_| now))
            })
            .min()
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        for n in 0..16 {
            if self.port.is_none()
                && self.channels[n].submitted
                && Self::needs_flash(&self.channels[n])
            {
                cx.fail("Standalone XP4 DMA cannot wait for a missing serial-flash peer");
                return;
            }
            if let Some(started) = self.ready_time(n) {
                let bytes = u64::from(self.channels[n].regs[0x10 / 4]) + 1;
                // A declared audio FIFO fills or drains at its own pace.
                let duration = if self.paced(n) {
                    self.paced_ticks(n, bytes)
                } else {
                    16u64.checked_add(bytes.div_ceil(16))
                };
                let Some(at) = duration.and_then(|d| started.checked_add(d)) else {
                    cx.fail("XP4 DMA deadline overflow");
                    return;
                };
                self.channels[n].due = Some(at);
                cx.schedule(at, n as u64);
            }
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        let n = token as usize;
        if n < 16
            && self.channels[n].submitted
            && self.channels[n].due.is_some_and(|at| at <= cx.now())
        {
            // Both channels of an exchange share one deadline: the first of
            // their events completes the pair.
            let result = match self.spi_exchange_of(n) {
                Some(register) => self.complete_spi(cx, register),
                None => self.complete(cx, n),
            };
            if let Err(e) = result {
                cx.fail(e);
            }
        }
    }
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        self.capture_portable()
    }
    fn validate_checkpoint(
        &self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_portable(data)
    }
    fn restore_checkpoint(
        &mut self,
        data: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.restore_portable(data)
    }
    fn save(&self) -> Value {
        let mut state = json!({"channels":self.channels.iter().map(|c|json!({"registers":c.regs.to_vec(),"next":c.due,"submitted":c.submitted,"submitted_at":c.submitted_at,"completed":c.completed})).collect::<Vec<_>>(),"irq_routes":self.routes,"request_mux":self.mux,"request_mux_changed":self.mux_changed,"request":self.request});
        if self.receiver.is_some() {
            state["transmit_receiver_connected"] = json!(true);
        }
        if !self.spi.is_empty() {
            state["spi_exchanges"] = json!(self.spi);
        }
        if let Some(audio) = &self.audio {
            state["audio"] = json!(audio);
        }
        if self.microphone().is_some() {
            state["microphone_frames"] = json!(self.microphone_frames);
        }
        if self.port.is_none() {
            state["serial_flash_peer"] = json!(false);
            state["reset_profile"] = json!(Self::STANDALONE_RESET);
            state["timing_profile"] = json!(Self::STANDALONE_TIMING);
            state["assumptions_recorded"] = json!(self.standalone_admitted);
        }
        state
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        self.restore_state(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::Host;
    struct TestHost {
        now: u64,
        ram: Vec<u8>,
        irqs: Vec<(u32, bool)>,
        events: Vec<(usize, u64, u64)>,
        records: Vec<Record>,
    }
    impl Host for TestHost {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, d: usize, t: u64, k: u64) {
            self.events.push((d, t, k));
        }
        fn set_irq(&mut self, l: u32, v: bool) {
            self.irqs.push((l, v));
        }
        fn raise_irq(&mut self, _c: usize, _l: u32) -> Result<(), String> {
            panic!("GIC uses physical levels")
        }
        fn ram_read(&self, a: u64, b: &mut [u8]) -> Result<(), String> {
            b.copy_from_slice(
                self.ram
                    .get(a as usize..a as usize + b.len())
                    .ok_or("DMA read bounds")?,
            );
            Ok(())
        }
        fn ram_write(&mut self, a: u64, b: &[u8]) -> Result<(), String> {
            self.ram
                .get_mut(a as usize..a as usize + b.len())
                .ok_or("DMA write bounds")?
                .copy_from_slice(b);
            Ok(())
        }
        fn record(&mut self, r: Record) {
            self.records.push(r);
        }
    }
    fn write(d: &mut dyn Device, h: &mut TestHost, id: usize, a: u64, v: u64, pc: u64) {
        let mut cx = Cx::new(h, 3, pc, id);
        d.write(&mut cx, a, 4, v);
        assert_eq!(cx.refusal(), None);
    }
    fn event(d: &mut dyn Device, h: &mut TestHost, id: usize, token: u64) {
        let mut cx = Cx::new(h, 0, 0, id);
        d.event(&mut cx, token);
        assert_eq!(cx.refusal(), None);
    }
    fn audio_dma(audio: Option<AudioPacing>) -> Result<DmaController, String> {
        let p = port(
            vec![0xff; 32],
            0,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap();
        DmaController::new(p, std::array::from_fn(|n| 207 + n as u32)).with_audio(audio)
    }
    /// X-T3 5.11 movie sound: 384 000 bytes/s on the 54 MHz board clock.
    fn movie_audio(channels: Vec<usize>, irq_at_end: bool) -> AudioPacing {
        AudioPacing {
            channels,
            bytes_per_second: 384_000,
            ticks_per_second: 54_000_000,
            irq_at_end,
            microphone: None,
        }
    }
    /// 16 bytes at 384 000 bytes/s.
    const AUDIO_BLOCK: u64 = 16 * 54_000_000 / 384_000;
    fn descriptor(h: &mut TestHost, at: usize, words: [u32; 6]) {
        for (i, w) in words.iter().enumerate() {
            h.ram[at + i * 4..at + 4 + i * 4].copy_from_slice(&w.to_le_bytes());
        }
    }
    /// Channel 4 receives 16-byte blocks from the fixed serial audio port 0
    /// FIFO into RAM at 0x100, then follows `next`.
    fn start_movie_audio(dma: &mut DmaController, h: &mut TestHost, next: u64) -> Option<String> {
        let ch = DMA + 0x4000;
        for (o, v) in [
            (0x10, 15),
            (0x14, 0xfff4f000),
            (0x18, 0x100),
            (0x1c, 0x20f04),
            (0x20, 0x20f00),
            (0x24, next),
        ] {
            write(dma, h, 0, ch + o, v, 0);
        }
        let mut cx = Cx::new(h, 3, 0, 0);
        dma.write(&mut cx, ch + 0x28, 4, 0x10201011);
        cx.refusal().map(str::to_owned)
    }
    fn advance(dma: &mut DmaController, h: &mut TestHost) {
        dma.advance(&mut Cx::new(h, 0, 0, 0));
    }
    fn load(dma: &mut DmaController, h: &mut TestHost, address: u64) -> u64 {
        dma.read(&mut Cx::new(h, 0, 0, 0), address, 4)
    }

    #[test]
    fn audio_channels_are_explicit_and_validated() {
        // Absent: a linked list and a FIFO source keep their refusals.
        let mut plain = audio_dma(None).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: vec![0xaa; 0x400],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        assert!(
            start_movie_audio(&mut plain, &mut h, 0x201)
                .is_some_and(|e| e.contains("extent/repeat"))
        );
        write(&mut plain, &mut h, 0, DMA + 0x4028, 0, 0);
        assert_eq!(start_movie_audio(&mut plain, &mut h, 0), None);
        advance(&mut plain, &mut h);
        assert_eq!(plain.next_deadline(h.now), Some(100 + 16 + 1));
        h.now = 117;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        plain.event(&mut cx, 4);
        assert!(cx.refusal().is_some());
        assert!(plain.save().get("audio").is_none());
        // A listed channel only.
        let mut other = audio_dma(Some(movie_audio(vec![5], true))).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: vec![0xaa; 0x400],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        assert!(start_movie_audio(&mut other, &mut h, 0x201).is_some());
        for bad in [
            movie_audio(vec![], true),
            movie_audio(vec![16], true),
            movie_audio(vec![4, 4], true),
            AudioPacing {
                bytes_per_second: 0,
                ..movie_audio(vec![4], true)
            },
            AudioPacing {
                ticks_per_second: 0,
                ..movie_audio(vec![4], true)
            },
        ] {
            assert!(audio_dma(Some(bad)).is_err());
        }
        let standalone = DmaController::standalone(
            std::array::from_fn(|n| 207 + n as u32),
            DmaController::STANDALONE_RESET,
            DmaController::STANDALONE_TIMING,
        )
        .unwrap();
        assert!(
            standalone
                .with_audio(Some(movie_audio(vec![4], true)))
                .is_err()
        );
        let unknown = json!({"channels": [4], "bytes_per_second": 384000, "ticks_per_second": 54000000, "extra": 1});
        assert!(serde_json::from_value::<AudioPacing>(unknown).is_err());
    }

    #[test]
    fn a_linked_audio_channel_records_paced_silence_block_after_block() {
        let mut dma = audio_dma(Some(movie_audio(vec![4], false))).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: vec![0xaa; 0x400],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        descriptor(&mut h, 0x200, [15, 0xfff4f000, 0x110, 0x20f04, 0x20f00, 0]);
        assert_eq!(start_movie_audio(&mut dma, &mut h, 0x201), None);
        let ch = DMA + 0x4000;
        advance(&mut dma, &mut h);
        let first = 100 + AUDIO_BLOCK;
        assert_eq!(dma.next_deadline(h.now), Some(first));
        // Mid-block, the incremented destination reads where the transfer has
        // got to, in whole 4-byte units; the fixed source does not move.
        h.now = 100 + AUDIO_BLOCK * 10 / 16;
        assert_eq!(load(&mut dma, &mut h, ch + 0x18), 0x108);
        assert_eq!(load(&mut dma, &mut h, ch + 0x14), 0xfff4f000);
        h.now = first;
        event(&mut dma, &mut h, 0, 4);
        assert_eq!(&h.ram[0x100..0x110], &[0; 16]);
        assert_eq!(h.ram[0x110], 0xaa);
        assert_eq!(h.irqs.last(), Some(&(211, true)));
        // The next descriptor is loaded and the channel keeps running.
        assert_eq!(dma.channels[4].regs[0x30 / 4], 0x10001);
        assert_eq!(dma.channels[4].regs[0x18 / 4], 0x110);
        assert_eq!(dma.channels[4].regs[0x24 / 4], 0);
        assert!(dma.channels[4].submitted);
        write(&mut dma, &mut h, 0, ch + 0x30, 1, 0);
        assert_eq!(h.irqs.last(), Some(&(211, false)));
        assert_eq!(dma.channels[4].regs[0x30 / 4], 0x10000);
        advance(&mut dma, &mut h);
        h.now = first + AUDIO_BLOCK;
        event(&mut dma, &mut h, 0, 4);
        assert_eq!(&h.ram[0x110..0x120], &[0; 16]);
        assert!(!dma.channels[4].submitted);
        assert_eq!(dma.channels[4].regs[0x30 / 4], 1);
        assert_eq!(dma.channels[4].completed, 2);
        // A descriptor with bits 1..3 set is refused at start and when loaded.
        write(&mut dma, &mut h, 0, ch + 0x30, 1, 0);
        assert!(start_movie_audio(&mut dma, &mut h, 0x203).is_some());
        write(&mut dma, &mut h, 0, ch + 0x28, 0, 0);
        descriptor(
            &mut h,
            0x200,
            [15, 0xfff4f000, 0x110, 0x20f04, 0x20f00, 0x245],
        );
        assert_eq!(start_movie_audio(&mut dma, &mut h, 0x201), None);
        advance(&mut dma, &mut h);
        h.now += AUDIO_BLOCK;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        dma.event(&mut cx, 4);
        assert!(
            cx.refusal()
                .is_some_and(|e| e.contains("linked descriptor"))
        );
    }

    /// X-T3 5.11 RAW conversion: a declared storage channel copies RAM to RAM
    /// through a linked list, block after block, and raises its IRQ at the
    /// end of the list only. An undeclared channel still refuses the list.
    #[test]
    fn a_declared_linked_channel_copies_its_list_and_raises_its_irq_at_the_end() {
        let mut dma = audio_dma(None).unwrap().with_linked(vec![1]).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: (0..0x400).map(|i| i as u8).collect(),
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        // Three 16-byte blocks: 0x100 -> 0x200, then two descriptors 0x20
        // apart, the last one ending the list.
        descriptor(&mut h, 0x300, [15, 0x110, 0x210, 0x30700, 0x30700, 0x321]);
        descriptor(&mut h, 0x320, [15, 0x120, 0x220, 0x30700, 0x30700, 0]);
        let expected = h.ram[0x100..0x130].to_vec();
        let start = |dma: &mut DmaController, h: &mut TestHost, n: u64| {
            let ch = DMA + n * 0x1000;
            for (o, v) in [
                (0x10, 15),
                (0x14, 0x100),
                (0x18, 0x200),
                (0x1c, 0x30700),
                (0x20, 0x30700),
                (0x24, 0x301),
            ] {
                write(dma, h, 0, ch + o, v, 0);
            }
            let mut cx = Cx::new(h, 3, 0, 0);
            dma.write(&mut cx, ch + 0x28, 4, 0x11100001);
            cx.refusal().map(str::to_owned)
        };
        assert_eq!(start(&mut dma, &mut h, 1), None);
        for block in 1..=3 {
            advance(&mut dma, &mut h);
            h.now = dma.next_deadline(h.now).unwrap();
            event(&mut dma, &mut h, 0, 1);
            assert_eq!(dma.channels[1].completed, block);
            assert_eq!(dma.channels[1].submitted, block < 3, "block {block}");
            if block < 3 {
                assert!(h.irqs.is_empty(), "block {block}");
                assert_eq!(dma.channels[1].regs[0x30 / 4], 0x10000);
            }
        }
        assert_eq!(h.ram[0x200..0x230], expected[..]);
        assert_eq!(h.ram[0x230], 0x30);
        assert_eq!(h.irqs, vec![(208, true)]);
        assert_eq!(dma.channels[1].regs[0x30 / 4], 1);
        // An undeclared channel keeps the refusal.
        assert!(
            start(&mut dma, &mut h, 2).is_some_and(|e| e.contains("extent/repeat")),
            "channel 2"
        );
        // Declarations are checked: duplicates, out of range, audio channels.
        for channels in [vec![1, 1], vec![16]] {
            assert!(audio_dma(None).unwrap().with_linked(channels).is_err());
        }
        let audio = audio_dma(Some(movie_audio(vec![4], false))).unwrap();
        assert!(audio.with_linked(vec![4]).is_err());
        // A declared channel whose fixed side is a serial controller keeps the
        // SPI refusal of a linked descriptor.
        let (links, _) = spi_links();
        let mut spi = audio_dma(None)
            .unwrap()
            .with_linked(vec![5])
            .unwrap()
            .with_serial_links(links);
        let mut host = ram_host();
        spi_channel(&mut spi, &mut host, 5, false, 4, 0x400);
        write(&mut spi, &mut host, 0, DMA + 0x5024, 0x201, 0);
        let error = start_spi_channel(&mut spi, &mut host, 5).unwrap();
        assert!(error.contains("cannot link a next descriptor"), "{error}");
    }

    #[test]
    fn a_declared_linked_channels_narrow_head_block_moves_nothing_and_loads_its_list() {
        // X-T4 2.12 RAW CONVERSION: a one-byte head, fixed source, 8 bytes
        // wide, then the list's lines.
        let mut dma = audio_dma(None).unwrap().with_linked(vec![1]).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: (0..0x400).map(|i| i as u8).collect(),
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        descriptor(&mut h, 0x300, [15, 0x100, 0x210, 0x30700, 0x30700, 0]);
        let (before, expected) = (h.ram[0x200..0x210].to_vec(), h.ram[0x100..0x110].to_vec());
        let ch = DMA + 0x1000;
        for (o, v) in [
            (0x10, 0),
            (0x14, 0x100),
            (0x18, 0x200),
            (0x1c, 0x30f04),
            (0x20, 0x30f00),
            (0x24, 0x301),
        ] {
            write(&mut dma, &mut h, 0, ch + o, v, 0);
        }
        let mut cx = Cx::new(&mut h, 3, 0, 0);
        dma.write(&mut cx, ch + 0x28, 4, 0x11100001);
        assert_eq!(cx.refusal(), None);
        for _ in 0..2 {
            advance(&mut dma, &mut h);
            h.now = dma.next_deadline(h.now).unwrap();
            event(&mut dma, &mut h, 0, 1);
        }
        assert_eq!(dma.channels[1].completed, 2);
        assert_eq!(h.ram[0x200..0x210], before[..]);
        assert_eq!(h.ram[0x210..0x220], expected[..]);
        assert_eq!(h.irqs, vec![(208, true)]);
    }

    #[test]
    fn irq_at_end_keeps_a_linked_audio_channel_quiet_until_the_list_ends() {
        let mut dma = audio_dma(Some(movie_audio(vec![4], true))).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: vec![0xaa; 0x400],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        // A self-linked descriptor (the firmware's ring), then a terminal one.
        descriptor(
            &mut h,
            0x200,
            [15, 0xfff4f000, 0x110, 0x20f04, 0x20f00, 0x201],
        );
        descriptor(&mut h, 0x240, [15, 0xfff4f000, 0x120, 0x20f04, 0x20f00, 0]);
        assert_eq!(start_movie_audio(&mut dma, &mut h, 0x201), None);
        for k in 1..=3u64 {
            advance(&mut dma, &mut h);
            assert_eq!(dma.next_deadline(h.now), Some(100 + k * AUDIO_BLOCK));
            h.now = 100 + k * AUDIO_BLOCK;
            event(&mut dma, &mut h, 0, 4);
            assert!(h.irqs.is_empty(), "linked block {k} raised the IRQ");
            assert_eq!(dma.channels[4].regs[0x30 / 4], 0x10000);
            assert!(dma.channels[4].submitted);
        }
        // Mid-block, the position follows the declared pace.
        h.now += AUDIO_BLOCK / 2;
        assert_eq!(load(&mut dma, &mut h, DMA + 0x4018), 0x118);
        // The guest points the ring at its end: block 4 reloads the ring (now
        // linked to the end), block 5 loads the terminal descriptor, block 6
        // ends the list and raises the IRQ.
        h.ram[0x214..0x218].copy_from_slice(&0x241u32.to_le_bytes());
        for k in 4..=5u64 {
            advance(&mut dma, &mut h);
            h.now = 100 + k * AUDIO_BLOCK;
            event(&mut dma, &mut h, 0, 4);
            assert!(h.irqs.is_empty());
        }
        advance(&mut dma, &mut h);
        h.now = 100 + 6 * AUDIO_BLOCK;
        event(&mut dma, &mut h, 0, 4);
        assert_eq!(h.irqs.last(), Some(&(211, true)));
        assert!(!dma.channels[4].submitted);
        assert_eq!(dma.channels[4].regs[0x30 / 4], 1);
        assert_eq!(dma.channels[4].regs[0x18 / 4], 0x130);
        assert_eq!(dma.channels[4].completed, 6);
    }

    #[test]
    fn a_playback_block_drains_into_the_audio_port_at_its_pace() {
        let mut dma = audio_dma(Some(movie_audio(vec![7], true))).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: vec![0x55; 0x400],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        // X-T3 5.11 playback: channel 7, source incremented, fixed destination
        // 0xfff4f004 (serial audio port 0 transmit).
        let ch = DMA + 0x7000;
        let program = |dma: &mut DmaController, h: &mut TestHost, destination: u64| {
            for (o, v) in [
                (0x10, 31),
                (0x14, 0x100),
                (0x18, destination),
                (0x1c, 0x20f00),
                (0x20, 0x20f04),
                (0x24, 0),
            ] {
                write(dma, h, 0, ch + o, v, 0);
            }
            write(dma, h, 0, ch + 0x28, 0x10201011, 0);
            advance(dma, h);
        };
        program(&mut dma, &mut h, 0xfff4f004);
        assert_eq!(dma.next_deadline(h.now), Some(100 + 2 * AUDIO_BLOCK));
        h.now = 100 + AUDIO_BLOCK;
        assert_eq!(load(&mut dma, &mut h, ch + 0x14), 0x110);
        h.now = 100 + 2 * AUDIO_BLOCK;
        event(&mut dma, &mut h, 0, 7);
        assert!(h.ram.iter().all(|&b| b == 0x55));
        assert_eq!(h.irqs.last(), Some(&(214, true)));
        assert_eq!(dma.channels[7].regs[0x14 / 4], 0x120);
        assert_eq!(dma.channels[7].regs[0x18 / 4], 0xfff4f004);
        assert!(!dma.channels[7].submitted);
        // A fixed RAM destination is still refused.
        write(&mut dma, &mut h, 0, ch + 0x30, 1, 0);
        program(&mut dma, &mut h, 0x200);
        h.now += 100;
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        dma.event(&mut cx, 7);
        assert!(
            cx.refusal()
                .is_some_and(|e| e.contains("fixed-destination"))
        );
    }

    #[test]
    fn a_running_audio_list_survives_a_checkpoint_bound_to_its_declaration() {
        let declared = || audio_dma(Some(movie_audio(vec![4], true))).unwrap();
        let mut dma = declared();
        let mut h = TestHost {
            now: 100,
            ram: vec![0xaa; 0x400],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        descriptor(
            &mut h,
            0x200,
            [15, 0xfff4f000, 0x110, 0x20f04, 0x20f00, 0x201],
        );
        assert_eq!(start_movie_audio(&mut dma, &mut h, 0x201), None);
        advance(&mut dma, &mut h);
        h.now = 100 + AUDIO_BLOCK;
        event(&mut dma, &mut h, 0, 4);
        advance(&mut dma, &mut h);
        h.now += AUDIO_BLOCK / 2;
        let saved = dma.save();
        assert_eq!(saved["audio"]["channels"], json!([4]));
        let mut restored = declared();
        restored.restore(&saved).unwrap();
        assert_eq!(load(&mut restored, &mut h, DMA + 0x4018), 0x118);
        assert_eq!(restored.next_deadline(h.now), Some(100 + 2 * AUDIO_BLOCK));
        // A different declaration, or none, refuses the checkpoint.
        for other in [
            None,
            Some(movie_audio(vec![4], false)),
            Some(movie_audio(vec![4, 7], true)),
        ] {
            assert!(audio_dma(other).unwrap().restore(&saved).is_err());
        }
        let mut undeclared = saved.clone();
        undeclared.as_object_mut().unwrap().remove("audio");
        assert!(audio_dma(None).unwrap().restore(&undeclared).is_err());
    }

    /// X-T3 5.11 movie sound: two 32-bit slots a frame, 24-bit samples
    /// left-justified (shift 8); left = n + 1, right = 0xfffffe + 2n, so the
    /// right ramp wraps 24 bits within the test.
    fn test_microphone() -> AudioPacing {
        AudioPacing {
            microphone: Some(TestMicrophone {
                fifo: 0xfff4f000,
                slots: vec![[1, 1], [0xfffffe, 2]],
                shift: 8,
            }),
            ..movie_audio(vec![4], true)
        }
    }

    #[test]
    fn a_test_microphone_fills_the_movie_audio_ring_with_its_declared_ramp() {
        let mut dma = audio_dma(Some(test_microphone())).unwrap();
        let mut h = TestHost {
            now: 100,
            ram: vec![0xaa; 0x400],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        // Three linked 16-byte blocks of 2 frames each.
        descriptor(
            &mut h,
            0x200,
            [15, 0xfff4f000, 0x110, 0x20f04, 0x20f00, 0x241],
        );
        descriptor(&mut h, 0x240, [15, 0xfff4f000, 0x120, 0x20f04, 0x20f00, 0]);
        assert_eq!(start_movie_audio(&mut dma, &mut h, 0x201), None);
        let mut saved = None;
        for k in 1..=3u64 {
            advance(&mut dma, &mut h);
            h.now = 100 + k * AUDIO_BLOCK;
            event(&mut dma, &mut h, 0, 4);
            if k == 1 {
                saved = Some(dma.save());
            }
        }
        assert!(!dma.channels[4].submitted);
        let slot = |a: usize| u32::from_le_bytes(h.ram[a..a + 4].try_into().unwrap());
        // Frames 0..5 in order, each slot = value << 8 (low byte zero).
        let expect = [(1, 0xfffffe), (2, 0), (3, 2), (4, 4), (5, 6), (6, 8)];
        for (f, (l, r)) in expect.into_iter().enumerate() {
            assert_eq!(
                (slot(0x100 + f * 8), slot(0x104 + f * 8)),
                (l << 8, r << 8),
                "frame {f}"
            );
        }
        assert_eq!(&h.ram[0x130..0x140], &[0xaa; 16]);
        assert_eq!(dma.microphone_frames, 6);
        assert_eq!(dma.save()["microphone_frames"], 6);

        // The frame count is checkpointed, and only with the option.
        let saved = saved.unwrap();
        assert_eq!(saved["microphone_frames"], 2);
        let mut again = audio_dma(Some(test_microphone())).unwrap();
        again.restore(&saved).unwrap();
        assert_eq!(again.microphone_frames, 2);
        let mut missing = saved.clone();
        missing.as_object_mut().unwrap().remove("microphone_frames");
        assert!(
            audio_dma(Some(test_microphone()))
                .unwrap()
                .restore(&missing)
                .is_err()
        );
        let silent = audio_dma(Some(movie_audio(vec![4], true))).unwrap();
        assert!(silent.save().get("microphone_frames").is_none());
        assert!(silent.save()["audio"].get("microphone").is_none());
        assert!(
            audio_dma(Some(movie_audio(vec![4], true)))
                .unwrap()
                .restore(&saved)
                .is_err()
        );

        // A block of partial frames, or of 2-byte units, is refused.
        for (size, source) in [(11, 0x20f04), (15, 0x10f04)] {
            let mut dma = audio_dma(Some(test_microphone())).unwrap();
            let mut h = TestHost {
                now: 100,
                ram: vec![0xaa; 0x400],
                irqs: vec![],
                events: vec![],
                records: vec![],
            };
            for (o, v) in [
                (0x10, size),
                (0x14, 0xfff4f000),
                (0x18, 0x100),
                (0x1c, source),
                (0x20, 0x20f00),
                (0x24, 0),
                (0x28, 0x10201011),
            ] {
                write(&mut dma, &mut h, 0, DMA + 0x4000 + o, v, 0);
            }
            advance(&mut dma, &mut h);
            h.now += AUDIO_BLOCK;
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            dma.event(&mut cx, 4);
            assert!(
                cx.refusal()
                    .is_some_and(|e| e.contains("whole 4-byte frames")),
                "{size} {source:#x}"
            );
        }

        // Invalid declarations are refused.
        for bad in [
            TestMicrophone {
                fifo: 0x1000,
                slots: vec![[0, 1]],
                shift: 8,
            },
            TestMicrophone {
                fifo: 0xfff4f002,
                slots: vec![[0, 1]],
                shift: 8,
            },
            TestMicrophone {
                fifo: 0xfff4f000,
                slots: vec![],
                shift: 8,
            },
            TestMicrophone {
                fifo: 0xfff4f000,
                slots: vec![[0, 1]; 9],
                shift: 8,
            },
            TestMicrophone {
                fifo: 0xfff4f000,
                slots: vec![[0, 1]],
                shift: 32,
            },
        ] {
            let audio = AudioPacing {
                microphone: Some(bad),
                ..movie_audio(vec![4], true)
            };
            assert!(audio_dma(Some(audio)).is_err());
        }
    }

    #[test]
    fn initialization_status_requires_enable_then_configuration_and_survives_restore() {
        let make = || {
            SerialFlashController::new(
                port(
                    vec![],
                    0x20,
                    Geometry {
                        erase_bytes: 65536,
                        page_bytes: 256,
                        erase_ticks: 100,
                        page_ticks: 10,
                    },
                )
                .unwrap(),
                37,
            )
        };
        let mut flash = make();
        let mut h = TestHost {
            now: 100,
            ram: vec![],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        // X-T30 2.01 main 01070144 and loader 00006ea8 use these three stages.
        write(&mut flash, &mut h, 0, CONTROLLER + 0xb4, 0, 0);
        assert_eq!(flash.regs[0xbc / 4] & 0x8001, 0);
        write(&mut flash, &mut h, 0, CONTROLLER + 0xb4, 0x40000000, 0);
        assert_eq!(flash.next_deadline(h.now), Some(108));
        assert_eq!(flash.regs[0xbc / 4] & 0x8001, 0);
        let mut resumed = make();
        resumed.restore(&flash.save()).unwrap();
        h.now = 107;
        event(&mut resumed, &mut h, 0, 5);
        assert_eq!(resumed.regs[0xbc / 4] & 0x8001, 0);
        h.now = 108;
        event(&mut resumed, &mut h, 0, 5);
        assert_eq!(resumed.regs[0xbc / 4] & 0x8001, 0x8000);
        write(&mut resumed, &mut h, 0, CONTROLLER + 0xb4, 0xc03f0020, 0);
        assert_eq!(resumed.next_deadline(h.now), Some(116));
        assert_eq!(resumed.regs[0xbc / 4] & 1, 0);
        h.now = 116;
        event(&mut resumed, &mut h, 0, 6);
        assert_eq!(resumed.regs[0xbc / 4] & 0x8001, 0x8001);
        assert_eq!(resumed.operations, 0); // Initialization is not a NOR command.
        assert!(h.irqs.is_empty());
        // Restart clears status and cancels a pending initialization event.
        write(&mut resumed, &mut h, 0, CONTROLLER + 0xb4, 0, 0);
        write(&mut resumed, &mut h, 0, CONTROLLER + 0xb4, 0x40000000, 0);
        write(&mut resumed, &mut h, 0, CONTROLLER + 0xb4, 0, 0);
        h.now = 124;
        event(&mut resumed, &mut h, 0, 5);
        assert_eq!(resumed.regs[0xbc / 4] & 0x8001, 0);
        assert_eq!(resumed.next_deadline(h.now), None);
        // The X-T3 configuration differs in bits 16..22; it uses the same stages.
        write(&mut resumed, &mut h, 0, CONTROLLER + 0xb4, 0x40000000, 0);
        h.now = 132;
        event(&mut resumed, &mut h, 0, 5);
        write(&mut resumed, &mut h, 0, CONTROLLER + 0xb4, 0xc01f001e, 0);
        let mut configured = make();
        configured.restore(&resumed.save()).unwrap();
        h.now = 140;
        event(&mut configured, &mut h, 0, 6);
        assert_eq!(configured.regs[0xbc / 4] & 0x8001, 0x8001);
        // Configuration without enable, or an unknown form, must not become ready.
        let mut cold = make();
        for value in [0xc03f0020, 0xc01f001e, 0xc07f0020] {
            let mut cx = Cx::new(&mut h, 0, 0, 0);
            cold.write(&mut cx, CONTROLLER + 0xb4, 4, value);
            assert!(cx.is_unmodeled());
            assert_eq!(cold.next_deadline(140), None);
            assert_eq!(cold.regs[0xbc / 4] & 0x8001, 0);
        }
        // Alternate setup in X-T30 01070bb0 / X-T3 01076840 was already
        // accepted as a passive configuration write; do not invent status.
        let mut cx = Cx::new(&mut h, 0, 0, 0);
        cold.write(&mut cx, CONTROLLER + 0xb4, 4, 0x80200020);
        assert!(!cx.is_unmodeled());
        assert_eq!(cold.regs[0xb4 / 4], 0x80200020);
        assert_eq!(cold.regs[0xbc / 4] & 0x8001, 0);
        assert_eq!(cold.next_deadline(140), None);
    }

    #[test]
    fn route_strobes_preserve_peer_and_late_selection_starts_a_full_transfer() {
        let image: Vec<u8> = (0..32).collect();
        let p = port(
            image.clone(),
            0,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap();
        let mut flash = SerialFlashController::new(p.clone(), 37);
        let mut dma = DmaController::new(p, std::array::from_fn(|n| 207 + n as u32));
        let mut h = TestHost {
            now: 100,
            ram: vec![0; 0x2000],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        for (o, v) in [
            (0x14, FLASH),
            (0x18, 0x1000),
            (0x10, 31),
            (0x1c, 0x30f04),
            (0x20, 0x30f00),
            (0x24, 0),
            (0x28, 0x10201011),
        ] {
            write(&mut dma, &mut h, 1, DMA + o, v, 0);
        }
        for (o, v) in [(0x20, 0x707), (0x68, FLASH), (0x6c, 32), (0x60, 1)] {
            write(&mut flash, &mut h, 0, CONTROLLER + o, v, 0);
        }
        h.now = 108;
        event(&mut flash, &mut h, 0, 2);
        assert_eq!(dma.next_deadline(h.now), None); // No matching request lane yet.
        h.now = 200;
        write(&mut dma, &mut h, 1, 0xfff4a500, 0x12c2a, 0);
        assert_eq!(dma.next_deadline(h.now), Some(200));
        h.now = 201;
        write(&mut dma, &mut h, 1, 0xfff4a500, 0x1002c2c, 0xdeadbeef);
        h.now = 205;
        write(&mut dma, &mut h, 1, 0xfff4a500, 0x12c2a, 0); // Same lane value changes no condition.
        assert_eq!(dma.mux[&0xfff4a500], 0x2c2a);
        assert_eq!(&dma.mux_changed[..2], &[200, 201]);
        h.now = 206;
        dma.advance(&mut Cx::new(&mut h, 0, 0, 1));
        assert_eq!(dma.next_deadline(h.now), Some(218));
        let resumed_port = port(
            image.clone(),
            0,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap();
        let mut resumed_flash = SerialFlashController::new(resumed_port.clone(), 37);
        let mut resumed_dma =
            DmaController::new(resumed_port, std::array::from_fn(|n| 207 + n as u32));
        resumed_flash.restore(&flash.save()).unwrap();
        resumed_dma.restore(&dma.save()).unwrap();
        assert_eq!(resumed_flash.save(), flash.save());
        assert_eq!(resumed_dma.save(), dma.save());
        let mut resumed_host = TestHost {
            now: 217,
            ram: h.ram.clone(),
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        let pending = resumed_dma.save();
        event(&mut resumed_dma, &mut resumed_host, 1, 0);
        assert_eq!(resumed_dma.save(), pending);
        resumed_host.now = 218;
        event(&mut resumed_dma, &mut resumed_host, 1, 0);
        h.now = 217;
        let before = dma.save();
        event(&mut dma, &mut h, 1, 0);
        assert_eq!(dma.save(), before);
        assert_eq!(h.ram[0x1000..0x1020], [0; 32]);
        h.now = 218;
        event(&mut dma, &mut h, 1, 0);
        assert_eq!(&h.ram[0x1000..0x1020], image);
        assert_eq!(h.irqs, [(207, true)]);
        assert_eq!(dma.next_deadline(h.now), None);
        assert_eq!(resumed_dma.save(), dma.save());
        assert_eq!(resumed_flash.save(), flash.save());
        assert_eq!(resumed_host.ram, h.ram);
        assert_eq!(resumed_host.irqs, h.irqs);
    }
    #[test]
    fn the_epoch_moves_on_completed_mutations_and_on_read_state_changes_only() {
        let geometry = Geometry {
            erase_bytes: 131072,
            page_bytes: 256,
            erase_ticks: 20,
            page_ticks: 7,
        };
        let source = port(vec![0; geometry.erase_bytes], 0x123456, geometry).unwrap();
        let epoch = source.lock().unwrap().epoch();
        let mut flash = SerialFlashController::new(source.clone(), 37);
        let mut host = TestHost {
            now: 100,
            ram: vec![],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        let now = || epoch.load(Ordering::SeqCst);
        let start = now();
        // Clock, sample point and mode change the state a mapped read is taken in; an unchanged rewrite does not.
        write(&mut flash, &mut host, 0, CONTROLLER + 4, 0x13, 0);
        assert_eq!(now(), start + 1);
        write(&mut flash, &mut host, 0, CONTROLLER + 4, 0x13, 0);
        assert_eq!(now(), start + 1);
        write(&mut flash, &mut host, 0, CONTROLLER + 0x10, 5, 0);
        write(&mut flash, &mut host, 0, CONTROLLER + 0x14, 0x101003, 0);
        assert_eq!(now(), start + 3);
        // Command traffic that changes no array byte leaves it.
        write(&mut flash, &mut host, 0, CONTROLLER + 0x90, 0x06000001, 0);
        host.now = 108;
        event(&mut flash, &mut host, 0, 1);
        assert_eq!(now(), start + 3);
        // The erase moves it when it completes, not when it is accepted.
        write(
            &mut flash,
            &mut host,
            0,
            CONTROLLER + 0x94,
            FLASH + 0x1234,
            0,
        );
        write(&mut flash, &mut host, 0, CONTROLLER + 0x90, 0x210b0001, 0);
        host.now = 116;
        event(&mut flash, &mut host, 0, 1);
        assert_eq!(now(), start + 3);
        host.now = 136;
        flash.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(now(), start + 4);
    }
    #[test]
    fn nor_medium_includes_only_contiguous_declared_erased_ranges() {
        let geometry = Geometry {
            erase_bytes: 4096,
            page_bytes: 256,
            erase_ticks: 2,
            page_ticks: 2,
        };
        let nor = Nor::new(vec![0x7f; 17], 0x123456, geometry)
            .unwrap()
            .with_strict_backing()
            .with_erased_ranges(vec![
                ErasedRange {
                    offset: 17,
                    length: 15,
                },
                ErasedRange {
                    offset: 64,
                    length: 16,
                },
            ])
            .unwrap();
        let flash = SerialFlashController::new(port_from_nor(nor), 37);
        let medium = flash.nor_medium().unwrap();
        assert_eq!(&medium[..17], &[0x7f; 17]);
        assert_eq!(&medium[17..], &[0xff; 15]);
    }
    #[test]
    fn nor_medium_exports_only_completed_contiguous_backing() {
        let geometry = Geometry {
            erase_bytes: 4096,
            page_bytes: 256,
            erase_ticks: 2,
            page_ticks: 2,
        };
        let mut nor = Nor::new(vec![0x7f; 8192], 0x123456, geometry)
            .unwrap()
            .with_strict_backing();
        nor.overlay.insert(16, vec![0x23; 256]);
        let port = port_from_nor(nor);
        let mut flash = SerialFlashController::new(port.clone(), 37);
        let medium = flash.nor_medium().unwrap();
        assert_eq!(medium.len(), 8192);
        assert_eq!(medium[4099], 0x23);
        let state = flash.save();
        // Restoring requires the same strict-backing declaration.
        let fresh = port_from_nor(
            Nor::new(vec![0x7f; 8192], 0x123456, geometry)
                .unwrap()
                .with_strict_backing(),
        );
        let mut restored = SerialFlashController::new(fresh, 37);
        restored.restore(&state).unwrap();
        assert_eq!(restored.nor_medium().unwrap(), medium);
        flash.due = Some((1, 1));
        assert!(flash.nor_medium().is_err());
        assert!(flash.reset_nor_program_coverage().is_err());
        flash.due = None;
        port.lock().unwrap().nor.overlay.insert(32, vec![0; 256]);
        assert!(flash.nor_medium().is_err());
    }
    #[test]
    fn program_coverage_coalesces_byte_edges_and_clear_splits() {
        let mut coverage = ProgramCoverage::default();
        coverage.mark(7, 10, true);
        coverage.mark(12, 17, true);
        assert_eq!(coverage.ranges(), vec![(7, 10), (12, 17)]);
        coverage.mark(10, 12, true);
        assert_eq!(coverage.ranges(), vec![(7, 17)]);
        coverage.mark(8, 16, false);
        assert_eq!(coverage.ranges(), vec![(7, 8), (16, 17)]);
        coverage.mark(FLASH_SIZE as usize - 1, FLASH_SIZE as usize, true);
        assert_eq!(
            coverage.ranges(),
            vec![
                (7, 8),
                (16, 17),
                (FLASH_SIZE as usize - 1, FLASH_SIZE as usize)
            ]
        );
    }
    #[test]
    fn completion_coverage_tracks_identical_programs_erase_and_restore() {
        let geometry = Geometry {
            erase_bytes: 4096,
            page_bytes: 256,
            erase_ticks: 20,
            page_ticks: 7,
        };
        let source = port(vec![0xff; 8192], 0x123456, geometry).unwrap();
        let flash = SerialFlashController::new(source.clone(), 37);
        let mut host = TestHost {
            now: 100,
            ram: vec![],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        assert_eq!(flash.save()["nor"]["program_count"], 0);
        assert_eq!(flash.save()["nor"]["programmed_ranges"], json!([]));
        {
            let mut p = source.lock().unwrap();
            // Disabled and invalid requests never contribute to coverage.
            assert!(
                p.nor
                    .begin(
                        100,
                        Mutation::Program {
                            address: FLASH + 10,
                            bytes: vec![0xff]
                        }
                    )
                    .is_err()
            );
            p.nor.write_enable = true;
            assert!(
                p.nor
                    .begin(
                        100,
                        Mutation::Program {
                            address: FLASH + 255,
                            bytes: vec![0xff; 2]
                        }
                    )
                    .is_err()
            );
            p.nor
                .begin(
                    100,
                    Mutation::Program {
                        address: FLASH + 10,
                        bytes: vec![0xff; 3],
                    },
                )
                .unwrap();
        }
        host.now = 106;
        source
            .lock()
            .unwrap()
            .nor
            .complete(&mut Cx::new(&mut host, 0, 0, 0));
        let pending = flash.save();
        assert!(flash.reset_nor_program_coverage().is_err());
        assert_eq!(pending["nor"]["program_count"], 0);
        assert_eq!(pending["nor"]["programmed_ranges"], json!([]));
        let target = port(vec![0xff; 8192], 0x123456, geometry).unwrap();
        let mut resumed = SerialFlashController::new(target.clone(), 37);
        resumed.restore(&pending).unwrap();
        host.now = 107;
        target
            .lock()
            .unwrap()
            .nor
            .complete(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(resumed.save()["nor"]["program_count"], 1);
        assert_eq!(
            resumed.save()["nor"]["programmed_ranges"],
            json!([[10, 13]])
        );
        // Adjacent identical writes coalesce and each completion is counted.
        {
            let mut p = target.lock().unwrap();
            p.nor.write_enable = true;
            p.nor
                .begin(
                    107,
                    Mutation::Program {
                        address: FLASH + 13,
                        bytes: vec![0xff; 3],
                    },
                )
                .unwrap();
        }
        host.now = 114;
        target
            .lock()
            .unwrap()
            .nor
            .complete(&mut Cx::new(&mut host, 0, 0, 0));
        let complete = resumed.save();
        assert_eq!(complete["nor"]["program_count"], 2);
        assert_eq!(complete["nor"]["programmed_ranges"], json!([[10, 16]]));
        let fresh = port(vec![0xff; 8192], 0x123456, geometry).unwrap();
        let mut restored = SerialFlashController::new(fresh.clone(), 37);
        restored.restore(&complete).unwrap();
        assert_eq!(restored.save(), complete);
        let mut invalid = complete.clone();
        invalid["nor"]["programmed_ranges"] = json!([[10, 13], [13, 16]]);
        assert!(restored.restore(&invalid).is_err());
        assert_eq!(restored.save(), complete);
        let mut old = complete.clone();
        old["nor"].as_object_mut().unwrap().remove("program_count");
        old["nor"]
            .as_object_mut()
            .unwrap()
            .remove("programmed_ranges");
        restored.restore(&old).unwrap();
        assert_eq!(restored.save()["nor"]["programmed_ranges"], json!([]));
        restored.restore(&complete).unwrap();
        {
            let mut p = fresh.lock().unwrap();
            p.nor.write_enable = true;
            p.nor
                .begin(
                    114,
                    Mutation::Erase {
                        address: FLASH,
                        size: 4096,
                    },
                )
                .unwrap();
        }
        host.now = 133;
        fresh
            .lock()
            .unwrap()
            .nor
            .complete(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(
            restored.save()["nor"]["programmed_ranges"],
            json!([[10, 16]])
        );
        host.now = 134;
        fresh
            .lock()
            .unwrap()
            .nor
            .complete(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(restored.save()["nor"]["program_count"], 2);
        assert_eq!(restored.save()["nor"]["programmed_ranges"], json!([]));
        let medium = restored.nor_medium().unwrap();
        restored.reset_nor_program_coverage().unwrap();
        assert_eq!(restored.save()["nor"]["program_count"], 0);
        assert_eq!(restored.save()["nor"]["programmed_ranges"], json!([]));
        assert_eq!(restored.nor_medium().unwrap(), medium);
    }
    #[test]
    fn four_kib_erase_checkpoint_preserves_a_larger_physical_block_geometry() {
        let geometry = Geometry {
            erase_bytes: 131072,
            page_bytes: 256,
            erase_ticks: 20,
            page_ticks: 7,
        };
        let image = vec![0; geometry.erase_bytes];
        let source = port(image.clone(), 0x123456, geometry).unwrap();
        let mut flash = SerialFlashController::new(source.clone(), 37);
        let target = port(image, 0x123456, geometry).unwrap();
        let mut resumed = SerialFlashController::new(target.clone(), 37);
        let mut host = TestHost {
            now: 100,
            ram: vec![],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        write(&mut flash, &mut host, 0, CONTROLLER + 0x90, 0x06000001, 0);
        host.now = 108;
        event(&mut flash, &mut host, 0, 1);
        write(
            &mut flash,
            &mut host,
            0,
            CONTROLLER + 0x94,
            FLASH + 0x1234,
            0,
        );
        write(&mut flash, &mut host, 0, CONTROLLER + 0x90, 0x210b0001, 0);
        host.now = 116;
        event(&mut flash, &mut host, 0, 1);
        assert_eq!(flash.next_deadline(host.now), Some(136));
        resumed.restore(&flash.save()).unwrap();
        assert_eq!(resumed.save(), flash.save());
        let before = resumed.save();
        host.now = 135;
        resumed.advance(&mut Cx::new(&mut host, 3, 0xdead0000, 0));
        assert_eq!(resumed.save(), before);
        assert_eq!(
            target
                .lock()
                .unwrap()
                .nor
                .read(FLASH + 0x1000, 4096)
                .unwrap(),
            vec![0; 4096]
        );
        host.now = 136;
        for model in [&mut flash, &mut resumed] {
            model.advance(&mut Cx::new(&mut host, 0, 0, 0));
        }
        assert_eq!(resumed.save(), flash.save());
        let bytes = target
            .lock()
            .unwrap()
            .nor
            .read(FLASH, geometry.erase_bytes)
            .unwrap();
        assert_eq!(&bytes[..0x1000], vec![0; 0x1000]);
        assert_eq!(&bytes[0x1000..0x2000], vec![255; 0x1000]);
        assert_eq!(&bytes[0x2000..], vec![0; geometry.erase_bytes - 0x2000]);

        let mut invalid = before;
        invalid["nor"]["pending"]["size"] = json!(8192);
        assert!(resumed.restore(&invalid).is_err());
    }
    #[test]
    fn executable_nor_tracks_completed_program_and_erase() {
        let geometry = Geometry {
            erase_bytes: 4096,
            page_bytes: 256,
            erase_ticks: 20,
            page_ticks: 7,
        };
        let nor = Nor::new(vec![0xff; 8192], 0x123456, geometry)
            .unwrap()
            .with_executable_range(ExecutableRange::new(4096, 4096).unwrap())
            .unwrap()
            .with_strict_backing();
        let view = nor.executable_view().unwrap();
        let source = port_from_nor(nor);
        let flash = SerialFlashController::new(source.clone(), 37);
        let mut host = TestHost {
            now: 100,
            ram: vec![],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        {
            let mut p = source.lock().unwrap();
            p.nor.write_enable = true;
            p.nor
                .begin(
                    100,
                    Mutation::Program {
                        address: FLASH + 4096 + 4,
                        bytes: vec![0x12, 0x34],
                    },
                )
                .unwrap();
        }
        assert!(flash.nor_medium().is_err());
        assert_eq!(unsafe { *view.as_ptr().add(4) }, 0xff);
        host.now = 107;
        source
            .lock()
            .unwrap()
            .nor
            .complete(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(&flash.nor_medium().unwrap()[4100..4102], &[0x12, 0x34]);
        assert_eq!(unsafe { *view.as_ptr().add(4) }, 0x12);
        assert_eq!(
            source
                .lock()
                .unwrap()
                .nor
                .read_array(FLASH + 4096 + 4, 2)
                .unwrap(),
            vec![0x12, 0x34]
        );
        {
            let mut p = source.lock().unwrap();
            p.nor.write_enable = true;
            p.nor
                .begin(
                    107,
                    Mutation::Erase {
                        address: FLASH + 4096,
                        size: 4096,
                    },
                )
                .unwrap();
        }
        host.now = 127;
        source
            .lock()
            .unwrap()
            .nor
            .complete(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(unsafe { *view.as_ptr().add(4) }, 0xff);
        assert_eq!(flash.nor_medium().unwrap()[4100], 0xff);
    }
    #[test]
    fn nor_mutations_and_dirty_pages_survive_a_fresh_physical_port() {
        let geometry = Geometry {
            erase_bytes: 256,
            page_bytes: 16,
            erase_ticks: 20,
            page_ticks: 7,
        };
        let source = port(vec![255; 256], 0x123456, geometry).unwrap();
        let mut flash = SerialFlashController::new(source.clone(), 37);
        let target = port(vec![255; 256], 0x123456, geometry).unwrap();
        let mut resumed = SerialFlashController::new(target.clone(), 37);
        let mut host = TestHost {
            now: 106,
            ram: vec![],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        source.lock().unwrap().nor.write_enable = true;
        source
            .lock()
            .unwrap()
            .nor
            .begin(
                100,
                Mutation::Program {
                    address: FLASH + 4,
                    bytes: vec![0x12, 0x34],
                },
            )
            .unwrap();
        resumed.restore(&flash.save()).unwrap();
        let before = resumed.save();
        resumed.advance(&mut Cx::new(&mut host, 3, 0xdead0000, 0));
        assert_eq!(resumed.save(), before);
        host.now = 107;
        for model in [&mut flash, &mut resumed] {
            model.advance(&mut Cx::new(&mut host, 0, 0, 0));
        }
        assert_eq!(flash.save(), resumed.save());
        assert_eq!(
            target.lock().unwrap().nor.read(FLASH + 4, 2).unwrap(),
            [0x12, 0x34]
        );
        source.lock().unwrap().nor.write_enable = true;
        source
            .lock()
            .unwrap()
            .nor
            .begin(
                110,
                Mutation::Erase {
                    address: FLASH,
                    size: 256,
                },
            )
            .unwrap();
        resumed.restore(&flash.save()).unwrap();
        host.now = 130;
        for model in [&mut flash, &mut resumed] {
            model.advance(&mut Cx::new(&mut host, 0, 0, 0));
        }
        assert_eq!(flash.save(), resumed.save());
        assert_eq!(
            target.lock().unwrap().nor.read(FLASH, 256).unwrap(),
            vec![255; 256]
        );
    }

    #[test]
    fn cold_nor_retains_completed_bytes_without_the_pending_page_program() {
        use fujimod_emulator_devices::capability::FlashStore;
        let geometry = Geometry {
            erase_bytes: 256,
            page_bytes: 16,
            erase_ticks: 20,
            page_ticks: 7,
        };
        let source = port(vec![255; 256], 0x123456, geometry).unwrap();
        let mut flash = SerialFlashController::new(source.clone(), 37);
        let mut host = TestHost {
            now: 7,
            ram: Vec::new(),
            irqs: Vec::new(),
            events: Vec::new(),
            records: Vec::new(),
        };
        source.lock().unwrap().nor.write_enable = true;
        source
            .lock()
            .unwrap()
            .nor
            .begin(
                0,
                Mutation::Program {
                    address: FLASH,
                    bytes: vec![0x28],
                },
            )
            .unwrap();
        flash.advance(&mut Cx::new(&mut host, 0, 0, 0));
        source.lock().unwrap().nor.write_enable = true;
        source
            .lock()
            .unwrap()
            .nor
            .begin(
                7,
                Mutation::Program {
                    address: FLASH + 1,
                    bytes: vec![0x12],
                },
            )
            .unwrap();
        let saved = flash.committed().unwrap();

        let target = port(vec![255; 256], 0x123456, geometry).unwrap();
        let mut cold = SerialFlashController::new(target.clone(), 37);
        cold.retain_committed(&saved).unwrap();
        assert_eq!(cold.nor_medium().unwrap()[..2], [0x28, 0xff]);
        assert_eq!(cold.next_deadline(7), None);
        assert!(!target.lock().unwrap().nor.write_enable);
    }
    fn transfer(pc: u64) -> (Value, Value, Vec<u8>, Vec<(u32, bool)>, Vec<Record>) {
        let mut image = vec![0xff; 0x120];
        for (i, b) in image[0x100..].iter_mut().enumerate() {
            *b = i as u8;
        }
        let p = port(
            image,
            0x332211,
            Geometry {
                erase_bytes: 131072,
                page_bytes: 256,
                erase_ticks: 4096,
                page_ticks: 512,
            },
        )
        .unwrap();
        let mut flash = SerialFlashController::new(p.clone(), 37);
        let mut dma = DmaController::new(p, std::array::from_fn(|n| 207 + n as u32));
        let mut h = TestHost {
            now: 100,
            ram: vec![0; 0x2000],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        write(&mut flash, &mut h, 0, CONTROLLER + 0x90, 0x9fa00001, pc);
        h.now = 107;
        let before = flash.save();
        event(&mut flash, &mut h, 0, 1);
        assert_eq!(flash.save(), before);
        h.now = 108;
        event(&mut flash, &mut h, 0, 1);
        assert_eq!(flash.regs[0xa0 / 4], 0x332211);
        assert_ne!(flash.regs[0] & 0x80000000, 0);
        for (o, v) in [
            (0x14, FLASH + 0x100),
            (0x18, 0x1000),
            (0x10, 31),
            (0x1c, 0x30f04),
            (0x20, 0x30f00),
            (0x24, 0),
            (0x28, 0x10201011),
        ] {
            write(&mut dma, &mut h, 1, DMA + o, v, pc);
        }
        write(&mut dma, &mut h, 1, 0xfff4a500, 0x12c2a, pc);
        assert_eq!(dma.next_deadline(h.now), None); // Guest-only condition, no polling deadline.
        for (o, v) in [(0x20, 0x707), (0x68, FLASH + 0x100), (0x6c, 32), (0x60, 1)] {
            write(&mut flash, &mut h, 0, CONTROLLER + o, v, pc);
        }
        h.now = 116;
        event(&mut flash, &mut h, 0, 2);
        assert_eq!(dma.next_deadline(h.now), Some(116));
        {
            let mut cx = Cx::new(&mut h, 0, 0, 1);
            dma.advance(&mut cx);
            assert_eq!(cx.refusal(), None);
        }
        assert_eq!(dma.next_deadline(h.now), Some(134));
        h.now = 133;
        let before = dma.save();
        event(&mut dma, &mut h, 1, 0);
        assert_eq!(dma.save(), before);
        assert_eq!(h.ram[0x1000], 0);
        h.now = 134;
        event(&mut dma, &mut h, 1, 0);
        assert_eq!(&h.ram[0x1000..0x1020], &(0u8..32).collect::<Vec<_>>());
        assert_eq!(h.irqs, vec![(207, true)]);
        assert_eq!(dma.next_deadline(h.now), None);
        let before = dma.save();
        assert_eq!(dma.save(), before);
        assert_eq!(h.irqs.len(), 1);
        write(&mut dma, &mut h, 1, DMA + 0x30, 0, pc);
        assert_eq!(h.irqs.last(), Some(&(207, false)));
        (flash.save(), dma.save(), h.ram, h.irqs, h.records)
    }
    #[test]
    fn real_buffers_deadlines_irq_and_observations_are_program_independent() {
        assert_eq!(transfer(0x1000), transfer(0xabcde0));
    }
    fn mutations(pc: u64, executable: bool) -> (Value, Vec<Record>) {
        let nor = Nor::new(
            vec![0; 8192],
            0,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap();
        let nor = if executable {
            nor.with_executable_range(ExecutableRange::new(4096, 4096).unwrap())
                .unwrap()
        } else {
            nor
        };
        let view = nor.executable_view();
        let p = port_from_nor(nor);
        let mut flash = SerialFlashController::new(p.clone(), 37);
        let mut dma = DmaController::new(p.clone(), std::array::from_fn(|n| 207 + n as u32));
        let mut h = TestHost {
            now: 100,
            ram: vec![0; 8192],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        write(&mut flash, &mut h, 0, CONTROLLER + 0x44, 0x4000, pc);
        write(&mut flash, &mut h, 0, CONTROLLER + 0x90, 0x06000001, pc);
        h.now = 108;
        event(&mut flash, &mut h, 0, 1);
        assert_eq!(p.lock().unwrap().nor.status(), 2);
        assert_eq!(h.irqs, [(37, true)]);
        write(&mut flash, &mut h, 0, CONTROLLER + 0x44, 0, pc);
        assert_eq!(h.irqs, [(37, true), (37, false)]);
        write(&mut flash, &mut h, 0, CONTROLLER + 0x44, 0x4000, pc);
        assert_eq!(h.irqs, [(37, true), (37, false)]); // Rearm does not replay old completion.
        write(&mut flash, &mut h, 0, CONTROLLER + 0x44, 0, pc);
        write(&mut flash, &mut h, 0, CONTROLLER + 0x94, FLASH + 0x1011, pc);
        write(&mut flash, &mut h, 0, CONTROLLER + 0x90, 0xdc0b0001, pc);
        h.now = 116;
        event(&mut flash, &mut h, 0, 1);
        assert_eq!(p.lock().unwrap().nor.status(), 1);
        assert_eq!(flash.next_deadline(116), Some(136));
        let before = flash.save();
        h.now = 135;
        flash.advance(&mut Cx::new(&mut h, 0, pc, 0));
        assert_eq!(flash.save(), before);
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x1000, 4).unwrap(),
            [0; 4]
        );
        h.now = 136;
        flash.advance(&mut Cx::new(&mut h, 0, pc, 0));
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x1000, 4096).unwrap(),
            vec![255; 4096]
        );
        assert_eq!(p.lock().unwrap().nor.read(FLASH, 4).unwrap(), [0; 4]);
        for value in [0xf0, 0xff] {
            h.ram[0x1000..0x1020].fill(value);
            write(&mut flash, &mut h, 0, CONTROLLER + 0x90, 0x06000001, pc);
            h.now += 8;
            event(&mut flash, &mut h, 0, 1);
            for (o, v) in [
                (0x14, 0x1000),
                (0x18, FLASH + 0x1004),
                (0x10, 31),
                (0x1c, 0x30f00),
                (0x20, 0x30f04),
                (0x24, 0),
                (0x28, 0x10201011),
            ] {
                write(&mut dma, &mut h, 1, DMA + o, v, pc);
            }
            write(&mut dma, &mut h, 1, 0xfff4a500, 0x12c2b, pc);
            assert_eq!(dma.next_deadline(h.now), None);
            for (o, v) in [(0x20, 0x202), (0x78, FLASH + 0x1004), (0x7c, 32), (0x70, 1)] {
                write(&mut flash, &mut h, 0, CONTROLLER + o, v, pc);
            }
            h.now += 8;
            event(&mut flash, &mut h, 0, 4);
            dma.advance(&mut Cx::new(&mut h, 0, pc, 1));
            h.now += 18;
            event(&mut dma, &mut h, 1, 0);
            assert_eq!(flash.next_deadline(h.now), Some(h.now));
            flash.advance(&mut Cx::new(&mut h, 0, pc, 0));
            assert_eq!(p.lock().unwrap().nor.status(), 1);
            let before = flash.save();
            h.now += 11;
            flash.advance(&mut Cx::new(&mut h, 0, pc, 0));
            assert_eq!(flash.save(), before);
            h.now += 1;
            flash.advance(&mut Cx::new(&mut h, 0, pc, 0));
            assert_eq!(
                p.lock().unwrap().nor.read(FLASH + 0x1004, 32).unwrap(),
                vec![0xf0; 32]
            );
            if let Some(view) = &view {
                let mapped = unsafe { std::slice::from_raw_parts(view.as_ptr().add(4), 32) };
                assert_eq!(mapped, &[0xf0; 32]);
            }
        }
        assert_eq!(p.lock().unwrap().nor.bytes.as_slice(), vec![0; 8192]); // Immutable supplied image.
        assert_eq!(p.lock().unwrap().nor.status(), 0);
        (flash.save(), h.records)
    }
    #[test]
    fn erase_and_dma_program_use_wel_wip_real_bytes_and_one_to_zero_bits() {
        for executable in [false, true] {
            assert_eq!(
                mutations(0x1234, executable),
                mutations(0xabcdef, executable)
            );
        }
    }
    fn program_timing(late: bool) -> (Value, Value, Vec<Record>) {
        let p = port(
            vec![255; 8192],
            0,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap();
        let mut flash = SerialFlashController::new(p.clone(), 37);
        let mut dma = DmaController::new(p.clone(), std::array::from_fn(|n| 207 + n as u32));
        let mut h = TestHost {
            now: 100,
            ram: vec![0xa5; 8192],
            irqs: vec![],
            events: vec![],
            records: vec![],
        };
        write(&mut flash, &mut h, 0, CONTROLLER + 0x90, 0x06000001, 0);
        h.now = 108;
        event(&mut flash, &mut h, 0, 1);
        h.now = 120;
        for (o, v) in [
            (0x14, 0x1000),
            (0x18, FLASH + 0x1004),
            (0x10, 31),
            (0x1c, 0x30f00),
            (0x20, 0x30f04),
            (0x24, 0),
            (0x28, 0x10201011),
        ] {
            write(&mut dma, &mut h, 1, DMA + o, v, 0);
        }
        write(&mut dma, &mut h, 1, 0xfff4a500, 0x12c2b, 0);
        for (o, v) in [(0x20, 0x202), (0x78, FLASH + 0x1004), (0x7c, 32), (0x70, 1)] {
            write(&mut flash, &mut h, 0, CONTROLLER + o, v, 0);
        }
        h.now = if late { 140 } else { 128 };
        event(&mut flash, &mut h, 0, 4);
        dma.advance(&mut Cx::new(&mut h, 0, 0, 1));
        assert_eq!(dma.next_deadline(h.now), Some(146));
        h.now = if late { 160 } else { 146 };
        event(&mut dma, &mut h, 1, 0);
        flash.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(flash.next_deadline(h.now), Some(158));
        h.now = 160;
        flash.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x1004, 32).unwrap(),
            vec![0xa5; 32]
        );
        (flash.save(), dma.save(), h.records)
    }
    #[test]
    fn program_fifo_checkpoint_uses_arrival_time_and_resumes_the_accepted_stream() {
        let make = || {
            let p = port(
                vec![255; 8192],
                0x20,
                Geometry {
                    erase_bytes: 4096,
                    page_bytes: 256,
                    erase_ticks: 20,
                    page_ticks: 12,
                },
            )
            .unwrap();
            (p.clone(), SerialFlashController::new(p, 37))
        };
        let (p, mut flash) = make();
        let mut dma = DmaController::new(p.clone(), std::array::from_fn(|n| 207 + n as u32));
        let mut h = ram_host();
        write(&mut flash, &mut h, 0, CONTROLLER + 0x90, 0x06000001, 0);
        h.now = 108;
        event(&mut flash, &mut h, 0, 1);
        h.now = 120;
        for (o, v) in [
            (0x14, 0x1000),
            (0x18, FLASH + 0x1004),
            (0x10, 31),
            (0x1c, 0x30f00),
            (0x20, 0x30f04),
            (0x24, 0),
            (0x28, 0x10201011),
        ] {
            write(&mut dma, &mut h, 1, DMA + o, v, 0);
        }
        write(&mut dma, &mut h, 1, 0xfff4a500, 0x12c2b, 0);
        for (o, v) in [(0x20, 0x202), (0x78, FLASH + 0x1004), (0x7c, 32), (0x70, 1)] {
            write(&mut flash, &mut h, 0, CONTROLLER + o, v, 0);
        }
        h.now = 128;
        event(&mut flash, &mut h, 0, 4);
        dma.advance(&mut Cx::new(&mut h, 0, 0, 1));
        h.now = 146;
        event(&mut dma, &mut h, 1, 0);
        let saved = flash.save();
        assert_eq!(saved["program_fifo"][0], json!(146));
        let (resumed_port, mut resumed) = make();
        resumed.restore(&saved).unwrap();
        assert_eq!(resumed.save(), saved);
        for model in [&mut flash, &mut resumed] {
            model.advance(&mut Cx::new(&mut h, 0, 0, 0));
            assert_eq!(model.next_deadline(h.now), Some(158));
        }
        h.now = 158;
        for model in [&mut flash, &mut resumed] {
            model.advance(&mut Cx::new(&mut h, 0, 0, 0));
        }
        assert_eq!(resumed.save(), flash.save());
        assert_eq!(
            resumed_port
                .lock()
                .unwrap()
                .nor
                .read(FLASH + 0x1004, 32)
                .unwrap(),
            h.ram[0x1000..0x1020]
        );

        // Every malformed FIFO must be rejected before changing the target.
        let mut negatives = Vec::new();
        for (field, value) in [
            ("write", json!(false)),
            ("accepted", json!(false)),
            ("accepted_at", json!(147)),
            ("size", json!(31)),
            ("address", json!(FLASH + 255)),
        ] {
            let mut invalid = saved.clone();
            invalid["stream"][field] = value;
            negatives.push(invalid);
        }
        let mut invalid = saved.clone();
        invalid["stream"] = Value::Null;
        negatives.push(invalid);
        let mut invalid = saved.clone();
        invalid["nor"]["write_enable"] = json!(false);
        negatives.push(invalid);
        let mut invalid = saved.clone();
        invalid["program_fifo"][1] = json!([]);
        negatives.push(invalid);
        let mut invalid = saved.clone();
        invalid["program_fifo"][0] = json!(u64::MAX);
        negatives.push(invalid);
        for invalid in negatives {
            let before = resumed.save();
            assert!(resumed.restore(&invalid).is_err());
            assert_eq!(resumed.save(), before);
        }
    }
    #[test]
    fn nor_deadline_overflow_preserves_write_enable_and_pending_state() {
        let mut nor = Nor::new(
            vec![255; 4096],
            0x20,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap();
        nor.write_enable = true;
        for mutation in [
            Mutation::Erase {
                address: FLASH,
                size: 4096,
            },
            Mutation::Program {
                address: FLASH + 4,
                bytes: vec![0xa5; 32],
            },
        ] {
            let before = nor.snapshot();
            assert!(nor.begin(u64::MAX, mutation).is_err());
            assert_eq!(nor.snapshot(), before);
        }
    }
    #[test]
    fn peer_acceptance_dma_and_array_program_keep_their_deadlines_when_delivered_late() {
        assert_eq!(program_timing(false), program_timing(true));
    }
    fn standalone() -> DmaController {
        DmaController::standalone(
            std::array::from_fn(|n| 207 + n as u32),
            DmaController::STANDALONE_RESET,
            DmaController::STANDALONE_TIMING,
        )
        .unwrap()
    }
    fn ram_host() -> TestHost {
        TestHost {
            now: 100,
            ram: (0..0x2000).map(|n| n as u8).collect(),
            irqs: vec![],
            events: vec![],
            records: vec![],
        }
    }
    fn configure_ram(
        dma: &mut DmaController,
        host: &mut TestHost,
        src: u64,
        dst: u64,
        count: u64,
        source_config: u64,
    ) {
        for (offset, value) in [
            (0x14, src),
            (0x18, dst),
            (0x10, count - 1),
            (0x1c, source_config),
            (0x20, 0),
            (0x24, 0),
        ] {
            write(dma, host, 0, DMA + offset, value, 0);
        }
    }
    #[test]
    fn panel_fifo_requires_request_21_and_hashes_guest_ram_before_irq90() {
        use crate::dotlcd::{Config, DotLcd, FIFO};
        use sha2::{Digest, Sha256};

        for (transfer_bytes, stalled) in [(256u32, false), (512, false), (256, true)] {
            let port = port(
                vec![],
                0x20,
                Geometry {
                    erase_bytes: 4096,
                    page_bytes: 256,
                    erase_ticks: 8,
                    page_ticks: 8,
                },
            )
            .unwrap();
            let mut panel = DotLcd::new(Config {
                transfer_bytes,
                delay_ticks: 64,
                never_complete: stalled,
                force_error: false,
            })
            .unwrap();
            let mut dma = DmaController::new(port, [207; 16]).with_panel(panel.shared.clone());
            let mut host = ram_host();
            host.ram = (0..0x6000).map(|i| (i % 251) as u8).collect();
            write(&mut panel, &mut host, 0, 0xfff30020, 0, 0);
            write(&mut panel, &mut host, 0, 0xfff300a0, 64, 0);
            for (offset, value) in [
                (0x10, u64::from(transfer_bytes - 1)),
                (0x14, 0x1000),
                (0x18, FIFO),
                (0x1c, 0x20000),
                (0x20, 0x20004),
                (0x28, 0x10201011),
            ] {
                write(&mut dma, &mut host, 1, DMA + offset, value, 0);
            }
            assert_eq!(dma.next_deadline(host.now), None);
            write(&mut dma, &mut host, 1, 0xfff4a500, 0x10015, 0);
            dma.advance(&mut Cx::new(&mut host, 0, 0, 1));
            host.now = dma.channels[0].due.unwrap();
            event(&mut dma, &mut host, 1, 0);
            let state = panel.save();
            assert_eq!(state["bytes"], transfer_bytes);
            assert_eq!(state["source"], 0x1000);
            assert_eq!(
                state["sha256"],
                format!(
                    "{:x}",
                    Sha256::digest(&host.ram[0x1000..0x1000 + transfer_bytes as usize])
                )
            );
            assert!(!host.irqs.contains(&(90, true)));
            host.now += 64;
            event(&mut panel, &mut host, 0, 1);
            assert_eq!(host.irqs.contains(&(90, true)), !stalled);
            assert_eq!(panel.save()["status"], u32::from(!stalled));
            if !stalled {
                write(&mut panel, &mut host, 0, 0xfff3002c, 1, 0);
                assert_eq!(host.irqs.last(), Some(&(90, false)));
            }
        }
    }

    #[test]
    fn panel_dma_rejects_mismatched_declared_length() {
        use crate::dotlcd::{Config, DotLcd, FIFO};
        let port = port(
            vec![],
            0x20,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 8,
                page_ticks: 8,
            },
        )
        .unwrap();
        let mut panel = DotLcd::new(Config {
            transfer_bytes: 256,
            delay_ticks: 64,
            never_complete: false,
            force_error: false,
        })
        .unwrap();
        let mut dma = DmaController::new(port, [207; 16]).with_panel(panel.shared.clone());
        let mut host = ram_host();
        host.ram = vec![0; 0x2000];
        write(&mut panel, &mut host, 0, 0xfff30020, 0, 0);
        for (offset, value) in [
            (0x10, 511),
            (0x14, 0x1000),
            (0x18, FIFO),
            (0x1c, 0x20000),
            (0x20, 0x20004),
            (0x28, 0x10201011),
        ] {
            write(&mut dma, &mut host, 1, DMA + offset, value, 0);
        }
        write(&mut dma, &mut host, 1, 0xfff4a500, 0x10015, 0);
        dma.advance(&mut Cx::new(&mut host, 0, 0, 1));
        host.now = dma.channels[0].due.unwrap();
        let mut cx = Cx::new(&mut host, 0, 0, 1);
        dma.event(&mut cx, 0);
        assert_eq!(cx.refusal(), Some("Unsupported dot-LCD DMA geometry"));
        assert_eq!(panel.save()["bytes"], 0);
    }

    #[test]
    fn standalone_original_sixteen_channel_initialization_has_no_transfer_or_irq() {
        let mut dma = standalone();
        let mut host = ram_host();
        assert!(dma.port.is_none());
        for channel in 0..16 {
            let address = DMA + channel * 0x1000;
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            let value = dma.read(&mut cx, address, 4);
            assert_eq!(value, 0);
            dma.write(&mut cx, address, 4, value | 0x10000000);
            assert!(cx.refusal().is_none());
        }
        assert!(
            dma.channels
                .iter()
                .all(|c| c.regs[0] == 0x10000000 && !c.submitted && c.due.is_none())
        );
        assert!(host.events.is_empty() && host.irqs.is_empty());
        assert_eq!(dma.save()["serial_flash_peer"], false);
        assert_eq!(dma.save()["reset_profile"], DmaController::STANDALONE_RESET);
        assert!(host.records.iter().any(|r| {
            serde_json::to_string(r)
                .unwrap()
                .contains("experimental assumptions")
        }));
    }
    #[test]
    fn standalone_ram_copy_and_fixed_source_fill_use_existing_timing_and_irq_ack() {
        for fixed in [false, true] {
            let mut dma = standalone();
            let mut host = ram_host();
            let count = if fixed { 20 } else { 32 };
            let expected = if fixed {
                host.ram[0x100..0x104]
                    .iter()
                    .copied()
                    .cycle()
                    .take(count)
                    .collect::<Vec<_>>()
            } else {
                host.ram[0x100..0x100 + count].to_vec()
            };
            configure_ram(
                &mut dma,
                &mut host,
                0x100,
                0x300,
                count as u64,
                if fixed { 0x20004 } else { 0 },
            );
            write(&mut dma, &mut host, 0, DMA + 0x28, 0x10000001, 0);
            dma.advance(&mut Cx::new(&mut host, 0, 0, 0));
            assert_eq!(dma.next_deadline(100), Some(118));
            let before = host.ram.clone();
            host.now = 117;
            event(&mut dma, &mut host, 0, 0);
            assert_eq!(host.ram, before);
            assert!(host.irqs.is_empty());
            host.now = 118;
            event(&mut dma, &mut host, 0, 0);
            assert_eq!(&host.ram[0x300..0x300 + count], &expected);
            assert_eq!(host.irqs.last(), Some(&(207, true)));
            write(&mut dma, &mut host, 0, DMA + 0x30, 0, 0);
            assert_eq!(host.irqs.last(), Some(&(207, false)));
            assert_eq!(dma.channels[0].regs[0x30 / 4], 0);
            assert_eq!(
                dma.channels[0].regs[0x14 / 4],
                if fixed { 0x100 } else { 0x120 }
            );
        }
    }
    #[test]
    fn standalone_missing_flash_peer_rejects_start_before_any_mutation() {
        for (src, dst, count, source_config) in [
            (FLASH, 0x300, 32, 0),
            (0x100, FLASH, 32, 0),
            (FLASH - 8, 0x300, 32, 0),
            (0x100, FLASH - 8, 32, 0),
            (FLASH - 2, 0x300, 16, 0x20004),
        ] {
            let mut dma = standalone();
            let mut host = ram_host();
            configure_ram(&mut dma, &mut host, src, dst, count, source_config);
            let before = dma.save();
            let ram = host.ram.clone();
            let records = host.records.len();
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            dma.write(&mut cx, DMA + 0x28, 4, 0x10000001);
            assert!(cx.take_refusal().unwrap().contains("no serial-flash peer"));
            assert_eq!(dma.save(), before);
            assert_eq!(host.ram, ram);
            assert_eq!(host.records.len(), records);
            assert!(host.events.is_empty() && host.irqs.is_empty());
        }
    }
    #[test]
    fn standalone_rejects_unknown_accesses_profiles_and_overflow_with_ram_bounds_intact() {
        let routes = std::array::from_fn(|n| 207 + n as u32);
        assert!(
            DmaController::standalone(routes, "default", DmaController::STANDALONE_TIMING).is_err()
        );
        assert!(
            DmaController::standalone(routes, DmaController::STANDALONE_RESET, "measured").is_err()
        );
        assert!(
            DmaController::standalone(
                [207; 16],
                DmaController::STANDALONE_RESET,
                DmaController::STANDALONE_TIMING
            )
            .is_err()
        );
        let mut dma = standalone();
        let mut host = ram_host();
        configure_ram(&mut dma, &mut host, 0x100, 0x300, 32, 0);
        let before = dma.save();
        for (address, size, value) in [
            (DMA, 1, 0),
            (DMA, 2, 0),
            (DMA, 8, 0),
            (DMA + 4, 4, 0),
            (DMA + 0x10000, 4, 0),
            (CONTROLLER, 4, 0),
            (FLASH, 4, 0),
            (DMA, 4, 1u64 << 32),
        ] {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            dma.write(&mut cx, address, size, value);
            assert!(cx.take_refusal().is_some());
            assert_eq!(dma.save(), before);
        }
        host.now = u64::MAX;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        dma.write(&mut cx, DMA + 0x28, 4, 0x10000001);
        assert!(cx.take_refusal().is_some());
        assert_eq!(dma.save(), before);
        let mut dma = standalone();
        let mut host = ram_host();
        configure_ram(&mut dma, &mut host, 0x1fff, 0x300, 32, 0);
        write(&mut dma, &mut host, 0, DMA + 0x28, 0x10000001, 0);
        dma.advance(&mut Cx::new(&mut host, 0, 0, 0));
        let before_ram = host.ram.clone();
        host.now = 118;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        dma.event(&mut cx, 0);
        assert!(cx.take_refusal().is_some());
        assert_eq!(host.ram, before_ram);
        assert!(host.irqs.is_empty());
    }
    #[test]
    fn standalone_checkpoint_binds_peer_mode_and_rejects_pending_flash_before_restore() {
        let mut dma = standalone();
        let mut host = ram_host();
        configure_ram(&mut dma, &mut host, 0x100, 0x300, 32, 0);
        write(&mut dma, &mut host, 0, DMA + 0x28, 0x10000001, 0);
        dma.advance(&mut Cx::new(&mut host, 0, 0, 0));
        let good = dma.save();
        let mut resumed = standalone();
        resumed.restore(&good).unwrap();
        assert_eq!(resumed.save(), good);
        for (field, value) in [
            ("serial_flash_peer", json!(true)),
            ("reset_profile", json!("other")),
            ("timing_profile", json!("other")),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            assert!(resumed.restore(&bad).is_err());
            assert_eq!(resumed.save(), good);
        }
        let mut bad = good.clone();
        bad["channels"][0]["registers"][0x14 / 4] = json!(FLASH);
        assert!(resumed.restore(&bad).is_err());
        assert_eq!(resumed.save(), good);
        let peer = port(
            vec![],
            0,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 8,
                page_ticks: 8,
            },
        )
        .unwrap();
        let mut coupled = DmaController::new(peer, std::array::from_fn(|n| 207 + n as u32));
        let coupled_state = coupled.save();
        assert!(coupled_state.get("serial_flash_peer").is_none());
        assert!(resumed.restore(&coupled_state).is_err());
        assert!(coupled.restore(&good).is_err());
        host.now = 118;
        event(&mut dma, &mut host, 0, 0);
        event(&mut resumed, &mut host, 0, 0);
        assert_eq!(dma.save(), resumed.save());
        resumed.restore(&dma.save()).unwrap();
    }
    #[test]
    fn standalone_ram_dma_is_independent_of_cpu_and_pc() {
        let mut results = Vec::new();
        for (cpu, pc) in [(0, 0), (3, 0xdead0000)] {
            let mut dma = standalone();
            let mut host = ram_host();
            for (offset, value) in [
                (0x14, 0x100),
                (0x18, 0x300),
                (0x10, 31),
                (0x1c, 0),
                (0x20, 0),
                (0x24, 0),
                (0x28, 0x10000001),
            ] {
                let mut cx = Cx::new(&mut host, cpu, pc, 0);
                dma.write(&mut cx, DMA + offset, 4, value);
                assert!(cx.take_refusal().is_none());
            }
            dma.advance(&mut Cx::new(&mut host, cpu, pc, 0));
            host.now = 118;
            dma.event(&mut Cx::new(&mut host, cpu, pc, 0), 0);
            results.push((
                dma.save(),
                host.ram,
                json!(host.records),
                host.events,
                host.irqs,
            ));
        }
        assert_eq!(results[0], results[1]);
    }

    #[test]
    fn transmit_receiver_waits_routes_and_retains_exact_words() {
        use crate::tx_receiver::TxReceiver;
        let receiver = Arc::new(Mutex::new(TxReceiver::new(0xfff30044, 22, 64).unwrap()));
        let mut dma = standalone().with_receiver(receiver.clone());
        let mut host = ram_host();
        let expected = host.ram[0x100..0x120].to_vec();
        for (offset, value) in [
            (0x14, 0x100),
            (0x18, 0xfff30044),
            (0x10, 31),
            (0x1c, 0x20000),
            (0x20, 0x20004),
            (0x28, 0x10000001),
        ] {
            write(&mut dma, &mut host, 0, DMA + offset, value, 0);
        }
        assert_eq!(dma.next_deadline(host.now), None);
        receiver.lock().unwrap().offer(200, 32).unwrap();
        assert_eq!(dma.next_deadline(host.now), None); // selector zero is not22
        host.now = 250;
        write(&mut dma, &mut host, 0, 0xfff4a500, 0x10000 | 22, 0);
        dma.advance(&mut Cx::new(&mut host, 0, 0, 0));
        host.now = 267;
        event(&mut dma, &mut host, 0, 0);
        assert!(receiver.lock().unwrap().bytes().is_empty());
        assert!(host.irqs.is_empty());
        host.now = 268;
        event(&mut dma, &mut host, 0, 0);
        assert_eq!(receiver.lock().unwrap().bytes(), expected);
        assert_eq!(dma.channels[0].regs[0x14 / 4], 0x120);
        assert_eq!(dma.channels[0].regs[0x18 / 4], 0xfff30044);
        assert_eq!(host.irqs, vec![(207, true)]);
        event(&mut dma, &mut host, 0, 0);
        assert_eq!(receiver.lock().unwrap().bytes(), expected);
        let saved = dma.save();
        assert!(dma.restore(&saved).is_err());
        assert!(standalone().restore(&saved).is_err());
    }

    #[test]
    fn transmit_receiver_deadline_overflow_has_no_effects() {
        let receiver = Arc::new(Mutex::new(
            crate::tx_receiver::TxReceiver::new(0x1000, 22, 32).unwrap(),
        ));
        receiver.lock().unwrap().offer(u64::MAX, 32).unwrap();
        let mut dma = standalone().with_receiver(receiver.clone());
        let mut host = ram_host();
        for (offset, value) in [
            (0x14, 0x100),
            (0x18, 0x1000),
            (0x10, 31),
            (0x1c, 0x20000),
            (0x20, 0x20004),
            (0x28, 0x10000001),
        ] {
            write(&mut dma, &mut host, 0, DMA + offset, value, 0);
        }
        write(&mut dma, &mut host, 0, 0xfff4a500, 0x10000 | 22, 0);
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        dma.advance(&mut cx);
        assert!(cx.take_refusal().is_some());
        assert!(receiver.lock().unwrap().bytes().is_empty());
        assert!(host.irqs.is_empty());
        assert!(host.events.is_empty());
        assert!(dma.channels[0].due.is_none());
    }

    fn protected_peer() -> Shared {
        port_from_nor(
            Nor::new(
                vec![0xff; 8192],
                0x20,
                Geometry {
                    erase_bytes: 4096,
                    page_bytes: 256,
                    erase_ticks: 20,
                    page_ticks: 12,
                },
            )
            .unwrap()
            .with_immutable_prefix(ImmutablePrefix::new(4096).unwrap())
            .unwrap(),
        )
    }
    #[test]
    fn immutable_source_retains_identity_and_rejects_mutations() {
        assert!(ImmutablePrefix::new(0).is_err());
        assert!(ImmutablePrefix::new(1).is_err());
        assert!(
            Nor::new(
                vec![255; 1024],
                0x20,
                Geometry {
                    erase_bytes: 4096,
                    page_bytes: 256,
                    erase_ticks: 20,
                    page_ticks: 12
                }
            )
            .unwrap()
            .with_immutable_prefix(ImmutablePrefix::new(4096).unwrap())
            .is_err()
        );
        let peer = protected_peer();
        let view = peer.lock().unwrap().immutable_view().unwrap();
        assert_eq!(view.as_ptr() as usize % 65536, 0);
        let mut p = peer.lock().unwrap();
        p.nor.write_enable = true;
        let before = p.nor.snapshot();
        assert!(
            p.nor
                .begin(
                    0,
                    Mutation::Program {
                        address: FLASH + 4095,
                        bytes: vec![0]
                    }
                )
                .is_err()
        );
        assert!(
            p.nor
                .begin(
                    0,
                    Mutation::Erase {
                        address: FLASH,
                        size: 4096
                    }
                )
                .is_err()
        );
        assert!(
            p.nor
                .begin(
                    0,
                    Mutation::Program {
                        address: FLASH + 4095,
                        bytes: vec![0; 2]
                    }
                )
                .is_err()
        );
        assert!(
            p.nor
                .begin(
                    0,
                    Mutation::Erase {
                        address: FLASH,
                        size: 8192
                    }
                )
                .is_err()
        );
        assert_eq!(before, p.nor.snapshot());
        assert_eq!(p.nor.read(FLASH, 4096).unwrap(), view.as_slice());
        p.nor
            .begin(
                0,
                Mutation::Program {
                    address: FLASH + 4096,
                    bytes: vec![0xa5],
                },
            )
            .unwrap();
        let mut host = ram_host();
        host.now = 12;
        p.nor.complete(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(p.nor.read(FLASH + 4096, 1).unwrap(), vec![0xa5]);
        p.nor.write_enable = true;
        p.nor
            .begin(
                12,
                Mutation::Erase {
                    address: FLASH + 4096,
                    size: 4096,
                },
            )
            .unwrap();
        host.now = 32;
        p.nor.complete(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(p.nor.read(FLASH + 4096, 1).unwrap(), vec![255]);
        drop(p);
        drop(peer);
        assert_eq!(view.as_slice(), vec![255; 4096]);
    }
    #[test]
    fn protected_command_stream_dma_and_restore_are_atomic() {
        let peer = protected_peer();
        let mut flash = SerialFlashController::new(peer.clone(), 37);
        let mut host = ram_host();
        flash.regs[0x94 / 4] = FLASH as u32;
        let before = flash.save();
        let effects = json!([host.events, host.irqs, host.records]);
        assert!(
            flash
                .access(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    CONTROLLER + 0x90,
                    4,
                    true,
                    0x210b0001
                )
                .is_err()
        );
        assert_eq!(flash.save(), before);
        assert_eq!(json!([host.events, host.irqs, host.records]), effects);
        flash.regs[0x94 / 4] = (FLASH + 4096) as u32;
        flash
            .access(
                &mut Cx::new(&mut host, 0, 0, 0),
                CONTROLLER + 0x90,
                4,
                true,
                0x210b0001,
            )
            .unwrap();
        let before = flash.save();
        let effects = json!([host.events, host.irqs, host.records]);
        assert!(
            flash
                .access(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    CONTROLLER + 0x94,
                    4,
                    true,
                    FLASH as u32
                )
                .is_err()
        );
        assert_eq!(flash.save(), before);
        flash.restore(&before).unwrap();
        assert_eq!(flash.save(), before);
        for pending in [
            json!({"at":200,"erase_address":FLASH,"size":4096}),
            json!({"at":200,"program_address":FLASH,"bytes":[0]}),
        ] {
            let mut bad = before.clone();
            bad["nor"]["pending"] = pending;
            bad["nor"]["write_enable"] = json!(false);
            assert!(flash.restore(&bad).is_err());
            assert_eq!(flash.save(), before);
        }
        let mut bad = before.clone();
        bad["nor"]["overlay"] = json!({"0": vec![0;256]});
        assert!(flash.restore(&bad).is_err());
        assert_eq!(flash.save(), before);
        let mut bad = before.clone();
        bad["registers"][0x94 / 4] = json!(FLASH);
        assert!(flash.restore(&bad).is_err());
        assert_eq!(flash.save(), before);
        bad = before.clone();
        bad["nor"]["immutable_prefix"] = json!(8192);
        assert!(flash.restore(&bad).is_err());
        assert_eq!(flash.save(), before);
        bad = before.clone();
        bad["stream"] =
            json!({"address":FLASH,"size":1,"write":true,"accepted":false,"accepted_at":0});
        assert!(flash.restore(&bad).is_err());
        assert_eq!(flash.save(), before);
        let mut bad = before.clone();
        bad["nor"]["immutable_prefix"] = Value::Null;
        assert!(flash.restore(&bad).is_err());
        assert_eq!(flash.save(), before);
        let mut unprotected = SerialFlashController::new(
            port(
                vec![255; 8192],
                0x20,
                Geometry {
                    erase_bytes: 4096,
                    page_bytes: 256,
                    erase_ticks: 20,
                    page_ticks: 12,
                },
            )
            .unwrap(),
            37,
        );
        let unprotected_before = unprotected.save();
        assert!(unprotected.restore(&before).is_err());
        assert_eq!(unprotected.save(), unprotected_before);
        for accepted in [false, true] {
            let mut bad = before.clone();
            bad["stream"] =
                json!({"address":FLASH,"size":1,"write":true,"accepted":accepted,"accepted_at":0});
            bad["nor"]["write_enable"] = json!(true);
            if accepted {
                bad["program_fifo"] = json!([100, [0]]);
            }
            assert!(flash.restore(&bad).is_err());
            assert_eq!(flash.save(), before);
        }
        assert_eq!(json!([host.events, host.irqs, host.records]), effects);
        flash.due = None;
        flash.regs[0x20 / 4] = 0x202;
        flash.regs[0x78 / 4] = FLASH as u32;
        flash.regs[0x7c / 4] = 1;
        peer.lock().unwrap().nor.write_enable = true;
        let before = flash.save();
        let effects = json!([host.events, host.irqs, host.records]);
        assert!(
            flash
                .access(
                    &mut Cx::new(&mut host, 0, 0, 0),
                    CONTROLLER + 0x70,
                    4,
                    true,
                    1
                )
                .is_err()
        );
        assert_eq!(flash.save(), before);
        assert_eq!(json!([host.events, host.irqs, host.records]), effects);
        let mut dma = DmaController::new(peer, std::array::from_fn(|n| 207 + n as u32));
        dma.channels[0].regs[0x18 / 4] = FLASH as u32;
        let before = dma.save();
        assert!(
            dma.access(
                &mut Cx::new(&mut host, 0, 0, 0),
                DMA + 0x28,
                4,
                true,
                0x10000001
            )
            .is_err()
        );
        assert_eq!(dma.save(), before);
        let mut bad = before.clone();
        bad["channels"][0]["submitted"] = json!(true);
        assert!(dma.restore(&bad).is_err());
        assert_eq!(dma.save(), before);
        assert_eq!(json!([host.events, host.irqs, host.records]), effects);
    }

    /// A serial controller peer that answers each word with its complement
    /// and keeps what the DMA engine asked of it.
    #[derive(Default)]
    struct Complement(Mutex<ComplementState>);
    #[derive(Default)]
    struct ComplementState {
        requests: u32,
        shifting: bool,
        exchange: Option<(u64, u64)>,
        words: Vec<(u16, u64)>,
    }
    impl crate::serial_link::SerialPeer for Complement {
        fn requests(&self) -> Result<u32, String> {
            Ok(self.0.lock().unwrap().requests)
        }
        fn check_idle(&self) -> Result<(), String> {
            let state = self.0.lock().unwrap();
            if state.shifting || state.exchange.is_some() {
                return Err("controller busy".into());
            }
            Ok(())
        }
        fn begin(
            &self,
            start: u64,
            bytes: u64,
            width: u64,
        ) -> Result<crate::serial_link::Exchange, String> {
            self.check_idle()?;
            if width != 1 {
                return Err("not one 8-bit word".into());
            }
            let end = start + bytes * 288;
            self.0.lock().unwrap().exchange = Some((start, end));
            Ok(crate::serial_link::Exchange {
                bits: 8,
                word_ticks: 288,
                end,
            })
        }
        fn shift(&self, tx: u16, tick: u64) -> Result<u16, String> {
            let mut state = self.0.lock().unwrap();
            assert!(
                state
                    .exchange
                    .is_some_and(|(start, end)| start < tick && tick <= end)
            );
            state.words.push((tx, tick));
            Ok(!tx & 0xff)
        }
        fn finish(&self, start: u64, end: u64) -> Result<(), String> {
            let mut state = self.0.lock().unwrap();
            if state.exchange != Some((start, end)) {
                return Err("exchange differs".into());
            }
            state.exchange = None;
            Ok(())
        }
    }
    const SPI2_DATA: u64 = 0xfff34008;
    fn spi_links() -> (crate::serial_link::SerialLinks, Arc<Complement>) {
        let links = crate::serial_link::SerialLinks::default();
        let peer = Arc::new(Complement::default());
        peer.0.lock().unwrap().requests = 3;
        links.register(SPI2_DATA, peer.clone()).unwrap();
        (links, peer)
    }
    fn spi_dma() -> (DmaController, Arc<Complement>, TestHost) {
        let (links, peer) = spi_links();
        (standalone().with_serial_links(links), peer, ram_host())
    }
    /// Programs channel `n` for `bytes` bytes between `buffer` and the SPI2
    /// data register as the observed driver does.
    fn spi_channel(
        dma: &mut DmaController,
        host: &mut TestHost,
        n: u64,
        transmit: bool,
        bytes: u64,
        buffer: u64,
    ) {
        let (src, dst, source, destination) = if transmit {
            (buffer, SPI2_DATA, 0, 4)
        } else {
            (SPI2_DATA, buffer, 4, 0)
        };
        for (offset, value) in [
            (0x10, bytes - 1),
            (0x14, src),
            (0x18, dst),
            (0x1c, source),
            (0x20, destination),
            (0x24, 0),
            (0x28, 0x00201011),
        ] {
            write(dma, host, 0, DMA + n * 0x1000 + offset, value, 0);
        }
    }
    /// The observed start: acknowledge, clear the enable bit, set it.
    fn start_spi_channel(dma: &mut DmaController, host: &mut TestHost, n: u64) -> Option<String> {
        let channel = DMA + n * 0x1000;
        let mut cx = Cx::new(host, 0, 0, 0);
        for (offset, value) in [(0x30, 0), (0x28, 0x00201011), (0x28, 0x10201011)] {
            dma.write(&mut cx, channel + offset, 4, value);
        }
        cx.refusal().map(str::to_owned)
    }
    fn field(record: &Record, key: &str) -> Option<Field> {
        record
            .fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }
    #[test]
    fn a_full_duplex_spi_exchange_moves_each_word_through_the_controller() {
        let (mut dma, peer, mut host) = spi_dma();
        // Observed routing: receive on channel 5 = request 4 (high lane),
        // transmit on channel 6 = request 5 (low lane).
        write(&mut dma, &mut host, 0, 0xfff4a508, 0x0100042c, 0);
        write(&mut dma, &mut host, 0, 0xfff4a50c, 0x00012c05, 0);
        spi_channel(&mut dma, &mut host, 5, false, 4, 0x400);
        spi_channel(&mut dma, &mut host, 6, true, 4, 0x300);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 5), None);
        // The receive channel alone waits: nothing shifts without a transmitter.
        dma.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(dma.next_deadline(100), None);
        assert!(host.events.is_empty());
        assert_eq!(load(&mut dma, &mut host, DMA + 0x5030), 0x10000);
        host.now = 150;
        assert_eq!(start_spi_channel(&mut dma, &mut host, 6), None);
        // Each start first acknowledges its channel (+0x30 = 0), which drops
        // that channel's IRQ line.
        assert_eq!(host.irqs, vec![(212, false), (213, false)]);
        host.irqs.clear();
        let end = 150 + 4 * 288;
        assert_eq!(dma.next_deadline(150), Some(end));
        assert_eq!(host.events, vec![(0, end, 6), (0, end, 5)]);
        let begun = host
            .records
            .iter()
            .find(|r| r.name == "XP4 SPI DMA exchange start")
            .unwrap();
        for (key, value) in [
            ("receive_request", 4u64),
            ("transmit_request", 5),
            ("bytes", 4),
            ("end", end),
        ] {
            assert_eq!(field(begun, key), Some(Field::int(value)), "{key}");
        }
        let before = host.ram.clone();
        host.now = end - 1;
        event(&mut dma, &mut host, 0, 5);
        assert_eq!(host.ram, before);
        assert!(host.irqs.is_empty());
        host.now = end;
        event(&mut dma, &mut host, 0, 5);
        // The partner's event finds the pair completed.
        event(&mut dma, &mut host, 0, 6);
        assert_eq!(&host.ram[0x400..0x404], &[0xff, 0xfe, 0xfd, 0xfc]);
        assert_eq!(
            peer.0.lock().unwrap().words,
            vec![(0, 438), (1, 726), (2, 1014), (3, 1302)]
        );
        assert!(peer.0.lock().unwrap().exchange.is_none());
        assert_eq!(host.irqs, vec![(213, true), (212, true)]);
        for (n, src, dst) in [(5, SPI2_DATA, 0x404), (6, 0x304, SPI2_DATA)] {
            let channel = DMA + n * 0x1000;
            assert_eq!(load(&mut dma, &mut host, channel + 0x30), 1);
            assert_eq!(load(&mut dma, &mut host, channel + 0x28), 0x00201011);
            assert_eq!(load(&mut dma, &mut host, channel + 0x14), src);
            assert_eq!(load(&mut dma, &mut host, channel + 0x18), dst);
        }
        assert!(dma.spi.is_empty() && dma.save().get("spi_exchanges").is_none());
        assert_eq!(
            host.records
                .iter()
                .filter(|r| r.name == "XP4 SPI DMA word")
                .count(),
            4
        );
        // The driver stops both channels; each acknowledge drops its IRQ.
        write(&mut dma, &mut host, 0, DMA + 0x5030, 0, 0);
        write(&mut dma, &mut host, 0, DMA + 0x6030, 0, 0);
        assert_eq!(&host.irqs[2..], &[(212, false), (213, false)]);
        // The next frame runs the same way.
        spi_channel(&mut dma, &mut host, 5, false, 4, 0x404);
        spi_channel(&mut dma, &mut host, 6, true, 4, 0x304);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 5), None);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 6), None);
        assert_eq!(dma.next_deadline(end), Some(end + 4 * 288));
    }
    #[test]
    fn spi_exchanges_refuse_what_the_model_does_not_cover() {
        let refused =
            |setup: &dyn Fn(&mut DmaController, &mut TestHost, &Complement) -> Option<String>| {
                let (mut dma, peer, mut host) = spi_dma();
                setup(&mut dma, &mut host, &peer).expect("refusal")
            };
        let cases: [(
            &str,
            &dyn Fn(&mut DmaController, &mut TestHost, &Complement) -> Option<String>,
        ); 8] = [
            ("transmit needs a running receive channel", &|d, h, _| {
                spi_channel(d, h, 6, true, 4, 0x300);
                start_spi_channel(d, h, 6)
            }),
            ("lengths differ", &|d, h, _| {
                spi_channel(d, h, 5, false, 4, 0x400);
                spi_channel(d, h, 6, true, 8, 0x300);
                start_spi_channel(d, h, 5).or_else(|| start_spi_channel(d, h, 6))
            }),
            ("receive request is not enabled", &|d, h, p| {
                p.0.lock().unwrap().requests = 1;
                spi_channel(d, h, 5, false, 4, 0x400);
                start_spi_channel(d, h, 5)
            }),
            ("transmit request is not enabled", &|d, h, p| {
                p.0.lock().unwrap().requests = 2;
                spi_channel(d, h, 5, false, 4, 0x400);
                spi_channel(d, h, 6, true, 4, 0x300);
                start_spi_channel(d, h, 5).or_else(|| start_spi_channel(d, h, 6))
            }),
            ("one word per unit", &|d, h, _| {
                spi_channel(d, h, 5, false, 4, 0x400);
                write(d, h, 0, DMA + 0x501c, 0x104, 0);
                start_spi_channel(d, h, 5)
            }),
            ("transfer widths differ", &|d, h, _| {
                spi_channel(d, h, 5, false, 4, 0x400);
                spi_channel(d, h, 6, true, 4, 0x300);
                write(d, h, 0, DMA + 0x601c, 0x10000, 0);
                write(d, h, 0, DMA + 0x6020, 0x10004, 0);
                start_spi_channel(d, h, 5).or_else(|| start_spi_channel(d, h, 6))
            }),
            ("controller busy", &|d, h, p| {
                p.0.lock().unwrap().shifting = true;
                spi_channel(d, h, 5, false, 4, 0x400);
                start_spi_channel(d, h, 5)
            }),
            ("already has a receive channel", &|d, h, _| {
                spi_channel(d, h, 5, false, 4, 0x400);
                spi_channel(d, h, 7, false, 4, 0x500);
                start_spi_channel(d, h, 5).or_else(|| start_spi_channel(d, h, 7))
            }),
        ];
        for (text, setup) in cases {
            let error = refused(setup);
            assert!(error.contains(text), "{text}: {error}");
        }
        // With a serial-flash peer (the standalone engine refuses linked and
        // repeated starts itself): no linked descriptor, no audio channel, no
        // restart.
        for (audio, next, text) in [
            (None, 0x201, "cannot link a next descriptor"),
            (
                Some(movie_audio(vec![5], true)),
                0,
                "declared audio channel",
            ),
            (None, 0, "start while busy"),
        ] {
            let (links, _) = spi_links();
            let mut dma = audio_dma(audio).unwrap().with_serial_links(links);
            let mut host = ram_host();
            spi_channel(&mut dma, &mut host, 5, false, 4, 0x400);
            write(&mut dma, &mut host, 0, DMA + 0x5024, next, 0);
            let error = start_spi_channel(&mut dma, &mut host, 5).or_else(|| {
                let mut cx = Cx::new(&mut host, 0, 0, 0);
                dma.write(&mut cx, DMA + 0x5028, 4, 0x10201011);
                cx.refusal().map(str::to_owned)
            });
            let error = error.unwrap();
            assert!(error.contains(text), "{text}: {error}");
        }
        // A running exchange keeps its channels: no stop, acknowledge or restart.
        let (mut dma, _, mut host) = spi_dma();
        spi_channel(&mut dma, &mut host, 5, false, 4, 0x400);
        spi_channel(&mut dma, &mut host, 6, true, 4, 0x300);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 5), None);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 6), None);
        for (offset, value, text) in [
            (0x5028, 0x00201011, "stopped during its exchange"),
            (0x6030, 0, "status written during its exchange"),
            (0x6028, 0x10201011, "submission"),
            (0x5010, 7, "reconfiguration while active"),
        ] {
            let mut cx = Cx::new(&mut host, 0, 0, 0);
            dma.write(&mut cx, DMA + offset, 4, value);
            let error = cx.refusal().unwrap();
            assert!(error.contains(text), "{offset:#x}: {error}");
        }
        // A waiting receive channel may be stopped but not acknowledged.
        let (mut dma, peer, mut host) = spi_dma();
        spi_channel(&mut dma, &mut host, 5, false, 4, 0x400);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 5), None);
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        dma.write(&mut cx, DMA + 0x5030, 4, 0);
        assert!(cx.refusal().unwrap().contains("waits for its exchange"));
        write(&mut dma, &mut host, 0, DMA + 0x5028, 0x00201011, 0);
        assert!(!dma.channels[5].submitted);
        assert!(peer.0.lock().unwrap().exchange.is_none() && dma.spi.is_empty());
    }
    #[test]
    fn channels_off_a_declared_data_register_keep_the_plain_engine() {
        // Same programming against an undeclared register: the plain engine
        // runs its timing and refuses the unmodeled fixed destination.
        let (dma, peer, mut host) = spi_dma();
        let mut panel = crate::dotlcd::DotLcd::new(crate::dotlcd::Config {
            transfer_bytes: 256,
            delay_ticks: 64,
            never_complete: false,
            force_error: false,
        })
        .unwrap();
        write(&mut panel, &mut host, 0, 0xfff30020, 0, 0);
        let mut dma = dma.with_panel(panel.shared.clone());
        for (offset, value) in [
            (0x10, 3),
            (0x14, 0x300),
            (0x18, 0xfff35008),
            (0x1c, 0),
            (0x20, 4),
            (0x24, 0),
        ] {
            write(&mut dma, &mut host, 0, DMA + 0x6000 + offset, value, 0);
        }
        write(&mut dma, &mut host, 0, DMA + 0x6028, 0x10201011, 0);
        dma.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(dma.next_deadline(100), Some(100 + 16 + 1));
        host.now = 117;
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        dma.event(&mut cx, 6);
        assert_eq!(
            cx.refusal(),
            Some("XP4 fixed-destination DMA is not modeled")
        );
        assert!(peer.0.lock().unwrap().words.is_empty());
        // A RAM copy is untouched by the links.
        let (mut dma, _, mut host) = spi_dma();
        configure_ram(&mut dma, &mut host, 0x100, 0x300, 32, 0);
        write(&mut dma, &mut host, 0, DMA + 0x28, 0x10000001, 0);
        dma.advance(&mut Cx::new(&mut host, 0, 0, 0));
        assert_eq!(dma.next_deadline(100), Some(118));
    }
    #[test]
    fn default_spi_exchange_serializes_for_the_old_strict_reader() {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct OldExchange {
            receive: usize,
            transmit: usize,
            start: u64,
            words: u64,
            width: u64,
            bits: u32,
            word_ticks: u64,
        }
        let x = SpiExchange {
            receive: 5,
            transmit: 6,
            start: 100,
            words: 4,
            width: 1,
            bits: 8,
            word_ticks: 288,
            timed: false,
            progress: 0,
        };
        let v = serde_json::to_value(x).unwrap();
        assert!(v.get("timed").is_none());
        assert!(v.get("progress").is_none());
        let old: OldExchange = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(
            (
                old.receive,
                old.transmit,
                old.start,
                old.words,
                old.width,
                old.bits,
                old.word_ticks
            ),
            (5, 6, 100, 4, 1, 8, 288)
        );
        let mut timed = x;
        timed.timed = true;
        timed.progress = 1;
        assert!(
            serde_json::from_value::<OldExchange>(serde_json::to_value(timed).unwrap()).is_err()
        );
        let decoded: SpiExchange = serde_json::from_value(v).unwrap();
        assert!(!decoded.timed);
        assert_eq!(decoded.progress, 0);
    }
    #[test]
    fn spi_timed_checkpoint_next_due_and_invalid_progress() {
        let (mut dma, _, mut host) = spi_dma();
        spi_channel(&mut dma, &mut host, 5, false, 4, 0x400);
        spi_channel(&mut dma, &mut host, 6, true, 4, 0x300);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 5), None);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 6), None);
        let legacy = dma.save();
        let key = SPI2_DATA.to_string();
        let (mut other, _, _) = spi_dma();
        let mut old = legacy.clone();
        old["spi_exchanges"][&key]
            .as_object_mut()
            .unwrap()
            .remove("timed");
        old["spi_exchanges"][&key]
            .as_object_mut()
            .unwrap()
            .remove("progress");
        other.restore(&old).unwrap();
        let mut good = legacy.clone();
        let start = good["spi_exchanges"][&key]["start"].as_u64().unwrap();
        let ticks = good["spi_exchanges"][&key]["word_ticks"].as_u64().unwrap();
        good["spi_exchanges"][&key]["timed"] = json!(true);
        good["spi_exchanges"][&key]["progress"] = json!(1);
        good["channels"][5]["next"] = json!(start + 2 * ticks);
        good["channels"][6]["next"] = json!(start + 2 * ticks);
        other.restore(&good).unwrap();
        for (pointer, value) in [
            (format!("/spi_exchanges/{key}/progress"), json!(4)),
            ("/channels/5/next".into(), json!(start + 3 * ticks)),
            (format!("/spi_exchanges/{key}/start"), json!(u64::MAX)),
            (format!("/spi_exchanges/{key}/word_ticks"), json!(u64::MAX)),
        ] {
            let mut bad = good.clone();
            *bad.pointer_mut(&pointer).unwrap() = value;
            assert!(other.restore(&bad).is_err(), "{pointer}");
        }
        let mut invalid_legacy = legacy.clone();
        invalid_legacy["spi_exchanges"][&key]["progress"] = json!(1);
        assert!(other.restore(&invalid_legacy).is_err());
    }
    #[test]
    fn a_running_spi_exchange_survives_a_checkpoint_bound_to_its_wiring() {
        let (mut dma, _, mut host) = spi_dma();
        spi_channel(&mut dma, &mut host, 5, false, 4, 0x400);
        spi_channel(&mut dma, &mut host, 6, true, 4, 0x300);
        assert_eq!(start_spi_channel(&mut dma, &mut host, 5), None);
        let waiting = dma.save();
        assert!(waiting.get("spi_exchanges").is_none());
        assert_eq!(start_spi_channel(&mut dma, &mut host, 6), None);
        let saved = dma.save();
        assert_eq!(saved["spi_exchanges"][SPI2_DATA.to_string()]["transmit"], 6);
        let portable = dma.checkpoint().unwrap();
        for state in [&waiting, &saved] {
            let (mut resumed, _, _) = spi_dma();
            resumed.restore(state).unwrap();
            assert_eq!(&resumed.save(), state);
        }
        let (mut resumed, peer, mut host) = spi_dma();
        resumed.restore_checkpoint(&portable).unwrap();
        assert_eq!(resumed.save(), saved);
        // The controller restores its own half; here the peer starts it.
        peer.0.lock().unwrap().exchange = Some((100, 100 + 4 * 288));
        host.now = 100 + 4 * 288;
        event(&mut resumed, &mut host, 0, 6);
        assert_eq!(&host.ram[0x400..0x404], &[0xff, 0xfe, 0xfd, 0xfc]);
        // Without the controller declared, or with an inconsistent pair, the
        // checkpoint is refused before anything changes.
        let mut unlinked = standalone();
        assert!(unlinked.restore(&saved).is_err());
        assert!(unlinked.validate_checkpoint(&portable).is_err());
        for (pointer, value) in [
            ("/spi_exchanges/4294131720/receive", json!(6)),
            ("/spi_exchanges/4294131720/word_ticks", json!(100)),
            ("/spi_exchanges/4294131720/start", json!(99)),
            ("/channels/5/next", json!(null)),
            ("/channels/6/registers/4", json!(7)),
        ] {
            let mut bad = saved.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            let (mut target, _, _) = spi_dma();
            let before = target.save();
            assert!(target.restore(&bad).is_err(), "{pointer}");
            assert_eq!(target.save(), before);
        }
        let mut lone = waiting.clone();
        lone["channels"][5]["next"] = json!(500);
        assert!(spi_dma().0.restore(&lone).is_err());
    }
}

#[cfg(test)]
mod mapped_read_tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;

    const PAD: u64 = 0xfff4108c;
    const PREFIX: [u32; 4] = [0xffffffff, 0, 0xaaaaaaaa, 0x55555555];
    const SCAN: (u32, u32) = (0x0800000b, 0x00101002);
    const RUN: (u32, u32) = (0x13, 0x00101003);
    const GOOD: std::ops::RangeInclusive<u32> = 4..=11;

    fn state((clock, mode): (u32, u32), good: &[u32]) -> MappedReadState {
        MappedReadState {
            control: (0x0078_0071, 0x0008_0041),
            clock,
            mode,
            samples: good.iter().map(|s| 1 | s << 1).collect(),
            pad: true,
        }
    }
    fn gate(good: impl IntoIterator<Item = u32>) -> MappedReadGate {
        let good: Vec<u32> = good.into_iter().collect();
        MappedReadGate {
            states: vec![state(SCAN, &good), state(RUN, &good)],
            miss_byte: 0xa5,
            pad: (PAD, 0xffff, 0x5545),
        }
    }
    fn nor() -> Shared {
        let mut bytes = vec![0xff; 0x2000];
        for (n, word) in PREFIX.iter().enumerate() {
            bytes[n * 4..n * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        bytes[0x1000..0x1004].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        port_from_nor(
            Nor::new(
                bytes,
                0x20,
                Geometry {
                    erase_bytes: 4096,
                    page_bytes: 256,
                    erase_ticks: 20,
                    page_ticks: 12,
                },
            )
            .unwrap(),
        )
    }
    fn gated(good: impl IntoIterator<Item = u32>) -> SerialFlashController {
        SerialFlashController::new(nor(), 37)
            .with_mapped_read_gate(gate(good))
            .unwrap()
    }
    fn store(f: &mut SerialFlashController, h: &mut TestHost, address: u64, value: u32) {
        let mut cx = h.cx();
        f.write(&mut cx, address, 4, value as u64);
        assert_eq!(cx.refusal(), None, "{address:#x}={value:#x}");
    }
    /// A mapped word, or the refusal it ends the run with.
    fn load(f: &mut SerialFlashController, h: &mut TestHost, address: u64) -> Result<u32, String> {
        let mut cx = h.cx();
        let value = f.read(&mut cx, address, 4) as u32;
        cx.refusal().map_or(Ok(value), |e| Err(format!("{e:?}")))
    }
    fn enable(f: &mut SerialFlashController, h: &mut TestHost) {
        let mut control = load(f, h, CONTROLLER).unwrap();
        control = (control & !0x0078_0000) + 0x0008_0000;
        control = ((control | 0x40) & !0x30) | 1;
        store(f, h, CONTROLLER, control);
    }
    /// The boot ROM's mode-1 sample scan: the second sample that reads the
    /// prefix ends it. Returns that sample register value.
    fn scan(f: &mut SerialFlashController, h: &mut TestHost) -> Result<Option<u32>, String> {
        store(f, h, CONTROLLER + 4, SCAN.0);
        store(f, h, CONTROLLER + 0x14, SCAN.1);
        let mut found = false;
        for sample in 0..16 {
            store(f, h, CONTROLLER + 0x10, 1 | sample << 1);
            let words = (0..4)
                .map(|n| load(f, h, FLASH + n * 4))
                .collect::<Result<Vec<_>, _>>()?;
            if words == PREFIX {
                if found {
                    return Ok(Some(1 | sample << 1));
                }
                found = true;
            }
        }
        Ok(None)
    }
    fn initialized(good: impl IntoIterator<Item = u32>) -> (SerialFlashController, TestHost) {
        let (mut f, mut h) = (gated(good), TestHost::new());
        enable(&mut f, &mut h);
        store(&mut f, &mut h, PAD, 0xffff_5545);
        (f, h)
    }

    #[test]
    fn rom_initialization_scans_to_the_second_good_sample_then_reads_array_data() {
        let (mut f, mut h) = initialized(GOOD);
        assert_eq!(scan(&mut f, &mut h), Ok(Some(1 | 5 << 1)));
        assert_eq!(f.mapped_misses, 4 * 4);
        store(&mut f, &mut h, CONTROLLER + 4, RUN.0);
        store(&mut f, &mut h, CONTROLLER + 0x14, RUN.1);
        assert_eq!(load(&mut f, &mut h, FLASH + 0x1000), Ok(0x1234_5678));
        assert_eq!(load(&mut f, &mut h, FLASH + 8), Ok(0xaaaa_aaaa));
        assert_eq!(load(&mut f, &mut h, PAD), Ok(0x5545));
        let saved = f.save();
        let mut resumed = gated(GOOD);
        resumed.restore(&saved).unwrap();
        assert_eq!(resumed.save(), saved);
        assert!(
            SerialFlashController::new(nor(), 37)
                .restore(&saved)
                .is_err()
        );
        assert!(gated(5..=12).restore(&saved).is_err());
    }

    #[test]
    fn a_read_before_initialization_is_refused() {
        let (mut f, mut h) = (gated(GOOD), TestHost::new());
        assert!(load(&mut f, &mut h, FLASH).is_err());
    }

    #[test]
    fn a_read_without_the_enable_bits_is_refused() {
        let (mut f, mut h) = (gated(GOOD), TestHost::new());
        store(&mut f, &mut h, PAD, 0xffff_5545);
        assert!(scan(&mut f, &mut h).is_err());
        // A bank field other than the declared one is also outside the read state.
        enable(&mut f, &mut h);
        store(&mut f, &mut h, CONTROLLER, 0x0010_0041);
        assert!(load(&mut f, &mut h, FLASH).is_err());
    }

    #[test]
    fn a_read_without_the_pad_function_is_refused() {
        let (mut f, mut h) = (gated(GOOD), TestHost::new());
        enable(&mut f, &mut h);
        assert!(scan(&mut f, &mut h).is_err());
        // The pad word is masked: a write that leaves a field unset is not enough.
        store(&mut f, &mut h, PAD, 0x00ff_0045);
        assert!(scan(&mut f, &mut h).is_err());
        store(&mut f, &mut h, PAD, 0xff00_5500);
        assert_eq!(scan(&mut f, &mut h), Ok(Some(1 | 5 << 1)));
    }

    #[test]
    fn a_sample_outside_the_declared_window_reads_the_miss_pattern() {
        let (mut f, mut h) = initialized(GOOD);
        store(&mut f, &mut h, CONTROLLER + 4, RUN.0);
        store(&mut f, &mut h, CONTROLLER + 0x14, RUN.1);
        store(&mut f, &mut h, CONTROLLER + 0x10, 1 | 3 << 1);
        assert_eq!(load(&mut f, &mut h, FLASH + 0x1000), Ok(0xa5a5_a5a5));
        let mut cx = h.cx();
        assert_eq!(f.read(&mut cx, FLASH + 1, 1), 0xa5);
        // No sample in the window: the scan finds none.
        let (mut f, mut h) = initialized([]);
        assert_eq!(scan(&mut f, &mut h), Ok(None));
        // One good sample is not enough for the ROM's scan either.
        let (mut f, mut h) = initialized([7]);
        assert_eq!(scan(&mut f, &mut h), Ok(None));
    }

    #[test]
    fn undeclared_clock_or_mode_is_refused() {
        let (mut f, mut h) = initialized(GOOD);
        assert!(scan(&mut f, &mut h).unwrap().is_some());
        store(&mut f, &mut h, CONTROLLER + 4, 0x0900000b);
        assert!(load(&mut f, &mut h, FLASH).is_err());
        store(&mut f, &mut h, CONTROLLER + 4, RUN.0);
        store(&mut f, &mut h, CONTROLLER + 0x14, SCAN.1);
        assert!(load(&mut f, &mut h, FLASH).is_err());
    }

    #[test]
    fn a_state_without_the_pad_requirement_reads_before_the_pad_is_set() {
        // A state may be declared without the pad function (for example the
        // controller's reset state); only its own registers then select it.
        let mut g = gate(GOOD);
        g.states.push(MappedReadState {
            control: (u32::MAX >> 1, 0),
            clock: RUN.0,
            mode: RUN.1,
            samples: vec![0],
            pad: false,
        });
        let (mut f, mut h) = (
            SerialFlashController::new(nor(), 37)
                .with_mapped_read_gate(g)
                .unwrap(),
            TestHost::new(),
        );
        store(&mut f, &mut h, CONTROLLER + 4, RUN.0);
        store(&mut f, &mut h, CONTROLLER + 0x14, RUN.1);
        assert_eq!(load(&mut f, &mut h, FLASH + 0x1000), Ok(0x1234_5678));
        store(&mut f, &mut h, CONTROLLER + 0x10, 1 | 4 << 1);
        assert_eq!(load(&mut f, &mut h, FLASH + 0x1000), Ok(0xa5a5_a5a5));
        // Once the control register leaves that state, the pad is required.
        enable(&mut f, &mut h);
        assert!(load(&mut f, &mut h, FLASH + 0x1000).is_err());
        store(&mut f, &mut h, PAD, 0xffff_5545);
        assert_eq!(load(&mut f, &mut h, FLASH + 0x1000), Ok(0x1234_5678));
    }

    #[test]
    fn an_aperture_store_is_refused() {
        let (mut f, mut h) = initialized(GOOD);
        let mut cx = h.cx();
        f.write(&mut cx, FLASH + 0x1000, 4, 0);
        assert!(cx.refusal().is_some());
    }

    #[test]
    fn the_gate_declaration_is_checked() {
        let mut bad = gate(GOOD);
        bad.pad.0 = CONTROLLER + 0x10;
        assert!(
            SerialFlashController::new(nor(), 37)
                .with_mapped_read_gate(bad)
                .is_err()
        );
        let mut bad = gate(GOOD);
        bad.states.clear();
        assert!(
            SerialFlashController::new(nor(), 37)
                .with_mapped_read_gate(bad)
                .is_err()
        );
        let mut bad = gate(GOOD);
        bad.states[1].control = (1, 3);
        assert!(
            SerialFlashController::new(nor(), 37)
                .with_mapped_read_gate(bad)
                .is_err()
        );
    }
}

#[cfg(test)]
mod strict_backing_tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;

    fn nor(bytes: Vec<u8>, strict: bool) -> Nor {
        let nor = Nor::new(
            bytes,
            0x20,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 8,
                page_ticks: 2,
            },
        )
        .unwrap();
        if strict {
            nor.with_strict_backing()
        } else {
            nor
        }
    }
    fn controller(bytes: Vec<u8>, strict: bool) -> SerialFlashController {
        SerialFlashController::new(port_from_nor(nor(bytes, strict)), 37)
    }

    #[test]
    fn exact_backing_bounds_empty_reads_and_default_erased_bytes() {
        let bytes = vec![0x42; 17];
        let strict = nor(bytes.clone(), true);
        assert_eq!(strict.read_array(FLASH, 17).unwrap(), bytes);
        assert_eq!(strict.read_array(FLASH + 16, 1).unwrap(), [0x42]);
        assert_eq!(strict.read_array(FLASH + 17, 0).unwrap(), Vec::<u8>::new());
        for (address, size) in [
            (FLASH + 16, 2),
            (FLASH + 17, 1),
            (FLASH + 18, 0),
            (FLASH - 1, 0),
            (u64::MAX, 8),
            (FLASH + 1, usize::MAX),
        ] {
            assert!(
                strict.read_array(address, size).is_err(),
                "{address:#x}+{size:#x}"
            );
        }
        let empty = nor(vec![], true);
        assert_eq!(empty.read_array(FLASH, 0).unwrap(), Vec::<u8>::new());
        assert!(empty.read_array(FLASH, 1).is_err());
        let erased = nor(vec![0x42; 17], false);
        assert_eq!(
            erased.read_array(FLASH + 16, 4).unwrap(),
            [0x42, 255, 255, 255]
        );
        assert_eq!(erased.read_array(FLASH + 17, 4).unwrap(), [255; 4]);
        assert!(erased.read_array(FLASH + FLASH_SIZE - 1, 2).is_err());
    }

    fn declared_ranges() -> Vec<ErasedRange> {
        vec![
            ErasedRange {
                offset: 17,
                length: 15,
            },
            ErasedRange {
                offset: 64,
                length: 16,
            },
            ErasedRange {
                offset: 80,
                length: 16,
            },
        ]
    }

    #[test]
    fn declared_erased_ranges_cover_only_their_union_with_the_asset() {
        let n = nor(vec![0x42; 17], true)
            .with_erased_ranges(declared_ranges())
            .unwrap();
        assert_eq!(
            n.read_array(FLASH + 16, 16).unwrap(),
            [vec![0x42], vec![255; 15]].concat()
        );
        assert_eq!(n.read_array(FLASH + 64, 32).unwrap(), vec![255; 32]);
        for offset in [0, 17, 32, 64, 80, 96] {
            assert_eq!(n.read_array(FLASH + offset, 0).unwrap(), Vec::<u8>::new());
        }
        for (offset, size) in [(31, 2), (32, 1), (33, 0), (63, 2), (95, 2), (97, 0)] {
            assert!(n.read_array(FLASH + offset, size).is_err());
        }
        assert!(
            nor(vec![0x42; 17], false)
                .with_erased_ranges(declared_ranges())
                .is_err()
        );
        for ranges in [
            vec![ErasedRange {
                offset: 16,
                length: 1,
            }],
            vec![ErasedRange {
                offset: 17,
                length: 0,
            }],
            vec![ErasedRange {
                offset: FLASH_SIZE,
                length: 1,
            }],
            vec![ErasedRange {
                offset: u64::MAX,
                length: 2,
            }],
            vec![
                ErasedRange {
                    offset: 64,
                    length: 16,
                },
                ErasedRange {
                    offset: 70,
                    length: 16,
                },
            ],
        ] {
            assert!(
                nor(vec![0x42; 17], true)
                    .with_erased_ranges(ranges)
                    .is_err()
            );
        }
        let mut reversed = declared_ranges();
        reversed.reverse();
        assert_eq!(
            nor(vec![0x42; 17], true)
                .with_erased_ranges(reversed)
                .unwrap()
                .read_backing,
            n.read_backing
        );
    }

    #[test]
    fn erased_range_stream_dma_and_checkpoint_preserve_declared_coverage() {
        let make = || {
            SerialFlashController::new(
                port_from_nor(
                    nor(vec![0x42; 17], true)
                        .with_erased_ranges(declared_ranges())
                        .unwrap(),
                ),
                37,
            )
        };
        let mut f = make();
        let mut host = TestHost::new();
        f.regs[0x20 / 4] = 0x707;
        f.regs[0x68 / 4] = (FLASH + 64) as u32;
        f.regs[0x6c / 4] = 32;
        f.access(&mut host.cx(), CONTROLLER + 0x60, 4, true, 1)
            .unwrap();
        let saved = f.save();
        let mut restored = make();
        restored.restore(&saved).unwrap();
        assert_eq!(restored.save(), saved);
        let mut no_ranges = controller(vec![0x42; 17], true);
        let before = no_ranges.save();
        assert!(no_ranges.restore(&saved).is_err());
        assert_eq!(no_ranges.save(), before);
        let mut changed = SerialFlashController::new(
            port_from_nor(
                nor(vec![0x42; 17], true)
                    .with_erased_ranges(vec![ErasedRange {
                        offset: 64,
                        length: 32,
                    }])
                    .unwrap(),
            ),
            37,
        );
        let before = changed.save();
        assert!(changed.restore(&saved).is_err());
        assert_eq!(changed.save(), before);
        // Admission and completion both reject a request crossing a hole.
        let mut invalid = make();
        invalid.regs[0x20 / 4] = 0x707;
        invalid.regs[0x68 / 4] = (FLASH + 24) as u32;
        invalid.regs[0x6c / 4] = 48;
        let before = invalid.save();
        assert!(
            invalid
                .access(&mut host.cx(), CONTROLLER + 0x60, 4, true, 1)
                .is_err()
        );
        assert_eq!(invalid.save(), before);
        for (offset, size, success) in [(64, 32, true), (24, 48, false)] {
            let port = port_from_nor(
                nor(vec![0x42; 17], true)
                    .with_erased_ranges(declared_ranges())
                    .unwrap(),
            );
            port.lock().unwrap().request = Some(Request {
                address: FLASH + offset,
                size,
                accepted: true,
                accepted_at: 0,
                write: false,
            });
            let mut dma = DmaController::new(port, std::array::from_fn(|n| 207 + n as u32));
            let channel = &mut dma.channels[0];
            channel.regs[0x14 / 4] = (FLASH + offset) as u32;
            channel.regs[0x18 / 4] = 0x100;
            channel.regs[0x10 / 4] = (size - 1) as u32;
            channel.submitted = true;
            channel.due = Some(0);
            let mut host = TestHost::new();
            host.ram[0x100..0x140].fill(0xa5);
            let before = dma.save();
            let result = dma.complete(&mut host.cx(), 0);
            assert_eq!(result.is_ok(), success);
            if success {
                assert_eq!(&host.ram[0x100..0x120], &[255; 32]);
                assert_eq!(&host.ram[0x120..0x140], &[0xa5; 32]);
            } else {
                assert_eq!(dma.save(), before);
                assert_eq!(&host.ram[0x100..0x140], &[0xa5; 64]);
                assert!(host.effects.is_empty());
            }
        }
    }

    #[test]
    fn coverage_precedes_sampling_miss_without_counting_an_unbacked_read() {
        let gate = MappedReadGate {
            states: vec![MappedReadState {
                control: (0, 0),
                clock: 0,
                mode: 0,
                samples: vec![1],
                pad: false,
            }],
            miss_byte: 0xa5,
            pad: (0xfff4108c, 0, 0),
        };
        let mut f = controller(vec![0x42; 17], true)
            .with_mapped_read_gate(gate.clone())
            .unwrap();
        let mut host = TestHost::new();
        assert_eq!(
            f.access(&mut host.cx(), FLASH + 16, 1, false, 0).unwrap(),
            0xa5
        );
        assert_eq!(f.mapped_misses, 1);
        let before = f.save();
        let error = f
            .access(&mut host.cx(), FLASH + 17, 1, false, 0)
            .unwrap_err();
        assert!(error.contains("outside supplied backing"));
        assert_eq!(f.save(), before);
        let mut legacy = controller(vec![0x42; 17], false)
            .with_mapped_read_gate(gate)
            .unwrap();
        assert_eq!(
            legacy
                .access(&mut host.cx(), FLASH + 17, 1, false, 0)
                .unwrap(),
            0xa5
        );
    }

    #[test]
    fn stream_refuses_crossing_backing_before_acceptance_or_dma() {
        let mut f = controller(vec![0x42; 17], true);
        let mut host = TestHost::new();
        f.regs[0x20 / 4] = 0x707;
        f.regs[0x68 / 4] = (FLASH + 16) as u32;
        f.regs[0x6c / 4] = 2;
        let before = f.save();
        assert!(
            f.access(&mut host.cx(), CONTROLLER + 0x60, 4, true, 1)
                .unwrap_err()
                .contains("outside supplied backing")
        );
        assert_eq!(f.save(), before);
        assert!(host.effects.is_empty());
        assert!(f.port.lock().unwrap().request.is_none());
        assert!(f.due.is_none());
        // A request ending exactly at the bound retains normal acceptance.
        f.regs[0x68 / 4] = (FLASH + 1) as u32;
        f.regs[0x6c / 4] = 16;
        f.access(&mut host.cx(), CONTROLLER + 0x60, 4, true, 1)
            .unwrap();
        assert_eq!(f.due, Some((8, 2)));
    }

    #[test]
    fn dma_completion_rechecks_read_backing_before_destination_or_completion_changes() {
        let port = port_from_nor(nor(vec![0x42; 17], true));
        // A deliberately inconsistent accepted request tests the independent
        // completion boundary, not only the normal submission validation.
        port.lock().unwrap().request = Some(Request {
            address: FLASH + 16,
            size: 2,
            accepted: true,
            accepted_at: 0,
            write: false,
        });
        let mut dma = DmaController::new(port, std::array::from_fn(|n| 207 + n as u32));
        let channel = &mut dma.channels[0];
        channel.regs[0x14 / 4] = (FLASH + 16) as u32;
        channel.regs[0x18 / 4] = 0x100;
        channel.regs[0x10 / 4] = 1;
        channel.submitted = true;
        channel.due = Some(0);
        let mut host = TestHost::new();
        host.ram[0x100..0x104].fill(0xa5);
        let before = dma.save();
        assert!(
            dma.complete(&mut host.cx(), 0)
                .unwrap_err()
                .contains("outside supplied backing")
        );
        assert_eq!(dma.save(), before);
        assert_eq!(&host.ram[0x100..0x104], &[0xa5; 4]);
        assert!(host.effects.is_empty());
    }

    #[test]
    fn partial_final_page_program_uses_internal_assembly_without_extending_read_coverage() {
        let mut n = nor(vec![255; 17], true);
        let initial_backing = n.read_backing.clone();
        n.write_enable = true;
        n.begin(
            0,
            Mutation::Program {
                address: FLASH + 16,
                bytes: vec![0x5a],
            },
        )
        .unwrap();
        let mut host = TestHost::new();
        host.now = 2;
        let mut cx = host.cx();
        n.complete(&mut cx);
        assert_eq!(cx.refusal(), None);
        assert!(n.pending.is_none());
        assert_eq!(n.read_array(FLASH + 16, 1).unwrap(), [0x5a]);
        assert_eq!(n.read(FLASH + 17, 1).unwrap(), [255]);
        assert!(n.read_array(FLASH + 17, 1).is_err());
        assert_eq!(n.read_backing, initial_backing);
        // Explicitly programmed bytes outside the input do not silently turn
        // a fixed read-coverage declaration into a larger one either.
        n.write_enable = true;
        n.begin(
            2,
            Mutation::Program {
                address: FLASH + 17,
                bytes: vec![0x12],
            },
        )
        .unwrap();
        host.now = 4;
        n.complete(&mut host.cx());
        assert_eq!(n.read(FLASH + 17, 1).unwrap(), [0x12]);
        assert!(n.read_array(FLASH + 17, 1).is_err());
    }

    #[test]
    fn checkpoint_requires_identical_backing_and_refuses_unbacked_read_stream_atomically() {
        let mut original = controller(vec![0x42; 17], true);
        original.regs[0] = 0x123;
        let saved = original.save();
        let mut same = controller(vec![0x42; 17], true);
        same.restore(&saved).unwrap();
        assert_eq!(same.save(), saved);
        for mut other in [
            controller(vec![0x42; 17], false),
            controller(vec![0x42; 18], true),
            controller(vec![0x43; 17], true),
        ] {
            let before = other.save();
            assert!(other.restore(&saved).is_err());
            assert_eq!(other.save(), before);
        }
        for (address, size) in [(FLASH + 16, 2), (FLASH + 18, 0), (u64::MAX, 8)] {
            let mut bad = saved.clone();
            bad["registers"][0] = json!(0x456);
            bad["stream"] = json!({"address":address,"size":size,"accepted":true,
                                  "accepted_at":0,"write":false});
            assert!(same.restore(&bad).is_err());
            assert_eq!(same.save(), saved);
        }
        let mut accepted = saved.clone();
        accepted["stream"] = json!({"address":FLASH + 1,"size":16,"accepted":true,
                                   "accepted_at":0,"write":false});
        same.restore(&accepted).unwrap();
        assert_eq!(same.save(), accepted);
        let mut legacy = controller(vec![0x42; 17], false);
        let mut old = legacy.save();
        old["nor"].as_object_mut().unwrap().remove("read_backing");
        legacy.restore(&old).unwrap();
        assert!(original.restore(&old).is_err());
        assert_eq!(original.save(), saved);
    }
}

#[cfg(test)]
mod write_protect_tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;

    fn nor(write_protect: bool) -> Shared {
        let mut bytes = vec![0xff; 0x2000];
        bytes[0x1000..0x1004].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        let nor = Nor::new(
            bytes,
            0x20,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap();
        port_from_nor(if write_protect {
            nor.with_write_protect()
        } else {
            nor
        })
    }
    fn store(f: &mut SerialFlashController, h: &mut TestHost, address: u64, value: u32) {
        let mut cx = h.cx();
        f.write(&mut cx, address, 4, value as u64);
        assert_eq!(cx.refusal(), None, "{address:#x}={value:#x}");
    }
    fn load(f: &mut SerialFlashController, h: &mut TestHost, address: u64) -> Result<u32, String> {
        let mut cx = h.cx();
        let value = f.read(&mut cx, address, 4) as u32;
        cx.refusal().map_or(Ok(value), |e| Err(format!("{e:?}")))
    }
    fn protected() -> (SerialFlashController, TestHost) {
        (SerialFlashController::new(nor(true), 37), TestHost::new())
    }
    fn command(f: &mut SerialFlashController, h: &mut TestHost, value: u32) -> Result<(), String> {
        let mut cx = h.cx();
        f.write(&mut cx, CONTROLLER + 0x90, 4, value as u64);
        cx.refusal().map_or(Ok(()), |e| Err(format!("{e:?}")))
    }

    #[test]
    fn write_protection_refuses_write_enable() {
        let (mut f, mut h) = protected();
        assert!(command(&mut f, &mut h, 0x0600_0001).is_err());
        assert!(!f.port.lock().unwrap().nor.write_enable);
    }

    #[test]
    fn write_protection_refuses_erase() {
        for opcode in [0xdc, 0x21] {
            let (mut f, mut h) = protected();
            store(&mut f, &mut h, CONTROLLER + 0x94, FLASH as u32);
            assert!(command(&mut f, &mut h, opcode << 24 | 0x000b_0001).is_err());
        }
    }

    #[test]
    fn write_protection_refuses_program() {
        let (mut f, mut h) = protected();
        // Even with write enable already latched, the stream never starts.
        f.port.lock().unwrap().nor.write_enable = true;
        store(&mut f, &mut h, CONTROLLER + 0x20, 0x202);
        store(&mut f, &mut h, CONTROLLER + 0x78, FLASH as u32);
        store(&mut f, &mut h, CONTROLLER + 0x7c, 256);
        let mut cx = h.cx();
        f.write(&mut cx, CONTROLLER + 0x70, 4, 1);
        assert!(cx.refusal().is_some());
        assert!(
            f.port
                .lock()
                .unwrap()
                .nor
                .begin(
                    0,
                    Mutation::Program {
                        address: FLASH,
                        bytes: vec![0]
                    }
                )
                .is_err()
        );
    }

    #[test]
    fn write_protection_leaves_transfers_outside_the_array_alone() {
        let port = nor(true);
        let nor = &port.lock().unwrap().nor;
        assert!(nor.check_mutation(0x1000, 0x100).is_ok());
        assert!(nor.check_mutation(FLASH - 4, 4).is_ok());
        assert!(nor.check_mutation(FLASH - 4, 8).is_err());
        assert!(nor.check_mutation(FLASH + FLASH_SIZE - 4, 4).is_err());
    }

    #[test]
    fn write_protection_keeps_identity_status_and_mapped_reads() {
        let (mut f, mut h) = protected();
        for (value, result) in [
            (0x9fa0_0001u32, 0x20u32),
            (0x0500_0001, 0),
            (0x0400_0001, 0),
        ] {
            command(&mut f, &mut h, value).unwrap();
            h.now += 8;
            let mut cx = h.cx();
            f.event(&mut cx, 1);
            assert_eq!(cx.refusal(), None);
            assert_eq!(f.regs[0xa0 / 4], result);
        }
        assert_eq!(load(&mut f, &mut h, FLASH + 0x1000), Ok(0x1234_5678));
        let saved = f.save();
        assert!(
            SerialFlashController::new(nor(false), 37)
                .restore(&saved)
                .is_err()
        );
    }
}

#[cfg(test)]
mod write_range_tests {
    use super::*;
    use fujimod_emulator_devices::Host;

    const PAGE: usize = 0x100;
    const ERASE: usize = 0x1000;

    struct HostState {
        now: u64,
        ram: Vec<u8>,
        irqs: Vec<(u32, bool)>,
        events: Vec<(usize, u64, u64)>,
        records: Vec<Record>,
    }
    impl Host for HostState {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, d: usize, t: u64, k: u64) {
            self.events.push((d, t, k));
        }
        fn set_irq(&mut self, l: u32, v: bool) {
            self.irqs.push((l, v));
        }
        fn raise_irq(&mut self, _c: usize, _l: u32) -> Result<(), String> {
            panic!("GIC uses physical levels")
        }
        fn ram_read(&self, a: u64, b: &mut [u8]) -> Result<(), String> {
            b.copy_from_slice(
                self.ram
                    .get(a as usize..a as usize + b.len())
                    .ok_or("DMA read bounds")?,
            );
            Ok(())
        }
        fn ram_write(&mut self, a: u64, b: &[u8]) -> Result<(), String> {
            self.ram
                .get_mut(a as usize..a as usize + b.len())
                .ok_or("DMA write bounds")?
                .copy_from_slice(b);
            Ok(())
        }
        fn record(&mut self, r: Record) {
            self.records.push(r);
        }
    }
    fn range(offset: u64, length: u64) -> WriteRange {
        WriteRange { offset, length }
    }
    fn strict() -> Nor {
        let mut bytes = vec![0xff; 0x4000];
        bytes[0x1000..0x1004].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        bytes[0x1004..0x1024].fill(0x0f);
        bytes[0x2000..0x2004].copy_from_slice(&0xdead_beefu32.to_le_bytes());
        Nor::new(
            bytes,
            0x20,
            Geometry {
                erase_bytes: ERASE,
                page_bytes: PAGE,
                erase_ticks: 20,
                page_ticks: 12,
            },
        )
        .unwrap()
        .with_strict_backing()
    }
    fn shared(ranges: Vec<WriteRange>) -> Result<Shared, String> {
        let nor = if ranges.is_empty() {
            strict()
        } else {
            strict().with_write_ranges(ranges)?
        };
        Ok(port_from_nor(nor))
    }
    fn write(d: &mut dyn Device, h: &mut HostState, id: usize, a: u64, v: u64) {
        let mut cx = Cx::new(h, 3, 0, id);
        d.write(&mut cx, a, 4, v);
        assert_eq!(cx.refusal(), None);
    }
    fn event(d: &mut dyn Device, h: &mut HostState, id: usize, token: u64) {
        let mut cx = Cx::new(h, 0, 0, id);
        d.event(&mut cx, token);
        assert_eq!(cx.refusal(), None);
    }
    fn refused(d: &mut dyn Device, h: &mut HostState, a: u64, v: u64) -> String {
        let mut cx = Cx::new(h, 3, 0, 0);
        d.write(&mut cx, a, 4, v);
        cx.refusal().expect("mutation must be refused").to_string()
    }
    fn host() -> HostState {
        HostState {
            now: 100,
            ram: vec![0; 0x4000],
            irqs: vec![],
            events: vec![],
            records: vec![],
        }
    }
    fn controller(ranges: Vec<WriteRange>) -> (Shared, SerialFlashController, HostState) {
        let p = shared(ranges).unwrap();
        let flash = SerialFlashController::new(p.clone(), 37);
        (p, flash, host())
    }

    #[test]
    fn erase_extent_checks_apply_only_with_an_extent_policy() {
        let commands = [0x2100_0000u32, 0xdc00_0000, 0x0600_0000, 0x0200_0000];
        let addresses = [
            0u32,
            FLASH as u32 - 1,
            (FLASH + FLASH_SIZE - 1) as u32,
            u32::MAX,
        ];
        for nor in [strict(), strict().with_write_protect()] {
            for command in commands {
                for address in addresses {
                    assert_eq!(nor.check_command(command, address), Ok(()));
                }
            }
        }
        let ranged = strict()
            .with_write_ranges(vec![range(0x1000, ERASE as u64)])
            .unwrap();
        for address in [0u32, u32::MAX] {
            assert!(ranged.check_command(0x2100_0000, address).is_err());
        }
        assert!(
            ranged
                .check_command(0x2100_0000, (FLASH + 0x2000) as u32)
                .is_err()
        );
        assert_eq!(
            ranged.check_command(0x2100_0000, (FLASH + 0x1004) as u32),
            Ok(())
        );
        assert_eq!(ranged.check_command(0x0600_0000, 0), Ok(()));
    }

    #[test]
    fn immutable_prefix_and_write_ranges_validate_in_either_order() {
        let prefix = || ImmutablePrefix::new(0x1000).unwrap();
        let declare = |ranges: Vec<WriteRange>, prefix_first: bool| {
            if prefix_first {
                strict()
                    .with_immutable_prefix(prefix())?
                    .with_write_ranges(ranges)
            } else {
                strict()
                    .with_write_ranges(ranges)?
                    .with_immutable_prefix(prefix())
            }
        };
        for ranges in [
            vec![range(0, PAGE as u64)],
            vec![range(0xf00, PAGE as u64)],
            vec![range(0x2000, PAGE as u64), range(0x800, PAGE as u64)],
        ] {
            for prefix_first in [true, false] {
                let error = declare(ranges.clone(), prefix_first).err().unwrap();
                assert!(error.contains("intersects immutable prefix"), "{error}");
            }
        }
        let ranges = vec![range(0x2000, PAGE as u64), range(0x1000, PAGE as u64)];
        let [first, second] = [true, false]
            .map(|prefix_first| declare(ranges.clone(), prefix_first).unwrap().snapshot());
        assert_eq!(first, second);
        assert_eq!(first["immutable_prefix"], json!(0x1000));
    }

    #[test]
    fn write_protection_and_write_ranges_contradict_in_either_order() {
        let ranges = || vec![range(0x1000, PAGE as u64)];
        let protect_first = strict()
            .with_write_protect()
            .with_write_ranges(ranges())
            .and_then(try_port_from_nor);
        let ranges_first = strict()
            .with_write_ranges(ranges())
            .map(Nor::with_write_protect)
            .and_then(try_port_from_nor);
        let [first, second] = [protect_first, ranges_first].map(|result| result.err().unwrap());
        assert_eq!(first, second);
        assert!(
            first.contains("contradict whole-array write protection"),
            "{first}"
        );
        assert!(try_port_from_nor(strict().with_write_protect()).is_ok());
        assert!(try_port_from_nor(strict().with_write_ranges(ranges()).unwrap()).is_ok());
    }

    #[test]
    fn write_ranges_reject_contradictions_and_invalid_extents() {
        assert!(
            Nor::new(
                vec![0xff; 0x4000],
                0x20,
                Geometry {
                    erase_bytes: ERASE,
                    page_bytes: PAGE,
                    erase_ticks: 20,
                    page_ticks: 12,
                }
            )
            .unwrap()
            .with_write_ranges(vec![range(0x1000, PAGE as u64)])
            .is_err()
        );
        assert!(
            strict()
                .with_write_protect()
                .with_write_ranges(vec![range(0x1000, PAGE as u64)])
                .is_err()
        );
        for ranges in [
            vec![],
            vec![range(0x1000, 0)],
            vec![range(0x1001, PAGE as u64)],
            vec![range(0x1000, PAGE as u64 + 1)],
            vec![range(FLASH_SIZE, PAGE as u64)],
            vec![range(0x1000, u64::MAX)],
            vec![range(0x1000, 0x200), range(0x1100, 0x200)],
            vec![range(0x8000, PAGE as u64)],
        ] {
            assert!(strict().with_write_ranges(ranges).is_err());
        }
        assert!(
            strict()
                .with_write_ranges(vec![range(0x1000, PAGE as u64)])
                .is_ok()
        );
    }

    #[test]
    fn write_range_erase_reports_wel_wip_deadline_completion_irq_and_ff_result() {
        let (p, mut f, mut h) = controller(vec![range(0x1000, ERASE as u64)]);
        write(&mut f, &mut h, 0, CONTROLLER + 0x44, 0x4000);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut f, &mut h, 0, 1);
        assert!(p.lock().unwrap().nor.write_enable);
        assert_eq!(p.lock().unwrap().nor.status(), 2);
        write(&mut f, &mut h, 0, CONTROLLER + 0x44, 0);
        write(&mut f, &mut h, 0, CONTROLLER + 0x44, 0x4000);
        write(&mut f, &mut h, 0, CONTROLLER + 0x94, FLASH + 0x1000);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0xdc0b0001);
        h.now = 116;
        event(&mut f, &mut h, 0, 1);
        assert!(!p.lock().unwrap().nor.write_enable);
        assert_eq!(p.lock().unwrap().nor.status(), 1);
        assert_eq!(f.next_deadline(116), Some(136));
        assert_eq!(h.irqs.last(), Some(&(37, true)));
        let before = f.save();
        h.now = 135;
        f.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(f.save(), before);
        h.now = 136;
        f.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(p.lock().unwrap().nor.status(), 0);
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x1000, ERASE).unwrap(),
            vec![0xff; ERASE]
        );
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x2000, 4).unwrap(),
            0xdead_beefu32.to_le_bytes()
        );
        assert_eq!(
            &p.lock().unwrap().nor.bytes.as_slice()[0x1000..0x1004],
            &0x1234_5678u32.to_le_bytes()
        );
        let overlay = &p.lock().unwrap().nor.overlay;
        assert!(overlay.contains_key(&(0x1000 / PAGE)));
        assert!(!overlay.contains_key(&(0x2000 / PAGE)));
    }

    #[test]
    fn write_range_refuses_outside_and_straddling_erase_atomically() {
        let (p, mut f, mut h) = controller(vec![range(0x1000, ERASE as u64)]);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut f, &mut h, 0, 1);
        assert!(p.lock().unwrap().nor.write_enable);
        write(&mut f, &mut h, 0, CONTROLLER + 0x94, FLASH + 0x2000);
        let before = f.save();
        assert!(
            refused(&mut f, &mut h, CONTROLLER + 0x90, 0xdc0b0001)
                .contains("outside declared write ranges")
        );
        assert_eq!(f.save(), before);
        assert!(p.lock().unwrap().nor.write_enable);
        assert!(p.lock().unwrap().nor.pending.is_none());
        assert!(p.lock().unwrap().nor.overlay.is_empty());

        let (p, mut f, mut h) = controller(vec![range(0x1000, 0x800)]);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut f, &mut h, 0, 1);
        write(&mut f, &mut h, 0, CONTROLLER + 0x94, FLASH + 0x1000);
        let before = f.save();
        assert!(
            refused(&mut f, &mut h, CONTROLLER + 0x90, 0xdc0b0001)
                .contains("outside declared write ranges")
        );
        assert_eq!(f.save(), before);
        assert!(p.lock().unwrap().nor.pending.is_none());
    }

    #[test]
    fn write_range_refuses_a_program_stream_that_crosses_the_range() {
        let (p, mut f, mut h) = controller(vec![range(0x1000, ERASE as u64)]);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut f, &mut h, 0, 1);
        for (o, v) in [(0x20u64, 0x202u64), (0x78, FLASH + 0x1f00), (0x7c, 0x200)] {
            write(&mut f, &mut h, 0, CONTROLLER + o, v);
        }
        let before = f.save();
        assert!(
            refused(&mut f, &mut h, CONTROLLER + 0x70, 1).contains("outside declared write ranges")
        );
        assert_eq!(f.save(), before);
        assert!(p.lock().unwrap().nor.pending.is_none());
        assert!(p.lock().unwrap().nor.overlay.is_empty());
        assert!(p.lock().unwrap().nor.write_enable);
    }

    #[test]
    fn write_range_program_is_one_to_zero_and_leaves_neighbors_alone() {
        let (p, mut flash, mut h) = controller(vec![range(0x1000, ERASE as u64)]);
        let mut dma = DmaController::new(p.clone(), std::array::from_fn(|n| 207 + n as u32));
        h.ram[0x1000..0x1020].fill(0xf0);
        write(&mut flash, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut flash, &mut h, 0, 1);
        for (o, v) in [
            (0x14u64, 0x1000u64),
            (0x18, FLASH + 0x1004),
            (0x10, 31),
            (0x1c, 0x30f00),
            (0x20, 0x30f04),
            (0x24, 0),
            (0x28, 0x10201011),
        ] {
            write(&mut dma, &mut h, 1, DMA + o, v);
        }
        write(&mut dma, &mut h, 1, 0xfff4a500, 0x12c2b);
        for (o, v) in [
            (0x20u64, 0x202u64),
            (0x78, FLASH + 0x1004),
            (0x7c, 32),
            (0x70, 1),
        ] {
            write(&mut flash, &mut h, 0, CONTROLLER + o, v);
        }
        h.now = 128;
        event(&mut flash, &mut h, 0, 4);
        dma.advance(&mut Cx::new(&mut h, 0, 0, 1));
        // The model preserves the scheduled acceptance tick (116), so the
        // DMA completes at 134 even when the guest delivers event 4 late.
        assert_eq!(dma.next_deadline(128), Some(134));
        h.now = 134;
        event(&mut dma, &mut h, 1, 0);
        flash.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(flash.next_deadline(134), Some(146));
        h.now = 146;
        flash.advance(&mut Cx::new(&mut h, 0, 0, 0));
        assert_eq!(p.lock().unwrap().nor.status(), 0);
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x1004, 32).unwrap(),
            vec![0; 32]
        );
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x1000, 4).unwrap(),
            0x1234_5678u32.to_le_bytes()
        );
        assert_eq!(
            p.lock().unwrap().nor.read(FLASH + 0x1024, 4).unwrap(),
            [0xff; 4]
        );
        assert_eq!(
            &p.lock().unwrap().nor.bytes.as_slice()[0x1004..0x1024],
            &[0x0f; 32]
        );
        assert_eq!(
            &p.lock().unwrap().nor.bytes.as_slice()[0x1024..0x1028],
            &[0xff; 4]
        );
        let saved = flash.save();
        assert_eq!(
            saved["nor"]["write_ranges"],
            json!([{ "offset": 0x1000, "length": ERASE }])
        );
        assert_eq!(saved["nor"]["program_count"], 1);
        assert_eq!(saved["nor"]["programmed_ranges"], json!([[0x1004, 0x1024]]));
        assert_eq!(&flash.nor_medium().unwrap()[0x1004..0x1024], &[0; 32]);
        let mut restored =
            SerialFlashController::new(shared(vec![range(0x1000, ERASE as u64)]).unwrap(), 37);
        restored.restore(&saved).unwrap();
        assert_eq!(restored.save(), saved);
        restored.reset_nor_program_coverage().unwrap();
        assert_eq!(restored.save()["nor"]["program_count"], 0);
        assert_eq!(
            restored.save()["nor"]["write_ranges"],
            saved["nor"]["write_ranges"]
        );
    }

    #[test]
    fn coalesced_program_coverage_restores_across_adjacent_write_ranges() {
        let ranges = vec![range(0x1000, PAGE as u64), range(0x1100, PAGE as u64)];
        let (p, flash, mut h) = controller(ranges.clone());
        for offset in [0x10ff, 0x1100] {
            let mut port = p.lock().unwrap();
            port.nor.write_enable = true;
            port.nor
                .begin(
                    h.now,
                    Mutation::Program {
                        address: FLASH + offset,
                        bytes: vec![0],
                    },
                )
                .unwrap();
            h.now += 12;
            port.nor.complete(&mut Cx::new(&mut h, 0, 0, 0));
        }
        assert!(
            p.lock()
                .unwrap()
                .nor
                .check_mutation(FLASH + 0x10ff, 2)
                .is_err()
        );
        let saved = flash.save();
        assert_eq!(saved["nor"]["programmed_ranges"], json!([[0x10ff, 0x1101]]));
        let mut restored = SerialFlashController::new(shared(ranges).unwrap(), 37);
        restored.restore(&saved).unwrap();
        assert_eq!(restored.save(), saved);
        let mut crossing = saved.clone();
        crossing["nor"]["programmed_ranges"] = json!([[0x10ff, 0x1201]]);
        assert!(restored.restore(&crossing).is_err());
        let mut with_gap = SerialFlashController::new(
            shared(vec![range(0x1000, PAGE as u64), range(0x1200, PAGE as u64)]).unwrap(),
            37,
        );
        let mut gap_state = with_gap.save();
        gap_state["nor"]["program_count"] = json!(2);
        gap_state["nor"]["programmed_ranges"] = json!([[0x10ff, 0x1201]]);
        assert!(with_gap.restore(&gap_state).is_err());
        let mut protected =
            SerialFlashController::new(port_from_nor(strict().with_write_protect()), 37);
        let mut protected_state = protected.save();
        protected_state["nor"]["program_count"] = json!(1);
        protected_state["nor"]["programmed_ranges"] = json!([[0x1000, 0x1001]]);
        assert!(protected.restore(&protected_state).is_err());
    }

    #[test]
    fn write_range_checkpoint_requires_identical_policy_and_valid_extents() {
        let (_p, mut f, mut h) = controller(vec![range(0x1000, ERASE as u64)]);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut f, &mut h, 0, 1);
        write(&mut f, &mut h, 0, CONTROLLER + 0x94, FLASH + 0x1000);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0xdc0b0001);
        h.now = 116;
        event(&mut f, &mut h, 0, 1);
        h.now = 136;
        f.advance(&mut Cx::new(&mut h, 0, 0, 0));
        let saved = f.save();

        let mut same =
            SerialFlashController::new(shared(vec![range(0x1000, ERASE as u64)]).unwrap(), 37);
        same.restore(&saved).unwrap();

        for ranges in [vec![range(0x2000, ERASE as u64)], vec![]] {
            let mut other = SerialFlashController::new(shared(ranges).unwrap(), 37);
            assert!(other.restore(&saved).is_err());
        }
        let mut other =
            SerialFlashController::new(shared(vec![range(0x1000, ERASE as u64)]).unwrap(), 37);
        let mut bad = saved.clone();
        bad["nor"]["overlay"] = json!({"48": vec![0u8; PAGE]});
        assert!(other.restore(&bad).is_err());

        let mut missing = saved.clone();
        missing["nor"]
            .as_object_mut()
            .unwrap()
            .remove("write_ranges");
        assert!(other.restore(&missing).is_err());

        let mut pending = saved.clone();
        pending["nor"]["pending"] =
            json!({"at": 200, "erase_address": FLASH + 0x3000u64, "size": ERASE});
        pending["nor"]["overlay"] = json!({});
        assert!(other.restore(&pending).is_err());
    }

    #[test]
    fn write_range_refuses_an_aligned_down_erase_that_leaves_the_range() {
        let (p, mut f, mut h) = controller(vec![range(0x1000, 0x800)]);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut f, &mut h, 0, 1);
        // The raw address is inside the range, but the declared 0x1000 erase
        // geometry aligns down to 0x1000 and would clear through 0x2000.
        write(&mut f, &mut h, 0, CONTROLLER + 0x94, FLASH + 0x1400);
        let before = f.save();
        assert!(
            refused(&mut f, &mut h, CONTROLLER + 0x90, 0xdc0b0001)
                .contains("outside declared write ranges")
        );
        assert_eq!(f.save(), before);
        assert!(p.lock().unwrap().nor.pending.is_none());
        assert!(p.lock().unwrap().nor.write_enable);
    }

    #[test]
    fn write_range_checkpoint_refuses_a_write_stream_outside_the_range() {
        let (_p, mut f, mut h) = controller(vec![range(0x1000, ERASE as u64)]);
        write(&mut f, &mut h, 0, CONTROLLER + 0x90, 0x06000001);
        h.now = 108;
        event(&mut f, &mut h, 0, 1);
        for (o, v) in [
            (0x20u64, 0x202u64),
            (0x78, FLASH + 0x1000),
            (0x7c, 32),
            (0x70, 1),
        ] {
            write(&mut f, &mut h, 0, CONTROLLER + o, v);
        }
        h.now = 116;
        event(&mut f, &mut h, 0, 4);
        let saved = f.save();
        assert_eq!(saved["stream"]["write"], json!(true));
        assert_eq!(saved["stream"]["accepted"], json!(true));

        let mut same =
            SerialFlashController::new(shared(vec![range(0x1000, ERASE as u64)]).unwrap(), 37);
        same.restore(&saved).unwrap();

        let mut outside = saved.clone();
        outside["stream"]["address"] = json!(FLASH + 0x3000u64);
        assert!(same.restore(&outside).is_err());

        let mut cross = saved.clone();
        cross["stream"]["address"] = json!(FLASH + 0x1f00u64);
        cross["stream"]["size"] = json!(0x200);
        assert!(same.restore(&cross).is_err());
    }
}

#[cfg(test)]
mod executable_nor_tests {
    use super::*;
    fn nor() -> Nor {
        Nor::new(
            vec![0x7f; 8192],
            0x123456,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 2,
                page_ticks: 2,
            },
        )
        .unwrap()
        .with_executable_range(ExecutableRange::new(4096, 4096).unwrap())
        .unwrap()
        .with_strict_backing()
    }
    fn ranged(executable: Option<ExecutableRange>) -> Shared {
        let nor = Nor::new(
            vec![0x7f; 0x3000],
            0x123456,
            Geometry {
                erase_bytes: 4096,
                page_bytes: 256,
                erase_ticks: 2,
                page_ticks: 2,
            },
        )
        .unwrap()
        .with_strict_backing()
        .with_write_ranges(vec![WriteRange {
            offset: 0x1000,
            length: 0x100,
        }])
        .unwrap();
        port_from_nor(match executable {
            Some(range) => nor.with_executable_range(range).unwrap(),
            None => nor,
        })
    }
    #[test]
    fn write_ranges_admit_executable_mutations_and_portable_checkpoints_carry_the_range() {
        let range = ExecutableRange::new(4096, 4096).unwrap();
        let port = ranged(Some(range));
        let view = port.lock().unwrap().nor.executable_view().unwrap();
        let flash = SerialFlashController::new(port.clone(), 37);
        let mut host = fujimod_emulator_devices::test_host::TestHost::new();
        {
            let mut p = port.lock().unwrap();
            p.nor.write_enable = true;
            assert!(
                p.nor
                    .begin(
                        0,
                        Mutation::Program {
                            address: FLASH + 0x1800,
                            bytes: vec![0]
                        }
                    )
                    .is_err()
            );
            p.nor
                .begin(
                    0,
                    Mutation::Program {
                        address: FLASH + 0x1010,
                        bytes: vec![0x12, 0x34],
                    },
                )
                .unwrap();
        }
        host.now = 2;
        port.lock().unwrap().nor.complete(&mut host.cx());
        assert_eq!(
            unsafe { std::slice::from_raw_parts(view.as_ptr().add(0x10), 2) },
            &[0x12, 0x34]
        );
        let saved = flash.checkpoint().unwrap();
        let fresh = ranged(Some(range));
        let fresh_view = fresh.lock().unwrap().nor.executable_view().unwrap();
        let mut restored = SerialFlashController::new(fresh, 37);
        restored.restore_checkpoint(&saved).unwrap();
        assert_eq!(
            unsafe { std::slice::from_raw_parts(fresh_view.as_ptr().add(0x10), 2) },
            &[0x12, 0x34]
        );
        assert_eq!(restored.save(), flash.save());
        for other in [None, Some(ExecutableRange::new(4096, 8192).unwrap())] {
            assert!(
                SerialFlashController::new(ranged(other), 37)
                    .validate_checkpoint(&saved)
                    .is_err()
            );
        }
    }
    #[test]
    fn executable_view_and_export_follow_completed_overlay_and_restore() {
        let mut nor = nor();
        let view = nor.executable_view().unwrap();
        assert_eq!(unsafe { *view.as_ptr().add(3) }, 0x7f);
        nor.overlay.insert(16, vec![0x23; 256]);
        nor.sync_executable(FLASH + 4096, 256);
        assert!(view.dirty());
        assert_eq!(unsafe { *view.as_ptr().add(3) }, 0x23);
        let port = port_from_nor(nor);
        let mut flash = SerialFlashController::new(port.clone(), 37);
        let media = flash.nor_medium().unwrap();
        assert_eq!(media.len(), 8192);
        assert_eq!(media[4099], 0x23);
        let state = flash.save();
        let mut wrong_range = state.clone();
        wrong_range["nor"]["executable_range"]["offset"] = json!(8192);
        assert!(flash.restore(&wrong_range).is_err());
        assert_eq!(flash.save(), state);
        let fresh = port_from_nor(super::executable_nor_tests::nor());
        let fresh_view = fresh.lock().unwrap().nor.executable_view().unwrap();
        let mut restored = SerialFlashController::new(fresh, 37);
        restored.restore(&state).unwrap();
        assert_eq!(unsafe { *fresh_view.as_ptr().add(3) }, 0x23);
        assert!(fresh_view.dirty());
        assert_eq!(restored.nor_medium().unwrap(), media);
        flash.due = Some((1, 1));
        assert!(flash.nor_medium().is_err());
    }
    #[test]
    fn executable_range_refuses_unbacked_and_misaligned_inputs() {
        assert!(
            Nor::new(
                vec![0; 8191],
                1,
                Geometry {
                    erase_bytes: 4096,
                    page_bytes: 256,
                    erase_ticks: 2,
                    page_ticks: 2
                }
            )
            .unwrap()
            .with_executable_range(ExecutableRange::new(4096, 4096).unwrap())
            .is_err()
        );
        assert!(ExecutableRange::new(0, 4096).is_err());
        assert!(ExecutableRange::new(4095, 4096).is_err());
        assert!(ExecutableRange::new(4096, 4095).is_err());
        assert!(ExecutableRange::new(usize::MAX - 4095, 4096).is_err());
    }
}
