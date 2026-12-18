//! The XP4 still DSP's host interface (X-T3 5.11 driver) and its local
//! memory as the ARM sees it.
//!
//! The still step "DSP" runs a program on a DSP core whose code the
//! firmware keeps in DRAM. What the DSP executes is not modeled. A core
//! behind the host interface decides what a started job does; the board
//! configuration selects it, never the program:
//!
//! - `stand-in` (the default): a job finishes after declared virtual time
//!   without writing anything. In an emulated X-T3 5.11 still capture the
//!   still chain issues one job per border strip of the RAW frame before the
//!   RECC step, so the strips keep their read-out contents.
//! - `reference` (test runs only): the test host supplies each job's effect
//!   through the pause-and-complete host request path (see [`Core`]). Every
//!   board result reports the intervention, and such a run never counts as
//!   a boot.
//!
//! The driver's sequences:
//!
//! - Power-up: the driver sets the upper half of 0xfff4aa20 and 0xfff4aa10
//!   bits 0, 2 and 1; it drives the reset bits 5, 4, 3, 6 and 1..0 of
//!   0xff70f01c, a gate word of the control request block 0xff70f000 that is
//!   modeled there, and clears and sets bit 5 of the clock words
//!   0xff482000/0xff482004 (bits 15..0 are accepted; the boot setup script
//!   writes 0xffff and 0xff). It writes the program address to 0xfff4aa1c and
//!   0xfa000010, the memory type 0xfff4a760, 0xfa000000 = 0, the data
//!   addresses 0xfa000014/0xfa000018 and 0xfa000008, waits for 0xfa400518
//!   bit 1 to read clear, then clears 0xfff4aa10 bit 1.
//! - A job's submit selects the banks 0xfff4a768/0xfff4a76c, registers the
//!   driver's handler on interrupt line 145 (level), copies the command words
//!   to 0xfa000040, writes the job pointer to 0xfa00001c, waits for
//!   0xfa000000 bit 16 and sets bit 0. Some submits first copy a constant
//!   table into local memory (0xc00 bytes at 0xfa0004f8, 0xa00 bytes at
//!   0xfa000500).
//! - The handler (and the driver's end) halts the DSP: it sets 0xfff4aa10
//!   bit 3, waits for 0xfa000000 bit 0 to read clear and clears bit 3.
//!
//! The window 0xfa000000..0xfa008000 is 32 KiB. Its first 0x40 bytes are the
//! host registers (+0x00 run and ready, +0x08, +0x10..+0x1c; +0x04, +0x0c
//! and +0x20..+0x3c refuse); 0x40..0x8000 is the DSP's local memory,
//! byte-addressable with any access size up to eight bytes. The size is a
//! declared assumption: no camera read above the first page is recorded.
//!
//! Declared assumptions (stand-in evidence until a camera run decides them):
//!
//! - Bit 16 of 0xfa000000 always reads set (ready); bit 0 reads set while a
//!   job runs and until it finishes. 0xfa400518 always reads 0.
//! - The finished-job interrupt holds until the halt request (0xfff4aa10
//!   bit 3); the handler writes nothing else before returning, so the halt
//!   is what drops it.
//! - A halt while a job runs has no effect: bit 0 keeps reading set, so the
//!   driver's unbounded stop loop spins as a hung camera would.
//! - Core reset (a write setting 0xfff4aa10 bit 1) while a job runs or has
//!   finished aborts it: nothing more completes, bit 0 reads clear and the
//!   interrupt drops. A camera hang test decides this; until then it is a
//!   declared assumption.
//! - A go while core reset is held, or before the last job was halted,
//!   refuses.
use fujimod_emulator_devices::{Cx, Device, Record, Value as Field, bus::HostRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const CONTROL: u64 = 0xfa00_0000;
const CONTROL_WINDOW: u64 = 0x8000;
const STATUS: u64 = 0xfa40_0518;
const CLOCK: [u64; 2] = [0xff48_2000, 0xff48_2004];
const SYSTEM: u64 = 0xfff4_aa10;
const PROGRAM: u64 = 0xfff4_aa1c;
const GATES: u64 = 0xfff4_aa20;
const MEMORY_TYPE: u64 = 0xfff4_a760;
const BANKS: [u64; 2] = [0xfff4_a768, 0xfff4_a76c];

const READY: u32 = 1 << 16;
const RUN: u32 = 1;
const CORE_RESET: u32 = 1 << 1;
const HALT: u32 = 1 << 3;
/// The DSP's local memory as offsets in the window.
const LOCAL: std::ops::Range<u64> = 0x40..CONTROL_WINDOW;
const LOCAL_BYTES: usize = (LOCAL.end - LOCAL.start) as usize;

/// The host request kind a `reference` job publishes.
pub const JOB_REQUEST: &str = "xp4-dsp-job";
/// The words a job request carries, in payload order: the window's
/// +0x08, +0x10, +0x14, +0x18 and +0x1c, the program word, the memory type
/// word and the two bank words.
const JOB_WORDS: [u64; 9] = [
    CONTROL + 0x08,
    CONTROL + 0x10,
    CONTROL + 0x14,
    CONTROL + 0x18,
    CONTROL + 0x1c,
    PROGRAM,
    MEMORY_TYPE,
    BANKS[0],
    BANKS[1],
];
/// The intervention a `reference` board reports in every result.
const REFERENCE_INTERVENTION: &str =
    "xp4-dsp reference core: the test host supplies each DSP job's effect";

/// Words outside the window and the bits the driver may set.
fn outside(address: u64) -> Option<u32> {
    match address {
        // Bit 5 gates the DSP; the boot setup script writes 0xffff and 0xff to the words, so the other
        // gate bits are accepted and stored (their targets are not modeled).
        a if CLOCK.contains(&a) => Some(0xffff),
        SYSTEM => Some(0xf),
        PROGRAM => Some(u32::MAX),
        GATES => Some(u32::MAX),
        // The address bits above 32 of the program fields, and the bank
        // selections (two bits each).
        MEMORY_TYPE => Some(0x3),
        a if BANKS.contains(&a) => Some(0x3),
        _ => None,
    }
}

/// Host-register offsets in the window and the bits the driver may set.
fn control(offset: u64) -> Option<u32> {
    match offset {
        0x00 => Some(RUN | READY),
        0x08 => Some(0x0f0f_000f),
        0x10 | 0x14 | 0x18 | 0x1c => Some(u32::MAX),
        _ => None,
    }
}

/// The DSP core behind the host interface, chosen by the board
/// configuration.
///
/// A `reference` job's request payload is little-endian: the go tick
/// (`u64`), the nine words of [`JOB_WORDS`] (`u32` each), then the local
/// memory 0x40..0x8000 as it stands at go. The host may read guest RAM
/// while the board is stopped, as the DSP's DMA would at go. Its result is:
///
/// - `u8` outcome: 0 completes after the duration, 1 never completes (only
///   a core reset ends the job);
/// - `u64` duration in ticks after the go tick (at least 1; 0 for never);
/// - `u32` count of local-memory writes, each `u32` window offset
///   (0x40..0x8000), `u32` length and the bytes;
/// - `u32` count of DRAM writes, each `u64` physical address, `u32` length
///   and the bytes.
///
/// A job that never completes carries no writes. The device applies the
/// writes at the completion deadline, the local ones first: a CPU store into
/// a region the host read after go is not seen, and DSP output becomes
/// visible only at completion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Core {
    /// A job finishes after the declared ticks and writes nothing.
    #[default]
    StandIn,
    /// The test host supplies each job's effect: a reported intervention.
    Reference,
}

impl Core {
    fn name(self) -> &'static str {
        match self {
            Self::StandIn => "stand-in",
            Self::Reference => "reference",
        }
    }
}

/// One write a `reference` job applies at completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    /// Window offset for local memory, physical address for DRAM.
    address: u64,
    #[serde(with = "fujimod_emulator_devices::checkpoint::bytes")]
    bytes: Vec<u8>,
}

/// A `reference` job's effect, held until its completion deadline.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Effect {
    local: Vec<Write>,
    dram: Vec<Write>,
}

impl Effect {
    fn bytes(writes: &[Write]) -> u64 {
        writes.iter().map(|w| w.bytes.len() as u64).sum()
    }
}

/// What the running job is waiting for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
enum Job {
    /// Completion at `due`, then `effect`.
    Due { due: u64, effect: Effect },
    /// A `reference` request the host has not answered.
    Requested { id: u64 },
    /// A `reference` job whose host declared it never completes.
    Never,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    words: BTreeMap<u64, u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    job: Option<Job>,
    /// The go tick of the running job.
    #[serde(default)]
    started: u64,
    #[serde(default)]
    finished: bool,
    /// Jobs that completed.
    #[serde(default)]
    commands: u64,
    /// Jobs a core reset ended before they completed.
    #[serde(default)]
    aborted: u64,
    #[serde(default)]
    next_request: u64,
    /// Whether the running job's request has been taken by the host.
    #[serde(default)]
    published: bool,
}

pub struct Dsp {
    irq: u32,
    ticks: u64,
    core: Core,
    state: State,
    /// Local memory 0x40..0x8000, checkpointed as one blob.
    local: Vec<u8>,
}

impl Dsp {
    pub fn new(irq: u32, ticks: u64, core: Core) -> Result<Self, String> {
        if !(32..512).contains(&irq) || ticks == 0 {
            return Err("Invalid XP4 DSP wiring".into());
        }
        Ok(Self {
            irq,
            ticks,
            core,
            state: State::default(),
            local: vec![0; LOCAL_BYTES],
        })
    }
    /// The physical windows the DSP host interface owns.
    pub fn windows(&self) -> Vec<(u64, u64)> {
        let mut windows = vec![(CONTROL, CONTROL + CONTROL_WINDOW), (STATUS, STATUS + 4)];
        windows.extend(
            [
                CLOCK[0],
                CLOCK[1],
                SYSTEM,
                PROGRAM,
                GATES,
                MEMORY_TYPE,
                BANKS[0],
                BANKS[1],
            ]
            .map(|a| (a, a + 4)),
        );
        windows
    }
    fn word(&self, address: u64) -> u32 {
        self.state.words.get(&address).copied().unwrap_or(0)
    }
    fn store(&mut self, address: u64, value: u32) {
        if value == 0 {
            self.state.words.remove(&address);
        } else {
            self.state.words.insert(address, value);
        }
    }
    fn running(&self) -> bool {
        self.state.job.is_some()
    }
    fn check(&self, state: &State) -> Result<(), String> {
        let declared = |a: &u64, v: &u32| {
            outside(*a)
                .or_else(|| {
                    a.checked_sub(CONTROL)
                        .filter(|o| *o < CONTROL_WINDOW)
                        .and_then(control)
                })
                .is_some_and(|m| v & !m == 0)
        };
        let writes_fit = |effect: &Effect| {
            effect
                .local
                .iter()
                .all(|w| local_range(w.address, w.bytes.len()).is_some())
        };
        let job = match &state.job {
            None => true,
            Some(Job::Due { effect, .. }) => {
                writes_fit(effect)
                    && (self.core == Core::Reference
                        || (effect.local.is_empty() && effect.dram.is_empty()))
            }
            Some(Job::Requested { id }) => self.core == Core::Reference && *id < state.next_request,
            Some(Job::Never) => self.core == Core::Reference,
        };
        if state.words.iter().any(|(a, v)| *v == 0 || !declared(a, v))
            || !job
            || (state.job.is_some() && state.finished)
            || (state.published && !matches!(state.job, Some(Job::Requested { .. })))
        {
            return Err("Invalid XP4 DSP checkpoint".into());
        }
        Ok(())
    }
    fn go(&mut self, cx: &mut Cx<'_>) {
        if self.running() || self.state.finished {
            return cx.fail("XP4 DSP command started before the last one was halted");
        }
        if self.word(SYSTEM) & CORE_RESET != 0 {
            return cx.unsupported("XP4 DSP go while core reset is held is unmodeled");
        }
        let now = cx.now();
        self.state.started = now;
        let words = JOB_WORDS.map(|a| self.word(a));
        let job = match self.core {
            Core::StandIn => {
                let Some(due) = now.checked_add(self.ticks) else {
                    return cx.fail("XP4 DSP deadline overflow");
                };
                Job::Due {
                    due,
                    effect: Effect::default(),
                }
            }
            Core::Reference => {
                let id = self.state.next_request;
                let Some(next) = id.checked_add(1) else {
                    return cx.fail("XP4 DSP request ID exhausted");
                };
                if let Err(error) = cx.request_pause() {
                    return cx.fail(format!("XP4 DSP reference core: {error}"));
                }
                self.state.next_request = next;
                self.state.published = false;
                Job::Requested { id }
            }
        };
        self.state.job = Some(job);
        let mut fields = vec![
            ("tick", Field::int(now)),
            ("core", Field::constant(self.core.name())),
        ];
        fields.extend(
            JOB_WORDS
                .iter()
                .zip(words)
                .map(|(&a, v)| (word_name(a), Field::hex(v.into()))),
        );
        cx.record(Record::new("XP4 DSP job started", fields));
    }
    /// End the running or finished job on a core reset.
    fn reset(&mut self, cx: &mut Cx<'_>) {
        if self.state.finished {
            self.state.finished = false;
            cx.set_irq(self.irq, false);
            cx.record(Record::new(
                "XP4 DSP finished job reset before its halt",
                [("tick", Field::int(cx.now()))],
            ));
        } else if self.state.job.take().is_some() {
            self.state.aborted += 1;
            self.state.published = false;
            cx.record(Record::new(
                "XP4 DSP job aborted by core reset",
                [
                    ("tick", Field::int(cx.now())),
                    ("started", Field::int(self.state.started)),
                ],
            ));
        }
    }
    fn request_payload(&self) -> Vec<u8> {
        let mut payload = Vec::with_capacity(8 + 4 * JOB_WORDS.len() + LOCAL_BYTES);
        payload.extend(self.state.started.to_le_bytes());
        for address in JOB_WORDS {
            payload.extend(self.word(address).to_le_bytes());
        }
        payload.extend(&self.local);
        payload
    }
    fn memory(&mut self, cx: &mut Cx<'_>, offset: u64, size: u8, value: Option<u64>) -> u64 {
        let Some(range) =
            local_range(offset, usize::from(size)).filter(|_| (1..=8).contains(&size))
        else {
            cx.unmodeled();
            return 0;
        };
        let bytes = &mut self.local[range];
        match value {
            Some(value) => {
                for (i, b) in bytes.iter_mut().enumerate() {
                    *b = (value >> (8 * i)) as u8;
                }
                0
            }
            None => bytes.iter().rev().fold(0, |v, &b| v << 8 | u64::from(b)),
        }
    }
}

/// The local-memory byte range of an access at window `offset`.
fn local_range(offset: u64, size: usize) -> Option<std::ops::Range<usize>> {
    let end = offset.checked_add(size as u64)?;
    (LOCAL.start <= offset && end <= LOCAL.end && size > 0)
        .then(|| (offset - LOCAL.start) as usize..(end - LOCAL.start) as usize)
}

fn word_name(address: u64) -> &'static str {
    match address {
        a if a == CONTROL + 0x08 => "config",
        a if a == CONTROL + 0x10 => "prefix",
        a if a == CONTROL + 0x14 => "code",
        a if a == CONTROL + 0x18 => "data",
        a if a == CONTROL + 0x1c => "job",
        PROGRAM => "program",
        MEMORY_TYPE => "memory_type",
        a if a == BANKS[0] => "bank_0",
        _ => "bank_1",
    }
}

/// A little-endian reader over a host result.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        if self.0.len() < n {
            return Err("XP4 DSP job result is truncated".into());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn writes(&mut self, wide: bool) -> Result<Vec<Write>, String> {
        let count = self.u32()?;
        let mut writes = Vec::new();
        for _ in 0..count {
            let address = if wide {
                self.u64()?
            } else {
                self.u32()?.into()
            };
            let length = self.u32()? as usize;
            let bytes = self.take(length)?.to_vec();
            if bytes.is_empty() {
                return Err("XP4 DSP job result has an empty write".into());
            }
            writes.push(Write { address, bytes });
        }
        Ok(writes)
    }
}

/// The job a host result declares: `None` never completes.
fn parse_result(result: &[u8]) -> Result<Option<(u64, Effect)>, String> {
    let mut reader = Reader(result);
    let outcome = reader.u8()?;
    let ticks = reader.u64()?;
    let local = reader.writes(false)?;
    let dram = reader.writes(true)?;
    if !reader.0.is_empty() {
        return Err("XP4 DSP job result has trailing bytes".into());
    }
    if let Some(w) = local
        .iter()
        .find(|w| local_range(w.address, w.bytes.len()).is_none())
    {
        return Err(format!(
            "XP4 DSP job result writes {:#x} bytes at window offset {:#x}, outside local memory 0x40..0x8000",
            w.bytes.len(),
            w.address
        ));
    }
    if let Some(w) = dram
        .iter()
        .find(|w| w.address.checked_add(w.bytes.len() as u64).is_none())
    {
        return Err(format!(
            "XP4 DSP job result DRAM write at {:#x} overflows",
            w.address
        ));
    }
    match outcome {
        0 if ticks > 0 => Ok(Some((ticks, Effect { local, dram }))),
        0 => Err("XP4 DSP job result completes after zero ticks".into()),
        1 if ticks == 0 && local.is_empty() && dram.is_empty() => Ok(None),
        1 => Err("XP4 DSP job result that never completes carries a duration or writes".into()),
        _ => Err(format!("XP4 DSP job result has unknown outcome {outcome}")),
    }
}

impl Device for Dsp {
    fn future_deadline_is_stable(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "xp4-dsp"
    }
    fn test_intervention(&self) -> Option<&'static str> {
        (self.core == Core::Reference).then_some(REFERENCE_INTERVENTION)
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let offset = address.wrapping_sub(CONTROL);
        if offset < CONTROL_WINDOW && offset >= LOCAL.start {
            return self.memory(cx, offset, size, None);
        }
        if size != 4 || address & 3 != 0 {
            cx.unmodeled();
            return 0;
        }
        let value = if address == STATUS {
            // Bit 1 (busy) reads clear.
            0
        } else if outside(address).is_some() {
            self.word(address)
        } else if offset == 0 {
            let running = if self.running() { RUN } else { 0 };
            READY | running
        } else if offset < CONTROL_WINDOW && control(offset).is_some() {
            self.word(address)
        } else {
            cx.unmodeled();
            return 0;
        };
        u64::from(value)
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let offset = address.wrapping_sub(CONTROL);
        if offset < CONTROL_WINDOW && offset >= LOCAL.start {
            self.memory(cx, offset, size, Some(value));
            return;
        }
        let Ok(value) = u32::try_from(value) else {
            return cx.unmodeled();
        };
        if size != 4 || address & 3 != 0 {
            return cx.unmodeled();
        }
        let mask = if let Some(mask) = outside(address) {
            mask
        } else if offset < CONTROL_WINDOW
            && let Some(mask) = control(offset)
        {
            mask
        } else {
            return cx.unmodeled();
        };
        if value & !mask != 0 {
            return cx.fail(format!(
                "XP4 DSP {address:#x} write {value:#x} sets bits outside {mask:#x}"
            ));
        }
        if address == CONTROL {
            if value & RUN != 0 {
                self.go(cx);
            }
            return;
        }
        if address == SYSTEM {
            if value & CORE_RESET != 0 {
                self.reset(cx);
            }
            // A halt drops a finished job's interrupt; while a job runs it
            // has no effect.
            if value & HALT != 0 && self.state.finished {
                self.state.finished = false;
                cx.set_irq(self.irq, false);
            }
        }
        self.store(address, value);
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let Some(Job::Due { due, .. }) = self.state.job else {
            return;
        };
        if due > cx.now() {
            return;
        }
        let Some(Job::Due { effect, .. }) = self.state.job.take() else {
            return;
        };
        for write in &effect.local {
            if let Some(range) = local_range(write.address, write.bytes.len()) {
                self.local[range].copy_from_slice(&write.bytes);
            }
        }
        for write in &effect.dram {
            if let Err(error) = cx.ram_write(write.address, &write.bytes) {
                return cx.fail(format!(
                    "XP4 DSP job DRAM write of {:#x} bytes at {:#x}: {error}",
                    write.bytes.len(),
                    write.address
                ));
            }
        }
        self.state.commands += 1;
        self.state.finished = true;
        cx.set_irq(self.irq, true);
        cx.record(Record::new(
            "XP4 DSP job completed",
            [
                ("tick", Field::int(due)),
                ("started", Field::int(self.state.started)),
                ("core", Field::constant(self.core.name())),
                ("local_writes", Field::int(effect.local.len() as u64)),
                ("local_bytes", Field::int(Effect::bytes(&effect.local))),
                ("dram_writes", Field::int(effect.dram.len() as u64)),
                ("dram_bytes", Field::int(Effect::bytes(&effect.dram))),
            ],
        ));
    }
    fn next_deadline(&self, _now: u64) -> Option<u64> {
        match self.state.job {
            Some(Job::Due { due, .. }) => Some(due),
            _ => None,
        }
    }
    fn take_host_request(&mut self) -> Option<HostRequest> {
        let Some(Job::Requested { id }) = self.state.job else {
            return None;
        };
        if self.state.published {
            return None;
        }
        self.state.published = true;
        Some(HostRequest {
            id,
            kind: JOB_REQUEST.into(),
            payload: self.request_payload(),
        })
    }
    fn has_host_request(&self) -> bool {
        matches!(self.state.job, Some(Job::Requested { .. }))
    }
    fn complete_host_request(
        &mut self,
        cx: &mut Cx<'_>,
        id: u64,
        result: &[u8],
    ) -> Result<(), String> {
        if self.state.job != Some(Job::Requested { id }) || !self.state.published {
            return Err("XP4 DSP job result has no matching published request".into());
        }
        let job = match parse_result(result)? {
            Some((ticks, effect)) => Job::Due {
                due: self
                    .state
                    .started
                    .checked_add(ticks)
                    .ok_or("XP4 DSP job result deadline overflows")?,
                effect,
            },
            None => Job::Never,
        };
        let (outcome, due) = match &job {
            Job::Due { due, .. } => ("completes", Field::int(*due)),
            _ => ("never completes", Field::None),
        };
        cx.record(Record::new(
            "XP4 DSP reference job result",
            [
                ("request", Field::int(id)),
                ("started", Field::int(self.state.started)),
                ("outcome", Field::constant(outcome)),
                ("due", due),
            ],
        ));
        self.state.job = Some(job);
        self.state.published = false;
        Ok(())
    }
    fn diagnostic_buffer(&self, name: &str) -> Result<&[u8], String> {
        match name {
            "local-memory" => Ok(&self.local),
            _ => Err(format!("xp4-dsp has no diagnostic buffer {name}")),
        }
    }
    /// The core, the host words and the job state; local memory and pending
    /// write bytes are reported by length (the bytes are the `local-memory`
    /// diagnostic buffer and the checkpoint).
    fn save(&self) -> Value {
        let job = match &self.state.job {
            None => Value::Null,
            Some(Job::Due { due, effect }) => json!({
                "due": due,
                "local_writes": effect.local.len(), "local_bytes": Effect::bytes(&effect.local),
                "dram_writes": effect.dram.len(), "dram_bytes": Effect::bytes(&effect.dram),
            }),
            Some(Job::Requested { id }) => {
                json!({"requested": id, "published": self.state.published})
            }
            Some(Job::Never) => json!({"never": true}),
        };
        json!({
            "core": self.core.name(),
            "test_intervention": self.test_intervention(),
            "words": self.state.words,
            "job": job,
            "started": self.state.started,
            "finished": self.state.finished,
            "commands": self.state.commands,
            "aborted": self.state.aborted,
            "local_memory": {"offset": LOCAL.start, "bytes": LOCAL_BYTES},
        })
    }
    /// A request waiting for its host result is outside a checkpoint: the
    /// host owns the other half of it.
    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        if matches!(self.state.job, Some(Job::Requested { .. })) {
            return Err("XP4 DSP checkpoint requires no pending host request".into());
        }
        Ok(
            fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(), &self.state)?
                .with_blobs(vec![Arc::from(self.local.as_slice())]),
        )
    }
    fn validate_checkpoint(
        &self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        if !saved.children().is_empty()
            || saved.blobs().len() != 1
            || saved.blobs()[0].len() != LOCAL_BYTES
        {
            return Err("xp4-dsp snapshot has unexpected parts".into());
        }
        let state: State = saved.decode(self.name())?;
        self.check(&state)
    }
    fn restore_checkpoint(
        &mut self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        self.state = saved.decode(self.name())?;
        self.local.copy_from_slice(&saved.blobs()[0]);
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.checkpoint()?.state())
    }
}

#[cfg(test)]
mod tests;
