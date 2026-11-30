use super::{Access, Execution, Register};
use fujimod_emulator_cpu::{
    Cpu,
    a64_round::{LONGEST_ROUND, round_is_pure},
};
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub(super) struct Polls {
    access: Cell<u64>,
    last: RefCell<Option<Sample>>,
    watching_accesses: Cell<bool>,
    finished: Cell<bool>,
    pub(super) skipped: Cell<u64>,
}

struct Sample {
    access: u64,
    pc: u64,
    address: u64,
    size: u32,
    value: u64,
    entries: u64,
    registers: Option<[u64; 33]>,
}

impl Polls {
    pub(super) fn begin(&self, enabled: bool) {
        self.last.replace(None);
        self.finished.set(!enabled);
        self.watching_accesses.set(false);
    }

    pub(super) fn note_access(&self) {
        if self.watching_accesses.get() {
            self.access.set(self.access.get().wrapping_add(1));
        }
    }

    fn finish(&self) {
        self.finished.set(true);
        self.watching_accesses.set(false);
    }

    /// The owner has joined all peers for this run. Two unchanged read
    /// boundaries and an instruction proof establish a complete round.
    /// The current load still runs and sees the same clocked publication.
    pub(super) fn read(&self, e: &Execution, address: u64, size: u32, value: u64, until: u64) {
        if self.finished.get()
            || !e.active.get()
            || e.interrupt_levels() != (false, false)
            || e.memory.flush_pending()
            || e.tracking_pending()
            || e.pause_requested
                .as_ref()
                .is_some_and(|pause| pause.load(std::sync::atomic::Ordering::Acquire) != 0)
        {
            return;
        }
        let (Ok(pc), Some(entries)) = (e.scalar(Register::Pc), e.progress()) else {
            return;
        };
        self.watching_accesses.set(true);
        let mut sample = Sample {
            access: self.access.get(),
            pc,
            address,
            size,
            value,
            entries,
            registers: None,
        };
        let previous = self.last.replace(None);
        let Some((previous, steps)) = previous.and_then(|p| {
            let steps = entries.checked_sub(p.entries)?;
            (p.access.wrapping_add(1) == sample.access
                && p.pc == pc
                && p.address == address
                && p.size == size
                && p.value == value
                && (2..=LONGEST_ROUND).contains(&steps))
            .then_some((p, steps))
        }) else {
            self.last.replace(Some(sample));
            return;
        };
        let observers = e.index.borrow();
        if e.trace.borrow().is_some()
            || !observers.instructions.is_empty()
            || !observers.blocks.is_empty()
            || !observers.reads.is_empty()
            || e.can_prove_loops()
            || e.turn.borrow().is_some()
        {
            self.finish();
            return;
        }
        drop(observers);
        let mut registers = [0; 33];
        let requested = std::array::from_fn::<_, 33, _>(|index| match index {
            0..=30 => Register::X(index as u8),
            31 => Register::Sp,
            _ => Register::Pstate,
        });
        if e.cpu.read_scalars(&requested, &mut registers).is_err() || registers[32] & (1 << 21) != 0
        {
            self.finish();
            return;
        }
        if previous.registers != Some(registers) {
            sample.registers = Some(registers);
            self.last.replace(Some(sample));
            return;
        }
        self.finish();
        let mut read = |pc| {
            let mut word = [0; 4];
            e.cpu.read_virtual(pc, Access::Fetch, &mut word).ok()?;
            Some(u32::from_le_bytes(word))
        };
        if !round_is_pure(&mut read, pc, steps, registers[30]) {
            return;
        }
        let Some(clock) = e.clock.get().and_then(|clock| clock.after(entries).ok()) else {
            return;
        };
        if clock.now >= until {
            return;
        }
        if let Ok(limit) = clock.ratio.budget(clock.now, clock.phase, until) {
            // The first entry at or beyond the deadline must read normally.
            let entries = e
                .accounting()
                .charge_poll_rounds(steps, limit.saturating_sub(1));
            self.skipped.set(self.skipped.get().saturating_add(entries));
        }
    }
}
