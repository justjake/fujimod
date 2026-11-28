//! Concurrent CPU windows with owner-only device and memory barriers.
use super::*;
use fujimod_emulator_cpu::{Clock, RunStatus, RunToken};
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
}
impl Epoch {
    fn new(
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
        }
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
                    | fujimod_emulator_cpu::timeline::Target::DeviceDeadline(_),
                ) => fujimod_perf::EngineEndReason::DeviceDeadline,
                _ => fujimod_perf::EngineEndReason::OtherExit,
            };
        } else if until_budget <= self.limit {
            self.boundary = fujimod_perf::EngineEndReason::OtherExit;
        }
        self.limit = self.limit.min(event_budget.min(until_budget));
        Ok(())
    }
    pub(super) fn room(&self, core: usize) -> u64 {
        self.limit.saturating_sub(self.progress[core])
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
    fn clock(&self, core: usize) -> Result<Clock, String> {
        self.clock.after(self.progress[core])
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
    exit: Option<Exit>,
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
        self.pending || self.failed || (self.done && self.watch_or_observer_stop)
    }
}

impl Board {
    /// Every return joins started runs, including failures. A pending callback
    /// is a parked CPU, not permission to touch devices while a peer executes.
    pub(super) fn interactive_window(
        &mut self,
        cores: &[usize],
        budget: usize,
        quantum: usize,
        boundary: fujimod_perf::EngineEndReason,
    ) -> Result<(), String> {
        let started = Instant::now();
        {
            let mut state = self.state.borrow_mut();
            // Window processors start together at the frontier.
            state.timeline.park(|_| false);
            state.parallel = Some(Epoch::new(
                self.cpus.len(),
                Clock {
                    now: state.timeline.now(),
                    phase: state.timeline.phase(),
                    ratio: state.timeline.ratio(),
                },
                budget as u64,
                boundary,
            ));
            state.code_run = RunCode::Unknown;
        }
        let result = self.interactive_cohort(cores, quantum);
        let mut state = self.state.borrow_mut();
        state.active_slice = None;
        state.parallel = None;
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
                    || state.continuation.borrow().fired
                    || cores
                        .iter()
                        .any(|&core| !state.released[core] || state.waiting[core])
                {
                    return Ok(());
                }
                if !state.parallel.as_ref().unwrap().open(cores) {
                    return Ok(());
                }
                for &core in cores {
                    let epoch = state.parallel.as_ref().unwrap();
                    let room = epoch.turn(cores, core, quantum as u64);
                    if room == 0 {
                        continue;
                    }
                    let cpu = &self.cpus[core];
                    if cpu.features().guest_clock {
                        cpu.set_guest_clock(epoch.clock(core)?)?;
                    }
                    cpu.set_loop_window(false)?;
                    let pc = scalar(&**cpu, Register::Pc)?;
                    let begin = if scalar(&**cpu, Register::Pstate)? & 0x20 != 0 {
                        pc | 1
                    } else {
                        pc
                    };
                    let boundary = epoch.boundary;
                    state.accounted[core] = 0;
                    let start_instructions = state.instructions[core];
                    prepared.push((
                        core,
                        pc,
                        start_instructions,
                        room,
                        boundary,
                        Run {
                            begin,
                            until: None,
                            watchdog_us: 0,
                            instructions: Some(room.min(usize::MAX as u64) as usize),
                        },
                    ));
                }
            }
            if prepared.is_empty() {
                return Ok(());
            }
            self.interactive_segment(prepared, quantum)?;
        }
    }

    // Every segment joins all its workers before returning, including errors.
    fn interactive_segment(
        &mut self,
        prepared: Vec<(usize, u64, u64, u64, fujimod_perf::EngineEndReason, Run)>,
        quantum: usize,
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
                    exit: None,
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
                            || self.state.borrow().continuation.borrow().fired;
                        match result {
                            Ok(exit) => entry.exit = Some(exit),
                            Err(e) => {
                                entry.failed = true;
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
                            || self.state.borrow().continuation.borrow().fired;
                        entry.failed = true;
                        error.get_or_insert_with(|| e.to_string());
                    }
                }
            }
            if !barrier && (error.is_some() || entries.iter().any(Entry::stops_peers)) {
                barrier = true;
                for entry in entries.iter_mut().filter(|e| !e.done) {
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
                for entry in &entries {
                    if let Err(e) = state.sync(&*self.cpus[entry.core], entry.core) {
                        error.get_or_insert(e);
                    }
                }
                if let Some(entry) = entries.iter().find(|e| e.pending) {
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
        for entry in &entries {
            if let Err(e) = state.sync(&*self.cpus[entry.core], entry.core) {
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
}
