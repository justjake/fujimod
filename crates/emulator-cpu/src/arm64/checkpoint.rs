//! ARMv8-A general, SIMD and architectural system state. Inspection reads the
//! stopped core; no execution or device access occurs.
use crate::{Cpu, Register, arm};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MIDR: u16 = 0xc000;
/// System state this backend can restore. Device acknowledgments, read-only
/// registers (including AFSR0/1 and AMAIR_EL1) and debug instrumentation are
/// excluded. SCTLR comes first so restore enables translation only after the
/// table registers are in place.
pub const SYSTEM: [u16; 20] = [
    0xc080, 0xc082, 0xc100, 0xc101, 0xc102, 0xc200, 0xc201, 0xc208, 0xc290, 0xc300, 0xc3a0, 0xc510,
    0xc600, 0xc681, 0xc684, 0xc708, 0xd000, 0xde82, 0xde83, 0xe208,
];
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    midr: u32,
    pstate: u32,
    registers: [u64; 31],
    sp: u64,
    pc: u64,
    fpcr: u32,
    fpsr: u32,
    vectors: [[u8; 16]; 32],
    system: [u64; SYSTEM.len()],
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    extra_system: BTreeMap<u16, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interrupt_pins: Option<(bool, bool)>,
}

fn system(encoding: u16) -> Register {
    Register::Arm64System(arm::SystemRegister::from_encoding(encoding))
}
fn scalar(cpu: &dyn Cpu, register: Register) -> Result<u64, String> {
    let mut bytes = [0; 8];
    let size = cpu.read_register(register, &mut bytes)?;
    if !matches!(size, 4 | 8) {
        return Err("ARMv8-A register width differs".into());
    }
    Ok(u64::from_le_bytes(bytes))
}
fn put32(cpu: &dyn Cpu, register: Register, value: u32) -> Result<(), String> {
    cpu.write_register(register, &value.to_le_bytes())
}
fn put64(cpu: &dyn Cpu, register: Register, value: u64) -> Result<(), String> {
    cpu.write_register(register, &value.to_le_bytes())
}
fn vector(cpu: &dyn Cpu, index: u8) -> Result<[u8; 16], String> {
    let mut value = [0; 16];
    if cpu.read_register(Register::V(index), &mut value)? != 16 {
        return Err("ARMv8-A vector register width differs".into());
    }
    Ok(value)
}

fn array<T, const N: usize>(
    values: impl IntoIterator<Item = Result<T, String>>,
) -> Result<[T; N], String> {
    values
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| "CPU snapshot array length differs".into())
}

impl State {
    pub fn pstate(&self) -> u32 {
        self.pstate
    }

    /// Inspect saved architectural state without reading or restoring a CPU.
    pub fn system_register(&self, encoding: u16) -> Option<u64> {
        if encoding == MIDR {
            return Some(u64::from(self.midr));
        }
        SYSTEM
            .iter()
            .position(|&register| register == encoding)
            .map(|index| self.system[index])
            .or_else(|| self.extra_system.get(&encoding).copied())
    }

    pub fn set_extra_system(&mut self, registers: BTreeMap<u16, u64>) {
        self.extra_system = registers;
    }
    pub fn interrupt_pins(&self) -> Option<(bool, bool)> {
        self.interrupt_pins
    }

    pub fn capture(cpu: &dyn Cpu) -> Result<Self, String> {
        let pstate = scalar(cpu, Register::Pstate)? as u32;
        check_level(pstate)?;
        Ok(Self {
            midr: scalar(cpu, system(MIDR))? as u32,
            pstate,
            registers: array((0..31u8).map(|index| scalar(cpu, Register::X(index))))?,
            sp: scalar(cpu, Register::Sp)?,
            pc: scalar(cpu, Register::Pc)?,
            fpcr: scalar(cpu, Register::Fpcr)? as u32,
            fpsr: scalar(cpu, Register::Fpsr)? as u32,
            vectors: array((0..32u8).map(|index| vector(cpu, index)))?,
            system: array(SYSTEM.iter().map(|&encoding| scalar(cpu, system(encoding))))?,
            extra_system: BTreeMap::new(),
            interrupt_pins: cpu.interrupt_pins().map(|pins| pins.levels()),
        })
    }
    pub fn validate(&self, cpu: &dyn Cpu) -> Result<(), String> {
        if self.midr != scalar(cpu, system(MIDR))? as u32 {
            return Err("CPU snapshot architectural identity differs".into());
        }
        check_level(self.pstate)?;
        if self
            .extra_system
            .keys()
            .any(|key| *key == MIDR || SYSTEM.contains(key))
        {
            return Err("ARMv8-A snapshot contains duplicate system registers".into());
        }
        Ok(())
    }
    pub fn install(&self, cpu: &dyn Cpu) -> Result<(), String> {
        self.validate(cpu)?;
        // PSTATE selects the SP bank, so it must precede the stack pointer.
        put32(cpu, Register::Pstate, self.pstate)?;
        for (index, &value) in self.registers.iter().enumerate() {
            put64(cpu, Register::X(index as u8), value)?;
        }
        put64(cpu, Register::Sp, self.sp)?;
        for (index, value) in self.vectors.iter().enumerate() {
            cpu.write_register(Register::V(index as u8), value)?;
        }
        put32(cpu, Register::Fpcr, self.fpcr)?;
        put32(cpu, Register::Fpsr, self.fpsr)?;
        // Translation controls first and SCTLR last: a table-walking
        // configuration never sees empty tables.
        for (encoding, &value) in SYSTEM.iter().zip(&self.system).skip(1) {
            put64(cpu, system(*encoding), value).map_err(|error| {
                format!("ARMv8-A snapshot system register {encoding:#06x} restore: {error}")
            })?;
        }
        for (&encoding, &value) in &self.extra_system {
            put64(cpu, system(encoding), value)?;
        }
        put64(cpu, system(SYSTEM[0]), self.system[0])
            .map_err(|error| format!("ARMv8-A snapshot SCTLR_EL1 restore: {error}"))?;
        put64(cpu, Register::Pc, self.pc)?;
        cpu.invalidate_code(None)
    }
}
fn check_level(pstate: u32) -> Result<(), String> {
    if pstate & 0x12 != 0 {
        return Err("invalid ARMv8-A snapshot processor mode".into());
    }
    if ((pstate >> 2) & 3) > 1 {
        return Err("durable ARMv8-A state is only implemented at EL0 and EL1".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_register_inspection_is_observational() {
        let state = State {
            midr: 0x410f_d034,
            pstate: 5,
            registers: [0; 31],
            sp: 0,
            pc: 0,
            fpcr: 0,
            fpsr: 0,
            vectors: [[0; 16]; 32],
            system: std::array::from_fn(|index| 0x1000 + index as u64),
            extra_system: BTreeMap::from([(0xc281, 0x1234)]),
            interrupt_pins: None,
        };
        let before = state.clone();
        assert_eq!(state.system_register(MIDR), Some(0x410f_d034));
        for (index, &encoding) in SYSTEM.iter().enumerate() {
            assert_eq!(state.system_register(encoding), Some(0x1000 + index as u64));
        }
        assert_eq!(state.system_register(0xc281), Some(0x1234));
        assert_eq!(state.system_register(0xd807), None);
        assert_eq!(state, before);
    }
}
