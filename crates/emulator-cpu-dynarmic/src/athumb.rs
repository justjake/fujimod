//! Thumb on ARMv7-A processors. Dynarmic translates T32 itself, IT blocks
//! and interworking included. The step path keeps doing what it does
//! outside the JIT in ARM state (status operations and exception returns,
//! board-owned coprocessor reads, exclusives against the cluster monitor,
//! the VFP access check) through each operation's ARM encoding.
use super::{Core, ExecutionError, ffi};
use fujimod_emulator_cpu::{arm::thumb, armv7a};

/// ITSTATE bits of the CPSR.
pub(super) const IT: u32 = 0x0600_fc00;

/// Whether a first halfword starts a 32-bit instruction.
pub(super) fn wide(first: u16) -> bool {
    first >= 0xe800
}

/// A Thumb instruction the step path checks before the JIT runs it, as its
/// ARM encoding. ARM condition fields are AL, or 15 for the unconditional
/// forms: ITSTATE conditions the Thumb instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mapped {
    /// CPS, MRS, MSR, SUBS PC, LR, RFE or SRS: the JIT runs none of them.
    Status(u32),
    /// A coprocessor, VFP or Advanced SIMD instruction.
    Coprocessor(u32),
    /// LDREX/STREX of any width, or CLREX, and the base offset.
    Exclusive(u32, u32),
}

/// The ARM encoding of a Thumb instruction, given as its first and second
/// halfwords, or None for one the JIT runs without a check.
pub(super) fn arm_encoding(first: u16, second: u16) -> Option<Mapped> {
    let (f, s) = (u32::from(first), u32::from(second));
    if !wide(first) {
        // CPSIE/CPSID with A, I and F.
        return (first & 0xffe8 == 0xb660)
            .then(|| Mapped::Status(0xf100_0000 | (2 + ((f >> 4) & 1)) << 18 | (f & 7) << 6));
    }
    let both = f << 16 | s;
    match first >> 8 {
        // The top nibble is the ARM condition: 1110, or 1111 for the
        // unconditional coprocessor forms.
        0xec | 0xed | 0xee | 0xfc | 0xfd | 0xfe => return Some(Mapped::Coprocessor(both)),
        0xef | 0xff => {
            // Advanced SIMD data processing; U moves from bit 28 to bit 24.
            let simd = 0xf200_0000 | ((f >> 12) & 1) << 24 | both & 0x00ff_ffff;
            return Some(Mapped::Coprocessor(simd));
        }
        _ if first & 0xff10 == 0xf900 => {
            // Advanced SIMD element and structure transfers.
            return Some(Mapped::Coprocessor(0xf400_0000 | both & 0x00ff_ffff));
        }
        _ => (),
    }
    let rn = f & 15;
    let rt = s >> 12;
    let rt2 = (s >> 8) & 15;
    let pair = rt2 == rt + 1 && rt & 1 == 0;
    let exclusive = |word: u32, offset| Some(Mapped::Exclusive(word | rn << 16, offset));
    match (first & 0xfff0, s & 0xff) {
        (0xe850, _) if rt2 == 15 => return exclusive(0xe190_0f9f | rt << 12, (s & 255) * 4),
        (0xe840, _) => return exclusive(0xe180_0f90 | rt2 << 12 | rt, (s & 255) * 4),
        (0xe8d0, 0x4f) if rt2 == 15 => return exclusive(0xe1d0_0f9f | rt << 12, 0),
        (0xe8d0, 0x5f) if rt2 == 15 => return exclusive(0xe1f0_0f9f | rt << 12, 0),
        (0xe8d0, 0x7f) if pair => return exclusive(0xe1b0_0f9f | rt << 12, 0),
        (0xe8c0, low) if rt2 == 15 && matches!(low >> 4, 4 | 5) => {
            let op = if low >> 4 == 4 {
                0xe1c0_0f90
            } else {
                0xe1e0_0f90
            };
            return exclusive(op | (s & 15) << 12 | rt, 0);
        }
        (0xe8c0, low) if low >> 4 == 7 && pair => {
            return exclusive(0xe1a0_0f90 | (s & 15) << 12 | rt, 0);
        }
        _ => (),
    }
    if first == 0xf3bf && second == 0x8f2f {
        return Some(Mapped::Exclusive(armv7a::CLREX, 0));
    }
    let status = match first & 0xffe0 {
        // MSR CPSR/SPSR, register; bit 5 of the second halfword is banked.
        0xf380 if s & 0xf0ff == 0x8000 => {
            0xe120_f000 | ((f >> 4) & 1) << 22 | (s & 0x0f00) << 8 | rn
        }
        // CPS with a mode or an interrupt change (the rest of the space
        // holds the hints, which the JIT raises).
        0xf3a0 if first == 0xf3af && s & 0xf800 == 0x8000 && s & 0x0700 != 0 => {
            0xf100_0000 | ((s >> 9) & 3) << 18 | ((s >> 8) & 1) << 17 | ((s >> 5) & 7) << 6 | s & 31
        }
        0xf3c0 if first == 0xf3de && s & 0xff00 == 0x8f00 => 0xe25e_f000 | s & 255,
        0xf3e0 if first & 0xffef == 0xf3ef && s & 0xf0ff == 0x8000 => {
            0xe10f_0000 | ((f >> 4) & 1) << 22 | (s & 0x0f00) << 4
        }
        // RFE and SRS map to the ARM encodings the status path refuses.
        _ if matches!(first & 0xffc0, 0xe800 | 0xe980) && first & 0x10 != 0 && s == 0xc000 => {
            0xf810_0a00 | rn << 16
        }
        _ if matches!(first & 0xffc0, 0xe800 | 0xe980)
            && f & 0x1f == 0x0d
            && s & 0xffe0 == 0xc000 =>
        {
            0xf84d_0500 | s & 31
        }
        _ => return None,
    };
    Some(Mapped::Status(status))
}

/// What the step path does with a Thumb instruction before the JIT.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Retired here; `boundary` as [`armv7a::block_boundary`].
    Retired { boundary: bool },
    /// The board performs this ARM encoding of it; it is 32 bits wide.
    Board(u32),
    /// Exception entry replaced it; the run stops.
    Aborted,
    /// The JIT runs it.
    Jit { boundary: bool },
}

impl Core {
    /// Check the Thumb instruction at `pc` before the JIT steps it. `pair`
    /// holds its first halfword in the low bits.
    pub(super) fn thumb_operation(
        &self,
        pc: u32,
        cpsr: u32,
        pair: u32,
    ) -> Result<Step, ExecutionError> {
        let (first, second) = (pair as u16, (pair >> 16) as u16);
        let next = pc.wrapping_add(if wide(first) { 4 } else { 2 });
        let Some(mapped) = arm_encoding(first, second) else {
            // A supervisor call ends a block, as in ARM state.
            return Ok(Step::Jit {
                boundary: first >> 8 == 0xdf,
            });
        };
        let in_it = cpsr & IT != 0;
        if in_it && !thumb::condition_passed(cpsr) {
            // A failed condition retires the instruction unexecuted.
            self.retire_thumb(next, true);
            return Ok(Step::Retired { boundary: false });
        }
        match mapped {
            Mapped::Exclusive(word, offset) => {
                // The board performs exclusives in ARM state only.
                let context = self.shared.exclusive.borrow().clone();
                let Some(context) = context.filter(|_| self.board_owns_instructions.get()) else {
                    return Ok(Step::Jit { boundary: false });
                };
                match armv7a::execute_exclusive_at(
                    self,
                    word,
                    offset,
                    cpsr,
                    context.owner,
                    &context.monitors,
                )? {
                    armv7a::ExclusiveExecution::Completed => {
                        self.shared.refresh_exclusive_stores()?;
                    }
                    armv7a::ExclusiveExecution::DataAbort(fault) => {
                        // Taken as in ARM state; the abort replaces this
                        // instruction, so ITSTATE is not advanced.
                        self.enter_exclusive_abort(pc, fault)?;
                        return Ok(Step::Aborted);
                    }
                }
                #[cfg(test)]
                self.shared
                    .inlined_exclusives
                    .set(self.shared.inlined_exclusives.get() + 1);
                self.retire_thumb(next, true);
                Ok(Step::Retired { boundary: false })
            }
            Mapped::Status(word) => {
                // Thumb keeps checking interrupts and the context after every
                // status operation (`boundary: true` below).
                let target = self
                    .status_operation(word, next)
                    .map_err(|error| format!("{error} (Thumb {pair:#010x} at {pc:#010x})"))?
                    .map(|outcome| outcome.next);
                let Some(target) = target else {
                    return Ok(Step::Jit { boundary: true });
                };
                unsafe { ffi::dynarmic_set_reg(self.inst, 15, target) };
                // An exception return replaces ITSTATE with the saved one.
                self.retire_thumb(target, word & 0x0fff_f000 != 0x025e_f000);
                Ok(Step::Retired { boundary: true })
            }
            Mapped::Coprocessor(word) => {
                // The board answers identity reads and counters, as in ARM
                // state. Its exit retires the instruction, so not in IT blocks.
                if !in_it
                    && word >> 28 != 15
                    && self.board_owns_instructions.get()
                    && self.shared.rprofile.is_none()
                    && armv7a::framework_instruction(word)
                    && !armv7a::mpidr_read(word)
                {
                    if let Some(base) = self.configuration_base.get()
                        && armv7a::cbar_read(word)
                    {
                        self.set_reg((word >> 12) & 15, base);
                        self.retire_thumb(next, false);
                        return Ok(Step::Retired { boundary: true });
                    }
                    return Ok(Step::Board(word));
                }
                if let Some(target) = self
                    .status_operation(word, next)
                    .map_err(|error| format!("{error} (Thumb {pair:#010x} at {pc:#010x})"))?
                    .map(|outcome| outcome.next)
                {
                    self.retire_thumb(target, true);
                    return Ok(Step::Retired { boundary: true });
                }
                if armv7a::is_vfp_instruction(word) && !self.vfp_accessible() {
                    // Entered, as in ARM state.
                    self.last_progress.set(self.last_progress.get() + 1);
                    return Err(ExecutionError::InvalidInstruction(format!(
                        "VFP or Advanced SIMD disabled at {pc:#010x}"
                    )));
                }
                if super::coprocessor_unanswered(word, self.shared.rprofile.is_some()) {
                    // Refused as in ARM state; a failed IT condition retired it above.
                    self.last_progress.set(self.last_progress.get() + 1);
                    return Err(ExecutionError::InvalidInstruction(format!(
                        "coprocessor instruction {pair:#010x} at {pc:#010x}"
                    )));
                }
                Ok(Step::Jit {
                    boundary: armv7a::block_boundary(word),
                })
            }
        }
    }

    /// Retire the current Thumb instruction with the next one at `next`,
    /// advancing ITSTATE unless the instruction replaced it.
    fn retire_thumb(&self, next: u32, advance: bool) {
        let cpsr = self.cpsr();
        if advance && cpsr & IT != 0 {
            unsafe { ffi::dynarmic_set_cpsr(self.inst, thumb::advance_it(cpsr)) };
        }
        unsafe { ffi::dynarmic_set_reg(self.inst, 15, next) };
        self.last_progress.set(self.last_progress.get() + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_system_operations_map_to_their_arm_encodings() {
        let status = |first, second| arm_encoding(first, second);
        // CPSID i, CPSIE aif.
        assert_eq!(status(0xb672, 0), Some(Mapped::Status(0xf10c_0080)));
        assert_eq!(status(0xb667, 0), Some(Mapped::Status(0xf108_01c0)));
        // MRS r3, CPSR; MRS r4, SPSR; MSR CPSR_fc, r2; MSR SPSR_c, r1.
        assert_eq!(status(0xf3ef, 0x8300), Some(Mapped::Status(0xe10f_3000)));
        assert_eq!(status(0xf3ff, 0x8400), Some(Mapped::Status(0xe14f_4000)));
        assert_eq!(status(0xf382, 0x8900), Some(Mapped::Status(0xe129_f002)));
        assert_eq!(status(0xf391, 0x8100), Some(Mapped::Status(0xe161_f001)));
        // SUBS PC, LR, #4; CPSID if, #0x13; RFEIA r0; SRSDB sp!, #0x13.
        assert_eq!(status(0xf3de, 0x8f04), Some(Mapped::Status(0xe25e_f004)));
        assert_eq!(status(0xf3af, 0x8773), Some(Mapped::Status(0xf10e_00d3)));
        assert_eq!(status(0xe990, 0xc000), Some(Mapped::Status(0xf810_0a00)));
        assert_eq!(status(0xe82d, 0xc013), Some(Mapped::Status(0xf84d_0513)));
        // Hints, barriers and ordinary instructions go to the JIT.
        for (first, second) in [(0xbf30, 0), (0xf3af, 0x8003), (0xf3bf, 0x8f4f), (0x4770, 0)] {
            assert_eq!(status(first, second), None, "{first:04x} {second:04x}");
        }
        // MRC p15, 0, r0, c0, c0, 5 (MPIDR); VMRS r2, FPEXC.
        assert_eq!(
            status(0xee10, 0x0fb0),
            Some(Mapped::Coprocessor(0xee10_0fb0))
        );
        assert_eq!(
            status(0xeef8, 0x2a10),
            Some(Mapped::Coprocessor(0xeef8_2a10))
        );
        // VADD.I32 q0, q1, q2; VLD1.32 {d0}, [r1].
        assert_eq!(
            status(0xef22, 0x0844),
            Some(Mapped::Coprocessor(0xf222_0844))
        );
        assert_eq!(
            status(0xf921, 0x078f),
            Some(Mapped::Coprocessor(0xf421_078f))
        );
        // LDRSB.W r0, [r1, #1] is an ordinary load.
        assert_eq!(status(0xf991, 0x0001), None);
    }

    #[test]
    fn thumb_exclusives_map_to_their_arm_encodings() {
        let exclusive = |first, second| arm_encoding(first, second);
        // LDREX r2, [r1, #8]; STREX r3, r2, [r1, #8].
        assert_eq!(
            exclusive(0xe851, 0x2f02),
            Some(Mapped::Exclusive(0xe191_2f9f, 8))
        );
        assert_eq!(
            exclusive(0xe841, 0x2302),
            Some(Mapped::Exclusive(0xe181_3f92, 8))
        );
        // LDREXB/H r2, [r1]; STREXB/H r3, r2, [r1].
        assert_eq!(
            exclusive(0xe8d1, 0x2f4f),
            Some(Mapped::Exclusive(0xe1d1_2f9f, 0))
        );
        assert_eq!(
            exclusive(0xe8d1, 0x2f5f),
            Some(Mapped::Exclusive(0xe1f1_2f9f, 0))
        );
        assert_eq!(
            exclusive(0xe8c1, 0x2f43),
            Some(Mapped::Exclusive(0xe1c1_3f92, 0))
        );
        assert_eq!(
            exclusive(0xe8c1, 0x2f53),
            Some(Mapped::Exclusive(0xe1e1_3f92, 0))
        );
        // LDREXD r2, r3, [r1]; STREXD r4, r2, r3, [r1]; CLREX.
        assert_eq!(
            exclusive(0xe8d1, 0x237f),
            Some(Mapped::Exclusive(0xe1b1_2f9f, 0))
        );
        assert_eq!(
            exclusive(0xe8c1, 0x2374),
            Some(Mapped::Exclusive(0xe1a1_4f92, 0))
        );
        assert_eq!(
            exclusive(0xf3bf, 0x8f2f),
            Some(Mapped::Exclusive(armv7a::CLREX, 0))
        );
        // TBB [r1, r2] shares the space; an odd LDREXD pair has no ARM form.
        assert_eq!(exclusive(0xe8d1, 0xf002), None);
        assert_eq!(exclusive(0xe8d1, 0x347f), None);
        for (first, second) in [(0xe851, 0x2f02), (0xe841, 0x2302), (0xe8c1, 0x2374)] {
            let Some(Mapped::Exclusive(word, _)) = exclusive(first, second) else {
                unreachable!()
            };
            assert!(armv7a::exclusive_instruction(word), "{word:#010x}");
        }
    }
}
