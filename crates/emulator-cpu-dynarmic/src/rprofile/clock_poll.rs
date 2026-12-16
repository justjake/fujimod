//! R-profile cycle-counter polling inside the owner's stable run window.
use super::Core;
use fujimod_emulator_cpu::{Access, Cpu, armv7r::pmu::poll::ClockPoll, loops::LoopMode};

impl Core {
    pub(crate) fn advance_clock_poll(
        &self,
        pc: u32,
        word: u32,
        cpsr: u32,
        remaining: u64,
    ) -> Result<bool, String> {
        let Some(profile) = &self.shared.rprofile else {
            return Ok(false);
        };
        if remaining < 6
            || self.loops.mode.get() != LoopMode::Accelerate
            || self.shared.device_accessed.get()
            || self.shared.parallel_ram.get()
            || cpsr & 31 == 0x10
            || cpsr & 0x0700_fe20 != 0
            || self.irq.get() && cpsr & (1 << 7) == 0
            || pc > u32::MAX - 11
            || self.loop_observed(pc.into(), u64::from(pc) + 11)
        {
            return Ok(false);
        }
        let Some(clock) = profile.clock.get() else {
            return Ok(false);
        };
        // Recheck both instructions on every entry, including after a peer
        // changed the code or the MPU denied a fetch in the next page.
        let mut bytes = [0; 8];
        if self
            .read_virtual(u64::from(pc) + 4, Access::Fetch, &mut bytes)
            .is_err()
        {
            return Ok(false);
        }
        let Some(poll) = ClockPoll::decode(word, bytes, |r| Ok(self.reg(r as u32)))? else {
            return Ok(false);
        };
        // A stepped R-profile MRC samples before its entry retires.
        let Some(step) = poll.advance(
            profile.pmu.get(),
            clock,
            self.last_progress.get(),
            remaining,
            cpsr,
        )?
        else {
            return Ok(false);
        };
        self.set_cpsr(step.cpsr)?;
        self.set_reg(step.dst as u32, step.value);
        self.set_reg(15, if step.exits { pc.wrapping_add(12) } else { pc });
        profile.pmu.set(step.counter);
        self.charge_loop(step.instructions);
        self.loops.clock_poll.set(
            self.loops
                .clock_poll
                .get()
                .saturating_add(step.instructions),
        );
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
