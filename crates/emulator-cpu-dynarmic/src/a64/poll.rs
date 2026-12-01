use super::*;
use fujimod_emulator_cpu::a64_round::{LONGEST_ROUND, round_is_pure_at};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Load {
    pub pc: u64,
    pub address: u64,
    pub width: u32,
    pub value: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Read {
    load: Load,
    entries: u64,
    steps: Option<u64>,
}

struct Probe {
    load: Load,
    steps: u64,
    until: u64,
    port: Arc<dyn SharedMmio>,
}

struct Boundary {
    pc: u64,
    load: Load,
    steps: u64,
    registers: [u64; 33],
    entries: u64,
}

#[derive(Default)]
pub(super) struct Poll {
    last: Cell<Option<Read>>,
    probe: RefCell<Option<Probe>>,
    boundary: RefCell<Option<Boundary>>,
    refused: Cell<Option<Load>>,
    #[cfg(test)]
    skipped: Cell<u64>,
}

impl Poll {
    pub(super) fn begin(&self) {
        self.last.take();
        self.probe.borrow_mut().take();
        self.boundary.borrow_mut().take();
        self.refused.take();
    }

    pub(super) fn last_read(&self) -> Option<Read> {
        self.last.take()
    }

    pub(super) fn read(
        &self,
        state: &State,
        port: &Arc<dyn SharedMmio>,
        previous: Option<Read>,
        load: Load,
        tick: u64,
        until: u64,
    ) {
        if !port.clocked_polls_are_isolated() || self.refused.get() == Some(load) {
            return;
        }
        let entries = state.count.get();
        let previous = previous.filter(|p| p.load == load);
        let steps = previous
            .and_then(|p| entries.checked_sub(p.entries))
            .filter(|steps| (2..=LONGEST_ROUND).contains(steps));
        self.last.set(Some(Read {
            load,
            entries,
            steps,
        }));
        // A short interval can also be two calls from unrelated code. Require
        // a second matching interval before interrupting the native run.
        let Some(steps) = steps.filter(|steps| previous.and_then(|p| p.steps) == Some(*steps))
        else {
            return;
        };
        if self.probe.borrow().is_some() {
            return;
        }
        let Some(clock) = state
            .clock
            .get()
            .and_then(|clock| clock.after(entries).ok())
        else {
            return;
        };
        if clock.now != tick
            || clock
                .ratio
                .budget(clock.now, clock.phase, until)
                .unwrap_or(0)
                < 128
        {
            return;
        }
        self.probe.replace(Some(Probe {
            load,
            steps,
            until,
            port: port.clone(),
        }));
        // The native block completes its real load and commits its state.
        unsafe { ffi::dynarmic_a64_stop_for_poll(state.jit()) };
    }

    pub(super) fn discard_interrupted_probe(&self, reason: u32) {
        if self.probe.borrow_mut().take().is_some() || reason != ffi::STOPPED {
            self.boundary.borrow_mut().take();
            self.last.take();
        }
    }

    pub(super) fn settle(&self, cpu: &Core, budget: u64) -> Result<(), ExecutionError> {
        let Some(probe) = self.probe.borrow_mut().take() else {
            return Ok(());
        };
        let state = &cpu.state;
        let isolated = || {
            probe.port.clocked_polls_are_isolated()
                && cpu.turn.borrow().is_none()
                && cpu.pause.load(Ordering::Acquire) == 0
                && cpu.pins.levels() == (false, false)
                && !state.invalidations.borrow().pending()
                && state.tlb_epoch.get() == state.cluster.tlb_epoch.load(Ordering::Acquire)
        };
        if !isolated() {
            self.boundary.borrow_mut().take();
            self.last.take();
            return Ok(());
        }

        let jit = state.jit();
        let pc = unsafe { ffi::dynarmic_a64_get_reg(jit, 32) };
        let registers = std::array::from_fn(|index| {
            let register = if index == 32 { 33 } else { index as u32 };
            unsafe { ffi::dynarmic_a64_get_reg(jit, register) }
        });
        let entries = state.count.get();
        let boundary = Boundary {
            pc,
            load: probe.load,
            steps: probe.steps,
            registers,
            entries,
        };
        let Some(previous) = self.boundary.replace(Some(boundary)) else {
            return Ok(());
        };
        if previous.load != probe.load
            || previous.steps != probe.steps
            || previous.pc != pc
            || entries.checked_sub(previous.entries) != Some(probe.steps)
        {
            return Ok(());
        }
        if previous.registers != registers || registers[32] & (1 << 21) != 0 {
            self.refused.set(Some(probe.load));
            return Ok(());
        }
        let mut read = |address| state.fetch(address).ok();
        if !round_is_pure_at(&mut read, pc, probe.load.pc, probe.steps, registers[30]) {
            self.refused.set(Some(probe.load));
            return Ok(());
        }
        let Some(clock) = state.clock.get() else {
            return Ok(());
        };
        let clock = clock.after(entries)?;
        let remaining = clock.ratio.budget(clock.now, clock.phase, probe.until)?;
        let skip = remaining
            .saturating_sub(1)
            .min(budget.saturating_sub(entries))
            / probe.steps
            * probe.steps;
        if isolated() {
            #[cfg(test)]
            self.skipped.set(self.skipped.get() + skip);
            state.count.set(entries + skip);
            self.last.take();
            self.boundary.borrow_mut().take();
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn skipped(&self) -> u64 {
        self.skipped.get()
    }
}
