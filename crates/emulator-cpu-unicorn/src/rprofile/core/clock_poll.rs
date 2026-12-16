//! A32 PMCCNTR; CMP; BLO loops over the processor's explicit clock.
//! No device register, program identity, or firmware address participates.
use super::*;
use fujimod_emulator_cpu::{armv7r::pmu::poll::ClockPoll, loops::LoopMode};

impl Execution {
    pub(super) fn clock_poll(&self, address: u64, word: u32, cpsr: u32) -> Result<bool, String> {
        if !ClockPoll::is_read(word)
            || address > u64::from(u32::MAX) - 11
            || self.loops.mode.get() != LoopMode::Accelerate
            || !self.loops.window.get()
            || self.memory.flush_pending()
            || self.pause_requested.load(Ordering::Acquire) != 0
            || cpsr & ((1 << 9) | (1 << 24)) != 0
            || self.irq.get() && cpsr & (1 << 7) == 0
        {
            return Ok(false);
        }
        let mut bytes = [0; 8];
        if self
            .cpu
            .read_virtual(address + 4, Access::Fetch, &mut bytes)
            .is_err()
        {
            return Ok(false);
        }
        let Some(poll) = ClockPoll::decode(word, bytes, |rhs| self.scalar(arm::CORE[rhs]))? else {
            return Ok(false);
        };
        let observers = self.observer_index.borrow();
        if observers.instructions.any_in(address, address + 11)
            || observers.blocks.any_in(address, address + 11)
        {
            return Ok(false);
        }
        drop(observers);
        let Some(clock) = self.clock.get() else {
            return Ok(false);
        };
        // The MRC has already been admitted by instruction accounting. Each
        // skipped iteration includes that read, its CMP and its branch.
        let current = self.count.get();
        let baseline = current
            .checked_sub(1)
            .ok_or("clock poll has no admitted read")?;
        let room = self.cap.get().saturating_sub(baseline);
        let Some(step) = poll.advance(self.pmu.get(), clock, current, room, cpsr)? else {
            return Ok(false);
        };
        self.set(arm::CORE[step.dst], step.value)?;
        self.set(arm::CPSR, step.cpsr)?;
        self.pmu.set(step.counter);
        let skipped = step.instructions;
        self.count.set(baseline + skipped);
        self.loops.clock_poll_instructions.set(
            self.loops
                .clock_poll_instructions
                .get()
                .saturating_add(skipped),
        );
        self.loops.accelerated_instructions.set(
            self.loops
                .accelerated_instructions
                .get()
                .saturating_add(skipped),
        );
        self.reset_budget();
        self.set(arm::PC, (address + if step.exits { 12 } else { 0 }) as u32)?;
        self.loops.resume.set(true);
        self.cpu.stop()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
