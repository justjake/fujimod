//! Poll loops of an AArch64 processor.
//!
//! Firmware waits for a device by reading a status register in a loop. When
//! the register is one whose value only device events change
//! (`Device::poll_stable`) and the loop only computes in registers, every
//! round is the round before it until such an event. The board then accounts
//! whole rounds at once and leaves their reads out. `mprofile_blocks::Poll`
//! is the same idea for an M-profile processor in block execution.
//!
//! What makes a round provably identical to the one before it:
//! - two consecutive device accesses of the processor are reads of the same
//!   register at the same PC, a fixed number of instruction entries apart,
//!   with no other callback of that processor in between (so the board took
//!   no action and delivered no interrupt between them);
//! - both reads return the same value, and every general register, SP and
//!   PSTATE are the same at both;
//! - no interrupt pin of the processor is raised;
//! - every instruction the processor can reach from the read within that
//!   number of entries only computes in registers or branches
//!   (`fujimod_emulator_cpu::a64_round::round_is_pure`),
//!   so the round has no input but the registers and the value read.
//!
//! All of this is host-only: the entry counts, the instants of device events
//! and the processor state are those of executing every round.

/// Saved register state at the end of a poll round (A64 or A32).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PollRegisters {
    A64([u64; 33]),
    A32([u64; 16]),
}

/// The last device read of a processor's run, as a poll loop candidate.
#[derive(Clone, Copy)]
pub(super) struct Poll {
    pub pc: u64,
    pub address: u64,
    pub size: u8,
    /// The register is `poll_stable`.
    pub stable: bool,
    /// The value the read returned and the processor's entry count then.
    pub value: u64,
    pub instructions: u64,
    /// Architectural general registers, SP and PSTATE/CPSR at the last read.
    pub registers: Option<PollRegisters>,
    /// The result of `round_is_pure` for a round length and a link register.
    /// This belongs only to the current CPU run: `sync_poll_loops` drops the
    /// candidate before every run, whose budget ends at device/DMA deadlines
    /// and peer turns. Architectural exits and observed stores also drop it.
    pub proven: Option<(u64, u64, bool)>,
}

/// Host-only state of the fast-forward, per processor where it says so.
pub(super) struct Polls {
    pub last: Vec<Option<Poll>>,
    /// The processor's current run may fast-forward poll loops.
    pub active: Vec<bool>,
    /// The entry count at which the processor's current run must end.
    pub run_end: Vec<u64>,
    /// Reads left out since the access callback last collected them.
    pub skipped_reads: u64,
    /// Counters: fast-forwards and the reads they left out.
    pub skips: Vec<u64>,
    pub reads: Vec<u64>,
    /// Counters: rounds that came back unchanged but are not provably pure,
    /// and the last such (pc, entries, link register).
    pub refused: Vec<u64>,
    pub refused_at: Vec<Option<(u64, u64, u64)>>,
}
impl Polls {
    pub(super) fn new(processors: usize) -> Self {
        Self {
            last: vec![None; processors],
            active: vec![false; processors],
            run_end: vec![0; processors],
            skipped_reads: 0,
            skips: vec![0; processors],
            reads: vec![0; processors],
            refused: vec![0; processors],
            refused_at: vec![None; processors],
        }
    }
}
