//! Explicit, bounded CPU/bus observation. No device consumes these records.
pub mod calls;
mod execution_metrics;
pub mod ranges;
use super::{Board, State, factory::MemoryMap, scalar};
pub use execution_metrics::{
    PublishedFastReadMappingKey, RegisterAccessKey, RegisterAccessSnapshot, RegisterAccessTotals,
};
use fujimod_emulator_cpu::{Access, Cpu, Hook, HookId, HookRange, Model, Register, arm};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ffi::c_void,
    rc::{Rc, Weak},
};
type Span = (u64, u64);
pub const MAX_INSTRUCTION_POINTS: usize = 16_384;
#[derive(Default)]
pub struct Records {
    ranges: Vec<Span>,
    limit: usize,
    // Each record is kept as its serialized JSON object: a bound of millions of
    // records stays near 300 bytes each instead of a multi-kilobyte `Value` map.
    rows: Vec<Box<str>>,
    violation: Option<String>,
    // CPU accesses whose program counter lies in one of these spans are not
    // recorded (a caller that discards its own code's accesses anyway).
    excluded_pcs: Vec<Span>,
}
impl Records {
    /// Stop recording CPU accesses made by instructions inside `spans`.
    pub fn exclude_pcs(&mut self, spans: Vec<Span>) -> Result<(), String> {
        if spans.iter().any(|&(lo, hi)| lo >= hi) {
            return Err("Memory watch PC exclusion needs non-empty spans".into());
        }
        self.excluded_pcs = union(spans);
        Ok(())
    }
    fn pc_excluded(&self, pc: u64) -> bool {
        let index = self.excluded_pcs.partition_point(|&(_, hi)| hi <= pc);
        self.excluded_pcs
            .get(index)
            .is_some_and(|&(lo, _)| lo <= pc)
    }
    fn overlaps(&self, address: u64, bytes: u64) -> bool {
        let end = address.saturating_add(bytes);
        let index = self.ranges.partition_point(|&(_, hi)| hi <= address);
        self.ranges.get(index).is_some_and(|&(lo, _)| lo < end)
    }
    fn push(&mut self, row: Value) {
        if self.violation.is_some() {
            return;
        }
        if self.rows.len() == self.limit {
            self.violation = Some(format!(
                "Memory watch exceeded its {} record bound",
                self.limit
            ));
        } else {
            self.rows.push(row.to_string().into_boxed_str());
        }
    }
    pub(super) fn transfer(&mut self, source: &str, physical: u64, address: u64, bytes: usize) {
        if self.overlaps(physical, bytes as u64) {
            self.push(
                json!({"source":source,"physical":physical,"address":address,
                "size":bytes,"core":null,"pc":null,"sp":null,"instructions":null,"tick":null}),
            );
        }
    }
    pub fn state(&self) -> Value {
        serde_json::from_str(&self.state_json(None)).expect("memory watch state is valid JSON")
    }
    /// Serialize the state without building `Value`s for the records.
    /// `violation` is reported when the watch itself recorded none.
    pub fn state_json(&self, violation: Option<&str>) -> String {
        let violation = self.violation.as_deref().or(violation);
        let size = self.rows.iter().map(|row| row.len() + 1).sum::<usize>();
        let mut out = String::with_capacity(size + 256);
        out.push_str(r#"{"enabled":true,"ranges":"#);
        out.push_str(&json!(self.ranges).to_string());
        out.push_str(r#","records":["#);
        for (index, row) in self.rows.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str(row);
        }
        out.push_str(r#"],"violation":"#);
        out.push_str(&json!(violation).to_string());
        out.push('}');
        out
    }
}
pub struct MemoryWatch {
    pub records: Rc<RefCell<Records>>,
    // Native hooks hold raw pointers into each box; boxing keeps them stable as the Vec grows.
    #[allow(clippy::vec_box)]
    contexts: Vec<Box<MemoryContext>>,
    hooks: Vec<(usize, HookId)>,
}
impl MemoryWatch {
    pub fn is_live(&self) -> bool {
        self.contexts
            .iter()
            .all(|context| context.cpu.upgrade().is_some())
    }
}
struct MemoryContext {
    state: Weak<RefCell<State>>,
    cpu: Weak<dyn Cpu>,
    records: Rc<RefCell<Records>>,
    maps: Vec<MemoryMap>,
    core: usize,
    sample_address: Option<u64>,
    sample_offsets: Vec<u64>,
    sample_bounds: Option<Span>,
}
impl MemoryContext {
    fn record(
        &self,
        source: &str,
        address: u64,
        size: u64,
        value: Option<u64>,
    ) -> Result<(), String> {
        let (Some(state), Some(cpu)) = (self.state.upgrade(), self.cpu.upgrade()) else {
            return Ok(());
        };
        // `address` is the address the processor used after its own
        // translation (the backend reports memory hooks in physical space).
        // The board's decoder/mapping tables then give the canonical physical
        // identity, so a store through a second alias of the same RAM is
        // decided against the same watched byte.
        let state = state.borrow();
        let physical = state
            .decoders
            .observed_physical(self.core, address, size)
            .or_else(|| {
                self.maps
                    .iter()
                    .find(|m| {
                        m.address <= address
                            && address.saturating_add(size) <= m.address + m.size as u64
                    })
                    .map(|m| m.physical + address - m.address)
            });
        let Some(physical) = physical else {
            return Ok(());
        };
        let mut records = self.records.borrow_mut();
        if !records.overlaps(physical, size) {
            return Ok(());
        }
        let pc = scalar(&*cpu, Register::Pc)?;
        if records.pc_excluded(pc) {
            return Ok(());
        }
        // Only an R-profile core can hide physical RAM behind a private TCM
        // overlay; an A-profile core's MMU is already reflected in `address`.
        if cpu.model() == Model::CortexR5F && tcm_overlap(&*cpu, address, size)? {
            return Err("Memory watch intersects a CPU-private TCM overlay".into());
        }
        // ARMv7 CPSR bit 9 is E; AArch64 PSTATE bit 9 is the debug mask.
        // The shared AArch64 execution graphs use the little-endian backend.
        let byte_order =
            if cpu.model() != Model::ArmV8A && scalar(&*cpu, Register::Pstate)? & (1 << 9) != 0 {
                "big"
            } else {
                "little"
            };
        let before = if source != "cpu-fetch" {
            if !(1..=16).contains(&size) {
                return Err("Memory watch cannot capture this CPU access width".into());
            }
            let mut bytes = vec![0; size as usize];
            cpu.read_memory(address, &mut bytes)?;
            Some(bytes)
        } else {
            None
        };
        let value = if source == "cpu-read" && size <= 8 {
            let bytes = before.as_ref().unwrap();
            Some(if byte_order == "little" {
                bytes
                    .iter()
                    .rev()
                    .fold(0u64, |v, b| (v << 8) | u64::from(*b))
            } else {
                bytes.iter().fold(0u64, |v, b| (v << 8) | u64::from(*b))
            })
        } else {
            value
        };
        let extra = cpu
            .instruction_progress()
            .unwrap_or(state.accounted[self.core])
            .saturating_sub(state.accounted[self.core])
            // A fetch precedes its instruction, which progress already counts.
            .saturating_sub(u64::from(source == "cpu-fetch"));
        let instructions = state.instructions.iter().sum::<u64>().saturating_add(extra);
        let elapsed = state
            .timeline
            .ratio()
            .advance_phase(state.timeline.phase(), extra)?
            .0;
        let tick = state
            .timeline
            .now()
            .saturating_add(elapsed.min(u64::MAX as u128) as u64);
        // Optional debugger-supplied per-core RAM sample, taken at the access.
        // A sample can be unavailable during early boot; observation continues.
        let mut sample_path = Vec::new();
        if (source == "cpu-read" || source == "cpu-fetch")
            && let Some(root) = self.sample_address
        {
            let mut sample_address = root;
            for index in 0..=self.sample_offsets.len() {
                let mut bytes = [0u8; 4];
                if cpu.read_memory(sample_address, &mut bytes).is_err() {
                    break;
                }
                let value = if byte_order == "little" {
                    u32::from_le_bytes(bytes)
                } else {
                    u32::from_be_bytes(bytes)
                };
                sample_path.push(value);
                if index == self.sample_offsets.len() {
                    break;
                }
                let Some(next) = u64::from(value).checked_add(self.sample_offsets[index]) else {
                    break;
                };
                let Some((lo, hi)) = self.sample_bounds else {
                    break;
                };
                if next < lo || next.checked_add(4).is_none_or(|end| end > hi) {
                    break;
                }
                sample_address = next;
            }
        }
        let sample = sample_path.first().copied();
        records.push(
            json!({"sample":sample,"sample_path":sample_path,"source":source,"address":address,"physical":physical,"size":size,
            "value":value,"before":before,"byte_order":byte_order,
            "core":self.core,"pc":pc,"sp":stack_pointer(&*cpu)?,
            "instructions":instructions,"tick":tick}),
        );
        Ok(())
    }
    fn fail(&self, error: String) {
        self.records.borrow_mut().violation.get_or_insert(error);
    }
}
/// The executing mode's stack pointer: an A/R-profile core reports its banked
/// `r13`; other models report the architectural stack pointer.
fn stack_pointer(cpu: &dyn Cpu) -> Result<u64, String> {
    match cpu.model() {
        Model::CortexR5F | Model::CortexA7 => scalar(cpu, Register::Arm32(arm::Register::R(13))),
        _ => scalar(cpu, Register::Sp),
    }
}
unsafe fn access(access: Access, address: u64, size: i32, value: i64, data: *mut c_void) {
    let context = unsafe { &*data.cast::<MemoryContext>() };
    let result = u64::try_from(size)
        .map_err(|_| "invalid observed memory width".into())
        .and_then(|size| {
            if size == 0 {
                return Err("invalid observed memory width".into());
            }
            context.record(
                if access == Access::Write {
                    "cpu-write"
                } else {
                    "cpu-read"
                },
                address,
                size,
                (access == Access::Write && size <= 8)
                    .then_some(value as u64 & (u64::MAX >> (64 - size.min(8) * 8))),
            )
        });
    if let Err(error) = result {
        context.fail(error);
    }
}
unsafe fn fetch(address: u64, size: u32, data: *mut c_void) {
    let context = unsafe { &*data.cast::<MemoryContext>() };
    if let Err(error) = context.record("cpu-fetch", address, size as u64, None) {
        context.fail(error);
    }
}
/// `fetch` of an A-profile core: the program counter is virtual, so record
/// the fetch at the address its MMU translates it to.
unsafe fn translated_fetch(address: u64, size: u32, data: *mut c_void) {
    let context = unsafe { &*data.cast::<MemoryContext>() };
    let Some(cpu) = context.cpu.upgrade() else {
        return;
    };
    // An untranslatable fetch aborts in the processor; it reads no memory.
    let Ok(physical) = cpu.translate(address, Access::Fetch) else {
        return;
    };
    if let Err(error) = context.record("cpu-fetch", physical, size as u64, None) {
        context.fail(error);
    }
}
pub(super) fn tcm_overlap(cpu: &dyn Cpu, address: u64, size: u64) -> Result<bool, String> {
    for opc2 in 0..2 {
        let tcm = cpu.coprocessor(
            arm::Coprocessor {
                cp: 15,
                opc1: 0,
                crn: 9,
                crm: 1,
                opc2,
                secure: 0,
                wide: false,
            },
            None,
        )?;
        if tcm & 1 != 0 {
            let base = tcm & 0xfffff000;
            let bytes = 512u64 << ((tcm >> 2) & 31);
            if address < base + bytes && base < address.saturating_add(size) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn union(mut ranges: Vec<Span>) -> Vec<Span> {
    ranges.sort_unstable();
    let mut out: Vec<Span> = vec![];
    for (lo, hi) in ranges {
        if let Some(last) = out.last_mut()
            && lo <= last.1
        {
            last.1 = last.1.max(hi);
        } else {
            out.push((lo, hi));
        }
    }
    out
}

// Limit backend hook count without widening the ranges recorded by Records.
// Joining the smallest gaps minimizes callbacks on unwatched addresses.
fn compact_hooks(ranges: Vec<Span>, maximum: usize) -> Vec<Span> {
    let ranges = union(ranges);
    if ranges.len() <= maximum {
        return ranges;
    }
    let mut gaps: Vec<_> = ranges
        .windows(2)
        .enumerate()
        .map(|(index, pair)| (pair[1].0 - pair[0].1, index))
        .collect();
    gaps.sort_unstable();
    let mut join = vec![false; gaps.len()];
    for &(_, index) in gaps.iter().take(ranges.len() - maximum) {
        join[index] = true;
    }
    let mut result = vec![ranges[0]];
    for (index, &(lo, hi)) in ranges.iter().enumerate().skip(1) {
        if join[index - 1] {
            result.last_mut().unwrap().1 = hi;
        } else {
            result.push((lo, hi));
        }
    }
    result
}
impl Board {
    pub fn transaction_watch_begin(&self, ranges: Vec<Span>, limit: usize) -> Result<(), String> {
        self.state
            .try_borrow_mut()
            .map_err(|_| "Bus transaction observation requires a paused board")?
            .bus
            .transaction_watch_begin(ranges, limit)
    }

    pub fn transaction_watch_end(&self) -> Result<super::bus::TransactionBatch, String> {
        self.state
            .try_borrow_mut()
            .map_err(|_| "Bus transaction observation requires a paused board")?
            .bus
            .transaction_watch_end()
    }

    pub fn transaction_watch_active(&self) -> Result<bool, String> {
        Ok(self
            .state
            .try_borrow()
            .map_err(|_| "Bus transaction observation requires a paused board")?
            .bus
            .transactions_active())
    }

    pub fn memory_watch_begin(
        &self,
        ranges: Vec<Span>,
        limit: usize,
        maps: Vec<MemoryMap>,
    ) -> Result<Box<MemoryWatch>, String> {
        self.memory_watch_begin_with_samples(ranges, limit, maps, vec![], vec![], None)
    }

    pub fn memory_watch_begin_with_samples(
        &self,
        ranges: Vec<Span>,
        limit: usize,
        maps: Vec<MemoryMap>,
        sample_addresses: Vec<u64>,
        sample_offsets: Vec<u64>,
        sample_bounds: Option<Span>,
    ) -> Result<Box<MemoryWatch>, String> {
        self.memory_watch_begin_with_reads(
            ranges,
            limit,
            maps,
            true,
            sample_addresses,
            sample_offsets,
            sample_bounds,
        )
    }

    /// Observe bounded CPU writes to physical memory, without observing reads.
    /// This is supported on AArch64 where a read/write hook would impose
    /// unnecessary overhead on polling loops.
    pub fn memory_write_watch_begin(
        &self,
        ranges: Vec<Span>,
        limit: usize,
        maps: Vec<MemoryMap>,
    ) -> Result<Box<MemoryWatch>, String> {
        self.memory_watch_begin_with_reads(ranges, limit, maps, false, vec![], vec![], None)
    }

    #[allow(clippy::too_many_arguments)]
    fn memory_watch_begin_with_reads(
        &self,
        ranges: Vec<Span>,
        limit: usize,
        maps: Vec<MemoryMap>,
        observe_reads: bool,
        sample_addresses: Vec<u64>,
        sample_offsets: Vec<u64>,
        sample_bounds: Option<Span>,
    ) -> Result<Box<MemoryWatch>, String> {
        if (!sample_addresses.is_empty() && sample_addresses.len() != self.cpus.len())
            || sample_offsets.len() > 4
            || (!sample_offsets.is_empty()
                && (sample_addresses.is_empty() || sample_bounds.is_none()))
            || sample_bounds.is_some_and(|(lo, hi)| lo >= hi || hi > 1 << 32)
        {
            return Err("Invalid per-core memory watch sample specification".into());
        }
        // A memory hook's bounds and the address it reports are physical: the
        // backend checks them after the processor's own MMU/MPU translation
        // (`cputlb.c` dispatches `UC_HOOK_MEM_*` with the translated page), so
        // one physical range covers every virtual alias, and a remap needs no
        // re-arming. AArch64's page-hook filter is disabled, so expose only a
        // write-only watch there to keep polling reads out of the callback.
        let incompatible = self.cpus.iter().enumerate().any(|(core, cpu)| {
            if matches!(cpu.model(), Model::CortexR5F | Model::CortexA7)
                || (cpu.model() == Model::ArmV8A && !observe_reads)
            {
                return false;
            }
            if observe_reads {
                return true;
            }
            let decoder_views = self.state.borrow().decoders.observation_maps(core);
            maps.iter().chain(&decoder_views).any(|map| {
                map.core == core
                    && ranges.iter().any(|&(lo, hi)| {
                        map.physical < hi && lo < map.physical.saturating_add(map.size as u64)
                    })
            })
        });
        if ranges.is_empty()
            || ranges.len() > 16384
            || limit == 0
            || limit > 1 << 22
            || ranges.iter().any(|&(lo, hi)| lo >= hi || hi > 1 << 32)
            || incompatible
        {
            return Err(if observe_reads {
                "Memory watch requires bounded physical ranges and R5F or A7 processors".into()
            } else {
                "Memory write watch requires bounded physical ranges and R5F, A7, or AArch64 processors".into()
            });
        }
        if self.preservation_active() {
            return Err("A preservation observation conflicts with memory watch".into());
        }
        let ranges = union(ranges);
        for &(lo, hi) in &ranges {
            let mut cursor = lo;
            while cursor < hi {
                let (base, backing) = self
                    .physical_memory
                    .regions()
                    .iter()
                    .find(|(base, b)| *base <= cursor && cursor < *base + b.len() as u64)
                    .ok_or("Memory watch range has no complete physical backing")?;
                cursor = hi.min(*base + backing.len() as u64);
            }
        }
        let records = Rc::new(RefCell::new(Records {
            ranges: ranges.clone(),
            limit,
            ..Default::default()
        }));
        let mut watch = Box::new(MemoryWatch {
            records: records.clone(),
            contexts: vec![],
            hooks: vec![],
        });
        for (core, cpu) in self.cpus.iter().enumerate() {
            let mut views = maps
                .iter()
                .filter(|m| m.core == core)
                .cloned()
                .collect::<Vec<_>>();
            views.extend(self.state.borrow().decoders.observation_maps(core));
            let mut spans = vec![];
            for map in &views {
                for &(lo, hi) in &ranges {
                    let start = lo.max(map.physical);
                    let end = hi.min(map.physical + map.size as u64);
                    if start < end {
                        spans.push((
                            (map.address + start - map.physical).saturating_sub(15),
                            map.address + end - map.physical,
                        ));
                    }
                }
            }
            watch.contexts.push(Box::new(MemoryContext {
                state: Rc::downgrade(&self.state),
                cpu: Rc::downgrade(cpu),
                records: records.clone(),
                maps: maps.iter().filter(|m| m.core == core).cloned().collect(),
                core,
                sample_address: sample_addresses.get(core).copied(),
                sample_offsets: sample_offsets.clone(),
                sample_bounds,
            }));
            let data = (&**watch.contexts.last().unwrap() as *const MemoryContext)
                .cast_mut()
                .cast();
            for (begin, end) in compact_hooks(spans, 256) {
                let mut hooks = vec![Hook::Memory {
                    callback: access,
                    data,
                    read: observe_reads,
                    write: true,
                    range: HookRange::Inclusive {
                        begin,
                        end: end - 1,
                    },
                }];
                // Instruction hooks compare the virtual program counter, which
                // equals the physical range on an MPU/R-profile core with no
                // MMU. An A-profile core observes every fetch once (below) and
                // translates it through its MMU, as data accesses arrive.
                if cpu.model() == Model::CortexR5F {
                    hooks.push(Hook::Instruction {
                        callback: fetch,
                        data,
                        range: HookRange::Inclusive {
                            begin,
                            end: end - 1,
                        },
                    });
                }
                for hook in hooks {
                    match unsafe { cpu.install_hook(hook) } {
                        Ok(id) => watch.hooks.push((core, id)),
                        Err(error) => {
                            self.memory_watch_end(&mut watch)?;
                            return Err(error);
                        }
                    }
                }
            }
            // A fetch is a read: a write-only watch records none, so code
            // running from a watched range does not fill its record bound.
            if cpu.model() == Model::CortexA7 && observe_reads {
                let hook = Hook::Instruction {
                    callback: translated_fetch,
                    data,
                    range: HookRange::All,
                };
                match unsafe { cpu.install_hook(hook) } {
                    Ok(id) => watch.hooks.push((core, id)),
                    Err(error) => {
                        self.memory_watch_end(&mut watch)?;
                        return Err(error);
                    }
                }
            }
        }
        self.physical_memory
            .observation
            .replace(Some(Rc::downgrade(&records)));
        Ok(watch)
    }
    pub fn memory_watch_end(&self, watch: &mut MemoryWatch) -> Result<(), String> {
        for (core, hook) in watch.hooks.drain(..) {
            self.cpus[core].remove_hook(hook)?;
        }
        self.physical_memory.observation.replace(None);
        Ok(())
    }
}

/// One architectural instruction entry in scheduler order.
#[derive(serde::Serialize)]
pub struct PcEntry {
    pub core: usize,
    pub pc: u64,
    pub size: u32,
}

#[derive(serde::Serialize)]
pub struct PcEntries {
    pub entries: Vec<PcEntry>,
    pub omitted: u64,
}

/// Bounded storage shared by instruction observers.
pub struct PcRecorder {
    limit: usize,
    records: PcEntries,
}

impl PcRecorder {
    pub fn new(limit: usize) -> Result<Self, String> {
        if limit == 0 || limit > 10_000_000 {
            return Err("PC trace needs a bound between 1 and 10000000 entries".into());
        }
        Ok(Self {
            limit,
            records: PcEntries {
                entries: Vec::new(),
                omitted: 0,
            },
        })
    }

    pub fn record(&mut self, core: usize, pc: u64, size: u32) {
        if self.records.entries.len() < self.limit {
            self.records.entries.push(PcEntry { core, pc, size });
        } else {
            self.records.omitted = self.records.omitted.saturating_add(1);
        }
    }

    pub fn take(&mut self) -> PcEntries {
        std::mem::replace(
            &mut self.records,
            PcEntries {
                entries: Vec::new(),
                omitted: 0,
            },
        )
    }
}

struct TraceHook {
    cpu: Weak<dyn Cpu>,
    hook: HookId,
    context: Box<TraceContext>,
}
struct TraceContext {
    core: usize,
    records: Rc<RefCell<PcRecorder>>,
}

/// Collect a bounded prefix of consecutive instruction entries. Hook ownership
/// is tied to this value. Dropping it releases the instrumentation.
pub struct PcTrace {
    records: Rc<RefCell<PcRecorder>>,
    hooks: Vec<TraceHook>,
}

unsafe fn trace_pc(pc: u64, size: u32, context: *mut c_void) {
    let context = unsafe { &*context.cast::<TraceContext>() };
    context.records.borrow_mut().record(context.core, pc, size);
}

impl PcTrace {
    pub fn take(mut self) -> PcEntries {
        self.detach();
        self.records.borrow_mut().take()
    }

    fn detach(&mut self) {
        for TraceHook { cpu, hook, context } in self.hooks.drain(..) {
            if cpu
                .upgrade()
                .is_some_and(|cpu| cpu.remove_hook(hook).is_err())
            {
                // The CPU still owns a callback pointing at this context.
                Box::leak(context);
            }
        }
    }
}

impl Drop for PcTrace {
    fn drop(&mut self) {
        self.detach();
    }
}

impl Board {
    pub fn trace_pcs(&self, limit: usize) -> Result<PcTrace, String> {
        if self.execution_policy() != fujimod_emulator_cpu::ExecutionPolicy::Exact {
            return Err("PC tracing requires exact execution policy".into());
        }
        let records = Rc::new(RefCell::new(PcRecorder::new(limit)?));
        let mut trace = PcTrace {
            records,
            hooks: Vec::new(),
        };
        for (core, cpu) in self.cpus.iter().enumerate() {
            let mut context = Box::new(TraceContext {
                core,
                records: trace.records.clone(),
            });
            let hook = unsafe {
                cpu.install_hook(Hook::Instruction {
                    callback: trace_pc,
                    data: (&mut *context as *mut TraceContext).cast(),
                    range: HookRange::All,
                })
            }?;
            trace.hooks.push(TraceHook {
                cpu: Rc::downgrade(cpu),
                hook,
                context,
            });
        }
        Ok(trace)
    }
}

/// Repeated entry observations stop before the selected instruction. Resume
/// executes that instruction once, even when it is itself a loop target.
pub(super) struct EntryPoints {
    addresses: RefCell<Vec<u64>>,
    /// The addresses requested with bit 0 set: Thumb entries, reported as requested.
    thumb: RefCell<Vec<u64>>,
    pause: Rc<Cell<bool>>,
    event: RefCell<Option<u64>>,
    skip: Cell<Option<u64>>,
}
impl EntryPoints {
    fn hit(&self, pc: u64) -> bool {
        if self.addresses.borrow().binary_search(&pc).is_err() {
            return false;
        }
        if self.skip.get() == Some(pc) {
            self.skip.set(None);
            return false;
        }
        let thumb = self.thumb.borrow().binary_search(&pc).is_ok();
        self.event.replace(Some(pc | u64::from(thumb)));
        self.skip.set(Some(pc));
        self.pause.set(true);
        true
    }
}
pub struct InstructionPoints {
    cpu: Weak<dyn Cpu>,
    entry: Rc<EntryPoints>,
    /// Installed hooks by address. A hook stays installed after its address
    /// leaves the active set, because removing and reinstalling it discards
    /// the translated code of its page both times.
    hooks: BTreeMap<u64, HookId>,
}
unsafe fn instruction(pc: u64, _: u32, data: *mut c_void) {
    let points = unsafe { &*data.cast::<InstructionPoints>() };
    if points.entry.hit(pc)
        && let Some(cpu) = points.cpu.upgrade()
    {
        let _ = cpu.stop_before_instruction();
    }
}
impl InstructionPoints {
    pub fn event(&self) -> Option<u64> {
        self.entry.event.borrow_mut().take()
    }
    /// `observed_pc` is the reported event, with bit 0 set for a Thumb entry.
    pub fn resume(&self, current_pc: u64, observed_pc: u64) {
        let observed_pc = observed_pc & !1;
        self.entry
            .skip
            .set((current_pc == observed_pc).then_some(observed_pc));
    }
}
impl super::State {
    pub(super) fn observe_entry(
        &mut self,
        core: usize,
        pc: u64,
        cpu: &dyn Cpu,
    ) -> Result<bool, String> {
        if self.entry_points[core].is_empty() {
            return Ok(false);
        }
        self.entry_points[core].retain(|entry| entry.strong_count() != 0);
        for entry in self.entry_points[core].iter().filter_map(Weak::upgrade) {
            if entry.hit(pc) {
                cpu.stop()?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}
impl Board {
    pub fn instruction_points_begin(
        &self,
        core: usize,
        addresses: Vec<u64>,
    ) -> Result<Box<InstructionPoints>, String> {
        self.cpu(core)?;
        let mut points = Box::new(InstructionPoints {
            cpu: Rc::downgrade(&self.cpus[core]),
            entry: Rc::new(EntryPoints {
                addresses: RefCell::new(vec![]),
                thumb: RefCell::new(vec![]),
                pause: self.host_pause.clone(),
                event: RefCell::new(None),
                skip: Cell::new(None),
            }),
            hooks: BTreeMap::new(),
        });
        if !self.cpu(core)?.features().instruction_progress {
            // These processors use the shared all-instruction callback. Check
            // there before architectural emulation and instruction accounting.
            self.state.borrow_mut().entry_points[core].push(Rc::downgrade(&points.entry));
        }
        if let Err(error) = self.instruction_points_update(core, &mut points, addresses) {
            self.instruction_points_end(core, &mut points)?;
            return Err(error);
        }
        Ok(points)
    }
    /// Replace the active addresses, installing hooks only for new ones. An
    /// address with bit 0 set is a Thumb entry in interworking form (a Thumb
    /// function pointer): it observes the instruction at the even address and
    /// its events keep bit 0.
    pub fn instruction_points_update(
        &self,
        core: usize,
        points: &mut InstructionPoints,
        mut addresses: Vec<u64>,
    ) -> Result<(), String> {
        let cpu = self.cpu(core)?;
        if addresses.len() > MAX_INSTRUCTION_POINTS {
            return Err("Instruction points require a bounded address set".into());
        }
        let mut thumb: Vec<u64> = addresses
            .iter()
            .filter(|pc| *pc & 1 != 0)
            .map(|pc| pc & !1)
            .collect();
        thumb.sort_unstable();
        thumb.dedup();
        for pc in &mut addresses {
            *pc &= !1;
        }
        addresses.sort_unstable();
        addresses.dedup();
        *points.entry.thumb.borrow_mut() = thumb;
        // A skip belongs to the stop it resumes from. Once its address leaves
        // the active set, or the host has moved the core elsewhere, it would
        // otherwise swallow that address's next hit.
        if let Some(pc) = points.entry.skip.get()
            && (addresses.binary_search(&pc).is_err()
                || self.read_register(core, Register::Pc)? != pc)
        {
            points.entry.skip.set(None);
        }
        *points.entry.addresses.borrow_mut() = addresses.clone();
        if !cpu.features().instruction_progress {
            return Ok(());
        }
        let added = addresses
            .iter()
            .filter(|pc| !points.hooks.contains_key(pc))
            .count();
        if points.hooks.len() + added > MAX_INSTRUCTION_POINTS {
            let inactive = points
                .hooks
                .keys()
                .filter(|pc| addresses.binary_search(pc).is_err())
                .copied()
                .collect::<Vec<_>>();
            for pc in inactive {
                if let Some(hook) = points.hooks.remove(&pc) {
                    cpu.remove_hook(hook)?;
                }
            }
        }
        let data = (&*points as *const InstructionPoints).cast_mut().cast();
        for pc in addresses {
            if points.hooks.contains_key(&pc) {
                continue;
            }
            let hook = unsafe {
                cpu.install_hook(Hook::Instruction {
                    callback: instruction,
                    data,
                    range: HookRange::Inclusive { begin: pc, end: pc },
                })
            }?;
            points.hooks.insert(pc, hook);
        }
        Ok(())
    }
    pub fn instruction_points_end(
        &self,
        core: usize,
        points: &mut InstructionPoints,
    ) -> Result<(), String> {
        self.cpu(core)?;
        self.state.borrow_mut().entry_points[core].retain(|entry| {
            entry
                .upgrade()
                .is_some_and(|entry| !Rc::ptr_eq(&entry, &points.entry))
        });
        for hook in std::mem::take(&mut points.hooks).into_values() {
            self.cpu(core)?.remove_hook(hook)?;
        }
        Ok(())
    }
}

pub struct FunctionWatch {
    pub recorder: Rc<RefCell<calls::Recorder>>,
    // Native hooks hold raw pointers into each box; boxing keeps them stable as the Vec grows.
    #[allow(clippy::vec_box)]
    contexts: Vec<Box<FunctionContext>>,
    pub range_counts: Option<Rc<RefCell<ranges::RangeCounts>>>,
    hooks: Vec<(usize, HookId)>,
}
struct FunctionContext {
    state: Weak<RefCell<State>>,
    cpu: Weak<dyn Cpu>,
    recorder: Rc<RefCell<calls::Recorder>>,
    maps: Vec<MemoryMap>,
    core: usize,
    last: Cell<Option<(u64, u64)>>,
    range_last: Cell<Option<(u64, u64)>>,
    range_counts: Option<Rc<RefCell<ranges::RangeCounts>>>,
    error: RefCell<Option<String>>,
}
impl FunctionContext {
    fn observe(&self, pc: u64) -> Result<(), String> {
        let (Some(state), Some(cpu)) = (self.state.upgrade(), self.cpu.upgrade()) else {
            return Ok(());
        };
        let state = state.borrow();
        let canonical = |address: u64| {
            // Explicit instruction addresses also cover ROM shadows and
            // CPU-private views. Only resolve an alias when the raw address
            // itself is not selected by this observer.
            if self.recorder.borrow().watches(address) {
                return address;
            }
            state
                .decoders
                .observed_physical(self.core, address, 1)
                .or_else(|| {
                    self.maps
                        .iter()
                        .find(|m| m.address <= address && address < m.address + m.size as u64)
                        .map(|m| m.physical + address - m.address)
                })
                .unwrap_or(address)
        };
        let address = canonical(pc);
        if !self.recorder.borrow().watches(address) {
            return Ok(());
        }
        let extra = cpu
            .instruction_progress()
            .ok_or("function watch requires exact CPU progress")?
            .saturating_sub(state.accounted[self.core]);
        let instructions = state
            .total_instructions()?
            .checked_add(extra)
            .ok_or("function watch instruction overflow")?;
        // A host point can stop and resume this same instruction. Capture its
        // original registers once, before any explicit discovery substitution.
        if self.last.replace(Some((pc, instructions))) == Some((pc, instructions)) {
            return Ok(());
        }
        let mut registers = [0; 16];
        for (index, register) in registers.iter_mut().take(15).enumerate() {
            *register = scalar(&*cpu, arm::CORE[index])? as u32;
        }
        registers[15] = scalar(&*cpu, Register::Pstate)? as u32;
        let resume_pc = canonical(u64::from(registers[14]) & !1);
        self.recorder
            .borrow_mut()
            .observe(self.core, address, instructions, registers, resume_pc);
        Ok(())
    }
}
unsafe fn function_with_ranges(pc: u64, size: u32, data: *mut c_void) {
    let context = unsafe { &*data.cast::<FunctionContext>() };
    let result = (|| -> Result<(), String> {
        let (Some(state), Some(cpu)) = (context.state.upgrade(), context.cpu.upgrade()) else {
            return Ok(());
        };
        let state = state.borrow();
        let extra = cpu
            .instruction_progress()
            .ok_or("function watch requires exact CPU progress")?
            .saturating_sub(state.accounted[context.core]);
        let instructions = state
            .total_instructions()?
            .checked_add(extra)
            .ok_or("function watch instruction overflow")?;
        if context.range_last.replace(Some((pc, instructions))) != Some((pc, instructions)) {
            context
                .range_counts
                .as_ref()
                .unwrap()
                .borrow_mut()
                .observe(context.core, pc);
        }
        Ok(())
    })();
    if let Err(error) = result {
        context.error.borrow_mut().get_or_insert(error);
    }
    unsafe { function(pc, size, data) };
}
unsafe fn function(pc: u64, _: u32, data: *mut c_void) {
    let context = unsafe { &*data.cast::<FunctionContext>() };
    if let Err(error) = context.observe(pc) {
        context.error.borrow_mut().get_or_insert(error);
    }
}
impl FunctionWatch {
    pub fn is_live(&self) -> bool {
        self.contexts
            .iter()
            .all(|context| context.cpu.upgrade().is_some())
    }

    pub fn check(&self) -> Result<(), String> {
        for context in &self.contexts {
            if let Some(error) = &*context.error.borrow() {
                return Err(error.clone());
            }
        }
        Ok(())
    }
}
impl Board {
    pub fn function_watch_begin(
        &self,
        recorder: calls::Recorder,
        maps: Vec<MemoryMap>,
        ranges: Option<Vec<(u64, u64)>>,
    ) -> Result<Box<FunctionWatch>, String> {
        let range_counts = ranges
            .map(|ranges| {
                ranges::RangeCounts::new(ranges, self.cpus.len())
                    .map(|counts| Rc::new(RefCell::new(counts)))
            })
            .transpose()?;
        let recorder = Rc::new(RefCell::new(recorder));
        let mut watch = Box::new(FunctionWatch {
            recorder: recorder.clone(),
            range_counts: range_counts.clone(),
            contexts: vec![],
            hooks: vec![],
        });
        for (core, cpu) in self.cpus.iter().enumerate() {
            // Watched entries are program-counter addresses; an A-profile
            // core matches them before its MMU translation.
            if !matches!(cpu.model(), Model::CortexR5F | Model::CortexA7) {
                self.function_watch_end(&mut watch)?;
                return Err("Function watch requires ARMv7 R- or A-profile processors".into());
            }
            watch.contexts.push(Box::new(FunctionContext {
                state: Rc::downgrade(&self.state),
                cpu: Rc::downgrade(cpu),
                recorder: recorder.clone(),
                maps: maps.iter().filter(|m| m.core == core).cloned().collect(),
                core,
                last: Cell::new(None),
                range_last: Cell::new(None),
                range_counts: range_counts.clone(),
                error: RefCell::new(None),
            }));
            let data = (&**watch.contexts.last().unwrap() as *const FunctionContext)
                .cast_mut()
                .cast();
            match unsafe {
                cpu.install_hook(Hook::Instruction {
                    callback: if range_counts.is_some() {
                        function_with_ranges
                    } else {
                        function
                    },
                    data,
                    range: HookRange::All,
                })
            } {
                Ok(id) => watch.hooks.push((core, id)),
                Err(error) => {
                    self.function_watch_end(&mut watch)?;
                    return Err(error);
                }
            }
        }
        Ok(watch)
    }
    pub fn function_watch_end(&self, watch: &mut FunctionWatch) -> Result<(), String> {
        for (core, hook) in watch.hooks.drain(..) {
            self.cpus[core].remove_hook(hook)?;
        }
        Ok(())
    }
}
