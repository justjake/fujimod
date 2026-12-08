//! Proven RAM spin waits of AArch64 processors in ordered slices.
//!
//! Ordered slices run one processor at a time, so a store a peer makes
//! reaches a processor spinning on RAM only when that processor runs again.
//! A peer that leaves a wait and reuses its flags within its own slice can
//! hide them from the spinning processor for good: a reused barrier then
//! strands the processors that had not yet looked, although on hardware they
//! see the flags within nanoseconds.
//!
//! When a processor's slice ends in a spin that `a64_spin::walk` proves (pure
//! instructions and RAM reads only, back in a state it was already in), the
//! processor is held:
//!
//! - its turns account the entries it would execute, without running it;
//! - the board watches the RAM the spin reads;
//! - a processor store or DMA write there walks it again from its own
//!   position with the new memory, as it would observe that memory if it ran
//!   next. It either leaves, and the entries of that walk are accounted at
//!   its next turn, or it is held in its new spin.
//!
//! An interrupt pin and the end of every run resume a held processor at its
//! exact state. No firmware address, function identity or software structure
//! takes part.
use super::*;
use fujimod_emulator_cpu::a64_spin::{self, Spin, Walk};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

#[cfg(test)]
mod tests;

/// Longest walk, in entries, that proves a spin or follows one out.
const WALK: usize = 128;

/// Instruction words read ahead of a slice's end to find a branch before a
/// walk is worth its cost.
const AHEAD: usize = 32;

/// A held processor.
pub(super) struct Held {
    spin: Spin,
    /// The processor's entry count at the walk's first state.
    entered: u64,
    /// Physical (address, end) of every read the walk made.
    reads: Vec<(u64, u64)>,
    /// PSTATE bits other than NZCV, which a spin does not change.
    pstate: u64,
}

/// State of held spins. Every run ends with no processor held, so only the
/// debt is board state, which a keyframe saves.
pub(super) struct Spins {
    held: Vec<Option<Held>>,
    /// A write reached a held processor's reads; it is walked again before
    /// any other write can land.
    woken: Vec<bool>,
    /// Entries a processor executed in a walk out of a spin, accounted at
    /// its next turn.
    debt: Vec<u64>,
    enabled: bool,
    counters: Vec<BTreeMap<&'static str, u64>>,
}

impl Spins {
    pub(super) fn new(cores: usize) -> Self {
        Self {
            held: (0..cores).map(|_| None).collect(),
            woken: vec![false; cores],
            debt: vec![0; cores],
            enabled: true,
            counters: vec![BTreeMap::new(); cores],
        }
    }
    pub(super) fn any_held(&self) -> bool {
        self.held.iter().any(Option::is_some)
    }
    pub(super) fn debt(&self) -> &[u64] {
        &self.debt
    }
    /// Refuse saved accounting for another processor count.
    pub(super) fn validate_debt(&self, debt: &[u64]) -> Result<(), String> {
        if debt.len() != self.debt.len() {
            return Err(format!(
                "keyframe spin debt covers {} processors, the board has {}",
                debt.len(),
                self.debt.len()
            ));
        }
        Ok(())
    }
    pub(super) fn restore_debt(&mut self, debt: &[u64]) -> Result<(), String> {
        self.validate_debt(debt)?;
        self.debt.copy_from_slice(debt);
        Ok(())
    }
    pub(super) fn counters(&self, core: usize) -> &BTreeMap<&'static str, u64> {
        &self.counters[core]
    }
    /// Entries each processor still owes from a walk out of a spin.
    pub(super) fn debt(&self) -> &[u64] {
        &self.debt
    }
    /// Take the debts of a saved board boundary. Neither the boundary nor
    /// the board it restores holds a processor (`checkpoint_boundary`).
    pub(super) fn restore_debt(&mut self, debt: &[u64]) -> Result<(), String> {
        if self.any_held() || self.woken.contains(&true) {
            return Err("spin debt restored while a processor is held".into());
        }
        if debt.len() != self.debt.len() {
            return Err("keyframe spin debt does not match the board's processors".into());
        }
        self.debt.copy_from_slice(debt);
        Ok(())
    }
    fn count(&mut self, core: usize, name: &'static str, n: u64) {
        *self.counters[core].entry(name).or_default() += n;
    }
}

/// DMA and host writes into held reads, noted by memory and served by the
/// scheduler before the next processor store.
#[derive(Default)]
pub(super) struct DmaWatch {
    ranges: RefCell<Vec<(u64, u64)>>,
    written: Cell<bool>,
}

impl memory::Memory {
    /// Note a DMA or host write at bus address `address` that reaches a held
    /// processor's reads.
    pub(super) fn note_spin_transfer(&self, address: u64, len: usize) {
        if self.spin_watch.ranges.borrow().is_empty() {
            return;
        }
        let hit = self
            .physical_spans(address, len)
            .into_iter()
            .any(|(at, n)| {
                let end = at.saturating_add(n as u64);
                self.spin_watch
                    .ranges
                    .borrow()
                    .iter()
                    .any(|&(begin, finish)| at < finish && begin < end)
            });
        if hit {
            self.spin_watch.written.set(true);
        }
    }
}

/// What a processor's turn does after its held spin and debt are served.
pub(super) enum Turn {
    /// Run the processor for this many entries.
    Run(u64),
    /// The turn's entries were all accounted.
    Done,
}

fn state_of(cpu: &dyn Cpu) -> Result<(a64_spin::State, u64), String> {
    let mut state = a64_spin::State::default();
    for (n, x) in state.x.iter_mut().enumerate() {
        *x = scalar(cpu, Register::X(n as u8))?;
    }
    state.sp = scalar(cpu, Register::Sp)?;
    state.pc = scalar(cpu, Register::Pc)?;
    let pstate = scalar(cpu, Register::Pstate)?;
    state.nzcv = (pstate as u32) & 0xf000_0000;
    Ok((state, pstate & !0xf000_0000))
}

fn restore(cpu: &dyn Cpu, state: &a64_spin::State, pstate: u64) -> Result<(), String> {
    // A walk never writes SP, so only the general registers, flags and PC
    // can differ from the state the processor was held in.
    for (n, x) in state.x.iter().enumerate() {
        set(cpu, Register::X(n as u8), *x)?;
    }
    set(cpu, Register::Pstate, pstate | u64::from(state.nzcv))?;
    set(cpu, Register::Pc, state.pc)
}

/// Read `bytes` of RAM at `address` through `cpu`'s translation, noting the
/// physical range in `reads`.
fn read_ram(
    cpu: &dyn Cpu,
    memory: &memory::Memory,
    reads: &RefCell<Vec<(u64, u64)>>,
    address: u64,
    access: fujimod_emulator_cpu::Access,
    bytes: usize,
) -> Option<u64> {
    let physical = cpu.translate(address, access).ok()?;
    let mut value = [0; 8];
    memory.read_backing(physical, &mut value[..bytes]).ok()?;
    let range = (physical, physical.checked_add(bytes as u64)?);
    let mut reads = reads.borrow_mut();
    if !reads.contains(&range) {
        reads.push(range);
    }
    Some(u64::from_le_bytes(value))
}

/// Walk `cpu` from `start` against RAM, collecting the physical ranges of
/// every instruction and datum it read: a write to either changes the spin.
fn walk(cpu: &dyn Cpu, memory: &memory::Memory, start: a64_spin::State) -> (Walk, Vec<(u64, u64)>) {
    use fujimod_emulator_cpu::Access;
    let reads = RefCell::new(Vec::new());
    // A loop fetches the same few words every round.
    let mut words: Vec<(u64, u32)> = Vec::new();
    let mut fetch = |pc: u64| {
        if let Some(&(_, word)) = words.iter().find(|(at, _)| *at == pc) {
            return Some(word);
        }
        let word = read_ram(cpu, memory, &reads, pc, Access::Fetch, 4)? as u32;
        words.push((pc, word));
        Some(word)
    };
    let mut load = |address: u64, bytes: u8| {
        read_ram(
            cpu,
            memory,
            &reads,
            address,
            Access::Read,
            usize::from(bytes),
        )
    };
    let outcome = a64_spin::walk(start, &mut fetch, &mut load, WALK);
    (outcome, reads.into_inner())
}

impl State {
    fn spin_ranges_changed(&self) {
        let ranges = self
            .spins
            .held
            .iter()
            .flatten()
            .flat_map(|held| held.reads.iter().copied())
            .collect();
        *self.memory.spin_watch.ranges.borrow_mut() = ranges;
    }
    /// Resume a held processor at its state at its current entry count.
    fn spin_resume(&mut self, cpu: &dyn Cpu, core: usize) -> Result<(), String> {
        let Some(held) = self.spins.held[core].take() else {
            return Ok(());
        };
        self.spins.woken[core] = false;
        let entries = self.instructions[core]
            .checked_sub(held.entered)
            .ok_or("held processor entry count moved backward")?;
        restore(cpu, &held.spin.state_after(entries), held.pstate)?;
        self.spins.count(core, "loop_spin_resumes", 1);
        self.spin_ranges_changed();
        Ok(())
    }
    /// Walk every woken processor again with the memory as it is now.
    pub(super) fn spin_serve(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        if self.memory.spin_watch.written.take() {
            for core in 0..self.spins.held.len() {
                if self.spins.held[core].is_some() {
                    self.spins.woken[core] = true;
                }
            }
        }
        if !self.spins.woken.contains(&true) {
            return Ok(());
        }
        for core in 0..self.spins.held.len() {
            if !std::mem::take(&mut self.spins.woken[core]) {
                continue;
            }
            let Some(held) = self.spins.held[core].take() else {
                continue;
            };
            let cpu = &*cpus[core];
            let entries = self.instructions[core]
                .checked_sub(held.entered)
                .ok_or("held processor entry count moved backward")?;
            let at = held.spin.state_after(entries);
            match walk(cpu, &self.memory, at) {
                (Walk::Spin(spin), reads) => {
                    self.spins.held[core] = Some(Held {
                        spin,
                        entered: self.instructions[core],
                        reads,
                        pstate: held.pstate,
                    });
                    self.spins.count(core, "loop_spin_rewalks", 1);
                }
                (Walk::Leaves { state, entries }, _) => {
                    restore(cpu, &state, held.pstate)?;
                    self.spins.debt[core] += entries;
                    self.spins.count(core, "loop_spin_wakes", 1);
                }
            }
        }
        self.spin_ranges_changed();
        Ok(())
    }
    /// A store by `writer` to physical `[address, address + size)`. Writes
    /// noted earlier have landed by now: serve them first, then note this
    /// one if it reaches a held processor's reads.
    pub(super) fn spin_store(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        writer: usize,
        address: u64,
        size: usize,
    ) -> Result<(), String> {
        if !self.spins.any_held() {
            return Ok(());
        }
        self.spin_serve(cpus)?;
        let end = address.saturating_add(size as u64);
        for core in 0..self.spins.held.len() {
            if core == writer {
                continue;
            }
            if let Some(held) = &self.spins.held[core]
                && held
                    .reads
                    .iter()
                    .any(|&(begin, finish)| address < finish && begin < end)
            {
                self.spins.woken[core] = true;
            }
        }
        Ok(())
    }
    /// Serve a processor's turn of `budget` entries: account a held spin or
    /// a debt instead of running it.
    pub(super) fn spin_turn(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        core: usize,
        budget: u64,
    ) -> Result<Turn, String> {
        self.spin_serve(cpus)?;
        if self.spins.held[core].is_some() {
            if self.pins[core] != (false, false) {
                // The processor takes an interrupt or keeps spinning masked;
                // either way it runs.
                self.spin_resume(&*cpus[core], core)?;
            } else {
                self.account(core, budget)?;
                self.instructions[core] = self.instructions[core]
                    .checked_add(budget)
                    .ok_or("instruction counter overflow")?;
                self.spins
                    .count(core, "loop_spin_held_instructions", budget);
                return Ok(Turn::Done);
            }
        }
        let pay = self.spins.debt[core].min(budget);
        if pay != 0 {
            self.spins.debt[core] -= pay;
            self.account(core, pay)?;
            self.instructions[core] = self.instructions[core]
                .checked_add(pay)
                .ok_or("instruction counter overflow")?;
        }
        Ok(if pay == budget {
            Turn::Done
        } else {
            Turn::Run(budget - pay)
        })
    }
    /// Resume every held processor and account what debt the frontier
    /// allows, so a run never ends with a processor held.
    pub(super) fn spin_settle(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        self.spin_serve(cpus)?;
        for core in 0..self.spins.held.len() {
            self.spin_resume(&*cpus[core], core)?;
            let debt = self.spins.debt[core];
            if debt != 0 {
                let room = self
                    .timeline
                    .processor_budget(core, debt, self.clock_limit)?;
                self.spins.debt[core] -= room;
                self.account(core, room)?;
                self.instructions[core] = self.instructions[core]
                    .checked_add(room)
                    .ok_or("instruction counter overflow")?;
            }
        }
        Ok(())
    }
}

impl Board {
    /// Hold proven spins (the default), or always run them, which is how
    /// tests compare held spins with execution without them.
    pub fn set_spin_waits(&self, enabled: bool) {
        self.state.borrow_mut().spins.enabled = enabled;
    }
    /// After a processor's slice ran its whole budget: hold it if it ends in
    /// a proven RAM spin while a peer can still write.
    pub(super) fn spin_hold(&self, core: usize, ran_budget: bool) -> Result<(), String> {
        // The run's polling option also governs scheduler-level RAM spins.
        // Its checkpointed value must disable every polling fast-forward.
        if !self.poll_loops.get() {
            return Ok(());
        }
        let cpu = &*self.cpus[core];
        if cpu.model() != fujimod_emulator_cpu::Model::ArmV8A {
            return Ok(());
        }
        let mut s = self.state.borrow_mut();
        if !s.spins.enabled
            || !ran_budget
            || s.parallel.is_some()
            || s.spins.held[core].is_some()
            || s.spins.debt[core] != 0
            || !s.released[core]
            || s.waiting[core]
            || s.pins[core] != (false, false)
            || s.error.is_some()
            || !s.runnable_peer(core)
            || s.memory.watching_writes()
            || self.isolated_core.get().is_some()
            || self.isolated_caller.get()
        {
            return Ok(());
        }
        // Every peer's stores must reach the watch.
        let hooked = (0..self.cpus.len()).all(|peer| {
            peer == core
                || self.store_hooks[peer].is_some()
                || self.store_hooks_on_demand[peer].is_some()
        });
        if !hooked {
            return Ok(());
        }
        // Straight-line code that leaves the model before a branch cannot
        // spin; most slices end in such code, and this costs no registers.
        let pc = scalar(cpu, Register::Pc)?;
        let mut fetch = |address: u64| {
            let physical = cpu
                .translate(address, fujimod_emulator_cpu::Access::Fetch)
                .ok()?;
            let mut word = [0; 4];
            s.memory.read_backing(physical, &mut word).ok()?;
            Some(u32::from_le_bytes(word))
        };
        if !a64_spin::may_spin(pc, &mut fetch, AHEAD) {
            return Ok(());
        }
        let (start, pstate) = state_of(cpu)?;
        // AArch64 state only: PSTATE.nRW is bit 4.
        if pstate & 0x10 != 0 {
            return Ok(());
        }
        s.spins.count(core, "loop_spin_walks", 1);
        let (Walk::Spin(spin), reads) = walk(cpu, &s.memory, start) else {
            return Ok(());
        };
        s.spins.held[core] = Some(Held {
            spin,
            entered: s.instructions[core],
            reads,
            pstate,
        });
        s.spins.count(core, "loop_spin_holds", 1);
        s.spin_ranges_changed();
        Ok(())
    }
}
