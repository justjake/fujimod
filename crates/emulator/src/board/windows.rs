//! Fixed guest-time windows for thread-owned XP5 processors.
use super::*;
use fujimod_emulator_cpu::{
    Clock, ExecutionError, MProfileAction, MProfileBatchCallback, MProfileObservation, Model,
    RunCohort, RunStart, RunStatus, RunToken, RunTurn, arm::thumb,
};
use fujimod_emulator_devices::gic::SoftwareInterruptWork;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::{Duration, Instant};

// Software interrupts coordinate CPUs that may briefly spin with IRQs masked.
// Give each runnable A-profile processor short, nonoverlapping grants while
// that hardware work is live.
const SOFTWARE_INTERRUPT_GRANT: u64 = 256;

/// The instructions one processor runs per turn while software interrupt work
/// is live. A processor's own hint may ask for more to amortize its handoff,
/// but a rendezvous that every core leaves after seeing all flags set needs the
/// other cores to run before the initiator can start its next request: a
/// 1024-instruction grant let the initiator clear the flags again first and
/// left a core spinning forever, while 256 and fewer completed every run.
fn software_interrupt_grant(hint: Option<NonZeroU64>) -> u64 {
    hint.map_or(SOFTWARE_INTERRUPT_GRANT, NonZeroU64::get)
        .min(SOFTWARE_INTERRUPT_GRANT)
}

#[derive(Clone, Copy)]
pub(super) struct WindowTicks {
    pub standard: u64,
    pub parked: u64,
    pub parked_native_time_scale: NonZeroU64,
    #[cfg(not(target_os = "emscripten"))]
    pub overlap_settlement: bool,
}

fn poll_for_window_progress(wakeup: &fujimod_emulator_cpu::RunWakeup, generation: u64) -> bool {
    for _ in 0..64 {
        if wakeup.generation() != generation {
            return true;
        }
        std::hint::spin_loop();
    }
    // Many window exits arrive before the cost of a park and wake. Longer
    // guest slices still use the blocking notification path.
    let until = Instant::now() + Duration::from_micros(60);
    loop {
        for _ in 0..128 {
            if wakeup.generation() != generation {
                return true;
            }
            std::hint::spin_loop();
        }
        if Instant::now() >= until {
            return wakeup.generation() != generation;
        }
    }
}

enum WindowRun {
    Independent,
    Counted(RunTurn),
    Coordinated(Arc<RunStart>),
}

#[cfg(not(target_os = "emscripten"))]
struct WindowSettlement {
    end: u64,
    effects: Vec<(u64, parallel_bus::Effect)>,
    sources: Vec<usize>,
}

enum WindowPass {
    Done,
    #[cfg(not(target_os = "emscripten"))]
    Continue {
        end: u64,
        scale: NonZeroU64,
        previous: WindowSettlement,
    },
}

#[cfg(not(target_os = "emscripten"))]
#[derive(Default)]
pub(super) struct OverlapEffects {
    pub(super) dma: Vec<parallel_bus::DmaWrite>,
    pub(super) signals: Vec<parallel_bus::Effect>,
    pub(super) domain_writes: Vec<(usize, u64, usize)>,
}

#[cfg(not(target_os = "emscripten"))]
impl OverlapEffects {
    fn publish(self, state: &mut State, cpus: &[Rc<dyn Cpu>]) -> Result<(), String> {
        for (owner, physical, bytes) in self.domain_writes {
            state
                .memory
                .note_domain_write(cpus, owner, physical, bytes)?;
        }
        state.with_host(cpus, |bus, host| {
            for (_, address, bytes) in self.dma {
                host.ram_write(address, &bytes)?;
            }
            for signal in self.signals {
                signal.apply(bus, host)?;
            }
            Ok(())
        })
    }
}

#[cfg(not(target_os = "emscripten"))]
struct EarlyRuns<'a> {
    board: &'a Board,
    tokens: Vec<Option<RunToken>>,
}

#[cfg(not(target_os = "emscripten"))]
impl Drop for EarlyRuns<'_> {
    fn drop(&mut self) {
        for (cpu, token) in self.board.cpus.iter().zip(&self.tokens) {
            if let Some(token) = *token {
                let _ = cpu.request_pause(token);
            }
        }
        while self.tokens.iter().any(Option::is_some) {
            let generation = self.board.run_wakeup.generation();
            let mut progressed = false;
            for (cpu, token) in self.board.cpus.iter().zip(&mut self.tokens) {
                if let Some(run) = *token {
                    match cpu.poll_run(run) {
                        Ok(RunStatus::Running) => {}
                        Ok(RunStatus::CallbackPending) => {
                            let _ = cpu.cancel_pending_callback(run);
                            progressed = true;
                        }
                        _ => {
                            *token = None;
                            progressed = true;
                        }
                    }
                }
            }
            if !progressed {
                self.board.run_wakeup.wait_for_change(generation);
            }
        }
    }
}

struct MProfileContext<'a> {
    state: &'a RefCell<State>,
    cpu: &'a dyn Cpu,
    core: usize,
    #[cfg(not(target_os = "emscripten"))]
    local: Option<Arc<mprofile::window::WindowProfile>>,
}

unsafe fn mprofile_observe(
    data: *mut c_void,
    observation: MProfileObservation,
) -> Result<MProfileAction, ExecutionError> {
    let cx = unsafe { &*data.cast::<MProfileContext<'_>>() };
    let mut state = cx.state.borrow_mut();
    state.sync(cx.cpu, cx.core)?;
    if state.scheduler_room(cx.core) == 0 || state.host_pause.get() || state.decoders.pending() {
        return Ok(MProfileAction::Stop);
    }
    let pc = u64::from(match observation {
        MProfileObservation::Instruction { pc, .. } | MProfileObservation::Recheck { pc } => pc,
    });
    let mut profile = state.mprofile[cx.core].as_ref().unwrap().lock();
    if profile.take_pending(cx.cpu, pc, false)? {
        return Ok(MProfileAction::Stop);
    }
    let MProfileObservation::Instruction { first, .. } = observation else {
        return Ok(MProfileAction::Execute);
    };
    if let Some(hint) = mprofile::window_hint(cx.cpu, pc, first)? {
        drop(profile);
        state.hint(cx.core, hint);
        return Ok(MProfileAction::Emulated);
    }
    match profile.before_instruction(cx.cpu, pc, first)? {
        mprofile::Entry::Execute => Ok(MProfileAction::Execute),
        entry => {
            if matches!(entry, mprofile::Entry::Wait) {
                drop(profile);
                state.waiting[cx.core] = true;
            }
            Ok(MProfileAction::Emulated)
        }
    }
}

fn is_window_aprofile(model: Model) -> bool {
    matches!(model, Model::ArmV8A | Model::CortexA7)
}

impl Board {
    pub(super) fn window_width(&self, state: &State, widths: WindowTicks) -> u64 {
        if widths.standard == widths.parked || state.parked_until_sgi.contains(&true) {
            return widths.standard;
        }
        let ap_processors = self.cpus.iter().enumerate().filter(|&(core, cpu)| {
            is_window_aprofile(cpu.model()) && state.released[core] && !state.waiting[core]
        });
        if ap_processors.take(2).count() > 1 || state.software_interrupt_work().active() {
            return widths.standard;
        }
        widths.parked
    }

    pub(super) fn run_fixed_window(
        &self,
        end: u64,
        room: u64,
        native_time_scale: NonZeroU64,
        #[cfg(not(target_os = "emscripten"))] allow_overlap: bool,
    ) -> Result<(), String> {
        #[cfg(not(target_os = "emscripten"))]
        {
            let mut end = end;
            let mut scale = native_time_scale;
            let mut previous = None;
            loop {
                match self.run_fixed_window_pass(end, room, scale, allow_overlap, previous)? {
                    WindowPass::Done => return Ok(()),
                    WindowPass::Continue {
                        end: next,
                        scale: next_scale,
                        previous: settlement,
                    } => {
                        end = next;
                        scale = next_scale;
                        previous = Some(settlement);
                    }
                }
            }
        }
        #[cfg(target_os = "emscripten")]
        self.run_fixed_window_pass(end, room, native_time_scale)
            .map(|_| ())
    }

    fn run_fixed_window_pass(
        &self,
        end: u64,
        room: u64,
        native_time_scale: NonZeroU64,
        #[cfg(not(target_os = "emscripten"))] allow_overlap: bool,
        #[cfg(not(target_os = "emscripten"))] previous: Option<WindowSettlement>,
    ) -> Result<WindowPass, String> {
        let started = Instant::now();
        #[cfg(not(target_os = "emscripten"))]
        let exclusive_window = self.window_services.begin_processor_window()?;
        #[cfg(not(target_os = "emscripten"))]
        let mut early = None;
        #[cfg(not(target_os = "emscripten"))]
        let mut carried = None;
        #[cfg(not(target_os = "emscripten"))]
        if let Some(previous) = previous {
            let launched = self.start_early_a53s(previous.end, end, native_time_scale)?;
            let mut state = self.state.borrow_mut();
            if launched.tokens.iter().any(Option::is_some) {
                state.overlap = Some(OverlapEffects::default());
                early = Some(launched);
            }
            let result = state.finish_worker_window(
                &self.cpus,
                previous.end,
                previous.effects,
                previous.sources,
            );
            carried = state.overlap.take();
            result?;
        }
        #[cfg(not(target_os = "emscripten"))]
        let host_devices;
        {
            let mut state = self.state.borrow_mut();
            let now = state.timeline.now();
            let ratio = state.timeline.ratio();
            let phase = state.timeline.phase();
            let runnable = state
                .released
                .iter()
                .zip(&state.waiting)
                .filter(|(r, w)| **r && !**w)
                .count();
            let budget = ratio
                .budget(now, phase, end)?
                .min(room.div_ceil(runnable.max(1) as u64));
            let clock = Clock { now, phase, ratio };
            let clocks = state
                .mprofile
                .iter()
                .map(|profile| {
                    profile.as_ref().map_or(Ok(clock), |profile| {
                        profile.lock().window_clock(now, native_time_scale)
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut epoch = interactive::Epoch::new(
                self.cpus.len(),
                clock,
                budget,
                fujimod_perf::EngineEndReason::OtherExit,
            );
            epoch.set_fixed_clocks(end, budget, clocks)?;
            state.timeline.park(|_| false);
            state.parallel = Some(epoch);
            // Every processor is parked: no early run is live without a
            // `previous` window, and a held processor ends overlap.
            state.spin_window_begin(&self.cpus)?;
            if let Some(events) = &state.window_events {
                let waiters = state
                    .waiting_event
                    .iter()
                    .enumerate()
                    .fold(0, |mask, (core, &waiting)| {
                        mask | (u32::from(waiting) << core)
                    });
                events.begin(waiters);
            }
            #[cfg(not(target_os = "emscripten"))]
            {
                host_devices = state.bus.loop_window()
                    && state.device_guard.is_none()
                    && !state.memory.watching_writes()
                    && state.bus.try_lend_worker_devices();
                if host_devices {
                    let previous_writes = carried
                        .as_mut()
                        .map_or_else(Vec::new, |effects| std::mem::take(&mut effects.dma));
                    self.window_services.begin(
                        state.memory.dma_view(),
                        state.device_workers,
                        state.bus.len(),
                        state.timeline.device_events_through(end),
                        &state.mprofile,
                        previous_writes,
                    );
                }
            }
        }
        #[cfg(not(target_os = "emscripten"))]
        let isolate_clocked_polls = host_devices && !allow_overlap && self.poll_loops.get();
        let result = loop {
            match self.run_window_processors(
                native_time_scale,
                #[cfg(not(target_os = "emscripten"))]
                &mut early,
                #[cfg(not(target_os = "emscripten"))]
                isolate_clocked_polls,
            ) {
                Ok(true) if !self.host_pause.get() && self.window_fetches.borrow().is_empty() => {
                    continue;
                }
                result => break result,
            }
        };
        // Every processor is parked: hold the processors that stopped in a
        // spin with their budget spent, before the next window starts them.
        let result = match result {
            Ok(more) => self.spin_window_evaluate().map(|()| more),
            error => error,
        };
        #[cfg(not(target_os = "emscripten"))]
        let interrupt_delivery = self.window_services.set_gic_cohort(None);
        #[cfg(not(target_os = "emscripten"))]
        drop(exclusive_window);
        let mut state = self.state.borrow_mut();
        if let Some(events) = &state.window_events {
            let pending = events.finish();
            for (core, latched) in state.events.iter_mut().enumerate() {
                *latched |= pending & (1 << core) != 0;
            }
        }
        let epoch = state.parallel.take().unwrap();
        #[cfg(not(target_os = "emscripten"))]
        let (previous_writes, worker_effects, sources) = if host_devices {
            let sources = state.bus.recover_worker_devices();
            let (previous, effects) = self.window_services.finish(&mut state.mprofile);
            (previous, effects, sources)
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        };
        state.active_slice = None;
        state.code_run = RunCode::Unknown;
        state.settled.clear();
        let interrupted =
            result.is_err() || self.host_pause.get() || !self.window_fetches.borrow().is_empty();
        let end = if interrupted {
            epoch.frontier()?.min(end)
        } else {
            end
        };
        #[cfg(not(target_os = "emscripten"))]
        if let Some(mut effects) = carried {
            if host_devices {
                effects.dma = previous_writes;
            }
            effects.publish(&mut state, &self.cpus)?;
            if allow_overlap {
                // Deliver the preceding window's signals after joining this
                // one and before speculating on any further work.
                state.push_pins(&self.cpus)?;
            }
        }
        // A callback can commit a DMA request before any core faults. Keep
        // those effects even when the error ends this window early.
        #[cfg(not(target_os = "emscripten"))]
        let effects =
            worker_effects
                .into_iter()
                .chain(epoch.dma.into_iter().map(|(tick, address, bytes)| {
                    (tick, parallel_bus::Effect::Write(address, bytes))
                }))
                .collect();
        let memory = state.apply_memory(&self.cpus);
        #[cfg(not(target_os = "emscripten"))]
        if allow_overlap
            && !interrupted
            && interrupt_delivery.is_ok()
            && memory.is_ok()
            && let Some((next_end, next_scale)) = self.overlap_successor(&state, end, host_devices)
        {
            self.count_fixed_window(started);
            return Ok(WindowPass::Continue {
                end: next_end,
                scale: next_scale,
                previous: WindowSettlement {
                    end,
                    effects,
                    sources,
                },
            });
        }
        #[cfg(not(target_os = "emscripten"))]
        let settlement =
            memory.and_then(|()| state.finish_worker_window(&self.cpus, end, effects, sources));
        #[cfg(target_os = "emscripten")]
        let settlement = memory.and_then(|()| state.finish_window(&self.cpus, end, epoch.dma));
        result?;
        #[cfg(not(target_os = "emscripten"))]
        interrupt_delivery?;
        settlement?;
        drop(state);
        self.map_window_fetches()?;
        self.count_fixed_window(started);
        Ok(WindowPass::Done)
    }

    /// Map the device pages that workers faulted fetching from in the window
    /// just settled (`execute_in_place`); the cores retry the fetch in the next.
    fn map_window_fetches(&self) -> Result<(), String> {
        for (core, pc) in std::mem::take(&mut *self.window_fetches.borrow_mut()) {
            if !self.execute_in_place(core, pc)? {
                return Err(format!(
                    "CPU{core} at {pc:#x}: instruction fetch from a page no device executes"
                ));
            }
        }
        Ok(())
    }

    fn count_fixed_window(&self, started: Instant) {
        self.interactive_windows
            .set(self.interactive_windows.get().saturating_add(1));
        self.interactive_host_duration_ns.set(
            self.interactive_host_duration_ns
                .get()
                .saturating_add(started.elapsed().as_nanos()),
        );
    }

    #[cfg(not(target_os = "emscripten"))]
    fn overlap_successor(
        &self,
        state: &State,
        end: u64,
        host_devices: bool,
    ) -> Option<(u64, NonZeroU64)> {
        if !host_devices
            || !state.decoders.is_empty()
            || state.memory.models_data_cache()
            || state.bus.needs_frontier_pcs()
            || self.progress_observer.is_some()
            || continuation::lock(&state.continuation).fired
            || state.bus.has_host_requests()
            || state.software_interrupt_work().active()
            // A held processor's watch changes only with every vCPU parked.
            || state.spins.any_held()
            || !self.cpus.iter().enumerate().any(|(core, cpu)| {
                is_window_aprofile(cpu.model())
                    && cpu.features().guest_clock
                    && !cpu.supports_instruction_grants()
                    && state.released[core]
                    && !state.waiting[core]
            })
        {
            return None;
        }
        let limit = state.clock_limit?;
        let widths = self.parallel_window_ticks?;
        let span = self.window_width(state, widths);
        let next = end.saturating_add(span).min(limit);
        (next > end).then_some((
            next,
            if next - end > widths.standard {
                widths.parked_native_time_scale
            } else {
                NonZeroU64::MIN
            },
        ))
    }

    #[cfg(not(target_os = "emscripten"))]
    fn start_early_a53s(
        &self,
        start: u64,
        end: u64,
        scale: NonZeroU64,
    ) -> Result<EarlyRuns<'_>, String> {
        // The previous barrier admitted no live SGI work. Preserve that
        // admission while the early runs execute. A newly issued SGI waits
        // for the owner to park those runs and admit its coordinated cohort.
        self.window_services
            .set_gic_cohort(Some(SoftwareInterruptWork::default()))?;
        let mut runs = EarlyRuns {
            board: self,
            tokens: vec![None; self.cpus.len()],
        };
        let mut state = self.state.borrow_mut();
        let clock = Clock {
            now: start,
            phase: 0,
            ratio: state.timeline.ratio(),
        };
        let budget = clock.ratio.budget(start, 0, end)?;
        for (core, cpu) in self.cpus.iter().enumerate() {
            if is_window_aprofile(cpu.model())
                && cpu.features().guest_clock
                && !cpu.supports_instruction_grants()
                && state.released[core]
                && !state.waiting[core]
                && !state.spins.is_held(core)
            {
                state.accounted[core] = 0;
                runs.tokens[core] = self.start_window_processor(
                    core,
                    None,
                    budget,
                    clock,
                    scale,
                    WindowRun::Independent,
                    false,
                )?;
            }
        }
        Ok(runs)
    }

    fn start_window_processor(
        &self,
        core: usize,
        mprofile: Option<&MProfileContext<'_>>,
        budget: u64,
        clock: Clock,
        native_time_scale: NonZeroU64,
        admission: WindowRun,
        sole_processor: bool,
    ) -> Result<Option<RunToken>, String> {
        let cpu = &*self.cpus[core];
        if cpu.features().guest_clock {
            cpu.set_window_guest_clock(clock, native_time_scale)?;
        }
        if mprofile.is_none() && cpu.model() == Model::CortexA7 {
            let (stable, anchor) = {
                let state = self.state.borrow();
                (
                    state.entry_points[core].is_empty() && !state.memory.watching_writes(),
                    cpu.supports_projected_device_reads()
                        .then(|| state.device_read_anchor(core))
                        .flatten(),
                )
            };
            cpu.set_loop_window(stable)?;
            cpu.set_window_sole_processor(sole_processor);
            if cpu.supports_projected_device_reads() {
                cpu.set_device_read_anchor(anchor);
            }
        }
        let pc = scalar(cpu, Register::Pc)?;
        let request = Run {
            begin: if mprofile.is_some() { pc | 1 } else { pc },
            until: None,
            watchdog_us: 0,
            instructions: Some(
                budget
                    .try_into()
                    .map_err(|_| "window instruction limit overflow")?,
            ),
        };
        if let Some(cx) = mprofile {
            #[cfg(not(target_os = "emscripten"))]
            if let Some(local) = &cx.local {
                return cpu
                    .start_local_mprofile(request, local.clone())
                    .map(Some)
                    .map_err(|error| error.to_string());
            }
            // This context is owned by run_window_processors until every token is joined.
            let observe = MProfileBatchCallback {
                observe: mprofile_observe,
                data: (cx as *const MProfileContext<'_>).cast_mut().cast(),
            };
            unsafe { cpu.start_mprofile_batch(request, observe) }
                .map(Some)
                .map_err(|e| e.to_string())
        } else {
            match admission {
                WindowRun::Independent => cpu.try_start_window_run(request, None),
                WindowRun::Counted(turn) => cpu.start_turn(request, turn).map(Some),
                WindowRun::Coordinated(start) => cpu.try_start_window_run(request, Some(start)),
            }
            .map_err(|error| error.to_string())
        }
    }

    fn run_window_processors(
        &self,
        native_time_scale: NonZeroU64,
        #[cfg(not(target_os = "emscripten"))] early: &mut Option<EarlyRuns<'_>>,
        #[cfg(not(target_os = "emscripten"))] isolate_clocked_polls: bool,
    ) -> Result<bool, String> {
        let sole_processor = {
            let state = self.state.borrow();
            state
                .released
                .iter()
                .zip(&state.waiting)
                .filter(|(released, waiting)| **released && !**waiting)
                .take(2)
                .count()
                == 1
        };
        // Every vCPU is parked here unless early runs are live: hold the
        // processors that stopped in a spin with their budget spent, before
        // their peers can leave a wait and reuse its flags.
        #[cfg(not(target_os = "emscripten"))]
        let early_live = early
            .as_ref()
            .is_some_and(|runs| runs.tokens.iter().any(Option::is_some));
        #[cfg(target_os = "emscripten")]
        let early_live = false;
        if !early_live {
            self.spin_window_evaluate()?;
        }
        let contexts: Vec<_> = self
            .cpus
            .iter()
            .enumerate()
            .map(|(core, cpu)| {
                (cpu.model() == Model::CortexM4).then_some(MProfileContext {
                    state: &self.state,
                    cpu: &**cpu,
                    core,
                    #[cfg(not(target_os = "emscripten"))]
                    local: self.window_services.inputs(core).map(|inputs| {
                        Arc::new(mprofile::window::WindowProfile::new(inputs, sole_processor))
                    }),
                })
            })
            .collect();
        // Architectural reset can restore RAM or registers and is completed
        // before any worker starts.
        let mut completed = {
            let mut state = self.state.borrow_mut();
            for cx in contexts.iter().flatten() {
                if !state.released[cx.core] {
                    continue;
                }
                if state.mprofile[cx.core].as_ref().unwrap().lock().needs_reset {
                    cx.cpu.restore(
                        state.reset_contexts[cx.core]
                            .as_deref()
                            .ok_or("missing M-profile reset context")?,
                    )?;
                    state.mprofile[cx.core]
                        .as_mut()
                        .unwrap()
                        .lock()
                        .reset(cx.cpu)?;
                }
                #[cfg(not(target_os = "emscripten"))]
                if cx.local.is_some() {
                    continue;
                }
                let pc = scalar(cx.cpu, Register::Pc)?;
                if state.mprofile[cx.core]
                    .as_mut()
                    .unwrap()
                    .lock()
                    .take_pending(cx.cpu, pc, false)?
                {
                    state.waiting[cx.core] = false;
                }
            }
            let epoch = state.parallel.as_ref().unwrap();
            state
                .released
                .iter()
                .zip(&state.waiting)
                .enumerate()
                .map(|(core, (&released, &waiting))| !released || waiting || epoch.room(core) == 0)
                .collect::<Vec<_>>()
        };
        let bounded = self.state.borrow().software_interrupt_work();
        #[cfg(not(target_os = "emscripten"))]
        let early_cohort = early
            .as_ref()
            .is_some_and(|runs| runs.tokens.iter().any(Option::is_some));
        #[cfg(target_os = "emscripten")]
        let early_cohort = false;
        // A prefetched vCPU can issue an SGI before the owner finishes the
        // preceding settlement. Park the early runs before admitting a new
        // coordinated cohort, whose members all have to enroll at dispatch.
        let restart = early_cohort && bounded.active();
        let native_time_scale = if bounded.active() {
            NonZeroU64::MIN
        } else {
            native_time_scale
        };
        #[cfg(not(target_os = "emscripten"))]
        if !restart {
            self.window_services.set_gic_cohort(Some(bounded))?;
        }
        let mut peers = self
            .cpus
            .iter()
            .zip(&completed)
            .filter_map(|(cpu, done)| (!done && is_window_aprofile(cpu.model())).then_some(cpu))
            .peekable();
        // Instruction-credit workers can grant exclusive execution briefly
        // during SGIs. Native HVF peers must stay concurrent so the next
        // participant can execute while the sending core is still running.
        let turns = (bounded.active()
            && peers
                .next()
                .is_some_and(|cpu| cpu.supports_instruction_grants())
            && peers.peek().is_some()
            && peers.all(|cpu| cpu.supports_instruction_grants()))
        .then(|| Arc::new(RunCohort::default()));
        let native_peers = self
            .cpus
            .iter()
            .zip(&completed)
            .filter(|(cpu, done)| !**done && is_window_aprofile(cpu.model()))
            .count();
        let coordinated =
            !restart && bounded == SoftwareInterruptWork::Multicast && native_peers > 1;
        let mut start = coordinated.then(|| Arc::new(RunStart::new(native_peers)));
        // A runnable peer whose allowance is spent cannot rejoin this window.
        if bounded == SoftwareInterruptWork::Multicast
            && self.cpus.iter().enumerate().any(|(core, cpu)| {
                let state = self.state.borrow();
                is_window_aprofile(cpu.model())
                    && state.released[core]
                    && !state.waiting[core]
                    && state.parallel.as_ref().unwrap().room(core) == 0
            })
        {
            start = None;
            for (cpu, done) in self.cpus.iter().zip(&mut completed) {
                if is_window_aprofile(cpu.model()) {
                    *done = true;
                }
            }
        }
        let mut first_dispatch = true;
        let mut boundary_change = restart;
        let mut runs = vec![None; self.cpus.len()];
        #[cfg(not(target_os = "emscripten"))]
        if let Some(early) = early.as_mut() {
            std::mem::swap(&mut runs, &mut early.tokens);
        }
        let mut failure = None;
        let mut stopping = false;
        #[cfg(not(target_os = "emscripten"))]
        let mut poll_admitted = false;
        loop {
            let generation = self.run_wakeup.generation();
            if !stopping
                && !boundary_change
                && failure.is_none()
                && start.is_none()
                && turns.is_none()
                && runs.iter().any(Option::is_some)
            {
                for core in 0..self.cpus.len() {
                    if completed[core]
                        && runs[core].is_none()
                        && is_window_aprofile(self.cpus[core].model())
                        && self.wake_window_sleeper(core)?
                    {
                        completed[core] = false;
                    }
                }
            }
            let should_stop = boundary_change || failure.is_some() || {
                let state = self.state.borrow();
                self.host_pause.get()
                    || state.error.is_some()
                    || state.decoders.pending()
                    || super::continuation::lock(&state.continuation).fired
            };
            if should_stop && !stopping {
                #[cfg(not(target_os = "emscripten"))]
                if poll_admitted {
                    self.window_services.admit_clocked_polls(None);
                    poll_admitted = false;
                }
                stopping = true;
                for (cpu, &run) in self.cpus.iter().zip(&runs) {
                    if let Some(token) = run
                        && let Err(error) = cpu.request_pause(token)
                    {
                        failure.get_or_insert_with(|| error.to_string());
                    }
                }
            }

            let states: Vec<_> = self
                .cpus
                .iter()
                .zip(&runs)
                .map(|(cpu, run)| run.map(|token| cpu.poll_run(token)))
                .collect();
            let all_parked = states
                .iter()
                .all(|status| !matches!(status, Some(Ok(RunStatus::Running))));
            let mut made_progress = false;
            for (core, (run, status)) in runs.iter_mut().zip(states).enumerate() {
                let cpu = &*self.cpus[core];
                if let Some(token) = *run {
                    let result = match status.unwrap() {
                        Ok(RunStatus::Running) => continue,
                        Ok(RunStatus::CallbackPending) => {
                            if !cpu.pending_callback_runs_beside_peers(token)
                                && cpu.features().shared_physical_maps
                            {
                                if !stopping {
                                    boundary_change = true;
                                    made_progress = true;
                                    continue;
                                }
                                if !all_parked {
                                    continue;
                                }
                            }
                            let result = if (stopping && !boundary_change) || failure.is_some() {
                                cpu.cancel_pending_callback(token)
                            } else {
                                cpu.service_pending_callback(token)
                            };
                            if let Err(error) = result {
                                failure.get_or_insert_with(|| error.to_string());
                            }
                            if !stopping && is_window_aprofile(cpu.model()) {
                                boundary_change |=
                                    self.state.borrow().software_interrupt_work() != bounded;
                            }
                            made_progress = true;
                            if stopping {
                                break;
                            }
                            continue;
                        }
                        Ok(RunStatus::Complete(result)) => result,
                        Err(error) => Err(error),
                    };
                    *run = None;
                    made_progress = true;
                    let mut state = self.state.borrow_mut();
                    #[cfg(not(target_os = "emscripten"))]
                    if let Some(local) = contexts[core].as_ref().and_then(|cx| cx.local.as_ref()) {
                        state.mprofile[core] = local.recover();
                        if state.mprofile[core].is_none() {
                            failure.get_or_insert_with(|| {
                                "M-profile worker did not return its controller".into()
                            });
                            continue;
                        }
                    }
                    // A fetch from a device page that may offer execution
                    // (serial-flash XIP) is mapped by the owner between
                    // windows, with every worker parked and the devices back.
                    let device_fetch = matches!(
                        &result,
                        Err(ExecutionError::Memory {
                            fault: fujimod_emulator_cpu::Fault::FetchProtected
                                | fujimod_emulator_cpu::Fault::FetchUnmapped,
                            ..
                        })
                    );
                    let result = state.sync(cpu, core).and_then(|()| match result {
                        Err(ExecutionError::Memory { .. }) if device_fetch => {
                            self.window_fetches
                                .borrow_mut()
                                .push((core, scalar(cpu, Register::Pc)?));
                            Ok(())
                        }
                        Err(ExecutionError::InvalidInstruction(_))
                            if cpu.model() == Model::CortexA7
                                && fujimod_emulator_cpu::armv7a::enter_disabled_vfp(cpu)? =>
                        {
                            state.armv7a_entries[core].undefined += 1;
                            Ok(())
                        }
                        Ok(Exit::Stopped) => Ok(()),
                        Ok(Exit::MProfileExceptionReturn(target)) if contexts[core].is_some() => {
                            state.mprofile[core]
                                .as_mut()
                                .unwrap()
                                .lock()
                                .exception_return(cpu, target)
                        }
                        Ok(Exit::Trap(trap))
                            if contexts[core].is_some()
                                && matches!(trap.syndrome, thumb::INVSTATE | thumb::NOCP) =>
                        {
                            state.mprofile[core].as_mut().unwrap().lock().usage_fault(
                                cpu,
                                trap.syndrome as u32,
                                trap.virtual_address as u32,
                            )
                        }
                        Ok(exit) => state.finish_exit(cpu, core, scalar(cpu, Register::Pc)?, exit),
                        Err(error) => {
                            let pc = scalar(cpu, Register::Pc)?;
                            Err(format!("CPU{core} at {pc:#x}: {error}"))
                        }
                    });
                    if let Err(error) = result {
                        failure.get_or_insert(error);
                    }
                    if device_fetch {
                        boundary_change = true;
                        continue;
                    }
                    if failure.is_none() && !stopping && is_window_aprofile(cpu.model()) {
                        if cpu.model() == Model::ArmV8A
                            && let Err(error) = state.deliver_processor_security(cpu, core)
                        {
                            failure = Some(error);
                        }
                        boundary_change |= state.software_interrupt_work() != bounded;
                        // A processor that stopped with its budget spent in a
                        // spin: park its peers now, hold it and watch its
                        // reads before they run on.
                        if failure.is_none()
                            && !boundary_change
                            && self.spin_window_candidate(&mut state, core)
                        {
                            boundary_change = true;
                        }
                    }
                }
                if stopping
                    || boundary_change
                    || failure.is_some()
                    || completed[core]
                    || start.as_ref().is_some_and(|start| start.closed())
                        && is_window_aprofile(cpu.model())
                {
                    continue;
                }
                let mut state = self.state.borrow_mut();
                let epoch = state.parallel.as_ref().unwrap();
                let budget = epoch.room(core);
                if !state.released[core] || state.waiting[core] || budget == 0 {
                    completed[core] = true;
                    continue;
                }
                let admission = if !is_window_aprofile(cpu.model()) {
                    WindowRun::Independent
                } else if let Some(turns) = &turns {
                    let grant = software_interrupt_grant(cpu.instruction_grant_hint());
                    let turn = turns.turn(core, grant);
                    WindowRun::Counted(
                        if let Some(start) = start.as_ref().filter(|_| first_dispatch) {
                            turn.with_start(start.clone())
                        } else {
                            turn
                        },
                    )
                } else if let Some(start) = start.as_ref().filter(|_| first_dispatch) {
                    WindowRun::Coordinated(start.clone())
                } else {
                    WindowRun::Independent
                };
                let clock = match epoch.clock(core) {
                    Ok(clock) => clock,
                    Err(error) => {
                        failure = Some(error);
                        continue;
                    }
                };
                state.accounted[core] = 0;
                #[cfg(not(target_os = "emscripten"))]
                let local = contexts[core].as_ref().and_then(|cx| cx.local.as_ref());
                #[cfg(not(target_os = "emscripten"))]
                if let Some(local) = local {
                    local.lend(state.mprofile[core].take().unwrap());
                }
                drop(state);
                match self.start_window_processor(
                    core,
                    contexts[core].as_ref(),
                    budget,
                    clock,
                    native_time_scale,
                    admission,
                    sole_processor,
                ) {
                    Ok(Some(token)) => {
                        *run = Some(token);
                        made_progress = true;
                    }
                    Ok(None) => {
                        #[cfg(not(target_os = "emscripten"))]
                        if let Some(local) = local {
                            self.state.borrow_mut().mprofile[core] = local.recover();
                        }
                        boundary_change = true;
                        made_progress = true;
                    }
                    Err(error) => {
                        #[cfg(not(target_os = "emscripten"))]
                        if let Some(local) = local {
                            self.state.borrow_mut().mprofile[core] = local.recover();
                        }
                        failure = Some(error);
                    }
                }
            }
            first_dispatch = false;
            #[cfg(not(target_os = "emscripten"))]
            if isolate_clocked_polls
                && made_progress
                && !poll_admitted
                && !stopping
                && !boundary_change
                && failure.is_none()
                && !bounded.active()
            {
                // A completed peer stays parked for this pass. Workers with
                // callbacks or more credit remain ineligible as peers.
                let mut unfinished = completed.iter().enumerate().filter(|(_, done)| !**done);
                if let Some((core, _)) = unfinished.next()
                    && unfinished.next().is_none()
                    && runs[core].is_some()
                    && is_window_aprofile(self.cpus[core].model())
                {
                    self.window_services.admit_clocked_polls(Some(core));
                    poll_admitted = true;
                }
            }
            if let Some(start) = &start
                && (failure.is_some() || boundary_change || stopping)
            {
                start.release();
            }
            if runs.iter().all(Option::is_none) {
                #[cfg(not(target_os = "emscripten"))]
                if poll_admitted {
                    self.window_services.admit_clocked_polls(None);
                }
                // The owner's own error explains a worker's generic
                // "owner callback failed", so it comes first.
                let error = self.state.borrow_mut().error.take();
                return error.or(failure).map_or(Ok(boundary_change), Err);
            }
            if !made_progress && !poll_for_window_progress(&self.run_wakeup, generation) {
                self.run_wakeup.wait_for_change(generation);
            }
        }
    }
}

impl Board {
    /// A core asleep in WFI whose interrupt pins are now high wakes inside
    /// the window, at the furthest peer's clock, instead of at its end.
    fn wake_window_sleeper(&self, core: usize) -> Result<bool, String> {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        if !state.released[core]
            || !state.waiting[core]
            || state.waiting_event[core]
            || state.parked_until_sgi[core]
        {
            return Ok(false);
        }
        let Some(g) = &state.interrupts else {
            return Ok(false);
        };
        let pins = g.gic.pins(core)?;
        if !(pins.0 || pins.1) {
            return Ok(false);
        }
        let cpu = &self.cpus[core];
        if cpu.features().architectural_exits {
            cpu.set_interrupt(fujimod_emulator_cpu::Interrupt::Irq, pins.0)?;
            cpu.set_interrupt(fujimod_emulator_cpu::Interrupt::Fiq, pins.1)?;
        }
        state.pins[core] = pins;
        state.waiting[core] = false;
        state.events[core] = true;
        let epoch = state.parallel.as_mut().ok_or("no window epoch")?;
        epoch.catch_up(core)?;
        Ok(epoch.room(core) > 0)
    }
}

impl State {
    fn software_interrupt_work(&self) -> SoftwareInterruptWork {
        self.interrupts
            .as_ref()
            .map_or_else(SoftwareInterruptWork::default, |map| {
                map.gic.software_interrupt_work()
            })
    }

    pub(super) fn window_tick(&self, core: usize) -> Result<Option<u64>, String> {
        self.parallel
            .as_ref()
            .and_then(|epoch| epoch.fixed_end.map(|end| (epoch, end)))
            .map(|(epoch, end)| epoch.clock(core).map(|clock| clock.now.min(end)))
            .transpose()
    }

    pub(super) fn window_access(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        binding: &Binding,
        address: u64,
        size: u8,
        value: Option<u64>,
        tick: u64,
    ) -> Result<u64, String> {
        let core = binding.core;
        if let Some(profile) = self.mprofile[core].as_mut()
            && (0xe000_0000..0xe010_0000).contains(&address)
        {
            return profile
                .lock()
                .access(&*cpus[core], address, size, value, tick);
        }
        if let Some(gic) = self.interrupts.as_mut()
            && let Some(result) = gic.access(core, address, size, value)
        {
            return result;
        }
        // Native traps that need the full instruction decoder can still arrive
        // here while the device is lent to the window. Use its same port.
        if let Some(port) = &binding.shared_mmio
            && let Some(offset) = address.checked_sub(binding.base)
            && let Some(result) = port.access_native(tick, offset, u32::from(size), value)
        {
            return result.map(|(word, _)| word);
        }
        // Device events due by the accessor's tick (a command that completes
        // a few ticks after it starts) fire before the access, as between
        // ordered slices; otherwise a poll sees the device frozen at the
        // window's start until the window ends.
        if tick > self.timeline.now()
            && let Some(end) = self.parallel.as_ref().and_then(|epoch| epoch.fixed_end)
        {
            self.advance_devices(cpus, tick.min(end))?;
        }
        // A core behind device time accesses at device time: devices never
        // see an accessor tick before the timeline's.
        let tick = tick.max(self.timeline.now());
        let pc = scalar(&*cpus[core], Register::Pc)?;
        self.memory_access = value.is_some();
        let result = self.with_host_at(cpus, Some((core, tick)), |bus, host| {
            bus.access(host, core, pc, address, size, value)
        });
        self.memory_access = false;
        result
    }

    #[cfg(not(target_os = "emscripten"))]
    fn finish_worker_window(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        end: u64,
        mut effects: Vec<(u64, parallel_bus::Effect)>,
        sources: Vec<usize>,
    ) -> Result<(), String> {
        effects.retain(|(_, effect)| match *effect {
            parallel_bus::Effect::Existing(_) => false,
            parallel_bus::Effect::Consumed(event) => {
                self.timeline.cancel_known_event(event);
                false
            }
            _ => true,
        });
        effects.sort_by_key(|(at, _)| *at);
        self.refresh_deadlines()?;
        self.refresh_processors()?;
        for (at, effect) in effects {
            self.advance_devices(cpus, at.min(end).max(self.timeline.now()))?;
            self.with_host(cpus, |bus, host| effect.apply(bus, host))?;
        }
        self.advance_devices(cpus, end)?;
        if !sources.is_empty() {
            self.with_host(cpus, |bus, host| {
                for source in sources {
                    bus.wake_dependents(host, source)?;
                }
                Ok(())
            })?;
            self.refresh_deadlines()?;
            self.due(cpus)?;
        }
        if self.overlap.is_none() {
            self.push_pins(cpus)?;
        } else {
            // The M-profile worker is still parked during this settlement.
            self.wake_pending_mprofile();
        }
        Ok(())
    }

    #[cfg(target_os = "emscripten")]
    fn finish_window(
        &mut self,
        cpus: &[Rc<dyn Cpu>],
        end: u64,
        mut dma: Vec<(u64, u64, Vec<u8>)>,
    ) -> Result<(), String> {
        use fujimod_emulator_devices::Host;
        dma.sort_by_key(|(at, _, _)| *at);
        self.refresh_deadlines()?;
        self.refresh_processors()?;
        for (at, address, bytes) in dma {
            self.advance_devices(cpus, at.min(end).max(self.timeline.now()))?;
            self.with_host(cpus, |_, host| host.ram_write(address, &bytes))?;
        }
        self.advance_devices(cpus, end)?;
        self.push_pins(cpus)?;
        Ok(())
    }

    fn advance_devices(&mut self, cpus: &[Rc<dyn Cpu>], end: u64) -> Result<(), String> {
        self.due(cpus)?;
        while self.timeline.now() < end {
            self.timeline.advance_waiting(true, Some(end))?;
            self.due(cpus)?;
        }
        Ok(())
    }
}

#[cfg(all(test, not(target_os = "emscripten")))]
mod tests {
    use super::*;
    use fujimod_catalog_configuration::RunEngine;
    use fujimod_emulator_devices::{Cx, Device};
    use std::sync::{Arc, Mutex};

    #[test]
    fn software_interrupt_grants_never_exceed_the_rendezvous_safe_size() {
        assert_eq!(software_interrupt_grant(None), SOFTWARE_INTERRUPT_GRANT);
        assert_eq!(
            software_interrupt_grant(NonZeroU64::new(1024)),
            SOFTWARE_INTERRUPT_GRANT
        );
        assert_eq!(software_interrupt_grant(NonZeroU64::new(64)), 64);
    }

    struct Probe(Arc<Mutex<Vec<u64>>>, std::thread::ThreadId);
    impl Device for Probe {
        fn name(&self) -> &'static str {
            "window-probe"
        }
        fn read(&mut self, cx: &mut Cx<'_>, _: u64, _: u8) -> u64 {
            cx.unmodeled();
            0
        }
        fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, _: u64) {
            assert_ne!(std::thread::current().id(), self.1);
            self.0.lock().unwrap().push(cx.now());
            cx.schedule(cx.now() + 20, 1);
            cx.schedule(cx.now() + 10, 2);
            if let Err(error) = cx.ram_write(0x5000, &[7]) {
                cx.fail(error);
            }
        }
        fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
            assert_eq!(std::thread::current().id(), self.1);
            let mut observed = [0];
            if let Err(error) = cx.ram_read(0x5000, &mut observed) {
                cx.fail(error);
            }
            assert_eq!(observed, [7]);
            self.0.lock().unwrap().extend([cx.now(), token]);
        }
        fn mmio_clock_ready(&self, _: u64, _: u64) -> bool {
            false
        }
    }

    const PORT: u64 = 0x8000;

    fn fixed_window_board(bus: Bus) -> Board {
        use factory::{Graph, MemoryMap, Options, Peripheral, Processor, Ram};
        let mut board = Graph {
            processors: (0..2)
                .map(|_| Processor {
                    model: Model::ArmV8A,
                    cpu_backend: Default::default(),
                    registers: vec![],
                    released: true,
                    parked_until_sgi: false,
                    mprofile: None,
                    rprofile: None,
                })
                .collect(),
            ram: vec![Ram {
                base: 0x4000,
                size: 0x4000,
            }],
            dma_mappings: vec![memory::BusMapping::ram(0x4000, 0x4000)],
            mappings: (0..2)
                .map(|core| MemoryMap {
                    core,
                    address: 0x4000,
                    physical: 0x4000,
                    size: 0x4000,
                    permissions: 7,
                })
                .collect(),
            peripherals: vec![Peripheral {
                core: 0,
                address: PORT,
                physical: PORT,
                size: 0x4000,
            }],
            decoders: vec![],
            instructions_per_tick: fujimod_emulator_cpu::timeline::Ratio::new(1, 1).unwrap(),
        }
        .build(
            Options::new(RunEngine::Unicorn)
                .with_translation_cache_size_bytes(1 << 20)
                .with_parallel_windows(100)
                .unwrap(),
            bus,
            None,
        )
        .unwrap();
        board
            .set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        for (core, address, words) in [
            (0, 0x4000, &[0xd503_201fu32, 0xb900_0020, 0xd503_207f][..]), // nop; str w0,[x1]; wfi
            (1, 0x4100, &[0xd503_207f][..]),                              // wfi
        ] {
            let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            board.write_physical(address, &bytes).unwrap();
            set(board.cpu(core).unwrap(), Register::Pc, address).unwrap();
        }
        set(board.cpu(0).unwrap(), Register::X(1), PORT).unwrap();
        board
    }

    #[test]
    fn fixed_window_uses_accessor_time_and_drains_events_in_time_order() {
        let samples = Arc::new(Mutex::new(Vec::new()));
        let mut bus = Bus::new(bus::Mode::Strict);
        bus.register(
            PORT,
            4096,
            Box::new(Probe(samples.clone(), std::thread::current().id())),
        )
        .unwrap();
        let mut board = fixed_window_board(bus);
        board.run_until(100, 8).unwrap();
        let samples = samples.lock().unwrap();
        assert!((1..=3).contains(&samples[0]));
        assert_eq!(
            *samples,
            [samples[0], samples[0] + 10, 2, samples[0] + 20, 1]
        );
        assert_eq!(board.now(), 100);
        assert_eq!(board.instruction_counts(), [3, 1]);
        assert_eq!(board.interactive_window_count(), 1);
        let report = board.run_report().unwrap();
        assert_eq!(report.devices.len(), 1);
        assert_eq!(report.devices[0].base, Some(PORT));
        assert_eq!(report.devices[0].accesses, 1);
        assert_eq!(report.devices[0].samples, 1);
    }

    /// A board with an armed read watch runs its processors one at a time: its hooks read board
    /// state, so they must not run on concurrent window workers.
    #[test]
    fn read_watch_keeps_interactive_windows_serial() {
        let load_board = |watch: bool| {
            let mut board = fixed_window_board(Bus::new(bus::Mode::Strict));
            for (core, address, data) in [(0, 0x4000, 0x5000), (1, 0x4100, 0x5004)] {
                // ldr w2,[x3]; wfi
                let bytes: Vec<_> = [0xb940_0062u32, 0xd503_207f]
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect();
                board.write_physical(address, &bytes).unwrap();
                set(board.cpu(core).unwrap(), Register::X(3), data).unwrap();
            }
            if watch {
                board.watch_reads(&[(0x5000, 8)]).unwrap();
            }
            board.run_until(100, 8).unwrap();
            board
        };
        assert_eq!(load_board(false).interactive_window_count(), 1);
        let board = load_board(true);
        assert_eq!(board.interactive_window_count(), 0);
        let (notes, dropped) = board.take_read_notes();
        assert_eq!(dropped, 0);
        let mut seen: Vec<_> = notes.iter().map(|n| (n.core, n.address, n.size)).collect();
        seen.sort_unstable();
        assert_eq!(seen, [(0, 0x5000, 4), (1, 0x5004, 4)]);
    }

    #[test]
    fn fixed_window_events_wake_a_waiter_once() {
        use factory::{Graph, MemoryMap, Options, Processor, Ram};
        let mut board = Graph {
            processors: (0..2)
                .map(|core| Processor {
                    model: Model::ArmV8A,
                    cpu_backend: Default::default(),
                    registers: vec![],
                    released: core == 0,
                    parked_until_sgi: false,
                    mprofile: None,
                    rprofile: None,
                })
                .collect(),
            ram: vec![Ram {
                base: 0x4000,
                size: 0x4000,
            }],
            dma_mappings: vec![memory::BusMapping::ram(0x4000, 0x4000)],
            mappings: (0..2)
                .map(|core| MemoryMap {
                    core,
                    address: 0x4000,
                    physical: 0x4000,
                    size: 0x4000,
                    permissions: 7,
                })
                .collect(),
            peripherals: vec![],
            decoders: vec![],
            instructions_per_tick: fujimod_emulator_cpu::timeline::Ratio::new(1, 1).unwrap(),
        }
        .build(
            Options::new(RunEngine::Unicorn)
                .with_translation_cache_size_bytes(1 << 20)
                .with_parallel_windows(100)
                .unwrap(),
            Bus::new(bus::Mode::Strict),
            None,
        )
        .unwrap();
        board
            .set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        const WFE: u32 = 0xd503_205f;
        const WFI: u32 = 0xd503_207f;
        const SEV: u32 = 0xd503_209f;
        const SEVL: u32 = 0xd503_20bf;
        const INC_X0: u32 = 0x9100_0400;
        for (core, address, words) in [
            (0, 0x4000, &[SEVL, WFE, WFE, INC_X0, WFE, INC_X0, WFI][..]),
            (1, 0x4100, &[SEV, WFI][..]),
        ] {
            let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            board.write_physical(address, &bytes).unwrap();
            set(board.cpu(core).unwrap(), Register::Pc, address).unwrap();
        }
        board.run_until(100, 100).unwrap();
        assert_eq!(board.instruction_counts(), [3, 0]);
        assert!(board.state.borrow().waiting_event[0]);
        board.state.borrow_mut().released[1] = true;
        board.run_until(300, 100).unwrap();
        assert_eq!(board.instruction_counts(), [5, 2]);
        assert_eq!(scalar(board.cpu(0).unwrap(), Register::X(0)).unwrap(), 1);
        assert!(board.state.borrow().waiting_event[0]);
        assert!(board.state.borrow().events[1]);
    }

    #[test]
    fn fixed_window_records_an_unclocked_write_and_stops_the_core() {
        use fujimod_emulator_devices::graph::{ClockGate, DeviceGraph, Mapping};

        let samples = Arc::new(Mutex::new(Vec::new()));
        let mut graph = DeviceGraph::new();
        let target = graph
            .register(
                PORT,
                4096,
                Box::new(Probe(samples.clone(), std::thread::current().id())),
            )
            .unwrap();
        graph
            .gate_mmio(
                target,
                ClockGate {
                    block: "test port".into(),
                    mapping: Mapping {
                        base: PORT,
                        size: 4096,
                    },
                    stall: true,
                },
            )
            .unwrap();
        let bus = Bus::from_graph_one_bus(bus::Mode::Strict, graph).unwrap();
        let mut board = fixed_window_board(bus);
        let error = board.run_until(100, 8).unwrap_err();
        assert!(error.contains("test port is unclocked"), "{error}");
        let faults = board.clock_faults().unwrap();
        assert_eq!(faults.len(), 1);
        assert_eq!(faults[0]["address"], PORT);
        assert_eq!(faults[0]["write"], true);
        assert!(samples.lock().unwrap().is_empty());
    }

    #[cfg(feature = "dynarmic")]
    #[test]
    fn fixed_window_services_nvic_on_its_owning_processor() {
        use factory::{Graph, MemoryMap, Options, Peripheral, Processor, Ram};
        use fujimod_catalog_configuration::RunCpuBackend;
        use fujimod_emulator_cpu::arm::Register as Arm;

        let mut board = Graph {
            processors: vec![Processor {
                model: Model::CortexM4,
                cpu_backend: RunCpuBackend::Dynarmic,
                registers: vec![],
                released: true,
                parked_until_sgi: false,
                mprofile: Some(mprofile::Config {
                    clock_hz: 100_000_000,
                    board_ticks_per_second: 1_000_000_000,
                    vector_base: 0,
                }),
                rprofile: None,
            }],
            ram: vec![Ram {
                base: 0,
                size: 0x4000,
            }],
            dma_mappings: vec![memory::BusMapping::ram(0, 0x4000)],
            mappings: vec![MemoryMap {
                core: 0,
                address: 0,
                physical: 0,
                size: 0x4000,
                permissions: 7,
            }],
            peripherals: vec![Peripheral {
                core: 0,
                address: 0xe000_0000,
                physical: 0xe000_0000,
                size: 0x100000,
            }],
            decoders: vec![],
            instructions_per_tick: fujimod_emulator_cpu::timeline::Ratio::new(1, 1).unwrap(),
        }
        .build(
            Options::new(RunEngine::Unicorn)
                .with_parallel_windows(100)
                .unwrap(),
            Bus::new(bus::Mode::Strict),
            None,
        )
        .unwrap();
        board
            .write_physical(0, &[0x00, 0x20, 0, 0, 0x01, 0x01, 0, 0])
            .unwrap();
        board
            .write_physical(11 * 4, &0x201u32.to_le_bytes())
            .unwrap();
        board
            .write_physical(16 * 4, &0x211u32.to_le_bytes())
            .unwrap();
        board
            .write_physical(0x200, &0x4770u16.to_le_bytes())
            .unwrap(); // bx lr
        let handler: Vec<u8> = [0x4b01u16, 0x2255, 0x601a, 0x4770, 0x0240, 0x0000]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(); // ldr r3,=0x240; movs r2,#0x55; str r2,[r3]; bx lr
        board.write_physical(0x210, &handler).unwrap();
        let code: Vec<u8> = [
            0x2101u16, // movs r1, #1
            0x4806,    // ldr r0, =NVIC_ISER0
            0x6001,    // str r1, [r0]
            0x6802,    // ldr r2, [r0]
            0xdf00,    // svc #0
            0x4805,    // ldr r0, =NVIC_ISPR0
            0x6001,    // str r1, [r0], pending IRQ0 before the next instruction
            0x4805,    // ldr r0, =0x240
            0x6805,    // ldr r5, [r0], must see the handler's write
            0x2600,    // movs r6, #0
            0x6006,    // str r6, [r0], clear the marker for the external IRQ
            0xbf30,    // wfi
            0xbf30,    // wfi after the external interrupt returns
            0xe7fd,    // b back to the second wfi if woken again
            0xe100, 0xe000, // NVIC_ISER0
            0xe200, 0xe000, // NVIC_ISPR0
            0x0240, 0x0000, // handler's marker
        ]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
        board.write_physical(0x100, &code).unwrap();
        board
            .set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        board.run_until(200, 8).unwrap();
        assert_eq!(
            board.read_register(0, Register::Arm32(Arm::R(2))).unwrap(),
            1
        );
        assert_eq!(
            board.read_register(0, Register::Arm32(Arm::R(5))).unwrap(),
            0x55
        );
        assert_eq!(board.instruction_counts(), [17]);
        assert_eq!(*board.mmio_callback_counts.borrow(), [0]);
        assert!(board.state.borrow().waiting[0]);
        let write_requests =
            |board: &Board| board.exit_counters().remove(0).unwrap()["worker_rpc_write_memory"];
        let before = write_requests(&board);
        board.raise_irq(0, 0).unwrap();
        board.run_until(300, 8).unwrap();
        let mut stored = [0; 4];
        board.read_physical(0x240, &mut stored).unwrap();
        assert_eq!(u32::from_le_bytes(stored), 0x55);
        assert!(matches!(
            board.state.borrow().mprofile[0],
            Some(mprofile::ProfileSlot::Local(_))
        ));
        assert_eq!(
            write_requests(&board),
            before,
            "interrupt stacking ran on the owner"
        );
    }
}
