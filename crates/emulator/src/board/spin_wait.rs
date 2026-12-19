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
//!
//! Concurrent windows hold processors the same way, with two differences.
//! A processor that stopped in a proven spin keeps its state across window
//! boundaries instead of being started again, and its reads are watched
//! through the backend, which stops any peer before a store to them lands
//! (`Cpu::watch_stores_of_peers`): no peer can complete a store the held
//! processor has not been walked for. The processor that made the store has
//! stopped and every processor is parked when the walk repeats, so the
//! holder either leaves the spin or is held again before any further peer
//! store. A peer that left a wait and reuses its flags no longer strands a
//! processor that a window boundary, a late start or a descheduled host
//! thread kept from reading them in time.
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
    /// Held between concurrent windows: the backend watches its reads, so
    /// `watched` lists the host backing ranges of `reads`.
    window: bool,
    watched: Vec<(usize, usize)>,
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
    /// The backend's store watch differs from the held processors' reads.
    watch_stale: bool,
    /// The backend watches stores to some ranges.
    watching: bool,
    /// The entries executed by processors whose stores the backend cannot
    /// report, when the first processor was held between windows.
    unobserved: u64,
}

impl Spins {
    pub(super) fn new(cores: usize) -> Self {
        Self {
            held: (0..cores).map(|_| None).collect(),
            woken: vec![false; cores],
            debt: vec![0; cores],
            enabled: true,
            counters: vec![BTreeMap::new(); cores],
            watch_stale: false,
            watching: false,
            unobserved: 0,
        }
    }
    pub(super) fn is_held(&self, core: usize) -> bool {
        self.held[core].is_some()
    }
    pub(super) fn any_held(&self) -> bool {
        self.held.iter().any(Option::is_some)
    }
    /// Held in ordered slices, whose stores the store hooks report.
    pub(super) fn any_ordered_held(&self) -> bool {
        self.held.iter().flatten().any(|held| !held.window)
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

/// Translations a walk made: (virtual page, access, physical page). A walk
/// repeats the same few pages every round, and a backend may translate
/// through its processor's own thread.
type Translations = RefCell<Vec<(u64, fujimod_emulator_cpu::Access, u64)>>;

/// Translate `address` for `access`, remembering the page's translation.
fn translate_cached(
    cpu: &dyn Cpu,
    translations: &Translations,
    address: u64,
    access: fujimod_emulator_cpu::Access,
) -> Option<u64> {
    const PAGE: u64 = 0x1000;
    let page = address & !(PAGE - 1);
    let cached = translations
        .borrow()
        .iter()
        .find(|(at, kind, _)| *at == page && *kind == access)
        .map(|&(_, _, physical)| physical);
    Some(match cached {
        Some(physical) => physical + (address - page),
        None => {
            let physical = cpu.translate(address, access).ok()?;
            translations
                .borrow_mut()
                .push((page, access, physical - (address - page)));
            physical
        }
    })
}

/// Read `bytes` of RAM at `address` through `cpu`'s translation, noting the
/// physical range in `reads`.
fn read_ram(
    cpu: &dyn Cpu,
    memory: &memory::Memory,
    reads: &RefCell<Vec<(u64, u64)>>,
    translations: &Translations,
    address: u64,
    access: fujimod_emulator_cpu::Access,
    bytes: usize,
) -> Option<u64> {
    let physical = translate_cached(cpu, translations, address, access)?;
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
    let translations = RefCell::new(Vec::new());
    // A loop fetches the same few words every round.
    let mut words: Vec<(u64, u32)> = Vec::new();
    let mut fetch = |pc: u64| {
        if let Some(&(_, word)) = words.iter().find(|(at, _)| *at == pc) {
            return Some(word);
        }
        let word = read_ram(cpu, memory, &reads, &translations, pc, Access::Fetch, 4)? as u32;
        words.push((pc, word));
        Some(word)
    };
    let mut load = |address: u64, bytes: u8| {
        read_ram(
            cpu,
            memory,
            &reads,
            &translations,
            address,
            Access::Read,
            usize::from(bytes),
        )
    };
    let outcome = a64_spin::walk(start, &mut fetch, &mut load, WALK);
    (outcome, reads.into_inner())
}

/// The host backing ranges of physical `reads`, merged where they touch.
fn backing_ranges(
    memory: &memory::Memory,
    reads: &[(u64, u64)],
) -> Result<Vec<(usize, usize)>, String> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &(begin, end) in reads {
        for (_, pointer, bytes) in memory.backing_chunks(begin, (end - begin) as usize)? {
            ranges.push((pointer.as_ptr() as usize, bytes));
        }
    }
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, bytes) in ranges {
        match merged.last_mut() {
            Some((last, length)) if start <= *last + *length => {
                *length = (*length).max(start + bytes - *last);
            }
            _ => merged.push((start, bytes)),
        }
    }
    Ok(merged)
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
        self.spins.watch_stale |= held.window;
        self.spin_ranges_changed();
        Ok(())
    }
    /// The processor that reports the VM's peer stores, if any.
    fn store_watcher<'a>(&self, cpus: &'a [Rc<dyn Cpu>]) -> Option<&'a dyn Cpu> {
        cpus.iter()
            .map(|cpu| &**cpu)
            .find(|cpu| cpu.features().peer_store_watch)
    }
    /// Install the backend's store watch for the processors held between
    /// windows. Every processor must be parked; elsewhere the watch stays as
    /// it is, which can only trap more stores than needed.
    fn spin_window_watch(&mut self, cpus: &[Rc<dyn Cpu>], parked: bool) -> Result<(), String> {
        if !parked || !(self.spins.watch_stale || self.spins.watching && !self.spins.any_held()) {
            return Ok(());
        }
        let mut ranges: Vec<(usize, usize)> = self
            .spins
            .held
            .iter()
            .flatten()
            .filter(|held| held.window)
            .flat_map(|held| held.watched.iter().copied())
            .collect();
        ranges.sort_unstable();
        let Some(watcher) = self.store_watcher(cpus) else {
            return Ok(());
        };
        // The ranges are the board's guest backing, which outlives the watch:
        // every one is removed before the run ends.
        unsafe { watcher.watch_stores_of_peers(&ranges) }?;
        self.spins.watching = !ranges.is_empty();
        self.spins.watch_stale = false;
        Ok(())
    }
    /// Walk processors held between windows again after stores that landed
    /// while every processor was parked: the backend's trapped stores and
    /// DMA noted by memory.
    fn spin_window_hits(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        if !self.spins.any_held() {
            return Ok(());
        }
        if self.spins.watching
            && let Some(watcher) = self.store_watcher(cpus)
        {
            let hits = watcher.take_peer_store_hits();
            if !hits.is_empty() {
                for core in 0..self.spins.held.len() {
                    let Some(held) = &self.spins.held[core] else {
                        continue;
                    };
                    if held.window
                        && held.watched.iter().any(|&(start, bytes)| {
                            hits.iter()
                                .any(|&(at, n)| start < at + n && at < start + bytes)
                        })
                    {
                        self.spins.woken[core] = true;
                        self.spins.count(core, "loop_spin_window_traps", 1);
                    }
                }
            }
        }
        self.spin_serve(cpus)
    }
    /// Entries executed so far by processors whose stores the backend cannot
    /// report to a held processor's watch.
    fn unobserved_work(&self, cpus: &[Rc<dyn Cpu>]) -> u64 {
        cpus.iter()
            .enumerate()
            .filter(|(_, cpu)| !cpu.features().peer_store_watch)
            .map(|(core, _)| self.instructions[core])
            .fold(0, u64::wrapping_add)
    }
    /// At a concurrent window's start, every processor parked: a held
    /// processor with an interrupt it can take runs this window; the others
    /// account the window's entries without running, and a processor that
    /// left its spin pays the entries of its walk out of it.
    pub(super) fn spin_window_begin(&mut self, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        if !self.spins.any_held() && self.spins.debt.iter().all(|&debt| debt == 0) {
            return Ok(());
        }
        self.spin_window_hits(cpus)?;
        // A processor the backend does not watch has run since the first
        // hold, so one of its stores may have reached a held processor's
        // reads unseen: every held processor runs this window and reads them.
        let unobserved = self.unobserved_work(cpus) != self.spins.unobserved;
        for core in 0..cpus.len() {
            if unobserved
                && self.spins.held[core]
                    .as_ref()
                    .is_some_and(|held| held.window)
            {
                self.spin_resume(&*cpus[core], core)?;
                self.spins.count(core, "loop_spin_unobserved_resumes", 1);
            }
            let interrupted = match &self.spins.held[core] {
                // Pins the processor takes end the spin besides the RAM it
                // reads.
                Some(held) => Some(self.interrupt_deliverable(core, held.pstate)?),
                None => None,
            };
            if let Some(interrupted) = interrupted {
                if interrupted {
                    self.spin_resume(&*cpus[core], core)?;
                    self.spins.count(core, "loop_spin_interrupt_resumes", 1);
                } else {
                    let room = self.parallel.as_ref().ok_or("no window epoch")?.room(core);
                    self.account_interactive(core, room)?;
                    self.instructions[core] = self.instructions[core]
                        .checked_add(room)
                        .ok_or("instruction counter overflow")?;
                    self.spins.count(core, "loop_spin_held_instructions", room);
                    continue;
                }
            }
            let room = self.parallel.as_ref().ok_or("no window epoch")?.room(core);
            let pay = self.spins.debt[core].min(room);
            if pay != 0 {
                self.spins.debt[core] -= pay;
                self.account_interactive(core, pay)?;
                self.instructions[core] = self.instructions[core]
                    .checked_add(pay)
                    .ok_or("instruction counter overflow")?;
            }
        }
        self.spin_window_watch(cpus, true)
    }
    /// Whether `core`, stopped with its window's whole budget spent, can be
    /// held between windows. A peer whose stores the backend cannot report
    /// releases every hold at the next window it has run in.
    fn window_hold_possible(&self, cpus: &[Rc<dyn Cpu>], core: usize) -> bool {
        let Some(epoch) = self.parallel.as_ref() else {
            return false;
        };
        let cpu = &*cpus[core];
        self.spins.enabled
            && epoch.fixed_end.is_some()
            && epoch.room(core) == 0
            && cpu.model() == fujimod_emulator_cpu::Model::ArmV8A
            && cpu.features().peer_store_watch
            && self.released[core]
            && !self.waiting[core]
            && !self.spins.is_held(core)
            && self.spins.debt[core] == 0
            && self.error.is_none()
            && !self.memory.watching_writes()
            && self.runnable_peer(core)
    }
    /// Whether `core`, with `pstate`'s interrupt masks, takes an interrupt
    /// that is pending now. The timeline and the interrupt controller raise
    /// the pins whether or not the processor runs, so a held processor sees
    /// every interrupt it could have taken at its next window.
    fn interrupt_deliverable(&self, core: usize, pstate: u64) -> Result<bool, String> {
        let gic = match &self.interrupts {
            Some(g) => g.gic.pins(core)?,
            None => (false, false),
        };
        let (irq, fiq) = (self.pins[core].0 || gic.0, self.pins[core].1 || gic.1);
        Ok(irq && pstate & 0x80 == 0 || fiq && pstate & 0x40 == 0)
    }
    /// Walk `core` from its stop state: a proven spin only the RAM it reads
    /// or an interrupt it takes can end.
    fn window_spin_proof(
        &self,
        cpus: &[Rc<dyn Cpu>],
        core: usize,
    ) -> Result<Result<(Spin, Vec<(u64, u64)>, u64), &'static str>, String> {
        let cpu = &*cpus[core];
        let pc = scalar(cpu, Register::Pc)?;
        let translations = RefCell::new(Vec::new());
        let mut fetch = |address: u64| {
            let physical = translate_cached(
                cpu,
                &translations,
                address,
                fujimod_emulator_cpu::Access::Fetch,
            )?;
            let mut word = [0; 4];
            self.memory.read_backing(physical, &mut word).ok()?;
            Some(u32::from_le_bytes(word))
        };
        if !a64_spin::may_spin(pc, &mut fetch, AHEAD) {
            return Ok(Err("loop_spin_window_refused_straight_line"));
        }
        let pstate = scalar(cpu, Register::Pstate)?;
        // AArch64 state only: PSTATE.nRW is bit 4.
        if pstate & 0x10 != 0 {
            return Ok(Err("loop_spin_window_refused_aarch32"));
        }
        // An interrupt it takes now ends the spin.
        if self.interrupt_deliverable(core, pstate)? {
            return Ok(Err("loop_spin_window_refused_interrupt"));
        }
        let (start, pstate) = state_of(cpu)?;
        let (Walk::Spin(spin), reads) = walk(cpu, &self.memory, start) else {
            return Ok(Err("loop_spin_window_refused_not_a_spin"));
        };
        Ok(Ok((spin, reads, pstate)))
    }
    /// Walk every woken processors again with the memory as it is now.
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
                    let watched = if held.window {
                        backing_ranges(&self.memory, &reads)?
                    } else {
                        Vec::new()
                    };
                    if watched != held.watched {
                        self.spins.watch_stale = true;
                    }
                    self.spins.held[core] = Some(Held {
                        spin,
                        entered: self.instructions[core],
                        reads,
                        pstate: held.pstate,
                        window: held.window,
                        watched,
                    });
                    self.spins.count(core, "loop_spin_rewalks", 1);
                }
                (Walk::Leaves { state, entries }, _) => {
                    restore(cpu, &state, held.pstate)?;
                    self.spins.debt[core] += entries;
                    self.spins.count(core, "loop_spin_wakes", 1);
                    self.spins.watch_stale |= held.window;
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
            if self.pins[core] != (false, false)
                || self.spins.held[core]
                    .as_ref()
                    .is_some_and(|held| held.window)
            {
                // The processor takes an interrupt or keeps spinning masked;
                // either way it runs. A processor held between concurrent
                // windows runs too: ordered slices report no peer stores to
                // the backend's watch.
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
        self.spin_window_watch(cpus, true)
    }
}

impl Board {
    /// A concurrent window's processor just spent its whole budget while its
    /// peers still run: whether it stopped in a spin worth parking them for,
    /// so that they cannot leave and reuse the flags it has not read yet
    /// before its reads are watched.
    pub(super) fn spin_window_candidate(&self, state: &mut State, core: usize) -> bool {
        if self.isolated_core.get().is_some() || self.isolated_caller.get() {
            return false;
        }
        if !state.window_hold_possible(&self.cpus, core) {
            state.spins.count(core, "loop_spin_window_refused_state", 1);
            return false;
        }
        match state.window_spin_proof(&self.cpus, core) {
            Ok(Ok(_)) => true,
            Ok(Err(reason)) => {
                state.spins.count(core, reason, 1);
                false
            }
            Err(_) => false,
        }
    }
    /// Every processor parked: hold the processors that stopped in a proven
    /// spin with their window's budget spent, and walk the held ones again
    /// after the stores that stopped the window.
    pub(super) fn spin_window_evaluate(&self) -> Result<(), String> {
        let mut s = self.state.borrow_mut();
        s.spin_window_hits(&self.cpus)?;
        for core in 0..self.cpus.len() {
            if self.isolated_core.get().is_some()
                || self.isolated_caller.get()
                || !s.window_hold_possible(&self.cpus, core)
            {
                continue;
            }
            s.spins.count(core, "loop_spin_window_walks", 1);
            let Ok((spin, reads, pstate)) = s.window_spin_proof(&self.cpus, core)? else {
                continue;
            };
            let watched = backing_ranges(&s.memory, &reads)?;
            let entered = s.instructions[core];
            if !s.spins.held.iter().flatten().any(|held| held.window) {
                s.spins.unobserved = s.unobserved_work(&self.cpus);
            }
            s.spins.held[core] = Some(Held {
                spin,
                entered,
                reads,
                pstate,
                window: true,
                watched,
            });
            s.spins.watch_stale = true;
            s.spins.count(core, "loop_spin_window_holds", 1);
            s.spin_ranges_changed();
        }
        s.spin_window_watch(&self.cpus, true)
    }
    /// Hold proven spins (the default), or always run them, which is how
    /// tests compare held spins with execution without them.
    pub fn set_spin_waits(&self, enabled: bool) {
        self.state.borrow_mut().spins.enabled = enabled;
    }
    /// After a processor's slice ran its whole budget: hold it if it ends in
    /// a proven RAM spin while a peer can still write.
    pub(super) fn spin_hold(&self, core: usize, ran_budget: bool) -> Result<(), String> {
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
            window: false,
            watched: Vec::new(),
        });
        s.spins.count(core, "loop_spin_holds", 1);
        s.spin_ranges_changed();
        Ok(())
    }
}
