//! Exact in-process board keyframes. No guest access, tick, deadline refresh,
//! diagnostic serialization or execution occurs while capturing/restoring.
use super::*;
use fujimod_emulator_cpu::{Snapshot as CpuSnapshot, exclusive::Monitors};
use std::collections::BTreeMap;
mod portable;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    #[serde(with = "portable::policy")]
    execution_policy: ExecutionPolicy,
    power_off: bool,
    #[serde(with = "portable::timeline")]
    timeline: Timeline,
    interrupt_changed: Vec<bool>,
    released: Vec<bool>,
    waiting: Vec<bool>,
    waiting_event: Vec<bool>,
    events: Vec<bool>,
    pins: Vec<(bool, bool)>,
    interrupt_delivery: Vec<bool>,
    irq_observations: Option<(usize, Vec<Value>)>,
    instructions: Vec<u64>,
    epoch_instructions: Vec<u64>,
    accounted: Vec<u64>,
    /// Entries each processor executed in a walk out of a held spin that the
    /// run's end left unaccounted. Its registers are already past them, so a
    /// keyframe without them cannot be restored.
    spin_debt: Vec<u64>,
    deadlines: Vec<Option<u64>>,
    generations: Vec<u64>,
    error: Option<String>,
    #[serde(with = "portable::records")]
    records: Vec<Record>,
    console: Vec<String>,
    #[serde(with = "portable::frames")]
    frames: BTreeMap<usize, fujimod_emulator_devices::graphics::scanout::Frame>,
    outputs: BTreeMap<usize, Value>,
    mprofile: Vec<Option<mprofile::Checkpoint>>,
    aprofile: Vec<Option<aprofile::Profile>>,
    armv7a: Vec<Option<armv7a::Profile>>,
    implementation_cluster: aprofile::cortex_a53::Registers,
    unmodeled_system: BTreeMap<(usize, u16, u64), (u64, u64)>,
    processor_deadlines: Vec<Option<u64>>,
    processor_generations: Vec<u64>,
    code_run: Option<usize>,
    /// The GIC's saved state.
    gic: Option<Value>,
}
pub struct Keyframe {
    owner: Weak<RefCell<State>>,
    processors: Vec<Box<dyn CpuSnapshot>>,
    devices: bus::Checkpoint,
    domain: Option<domain::Checkpoint>,
    memory: memory::Checkpoint,
    decoders: decoder::Checkpoint,
    exclusive: Monitors,
    saved: Saved,
    entries: observe::Entries,
    next_core: usize,
    slice_left: usize,
    quantum: Option<usize>,
    poll_loops: bool,
    host_pause: bool,
    isolated_core: Option<usize>,
    hooks: Vec<(usize, Option<HookId>)>,
    mmio: Vec<(usize, u64, usize, u64)>,
    controllers: Vec<Option<usize>>,
    observations: Vec<(usize, Vec<u64>)>,
    durable_blocker: Option<String>,
}
impl Keyframe {
    pub fn execution_policy(&self) -> ExecutionPolicy {
        self.saved.execution_policy
    }
    pub fn observations(&self) -> &[(usize, Vec<u64>)] {
        &self.observations
    }
    pub fn failure(&self) -> Option<&str> {
        self.saved.error.as_deref()
    }
    pub fn encoded_device_bytes(&self) -> usize {
        self.devices.encoded_bytes()
            + self
                .domain
                .as_ref()
                .map_or(0, domain::Checkpoint::encoded_bytes)
    }
    pub fn now(&self) -> u64 {
        self.saved.timeline.now()
    }
    pub fn instruction_counts(&self) -> &[u64] {
        &self.saved.instructions
    }
}
#[cfg(test)]
impl Keyframe {
    pub(super) fn spin_debt_mut(&mut self) -> &mut Vec<u64> {
        &mut self.saved.spin_debt
    }
}
impl State {
    fn checkpoint_boundary(&self) -> Result<(), String> {
        if self.active_slice.is_some() || self.parallel.is_some() || self.memory_access {
            return Err("keyframe requires a stopped board".into());
        }
        if self.spins.any_held() {
            return Err("keyframe requires all held spins to be settled".into());
        }
        if self.memory.models_data_cache() {
            return Err("keyframes do not support modeled data-cache state".into());
        }
        // A held processor's registers stand at the walk's first state, not
        // at its entry count; only its next turn resumes it.
        if self.spins.any_held() {
            return Err("keyframe requires no processor held in a spin".into());
        }
        Ok(())
    }
    fn checkpoint_state(&self) -> Saved {
        // Exhaustive matching makes a new runtime field an explicit checkpoint
        // decision. Wiring/allocations are retained by this exact Board owner.
        let Self {
            execution_policy,
            device_workers: _,
            host_scene: _,
            parked_until_sgi: _,
            host_pause: _,
            clock_limit: _,
            power_off,
            memory: _,
            bus: _,
            timeline,
            interrupts,
            core_interrupts: _,
            interrupt_changed,
            released,
            release_state_changed: _,
            pins_dirty: _,
            waiting,
            waiting_event,
            events,
            window_events: _,
            gic_guest_accessed: _,
            pins,
            interrupt_delivery,
            instructions,
            epoch_instructions,
            accounted,
            deadlines,
            generations,
            error,
            records,
            irq_observations,
            console,
            frames,
            outputs,
            mprofile,
            aprofile,
            armv7a,
            send_events: _,
            armv7a_entries: _,
            entry_points: _,
            implementation_cluster,
            unmodeled_system,
            processor_deadlines,
            processor_generations,
            reset_contexts: _,
            exclusive: _,
            code_run,
            code_shadow: _,
            blocks: _,
            run_entries: _,
            polls: _,
            // Every run ends with no processor held in a spin. Entries a
            // walk out of a spin executed past the run's end are accounted
            // at the processor's next turn: that debt is board state.
            spins,
            settled: _,
            active_slice: _,
            code_write_deferred: _,
            parallel: _,
            #[cfg(not(target_os = "emscripten"))]
                overlap: _,
            decoders: _,
            device_guard: _,
            memory_access: _,
            continuation: _,
            // Host loop fast-forward configuration, wiring and counters; the
            // proof leaves no architectural trace to restore.
            mprofile_loops: _,
            // Host-only diagnostics; not part of a keyframe.
            run_timing: _,
            access_histogram: _,
            store_observer: _,
            callback_service_time: _,
            domain: _,
        } = self;
        Saved {
            execution_policy: *execution_policy,
            power_off: *power_off,
            timeline: timeline.clone(),
            interrupt_changed: interrupt_changed.clone(),
            released: released.clone(),
            waiting: waiting.clone(),
            waiting_event: waiting_event.clone(),
            events: events.clone(),
            pins: pins.clone(),
            interrupt_delivery: interrupt_delivery.clone(),
            irq_observations: irq_observations.clone(),
            instructions: instructions.clone(),
            epoch_instructions: epoch_instructions.clone(),
            accounted: accounted.clone(),
            spin_debt: spins.debt().to_vec(),
            deadlines: deadlines.clone(),
            generations: generations.clone(),
            error: error.clone(),
            records: records.clone(),
            console: console.clone(),
            frames: frames.clone(),
            outputs: outputs.clone(),
            mprofile: mprofile
                .iter()
                .map(|p| p.as_ref().map(|p| p.lock().checkpoint()))
                .collect(),
            aprofile: aprofile.clone(),
            armv7a: armv7a.clone(),
            implementation_cluster: implementation_cluster.clone(),
            unmodeled_system: unmodeled_system.clone(),
            processor_deadlines: processor_deadlines.clone(),
            processor_generations: processor_generations.clone(),
            code_run: match code_run {
                RunCode::Running(core) => Some(*core),
                RunCode::Unknown | RunCode::DmaStopped(_) => None,
            },
            gic: interrupts.as_ref().map(|g| g.gic.save()),
        }
    }
    fn restore_state(&mut self, saved: &Saved) -> Result<(), String> {
        self.spins.restore_debt(&saved.spin_debt)?;
        self.execution_policy = saved.execution_policy;
        self.power_off = saved.power_off;
        self.clock_limit = None;
        self.timeline.clone_from(&saved.timeline);
        self.interrupt_changed.clone_from(&saved.interrupt_changed);
        self.released.clone_from(&saved.released);
        self.waiting.clone_from(&saved.waiting);
        self.waiting_event.clone_from(&saved.waiting_event);
        self.events.clone_from(&saved.events);
        self.pins.clone_from(&saved.pins);
        self.interrupt_delivery
            .clone_from(&saved.interrupt_delivery);
        self.irq_observations.clone_from(&saved.irq_observations);
        self.instructions.clone_from(&saved.instructions);
        self.epoch_instructions
            .clone_from(&saved.epoch_instructions);
        self.accounted.clone_from(&saved.accounted);
        self.spins.restore_debt(&saved.spin_debt)?;
        self.deadlines.clone_from(&saved.deadlines);
        self.generations.clone_from(&saved.generations);
        self.error.clone_from(&saved.error);
        self.records.clone_from(&saved.records);
        self.console.clone_from(&saved.console);
        self.frames.clone_from(&saved.frames);
        self.outputs.clone_from(&saved.outputs);
        for (profile, saved) in self.mprofile.iter_mut().zip(&saved.mprofile) {
            if let (Some(profile), Some(saved)) = (profile, saved) {
                profile.lock().restore_checkpoint(saved);
            }
        }
        self.aprofile.clone_from(&saved.aprofile);
        for (profile, saved) in self.armv7a.iter_mut().zip(&saved.armv7a) {
            match (profile, saved) {
                (Some(profile), Some(saved)) => profile.restore_from(saved),
                (profile, saved) => profile.clone_from(saved),
            }
        }
        self.implementation_cluster
            .clone_from(&saved.implementation_cluster);
        self.unmodeled_system.clone_from(&saved.unmodeled_system);
        self.processor_deadlines
            .clone_from(&saved.processor_deadlines);
        self.processor_generations
            .clone_from(&saved.processor_generations);
        self.code_run = saved.code_run.map_or(RunCode::Unknown, RunCode::Running);
        self.code_write_deferred = false;
        if let (Some(interrupts), Some(gic)) = (&mut self.interrupts, &saved.gic) {
            interrupts.gic.restore(gic)?;
        }
        Ok(())
    }
}
impl Board {
    fn durable_blocker(&self) -> Option<String> {
        if self.continuation.as_ref().is_some_and(|watch| watch.active)
            || self.read_set.try_borrow().map_or(true, |r| r.is_some())
            || self.isolated_core.get().is_some()
            || !self.discovery_stub_contexts.is_empty()
        {
            Some("durable snapshots require a whole-board session without an installed execution harness".into())
        } else {
            None
        }
    }
    /// In-memory keyframes share storage with their original board.
    pub fn owns_keyframe(&self, saved: &Keyframe) -> bool {
        Weak::ptr_eq(&saved.owner, &Rc::downgrade(&self.state))
    }
    fn keyframe_owner(&self, saved: &Keyframe) -> Result<(), String> {
        if !self.owns_keyframe(saved) {
            return Err("keyframe belongs to a different board".into());
        }
        Ok(())
    }
    pub fn checkpoint(&self, previous: Option<&Keyframe>) -> Result<Keyframe, String> {
        self.return_execute_in_place()?;
        let state = self
            .state
            .try_borrow()
            .map_err(|_| "keyframe requires a stopped board")?;
        state.checkpoint_boundary()?;
        if let Some(previous) = previous {
            self.keyframe_owner(previous)?;
        }
        // Refuse an unsupported device before copying any physical memory.
        let devices = state.bus.checkpoint(previous.map(|p| &p.devices))?;
        let domain = state
            .domain
            .as_ref()
            .map(|domain| domain.checkpoint(previous.and_then(|p| p.domain.as_ref())))
            .transpose()?;
        state.memory.rearm(&self.cpus)?;
        let processors = self
            .cpus
            .iter()
            .enumerate()
            .map(|(index, cpu)| cpu.snapshot(previous.map(|p| p.processors[index].as_ref())))
            .collect::<Result<_, _>>()?;
        let memory = state.memory.checkpoint();
        state.memory.rearm(&self.cpus)?;
        Ok(Keyframe {
            owner: Rc::downgrade(&self.state),
            processors,
            devices,
            domain,
            memory,
            decoders: state.decoders.checkpoint(),
            exclusive: state
                .exclusive
                .lock()
                .map_err(|_| "exclusive monitors poisoned")?
                .clone(),
            saved: state.checkpoint_state(),
            entries: self.entries.borrow().clone(),
            next_core: self.next_core.get(),
            slice_left: self.slice_left.get(),
            quantum: self.quantum.get(),
            poll_loops: self.poll_loops.get(),
            host_pause: self.host_pause.get(),
            isolated_core: self.isolated_core.get(),
            hooks: self.hook_wiring(),
            mmio: self.mmio.clone(),
            controllers: state
                .core_interrupts
                .iter()
                .map(|c| c.as_ref().map(|c| c.device))
                .collect(),
            observations: self.observation_topology(),
            durable_blocker: self.durable_blocker(),
        })
    }
    pub fn restore_keyframe(&mut self, saved: &Keyframe) -> Result<(), String> {
        self.return_execute_in_place()?;
        self.keyframe_owner(saved)?;
        let state = self
            .state
            .try_borrow_mut()
            .map_err(|_| "keyframe requires a stopped board")?;
        state.checkpoint_boundary()?;
        if saved.hooks != self.hook_wiring()
            || saved.observations != self.observation_topology()
            || saved.mmio != self.mmio
            || saved.controllers
                != state
                    .core_interrupts
                    .iter()
                    .map(|c| c.as_ref().map(|c| c.device))
                    .collect::<Vec<_>>()
            || state.mprofile.iter().map(Option::is_some).ne(saved
                .saved
                .mprofile
                .iter()
                .map(Option::is_some))
            || state
                .armv7a
                .iter()
                .map(|p| p.as_ref().map(|p| &p.config))
                .ne(saved
                    .saved
                    .armv7a
                    .iter()
                    .map(|p| p.as_ref().map(|p| &p.config)))
            || state.aprofile.iter().map(Option::is_some).ne(saved
                .saved
                .aprofile
                .iter()
                .map(Option::is_some))
        {
            return Err("keyframe execution wiring differs".into());
        }
        state.spins.validate_debt(&saved.saved.spin_debt)?;
        state.bus.validate_checkpoint(&saved.devices)?;
        match (&state.domain, &saved.domain) {
            (None, None) => (),
            (Some(domain), Some(saved_domain)) => domain.validate_checkpoint(saved_domain)?,
            _ => return Err("keyframe device domain differs".into()),
        }
        state.memory.validate_checkpoint(&saved.memory)?;
        state.memory.rearm(&self.cpus)?;
        state.decoders.validate_checkpoint(&saved.decoders)?;
        for (profile, saved_profile) in state.mprofile.iter().zip(&saved.saved.mprofile) {
            if let (Some(profile), Some(saved_profile)) = (profile, saved_profile) {
                profile.lock().validate_checkpoint(saved_profile)?;
            }
        }
        for (profile, saved_profile) in state.aprofile.iter().zip(&saved.saved.aprofile) {
            if let (Some(profile), Some(saved_profile)) = (profile, saved_profile) {
                profile.validate_checkpoint(saved_profile, saved.now())?;
            }
        }
        state
            .exclusive
            .lock()
            .map_err(|_| "exclusive monitors poisoned")?
            .validate_checkpoint(&saved.exclusive)?;
        if saved.saved.spin_debt.len() != state.spins.debt().len() {
            return Err("keyframe spin debt does not match the board's processors".into());
        }
        drop(state);
        // The engines learn the policy only from `set_execution_policy`.
        // Restoring the board's own copy alone would leave them on the policy
        // the board was built with, and a later request for the keyframe's
        // policy would find nothing to change. A keyframe is validated first,
        // so a refused one leaves the board on its own policy.
        self.set_execution_policy(saved.execution_policy())?;
        let mut state = self
            .state
            .try_borrow_mut()
            .map_err(|_| "keyframe requires a stopped board")?;
        let result = (|| {
            let memory = state.memory.clone();
            state
                .decoders
                .restore_checkpoint(&saved.decoders, &self.cpus, &memory)?;
            state
                .memory
                .restore_checkpoint(&saved.memory, &self.cpus, &state.exclusive)?;
            state.bus.restore_checkpoint(&saved.devices)?;
            for (cpu, saved) in self.cpus.iter().zip(&saved.processors) {
                cpu.restore(saved.as_ref())?;
            }
            // Some backend snapshots carry architecture only. Reapply the
            // saved board policy even when the receiving board already has
            // that policy: its CPU backends may still have their initial one.
            for cpu in self.cpus.iter() {
                cpu.set_execution_policy(saved.saved.execution_policy)?;
            }
            self.set_poll_loops(saved.poll_loops)?;
            // RAM/TCM restoration can invalidate reservations. The complete
            // physical domain rolls back only after every CPU has restored.
            state
                .exclusive
                .lock()
                .map_err(|_| "exclusive monitors poisoned")?
                .restore_checkpoint(&saved.exclusive)?;
            state.restore_state(&saved.saved)?;
            let enable_m4_reads =
                state.execution_policy == ExecutionPolicy::Interactive && board_loop_window(&state);
            for read in &self.m4_engine_reads {
                read.set_enabled(enable_m4_reads);
            }
            if let (Some(mut domain), Some(saved_domain)) = (state.domain.take(), &saved.domain) {
                domain.restore_checkpoint(saved_domain, &mut state.timeline)?;
                state.domain = Some(domain);
            }
            for (cpu, profile) in self.cpus.iter().zip(&state.aprofile) {
                cpu.set_fast_counters(profile.as_ref().map(aprofile::Profile::fast_counters))?;
            }
            state.memory.rearm(&self.cpus)?;
            Ok::<_, String>(())
        })();
        if let Err(error) = result {
            // A backend failure can follow partial mapping or RAM restoration.
            // Never execute a partially restored board.
            state.error = Some(format!("keyframe restore failed: {error}"));
            return Err(state.error.as_ref().unwrap().clone());
        }
        *self.entries.borrow_mut() = saved.entries.clone();
        self.next_core.set(saved.next_core);
        self.slice_left.set(saved.slice_left);
        self.quantum.set(saved.quantum);
        self.host_pause.set(saved.host_pause);
        self.isolated_core.set(saved.isolated_core);
        drop(state);
        // Watch the addresses the restored entries have not recorded yet.
        self.watch_prune.set((0, self.watch_prune.get().1));
        self.sync_watch_hooks()
    }
}

#[cfg(test)]
mod tests;
