//! Concurrent CPU windows with owner-only device and memory barriers.
use super::*;
use fujimod_emulator_cpu::domain::DomainWait;
use fujimod_emulator_cpu::{Clock, ExecutionError, Fault, Model, RunStatus, RunToken};
use std::time::Instant;

#[cfg(test)]
mod tests;

// A cohort survives owner callbacks. Run tokens reset their progress counters,
// but callbacks do not grant a fast peer a new share of the host budget.
pub(super) struct Epoch {
    clock: Clock,
    limit: u64,
    boundary: fujimod_perf::EngineEndReason,
    progress: Vec<u64>,
    advanced: u64,
    /// The M-profile core the owner thread executes itself while its peers
    /// run on their own threads. Only the owner changes board state, so
    /// while it executes that core, pins and deadlines can be a fixed point.
    pub(super) inline: Option<usize>,
    /// The domain worker may service local deadlines while its core waits.
    pub(super) wait_domain: Option<usize>,
    pub(super) fixed_end: Option<u64>,
    fixed_clocks: Option<Vec<(Clock, u64)>>,
    pub(super) dma: Vec<(u64, u64, Vec<u8>)>,
}
impl Epoch {
    pub(super) fn new(
        cores: usize,
        clock: Clock,
        limit: u64,
        boundary: fujimod_perf::EngineEndReason,
    ) -> Self {
        Self {
            clock,
            limit,
            boundary,
            progress: vec![0; cores],
            advanced: 0,
            inline: None,
            wait_domain: None,
            fixed_end: None,
            fixed_clocks: None,
            dma: Vec::new(),
        }
    }
    pub(super) fn set_fixed_clocks(
        &mut self,
        end: u64,
        cap: u64,
        clocks: impl IntoIterator<Item = Clock>,
    ) -> Result<(), String> {
        self.fixed_clocks = Some(
            clocks
                .into_iter()
                .map(|clock| {
                    let budget = clock.ratio.budget(clock.now, clock.phase, end)?;
                    Ok((clock, budget.min(cap)))
                })
                .collect::<Result<Vec<_>, String>>()?,
        );
        self.fixed_end = Some(end);
        Ok(())
    }
    pub(super) fn constrain(
        &mut self,
        timeline: &Timeline,
        until: Option<u64>,
    ) -> Result<(), String> {
        let event = timeline.next_event();
        let event_budget = event
            .map(|event| {
                self.clock
                    .ratio
                    .budget(self.clock.now, self.clock.phase, event.at)
            })
            .transpose()?
            .unwrap_or(u64::MAX);
        let until_budget = until
            .map(|until| {
                self.clock
                    .ratio
                    .budget(self.clock.now, self.clock.phase, until)
            })
            .transpose()?
            .unwrap_or(u64::MAX);
        if event_budget <= self.limit && event_budget <= until_budget {
            self.boundary = match event.map(|event| event.target) {
                Some(
                    fujimod_emulator_cpu::timeline::Target::DeviceEvent(_)
                    | fujimod_emulator_cpu::timeline::Target::DeviceDeadline(_)
                    | fujimod_emulator_cpu::timeline::Target::DomainEvent,
                ) => fujimod_perf::EngineEndReason::DeviceDeadline,
                _ => fujimod_perf::EngineEndReason::OtherExit,
            };
        } else if until_budget <= self.limit {
            self.boundary = fujimod_perf::EngineEndReason::OtherExit;
        }
        self.limit = self.limit.min(event_budget.min(until_budget));
        Ok(())
    }
    /// Move a core that slept through part of a fixed window up to the
    /// furthest clock among its peers, so its next run starts when it woke.
    pub(super) fn catch_up(&mut self, core: usize) -> Result<(), String> {
        let mut target = 0;
        for peer in 0..self.progress.len() {
            if peer != core {
                target = target.max(self.clock(peer)?.now);
            }
        }
        let clock = self.clock(core)?;
        if target > clock.now {
            let skip = clock.ratio.budget(clock.now, clock.phase, target)?;
            self.progress[core] = self.progress[core].saturating_add(skip);
        }
        Ok(())
    }
    pub(super) fn room(&self, core: usize) -> u64 {
        self.fixed_clocks
            .as_ref()
            .map_or(self.limit, |clocks| clocks[core].1.min(self.limit))
            .saturating_sub(self.progress[core])
    }
    /// This segment's turn for `core`: at most `quantum` beyond the cohort's
    /// slowest core and within the epoch. A core already that far ahead sits
    /// the segment out. Peers pause whenever one core needs a callback, so a
    /// core whose host thread is descheduled can make no progress for many
    /// segments; without this bound its peers would run up to a whole epoch
    /// ahead of it, and firmware flag rendezvous do not survive that skew.
    pub(super) fn turn(&self, cohort: &[usize], core: usize, quantum: u64) -> u64 {
        let slowest = cohort
            .iter()
            .map(|&peer| self.progress[peer])
            .min()
            .unwrap_or(self.progress[core]);
        self.room(core).min(
            slowest
                .saturating_add(quantum)
                .saturating_sub(self.progress[core]),
        )
    }
    /// Whether the cohort runs another segment. It ends when its first core
    /// reaches the limit: a peer that executed less does not run on alone,
    /// because shared memory shows it every store the exhausted cores made
    /// while those cores cannot answer. A core that leaves a flag rendezvous
    /// and clears the flags for its next round would then strand a peer that
    /// set its flag but had not yet read the others, as firmware cross-core
    /// cache maintenance does. The shortfall is forfeited, as by a slower
    /// core; the next epoch starts every core together at the frontier.
    pub(super) fn open(&self, cores: &[usize]) -> bool {
        cores.iter().all(|&core| self.room(core) > 0)
    }
    pub(super) fn clock(&self, core: usize) -> Result<Clock, String> {
        self.fixed_clocks
            .as_ref()
            .map_or(self.clock, |clocks| clocks[core].0)
            .after(self.progress[core])
    }
    pub(super) fn frontier(&self) -> Result<u64, String> {
        if self.fixed_clocks.is_some() {
            let mut now = self.clock.now;
            for core in 0..self.progress.len() {
                now = now.max(self.clock(core)?.now);
            }
            return Ok(now);
        }
        Ok(self.clock.after(self.advanced)?.now)
    }

    pub(super) fn advance(&mut self, core: usize, delta: u64) -> Result<u64, String> {
        self.progress[core] = self.progress[core]
            .checked_add(delta)
            .ok_or("concurrent processor progress overflow")?;
        let furthest = self.progress.iter().copied().max().unwrap_or(0);
        let delta = furthest.saturating_sub(self.advanced);
        self.advanced = furthest;
        Ok(delta)
    }
}

struct Entry {
    core: usize,
    pc: u64,
    token: RunToken,
    start_instructions: u64,
    instruction_limit: u64,
    boundary: fujimod_perf::EngineEndReason,
    engine_run: fujimod_perf::EngineRunGuard,
    done: bool,
    pending: bool,
    watch_or_observer_stop: bool,
    interrupted_by_scheduler: bool,
    failed: bool,
    data_fault: bool,
    thumb_settled: bool,
    exit: Option<Exit>,
    idle_accounted: u64,
}

impl State {
    fn domain_can_wake(&self, core: usize, epoch: &Epoch, room: u64) -> Result<bool, String> {
        if room == 0 {
            return Ok(false);
        }
        let end = epoch.clock(core)?.after(room)?.now;
        let mut profile = self.mprofile[core]
            .as_ref()
            .ok_or("missing M-profile controller")?
            .lock();
        Ok(profile.pending()
            || profile.next_deadline()?.is_some_and(|at| at <= end)
            || self
                .domain
                .as_ref()
                .and_then(domain::Service::next_remote_deadline)
                .is_some_and(|at| at <= end))
    }

    pub(super) fn account_interactive(&mut self, core: usize, delta: u64) -> Result<(), String> {
        let epoch = self
            .parallel
            .as_mut()
            .ok_or("no concurrent execution epoch")?;
        let elapsed = epoch.advance(core, delta)?;
        if epoch.fixed_end.is_some() {
            return Ok(());
        }
        let boundary = self.timeline.ratio().budget(
            self.timeline.now(),
            self.timeline.phase(),
            self.clock_limit.unwrap_or(u64::MAX),
        )?;
        let elapsed = self.timeline.budget(elapsed.min(boundary))?;
        self.timeline.advance_instructions(elapsed)
    }
}

impl Entry {
    /// Whether this run's state requires every peer to pause now. A callback
    /// needs the owner, and a watch or host stop ends the segment. A core that
    /// only used up its turn does not: pausing its peers then would let a core
    /// whose host thread is descheduled forfeit every turn, so the others run
    /// up to a whole epoch ahead of it. Firmware rendezvous assume no core
    /// gets that far ahead. A core that leaves a flag rendezvous and clears
    /// the flags for its next round strands a peer that set its flag but has
    /// not yet read the others (XP5 cross-core cache maintenance).
    fn stops_peers(&self) -> bool {
        self.pending || self.ends_segment()
    }
    /// A failure, watch or host stop: every peer pauses and the segment ends.
    fn ends_segment(&self) -> bool {
        self.failed || (self.done && self.watch_or_observer_stop)
    }
}

impl Board {
    /// Every return joins started runs, including failures. A pending callback
    /// is a parked CPU, not permission to touch devices while a peer executes.
    pub(super) fn interactive_window(
        &mut self,
        cores: &[usize],
        instruction_limit: u64,
        quantum: usize,
        wait_domain: Option<usize>,
    ) -> Result<(), String> {
        let started = Instant::now();
        {
            let mut state = self.state.borrow_mut();
            // Window processors start together at the frontier.
            state.timeline.park(|_| false);
            let mut epoch = Epoch::new(
                self.cpus.len(),
                Clock {
                    now: state.timeline.now(),
                    phase: state.timeline.phase(),
                    ratio: state.timeline.ratio(),
                },
                instruction_limit,
                fujimod_perf::EngineEndReason::OtherExit,
            );
            epoch.inline = cores.iter().copied().find(|&core| {
                let cpu = &*self.cpus[core];
                !cpu.features().asynchronous_runs
                    || mprofile_batches(cpu) && !state.domain_thread(core)
            });
            epoch.wait_domain = wait_domain;
            state.parallel = Some(epoch);
            state.code_run = RunCode::Unknown;
        }
        let result = (|| {
            let mut state = self.state.borrow_mut();
            if wait_domain.is_some() {
                state.refresh_processors()?;
                state.refresh_domain_proxy()?;
            }
            let boundary =
                engine_run_boundary(&state.timeline, instruction_limit, state.clock_limit, 0)?;
            let budget = state.timeline.budget(instruction_limit)?;
            if budget == 0 {
                return Err("scheduler made no progress at a device deadline".into());
            }
            let epoch = state.parallel.as_mut().unwrap();
            epoch.limit = budget;
            epoch.boundary = boundary;
            drop(state);
            self.interactive_cohort(cores, quantum)
        })();
        let mut state = self.state.borrow_mut();
        state.active_slice = None;
        state.parallel = None;
        state.code_run = RunCode::Unknown;
        state.settled.clear();
        self.next_core.set((cores[0] + 1) % self.cpus.len());
        self.slice_left.set(0);
        drop(state);
        self.interactive_windows
            .set(self.interactive_windows.get().saturating_add(1));
        self.interactive_host_duration_ns.set(
            self.interactive_host_duration_ns
                .get()
                .saturating_add(started.elapsed().as_nanos()),
        );
        result
    }

    fn interactive_cohort(&mut self, cores: &[usize], quantum: usize) -> Result<(), String> {
        let mprofile = cores
            .iter()
            .copied()
            .find(|&core| self.cpus[core].model() == Model::CortexM4);
        let inline = self.state.borrow().parallel.as_ref().unwrap().inline;
        loop {
            let mut prepared = Vec::with_capacity(cores.len());
            {
                let mut state = self.state.borrow_mut();
                state.apply_memory(&self.cpus)?;
                state.refresh_processors()?;
                state.due(&self.cpus)?;
                state.push_pins(&self.cpus)?;
                if let Some(error) = state.error.take() {
                    return Err(error);
                }
                if self.host_pause.get()
                    || super::continuation::lock(&state.continuation).fired
                    || cores.iter().any(|&core| {
                        !state.released[core]
                            || (state.waiting[core] && !state.window_services_wait(core))
                    })
                    || (state.parallel.as_ref().unwrap().wait_domain.is_some()
                        && (0..self.cpus.len()).any(|core| {
                            state.released[core] && !state.waiting[core] && !cores.contains(&core)
                        }))
                {
                    return Ok(());
                }
                if !state.parallel.as_ref().unwrap().open(cores) {
                    return Ok(());
                }
            }
            let threaded = mprofile.filter(|&core| self.state.borrow().domain_thread(core));
            if let Some(core) = inline.or(threaded) {
                self.prepare_batched_mprofile(core)?;
                let result = self.paced_segment(cores, inline, threaded, quantum);
                let mut state = self.state.borrow_mut();
                state.end_code_slice(&*self.cpus[core], core);
                state.code_run = RunCode::Unknown;
                state.settled.clear();
                drop(state);
                result?;
                continue;
            }
            let (blocks, _thumb_slice) = if let Some(core) = mprofile {
                // Block mode drops the run's instruction limit, so the block
                // runner carries the turn's bound: the M-profile core must
                // not run ahead of a peer whose host thread is descheduled.
                let turn = self.state.borrow().parallel.as_ref().unwrap().turn(
                    cores,
                    core,
                    quantum as u64,
                );
                self.prepare_mprofile_segment(core, turn)?
            } else {
                (false, None)
            };
            {
                let mut state = self.state.borrow_mut();
                for &core in cores {
                    let room = state
                        .parallel
                        .as_ref()
                        .unwrap()
                        .turn(cores, core, quantum as u64);
                    if room == 0 {
                        continue;
                    }
                    let (pc, start_instructions, boundary, mut run) =
                        self.prepare_turn(&mut state, core, room)?;
                    if mprofile == Some(core) && blocks {
                        run.instructions = None;
                    }
                    prepared.push((core, pc, start_instructions, room, boundary, run));
                }
            }
            let result = self.interactive_segment(prepared, quantum, mprofile);
            if let Some(core) = mprofile {
                let mut state = self.state.borrow_mut();
                state.end_code_slice(&*self.cpus[core], core);
                state.code_run = RunCode::Unknown;
                state.settled.clear();
            }
            result?;
        }
    }

    /// Prepare one core's turn of `room` entries from its current state.
    fn prepare_turn(
        &self,
        state: &mut State,
        core: usize,
        room: u64,
    ) -> Result<(u64, u64, fujimod_perf::EngineEndReason, Run), String> {
        let epoch = state.parallel.as_ref().unwrap();
        let cpu = &self.cpus[core];
        if cpu.features().guest_clock {
            cpu.set_guest_clock(epoch.clock(core)?)?;
        }
        if state.domain_thread(core) {
            cpu.set_domain_anchor(Some(fujimod_emulator_cpu::domain::DomainAnchor {
                clock: epoch.clock(core)?,
                entries: 0,
                published: board_loop_window(state),
                wait: if epoch.wait_domain == Some(core) {
                    DomainWait::Advance {
                        asleep: state.waiting[core],
                    }
                } else {
                    DomainWait::Yield
                },
            }));
        }
        cpu.set_loop_window(false)?;
        let pc = scalar(&**cpu, Register::Pc)?;
        let begin = match cpu.model() {
            Model::CortexM4 => pc | 1,
            Model::CortexR5F | Model::CortexA7 if scalar(&**cpu, Register::Pstate)? & 0x20 != 0 => {
                pc | 1
            }
            _ => pc,
        };
        let boundary = epoch.boundary;
        state.accounted[core] = 0;
        Ok((
            pc,
            state.instructions[core],
            boundary,
            Run {
                begin,
                until: None,
                watchdog_us: 0,
                instructions: Some(room.min(usize::MAX as u64) as usize),
            },
        ))
    }

    /// Start one asynchronous core's turn.
    fn start_turn(
        &self,
        state: &mut State,
        core: usize,
        room: u64,
    ) -> Result<Option<Entry>, String> {
        let (pc, start_instructions, boundary, request) = self.prepare_turn(state, core, room)?;
        let engine_run = fujimod_perf::engine_run(u8::try_from(core).unwrap_or(u8::MAX), true);
        match self.cpus[core].try_start_run(request) {
            Ok(Some(token)) => Ok(Some(Entry {
                core,
                pc,
                token,
                start_instructions,
                instruction_limit: room,
                boundary,
                engine_run,
                done: false,
                pending: false,
                watch_or_observer_stop: false,
                interrupted_by_scheduler: false,
                failed: false,
                data_fault: false,
                thumb_settled: false,
                exit: None,
                idle_accounted: 0,
            })),
            Ok(None) => {
                engine_run.cancel();
                Ok(None)
            }
            Err(e) => {
                engine_run.cancel();
                Err(e.to_string())
            }
        }
    }

    /// Account a finished turn and apply its exit.
    fn close_turn(&self, state: &mut State, mut entry: Entry, error: &mut Option<String>) {
        if let Err(e) = self.settle_interactive_entry(state, &mut entry, None) {
            error.get_or_insert(e);
        }
        if entry.exit.is_some() && state.window_services_wait(entry.core) {
            state.waiting[entry.core] = false;
        }
        if let Some(exit) = entry.exit
            && let Err(e) = state.finish_exit(&*self.cpus[entry.core], entry.core, entry.pc, exit)
        {
            entry.failed = true;
            error.get_or_insert(e);
        }
        let instructions = state.instructions[entry.core].saturating_sub(entry.start_instructions);
        let reason = super::engine_end_reason(
            entry.exit,
            instructions,
            entry.instruction_limit,
            entry.boundary,
            entry.watch_or_observer_stop,
            entry.failed,
            entry.interrupted_by_scheduler,
        );
        entry.engine_run.set_instructions(instructions);
        entry.engine_run.finish(reason);
    }

    /// Record a polled run status on its entry.
    fn poll_turn(&self, entry: &mut Entry, error: &mut Option<String>) -> bool {
        let complete = |entry: &mut Entry| {
            entry.done = true;
            entry.pending = false;
            entry.engine_run.stop();
            entry
                .engine_run
                .set_instructions(self.cpus[entry.core].instruction_progress().unwrap_or(0));
            entry.watch_or_observer_stop = self.host_pause.get()
                || super::continuation::lock(&self.state.borrow().continuation).fired;
        };
        match self.cpus[entry.core].poll_run(entry.token) {
            Ok(RunStatus::Running) => {
                entry.pending = false;
                return true;
            }
            Ok(RunStatus::CallbackPending) => entry.pending = true,
            Ok(RunStatus::Complete(result)) => {
                complete(entry);
                match result {
                    Ok(exit) => entry.exit = Some(exit),
                    Err(e) => {
                        entry.failed = true;
                        entry.data_fault = matches!(
                            e,
                            ExecutionError::Memory {
                                fault: Fault::ReadUnmapped
                                    | Fault::WriteUnmapped
                                    | Fault::ReadProtected
                                    | Fault::WriteProtected,
                                ..
                            }
                        );
                        error.get_or_insert_with(|| e.to_string());
                    }
                }
            }
            Err(e) => {
                complete(entry);
                entry.failed = true;
                error.get_or_insert_with(|| e.to_string());
            }
        }
        false
    }

    /// Run bounded turns beside a batched M-profile processor. The peers
    /// pace each other, and the processor with a local domain reports its
    /// effects at turn boundaries. Shared state changes that need a barrier
    /// park the other processors before the owner applies them.
    fn paced_segment(
        &mut self,
        cores: &[usize],
        inline: Option<usize>,
        threaded: Option<usize>,
        quantum: usize,
    ) -> Result<(), String> {
        let paced_peers: Vec<usize> = cores
            .iter()
            .copied()
            .filter(|&core| Some(core) != inline && Some(core) != threaded)
            .collect();
        let peers = paced_peers
            .iter()
            .copied()
            .chain(threaded)
            .collect::<Vec<_>>();
        // Allow enough room to overlap several local M4 deadlines during a
        // single native turn. A cohort with multiple peers still uses its
        // usual bound to keep their clocks close.
        let peer_quantum = if self
            .state
            .borrow()
            .parallel
            .as_ref()
            .unwrap()
            .wait_domain
            .is_some()
        {
            (quantum as u64).saturating_mul(16)
        } else {
            quantum as u64
        };
        let mut entries: Vec<Entry> = Vec::with_capacity(peers.len());
        let mut error = None;
        let inline_turn = inline
            .map(|core| -> Result<_, String> {
                let state = self.state.borrow();
                let epoch = state.parallel.as_ref().unwrap();
                Ok((
                    core,
                    scalar(&*self.cpus[core], Register::Pc)?,
                    state.instructions[core],
                    epoch.room(core),
                    epoch.boundary,
                    fujimod_perf::engine_run(u8::try_from(core).unwrap_or(u8::MAX), true),
                ))
            })
            .transpose()?;
        let mut inline_exit = None;
        let mut inline_done = inline.is_none();
        let mut inline_failed = false;
        // A peer callback, failure or host stop: pause and serve; no new turns.
        let mut barrier = false;
        let mut retry_at_barrier = false;
        // A core waits or left its release: finish the running turns.
        let mut ending = false;
        loop {
            let generation = self.run_wakeup.generation();
            let mut running = false;
            for entry in entries.iter_mut().filter(|entry| !entry.done) {
                running |= self.poll_turn(entry, &mut error);
            }
            // A peer's device access is served in place, as the inline core's
            // own accesses are, while the other peers keep running: on the
            // camera an access stalls only the accessing core.
            if !barrier && error.is_none() && !entries.iter().any(Entry::ends_segment) {
                let mut served = false;
                for entry in entries.iter_mut().filter(|entry| entry.pending) {
                    if !self.cpus[entry.core].pending_callback_runs_beside_peers(entry.token) {
                        continue;
                    }
                    entry.pending = false;
                    served = true;
                    let mut state = self.state.borrow_mut();
                    if let Err(e) = self.settle_interactive_entry(&mut state, entry, None) {
                        error.get_or_insert(e);
                        break;
                    }
                    match schedule::Slice::new(
                        entry.core,
                        state.instructions[entry.core],
                        quantum,
                        quantum,
                    ) {
                        Ok(slice) => state.active_slice = Some(slice),
                        Err(e) => {
                            error.get_or_insert(e);
                            break;
                        }
                    }
                    drop(state);
                    let result = self.cpus[entry.core].service_pending_callback(entry.token);
                    self.state.borrow_mut().active_slice = None;
                    if let Err(e) = result {
                        error.get_or_insert_with(|| e.to_string());
                        break;
                    }
                }
                running |= served;
            }
            // A served access can leave state that a new run needs every
            // peer parked to install.
            let quiesce = entries
                .iter()
                .any(|entry| !self.cpus[entry.core].runs_beside_peers());
            if !barrier
                && (retry_at_barrier
                    || quiesce
                    || error.is_some()
                    || entries.iter().any(Entry::stops_peers))
            {
                barrier = true;
                for entry in entries.iter_mut().filter(|entry| !entry.done) {
                    entry.interrupted_by_scheduler = true;
                    if let Err(e) = self.cpus[entry.core].request_pause(entry.token) {
                        entry.failed = true;
                        error.get_or_insert_with(|| e.to_string());
                    }
                }
            }
            if barrier {
                if entries.iter().all(|entry| entry.done) {
                    break;
                }
                if !running {
                    let mut state = self.state.borrow_mut();
                    for entry in &mut entries {
                        if let Err(e) = self.settle_interactive_entry(&mut state, entry, None) {
                            error.get_or_insert(e);
                        }
                    }
                    if let Some(entry) = entries.iter().find(|entry| entry.pending) {
                        match schedule::Slice::new(
                            entry.core,
                            state.instructions[entry.core],
                            quantum,
                            quantum,
                        ) {
                            Ok(slice) => state.active_slice = Some(slice),
                            Err(e) => {
                                error.get_or_insert(e);
                            }
                        }
                        drop(state);
                        let result = if error.is_some() {
                            self.cpus[entry.core].cancel_pending_callback(entry.token)
                        } else {
                            self.cpus[entry.core].service_pending_callback(entry.token)
                        };
                        if let Err(e) = result {
                            error.get_or_insert_with(|| e.to_string());
                        }
                        continue;
                    }
                }
                self.run_wakeup.wait_for_change(generation);
                continue;
            }
            // Close finished turns and start the next ones.
            {
                let mut state = self.state.borrow_mut();
                let mut index = 0;
                while index < entries.len() {
                    if entries[index].done {
                        let entry = entries.swap_remove(index);
                        self.close_turn(&mut state, entry, &mut error);
                    } else {
                        index += 1;
                    }
                }
                state.active_slice = None;
                if state.parallel.as_ref().unwrap().wait_domain.is_some() {
                    let State {
                        parallel,
                        timeline,
                        clock_limit,
                        ..
                    } = &mut *state;
                    if let Err(e) = parallel.as_mut().unwrap().constrain(timeline, *clock_limit) {
                        error.get_or_insert(e);
                    }
                    ending |= state.pins_dirty;
                }
                ending |= error.is_some()
                    || state.error.is_some()
                    || self.host_pause.get()
                    || super::continuation::lock(&state.continuation).fired
                    || cores.iter().any(|&core| {
                        !state.released[core]
                            || (state.waiting[core] && !state.window_services_wait(core))
                    });
                if !ending {
                    for &core in &peers {
                        if entries.iter().any(|entry| entry.core == core) {
                            continue;
                        }
                        let epoch = state.parallel.as_ref().unwrap();
                        let room = if epoch.wait_domain == Some(core) {
                            let room = epoch.turn(&paced_peers, core, peer_quantum);
                            if state.waiting[core] {
                                match state.domain_can_wake(core, epoch, room) {
                                    Ok(true) => (),
                                    Ok(false) => continue,
                                    Err(e) => {
                                        error.get_or_insert(e);
                                        break;
                                    }
                                }
                            }
                            room
                        } else if Some(core) == threaded {
                            // Peer requests can be serviced inside this turn
                            // at a native batch boundary.
                            epoch.room(core).min((quantum as u64).saturating_mul(4))
                        } else {
                            epoch.turn(&paced_peers, core, peer_quantum)
                        };
                        if room == 0 {
                            continue;
                        }
                        match self.start_turn(&mut state, core, room) {
                            Ok(Some(entry)) => {
                                entries.push(entry);
                                running = true;
                            }
                            Ok(None) => {
                                retry_at_barrier = true;
                                break;
                            }
                            Err(e) => {
                                error.get_or_insert(e);
                                break;
                            }
                        }
                    }
                }
            }
            if retry_at_barrier {
                continue;
            }
            if let Some(inline) = inline
                && !inline_done
                && !ending
                && error.is_none()
            {
                // Bound the inline core too. A peer may still need a
                // callback barrier before reaching the guest-time limit.
                let (room, turn) = {
                    let state = self.state.borrow();
                    let epoch = state.parallel.as_ref().unwrap();
                    (
                        epoch.room(inline),
                        epoch.turn(cores, inline, quantum as u64),
                    )
                };
                if room == 0 {
                    inline_done = true;
                } else if turn != 0 {
                    let before = self.state.borrow().instructions[inline];
                    match self.run_mprofile_batches(inline, turn) {
                        Ok(Exit::Stopped) => {
                            let state = self.state.borrow();
                            inline_done = state.instructions[inline] == before
                                || state.waiting[inline]
                                || !state.released[inline];
                        }
                        Ok(exit) => {
                            inline_exit = Some(exit);
                            inline_done = true;
                        }
                        Err(e) => {
                            inline_failed = true;
                            inline_done = true;
                            error.get_or_insert_with(|| e.to_string());
                        }
                    }
                    if let Err(e) = self.code_resync(inline) {
                        error.get_or_insert(e);
                    }
                    continue;
                }
            }
            if entries.is_empty() {
                break;
            }
            if !running || inline.is_some() || ending {
                self.run_wakeup.wait_for_change(generation);
            }
        }
        let mut state = self.state.borrow_mut();
        for entry in std::mem::take(&mut entries) {
            self.close_turn(&mut state, entry, &mut error);
        }
        state.active_slice = None;
        if let Some((
            inline,
            inline_pc,
            inline_start,
            inline_limit,
            inline_boundary,
            mut inline_run,
        )) = inline_turn
        {
            inline_run.stop();
            let cpu = &*self.cpus[inline];
            let settled = state
                .settle_block(inline, None)
                .and_then(|()| state.sync(cpu, inline));
            if let Err(e) = settled {
                inline_failed = true;
                error.get_or_insert(e);
            }
            if let Some(exit) = inline_exit
                && let Err(e) = state.finish_exit(cpu, inline, inline_pc, exit)
            {
                inline_failed = true;
                error.get_or_insert(e);
            }
            let instructions = state.instructions[inline].saturating_sub(inline_start);
            let reason = super::engine_end_reason(
                inline_exit,
                instructions,
                inline_limit,
                inline_boundary,
                self.host_pause.get() || super::continuation::lock(&state.continuation).fired,
                inline_failed,
                false,
            );
            inline_run.set_instructions(instructions);
            inline_run.finish(reason);
        }
        if let Err(e) = state.apply_memory(&self.cpus) {
            error.get_or_insert(e);
        }
        if let Some(e) = state.error.take() {
            error.get_or_insert(e);
        }
        error.map_or(Ok(()), Err)
    }

    /// Prepare the architectural controller and translations before a window.
    fn prepare_batched_mprofile(&mut self, core: usize) -> Result<(), String> {
        self.sync_store_hook(core)?;
        let mut state = self.state.borrow_mut();
        let cpu = &*self.cpus[core];
        if state.mprofile[core]
            .as_ref()
            .ok_or("M-profile processor requires its architectural controller")?
            .lock()
            .needs_reset
        {
            if let Some(shadow) = state.code_shadow[core].as_mut() {
                shadow.invalidate();
            }
            cpu.restore(
                state.reset_contexts[core]
                    .as_deref()
                    .ok_or("M-profile reset context is missing")?,
            )?;
            state.mprofile[core].as_mut().unwrap().lock().reset(cpu)?;
        }
        let peer_ran = !state.code_run.is_running(core);
        if let Some(shadow) = state.code_shadow[core].as_mut() {
            if shadow.changed() || peer_ran && shadow.unproven() {
                cpu.invalidate_code(None)?;
                shadow.discarded();
            } else if peer_ran {
                shadow.peer_ran();
            }
            shadow.begin_slice();
        } else if peer_ran && !state.memory.all_code_writers_report {
            cpu.revalidate_code()?;
        }
        state.code_run = RunCode::Running(core);
        state.code_write_deferred = false;
        state.settled.clear();
        state.run_entries[core] = 0;
        let enable = state.bus.loop_window();
        drop(state);
        for read in &self.m4_engine_reads {
            read.set_enabled(enable);
        }
        Ok(())
    }

    fn prepare_mprofile_segment(
        &mut self,
        core: usize,
        room: u64,
    ) -> Result<(bool, Option<thumb_accounting::Slice>), String> {
        self.sync_store_hook(core)?;
        {
            let mut state = self.state.borrow_mut();
            let profile = state.mprofile[core]
                .as_ref()
                .ok_or("M-profile processor requires its architectural controller")?;
            if profile.lock().needs_reset {
                let reset = state.reset_contexts[core]
                    .as_deref()
                    .ok_or("M-profile reset context is missing")?;
                self.cpus[core].restore(reset)?;
                state.mprofile[core]
                    .as_mut()
                    .unwrap()
                    .lock()
                    .reset(&*self.cpus[core])?;
                if let Some(shadow) = state.code_shadow[core].as_mut() {
                    shadow.invalidate();
                }
            }
        }
        self.code_resync(core)?;
        {
            let mut state = self.state.borrow_mut();
            let shadow = &mut state.code_shadow[core];
            if shadow
                .as_ref()
                .is_none_or(|shadow| shadow.changed() || shadow.unproven())
            {
                self.cpus[core].invalidate_code(None)?;
                if let Some(shadow) = shadow {
                    shadow.discarded();
                }
            }
            if let Some(shadow) = shadow {
                shadow.peer_ran();
                shadow.begin_slice();
            }
            // Guest writes and effects that can change these pages rendezvous
            // at the owner. The shadow is checked again after every segment.
            state.code_run = RunCode::Running(core);
            state.code_write_deferred = false;
            state.run_entries[core] = 0;
        }
        let (blocks, thumb_slice) = self.sync_block_mode(core, room)?;
        self.state.borrow_mut().blocks[core]
            .as_mut()
            .unwrap()
            .poll_enabled = false;
        let Some(thumb_slice) = thumb_slice else {
            return Ok((blocks, None));
        };
        let mut state = self.state.borrow_mut();
        let cpu = &*self.cpus[core];
        // The owner's deadline and pin push ran before this preparation.
        // All device/DMA and guest MMIO callbacks pause the cohort.
        state.settled.pass = true;
        state.arm_settled()?;
        let in_thread_mode = state.mprofile[core]
            .as_ref()
            .unwrap()
            .lock()
            .in_thread_mode();
        let interrupt_ready = state.mprofile[core].as_mut().unwrap().lock().pending();
        if !interrupt_ready {
            state.settled.idle = Some(core);
            let pc = scalar(cpu, Register::Pc)? & !1;
            if in_thread_mode
                && !state.enter_code(cpu, core, pc, 4)?
                && state.code_shadow[core]
                    .as_ref()
                    .and_then(|shadow| shadow.fetch(pc))
                    .is_some()
            {
                state.blocks[core].as_mut().unwrap().inline.arm(pc, room);
            }
        }
        Ok((blocks, Some(thumb_slice)))
    }

    // Every segment joins all its workers before returning, including errors.
    fn interactive_segment(
        &mut self,
        prepared: Vec<(usize, u64, u64, u64, fujimod_perf::EngineEndReason, Run)>,
        quantum: usize,
        mprofile: Option<usize>,
    ) -> Result<(), String> {
        let mut entries = Vec::with_capacity(prepared.len());
        let mut error = None;
        for (core, pc, start_instructions, instruction_limit, boundary, request) in prepared {
            let cpu = &self.cpus[core];
            let engine_run = fujimod_perf::engine_run(u8::try_from(core).unwrap_or(u8::MAX), true);
            match cpu.start_run(request) {
                Ok(token) => entries.push(Entry {
                    core,
                    pc,
                    token,
                    start_instructions,
                    instruction_limit,
                    boundary,
                    engine_run,
                    done: false,
                    pending: false,
                    watch_or_observer_stop: false,
                    interrupted_by_scheduler: false,
                    failed: false,
                    data_fault: false,
                    thumb_settled: false,
                    exit: None,
                    idle_accounted: 0,
                }),
                Err(e) => {
                    engine_run.cancel();
                    error = Some(e.to_string());
                    break;
                }
            }
        }
        let mut barrier = false;
        loop {
            let generation = self.run_wakeup.generation();
            let mut running = false;
            for entry in entries.iter_mut().filter(|e| !e.done) {
                match self.cpus[entry.core].poll_run(entry.token) {
                    Ok(RunStatus::Running) => {
                        entry.pending = false;
                        running = true;
                    }
                    Ok(RunStatus::CallbackPending) => entry.pending = true,
                    Ok(RunStatus::Complete(result)) => {
                        entry.done = true;
                        entry.pending = false;
                        entry.engine_run.stop();
                        entry.engine_run.set_instructions(
                            self.cpus[entry.core].instruction_progress().unwrap_or(0),
                        );
                        entry.watch_or_observer_stop = self.host_pause.get()
                            || super::continuation::lock(&self.state.borrow().continuation).fired;
                        match result {
                            Ok(exit) => entry.exit = Some(exit),
                            Err(e) => {
                                entry.failed = true;
                                entry.data_fault = matches!(
                                    e,
                                    ExecutionError::Memory {
                                        fault: Fault::ReadUnmapped
                                            | Fault::WriteUnmapped
                                            | Fault::ReadProtected
                                            | Fault::WriteProtected,
                                        ..
                                    }
                                );
                                error.get_or_insert_with(|| e.to_string());
                            }
                        }
                    }
                    Err(e) => {
                        entry.done = true;
                        entry.pending = false;
                        entry.engine_run.stop();
                        entry.engine_run.set_instructions(
                            self.cpus[entry.core].instruction_progress().unwrap_or(0),
                        );
                        entry.watch_or_observer_stop = self.host_pause.get()
                            || super::continuation::lock(&self.state.borrow().continuation).fired;
                        entry.failed = true;
                        error.get_or_insert_with(|| e.to_string());
                    }
                }
            }
            if !barrier && (error.is_some() || entries.iter().any(Entry::stops_peers)) {
                barrier = true;
                // The M-profile owner must finish admitting a shortened
                // block when its own observer opened the barrier. Its
                // budget and subsequent owner callbacks remain bounded by
                // this epoch. A peer's callback, fault or host stop may
                // preempt admission, but a peer finishing its turn cannot.
                let mprofile_admitting = error.is_none()
                    && entries
                        .iter()
                        .any(|entry| mprofile == Some(entry.core) && entry.pending)
                    && !entries
                        .iter()
                        .any(|entry| mprofile != Some(entry.core) && entry.stops_peers());
                for entry in entries.iter_mut().filter(|e| !e.done) {
                    if mprofile_admitting && mprofile == Some(entry.core) {
                        continue;
                    }
                    entry.interrupted_by_scheduler = true;
                    if let Err(e) = self.cpus[entry.core].request_pause(entry.token) {
                        entry.failed = true;
                        error.get_or_insert_with(|| e.to_string());
                    }
                }
            }
            if entries.iter().all(|e| e.done) {
                break;
            }
            if barrier && !running {
                // All assembly execution is stopped. Account the whole cluster
                // before a callback can settle timers or publish DMA.
                let mut state = self.state.borrow_mut();
                for entry in &mut entries {
                    if let Err(e) = self.settle_interactive_entry(&mut state, entry, mprofile) {
                        error.get_or_insert(e);
                    }
                }
                if let Some(entry) = entries
                    .iter()
                    .filter(|e| e.pending)
                    .min_by_key(|entry| mprofile != Some(entry.core))
                {
                    match schedule::Slice::new(
                        entry.core,
                        state.instructions[entry.core],
                        quantum,
                        quantum,
                    ) {
                        Ok(slice) => state.active_slice = Some(slice),
                        Err(e) => {
                            error.get_or_insert(e);
                        }
                    }
                    drop(state);
                    let result = if error.is_some() {
                        self.cpus[entry.core].cancel_pending_callback(entry.token)
                    } else {
                        self.cpus[entry.core].service_pending_callback(entry.token)
                    };
                    if let Err(e) = result {
                        error.get_or_insert_with(|| e.to_string());
                    }
                    // The response allows this CPU to retire its access and
                    // honor the sticky pause before another callback is served.
                    continue;
                }
            }
            self.run_wakeup.wait_for_change(generation);
        }
        let mut state = self.state.borrow_mut();
        for entry in &mut entries {
            if let Err(e) = self.settle_interactive_entry(&mut state, entry, mprofile) {
                error.get_or_insert(e);
            }
        }
        state.active_slice = None;
        for mut entry in entries {
            if let Some(exit) = entry.exit
                && let Err(e) =
                    state.finish_exit(&*self.cpus[entry.core], entry.core, entry.pc, exit)
            {
                entry.failed = true;
                error.get_or_insert(e);
            }
            let instructions =
                state.instructions[entry.core].saturating_sub(entry.start_instructions);
            let reason = super::engine_end_reason(
                entry.exit,
                instructions,
                entry.instruction_limit,
                entry.boundary,
                entry.watch_or_observer_stop,
                entry.failed,
                entry.interrupted_by_scheduler,
            );
            entry.engine_run.set_instructions(instructions);
            entry.engine_run.finish(reason);
        }
        if let Err(e) = state.apply_memory(&self.cpus) {
            error.get_or_insert(e);
        }
        if let Some(e) = state.error.take() {
            error.get_or_insert(e);
        }
        error.map_or(Ok(()), Err)
    }

    fn settle_interactive_entry(
        &self,
        state: &mut State,
        entry: &mut Entry,
        mprofile: Option<usize>,
    ) -> Result<(), String> {
        let core = entry.core;
        let cpu = &*self.cpus[core];
        if mprofile == Some(core) && entry.done && !entry.thumb_settled {
            entry.thumb_settled = true;
            if entry.data_fault {
                state.settle_interrupted_block(cpu, core, scalar(cpu, Register::Pc)? & !1, true)?;
            } else {
                state.settle_block(core, None)?;
            }
        }
        let idle = cpu.idle_progress();
        if idle != entry.idle_accounted {
            let delta = idle
                .checked_sub(entry.idle_accounted)
                .ok_or("processor idle progress moved backward")?;
            state.account_interactive(core, delta)?;
            entry.idle_accounted = idle;
        }
        state.sync(cpu, core)?;
        state.sync_threaded_domain(&self.cpus, core)
    }
}
