//! A stopped EL0/EL1 CPU can still make monitor calls after a restore.
//! The native snapshot retains the monitor separately from the portable
//! EL0/EL1 state used for handover to other engines.
use crate::{Core, Cpu, Register, arm};
use fujimod_emulator_cpu::arm64::checkpoint;
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

// System controls last, after the translation registers.
const MONITOR: [u16; 15] = [
    0xe005, // VMPIDR_EL2, independent of the board-provided physical affinity
    0xf208, 0xf600, 0xf682, // SP_EL2, VBAR_EL3, TPIDR_EL3
    0xf200, 0xf201, 0xf290, 0xf300, // SPSR, ELR, ESR, FAR
    0xf100, 0xf102, 0xf510, // TTBR0, TCR, MAIR
    0xf08a, 0xf088, 0xe088, 0xf080, // CPTR_EL3, SCR_EL3, HCR_EL2, SCTLR_EL3
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct State {
    core: checkpoint::State,
    monitor: [u64; MONITOR.len()],
    sp_el3: u64,
}

fn register(encoding: u16) -> Register {
    Register::Arm64System(arm::SystemRegister::from_encoding(encoding))
}

impl State {
    pub(crate) fn core(&self) -> &checkpoint::State {
        &self.core
    }
    pub(super) fn capture(cpu: &Core) -> Result<Self, String> {
        let core = checkpoint::State::capture(cpu)?;
        let monitor = super::array(MONITOR.map(|encoding| {
            let mut bytes = [0; 8];
            cpu.read_register(register(encoding), &mut bytes)
                .map_err(|e| format!("monitor register {encoding:#06x}: {e}"))?;
            let value = u64::from_le_bytes(bytes);
            // The A53 reset image leaves SCR_EL3.AW/FW clear until the first
            // write. Both bits are RES1 in AArch64 (Unicorn scr_write).
            Ok(if encoding == 0xf088 {
                value | 0x30
            } else {
                value
            })
        }))?;
        let mut stack = [0; 8];
        cpu.read_register(Register::SpEl3, &mut stack)?;
        Ok(Self {
            core,
            monitor,
            sp_el3: u64::from_le_bytes(stack),
        })
    }
    pub(super) fn validate(&self, cpu: &Core) -> Result<(), String> {
        self.core.validate(cpu)?;
        if MONITOR
            .iter()
            .any(|&r| self.core.system_register(r).is_some())
        {
            return Err("duplicate monitor register in ARMv8-A snapshot".into());
        }
        Ok(())
    }
    pub(super) fn install(&self, cpu: &Core) -> Result<(), String> {
        self.validate(cpu)?;
        // Switch away from EL3 before restoring the banked monitor stack.
        self.core.install(cpu)?;
        cpu.write_register(Register::SpEl3, &self.sp_el3.to_le_bytes())?;
        for (encoding, value) in MONITOR.into_iter().zip(self.monitor) {
            cpu.write_register(register(encoding), &value.to_le_bytes())?;
        }
        Ok(())
    }
}
