//! ARM926EJ-S and ARM946E-S architectural helpers, independent of the execution backend.
//!
//! WFI encoding and exception behavior follow ARM Architecture Reference
//! Manual ARMv5TEJ and the ARM926EJ-S TRM:
//! https://developer.arm.com/documentation/ddi0198/latest/
use crate::{Cpu, Register, arm};

const CPSR_MODE: u32 = 0x1f;
const CPSR_T: u32 = 1 << 5;
const CPSR_I: u32 = 1 << 7;
const CPSR_J: u32 = 1 << 24;
const MODE_IRQ: u32 = 0x12;

/// True for a condition-passing ARM9 `MCR p15, 0, Rd, c7, c0, 4` WFI.
/// Rd is architecturally ignored here, but PC is rejected as unpredictable.
/// WFI wakeup is independent of CPSR.I; that mask only blocks IRQ exception
/// entry, which is handled separately by `enter_irq`.
pub fn is_wfi(word: u32, cpsr: u32) -> bool {
    let rd = (word >> 12) & 15;
    word & 0x0fff_0fff == 0x0e07_0f90
        && rd != 15
        && cpsr & CPSR_T == 0
        && arm::condition_passes(word >> 28, cpsr)
}

/// Enter an asserted IRQ at an instruction boundary.
///
/// Saves the complete old CPSR to SPSR_irq, sets IRQ mode and I, clears the
/// ARM/Thumb and Jazelle state bits, preserves F and condition flags, sets
/// LR_irq to old PC + 4, then vectors through the ARM9 high-vector control.
pub fn enter_irq(cpu: &dyn Cpu) -> Result<bool, String> {
    let read = |register| {
        let mut bytes = [0; 8];
        cpu.read_register(register, &mut bytes)?;
        Ok::<u32, String>(u64::from_le_bytes(bytes) as u32)
    };
    let write = |register, value: u32| cpu.write_register(register, &value.to_le_bytes());

    let old_cpsr = read(arm::CPSR)?;
    if old_cpsr & CPSR_I != 0 {
        return Ok(false);
    }
    let old_pc = read(Register::Pc)?;
    let sctlr = cpu.coprocessor(
        arm::Coprocessor {
            cp: 15,
            opc1: 0,
            crn: 1,
            crm: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        },
        None,
    )? as u32;
    let vector_base = if sctlr & (1 << 13) != 0 {
        0xffff_0000
    } else {
        0
    };

    // Switching modes banks SPSR and r14. Write the complete prior CPSR only
    // after entering IRQ mode so the SPSR alias is the IRQ bank.
    let irq_cpsr = (old_cpsr & !(CPSR_MODE | CPSR_T | CPSR_J)) | MODE_IRQ | CPSR_I;
    write(arm::CPSR, irq_cpsr)?;
    write(arm::SPSR, old_cpsr)?;
    write(arm::CORE[14], old_pc.wrapping_add(4))?;
    write(Register::Pc, vector_base + 0x18)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wfi_decoder_obeys_condition_and_arm_state() {
        // MCR p15, 0, r3, c7, c0, 4: EQ passes with Z=1.
        let eq_wfi = 0x0e07_3f90;
        assert!(is_wfi(eq_wfi, 1 << 30));
        assert!(!is_wfi(eq_wfi, 0));
        assert!(is_wfi(0xee07_3f90, 0)); // AL is valid with Z clear.
        assert!(!is_wfi(eq_wfi, (1 << 30) | CPSR_T));
    }

    #[test]
    fn wfi_decoder_rejects_other_cp15_operation() {
        // Same CP15 family, but c7,c0,5 rather than c7,c0,4.
        assert!(!is_wfi(0xee07_3fb0, 0));
        // Rd=PC is not a valid encoding for this instruction.
        assert!(!is_wfi(0xee07_ff90, 0));
    }
}
