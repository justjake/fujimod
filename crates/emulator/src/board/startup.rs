use super::Board;

/// One initial device-bus write, timed from the start of the powered epoch.
pub struct StartupDeviceWrite {
    pub tick: u64,
    pub address: u64,
    pub size: u8,
    pub value: u64,
}

impl Board {
    /// Begin execution within an already-started round-robin turn.
    pub fn initialize_processor_turn(
        &mut self,
        core: usize,
        previous_entries: usize,
        quantum: usize,
    ) -> Result<(), String> {
        self.cpu(core)?;
        if !self.epoch_is_unexecuted() || quantum == 0 {
            return Err(
                "initial processor turn needs an unexecuted board and nonzero quantum".into(),
            );
        }
        self.quantum.set(Some(quantum));
        self.next_core.set(core);
        self.slice_left
            .set((quantum - previous_entries % quantum) % quantum);
        Ok(())
    }

    /// Apply initial bus traffic and its scheduled effects before any processor runs.
    pub fn initialize_device_bus(
        &mut self,
        core: usize,
        writes: impl IntoIterator<Item = StartupDeviceWrite>,
        elapsed_ticks: u64,
        phase: u64,
    ) -> Result<(), String> {
        self.cpu(core)?;
        if !self.epoch_is_unexecuted() || self.is_powered_off() {
            return Err("initial device writes require a powered, unexecuted board".into());
        }
        let mut state = self.state.borrow_mut();
        let epoch = state.timeline.now();
        let target = |tick: u64| {
            epoch
                .checked_add(tick)
                .ok_or("initial device time overflows")
        };
        let end = target(elapsed_ticks)?;
        let advance = |state: &mut super::State, at, phase| -> Result<(), String> {
            state.refresh_deadlines()?;
            while let Some(event) = state.timeline.next_event().filter(|event| event.at < at) {
                state.timeline.move_to(event.at, 0)?;
                state.due(&self.cpus)?;
                state.apply_memory(&self.cpus)?;
            }
            state.timeline.move_to(at, phase)?;
            state.due(&self.cpus)?;
            state.apply_memory(&self.cpus)
        };
        for write in writes {
            let at = target(write.tick)?;
            if at < state.timeline.now() || at > end {
                return Err("initial device writes are out of time order".into());
            }
            advance(&mut state, at, 0)?;
            state.memory_access = true;
            let result = state.with_host(&self.cpus, |bus, host| {
                bus.access(host, core, 0, write.address, write.size, Some(write.value))
            });
            state.memory_access = false;
            result?;
            state.relay_domain_links(&self.cpus)?;
            state.apply_memory(&self.cpus)?;
        }
        advance(&mut state, end, phase)?;
        state.refresh_processors()?;
        state.push_pins(&self.cpus)?;
        Ok(())
    }
}
