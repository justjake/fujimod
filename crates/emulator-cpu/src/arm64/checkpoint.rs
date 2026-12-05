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

/// Prefix of [`Portable::encode`]. Adapted from justjake/fujimod#1147, whose
/// `FMA64ST1` carried the core alone; this envelope also carries the explicit
/// Cortex-A53 cache/control model so a modeled core keeps it across engines.
pub const PORTABLE_MAGIC: &[u8; 8] = b"FMA64ST2";
const SCTLR: u16 = 0xc080;
const CSSELR: u16 = 0xd000;

/// A stopped EL0/EL1 core as any engine that implements ARMv8-A EL0/EL1 can
/// install it. Engines own their native snapshot formats; this one exists so an
/// engine switch never parses another engine's format. No exclusive
/// reservation is carried: a store-exclusive pending across the switch fails.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Portable {
    state: State,
    model: Option<super::cortex_a53::State>,
}

impl Portable {
    /// Pair a captured core with its explicit model, refusing state above EL1
    /// and a model that disagrees with the captured SCTLR or cache selector.
    pub fn new(state: State, model: Option<super::cortex_a53::State>) -> Result<Self, String> {
        let portable = Self { state, model };
        portable.validate()?;
        Ok(portable)
    }
    fn validate(&self) -> Result<(), String> {
        check_level(self.state.pstate)?;
        let Some(model) = &self.model else {
            return Ok(());
        };
        model.validate()?;
        if self.state.pstate & 0xc != 0x4 {
            return Err("portable Cortex-A53 model requires AArch64 EL1 state".into());
        }
        let mut model = model.clone();
        for encoding in [SCTLR, CSSELR] {
            if model.access(encoding, None)? != self.state.system_register(encoding) {
                return Err(format!(
                    "portable Cortex-A53 model {encoding:#06x} differs from the captured register"
                ));
            }
        }
        Ok(())
    }
    pub fn state(&self) -> &State {
        &self.state
    }
    pub fn model(&self) -> Option<&super::cortex_a53::State> {
        self.model.as_ref()
    }
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let mut bytes = PORTABLE_MAGIC.to_vec();
        serde_json::to_writer(&mut bytes, self).map_err(|error| error.to_string())?;
        Ok(bytes)
    }
    /// Decode [`Portable::encode`] bytes; `None` for another engine's format.
    pub fn decode(bytes: &[u8]) -> Result<Option<Self>, String> {
        let Some(json) = bytes.strip_prefix(PORTABLE_MAGIC.as_slice()) else {
            return Ok(None);
        };
        let portable: Self = serde_json::from_slice(json)
            .map_err(|error| format!("portable ARMv8-A snapshot: {error}"))?;
        portable.validate()?;
        Ok(Some(portable))
    }
}

impl State {
    pub fn pstate(&self) -> u32 {
        self.pstate
    }
    pub fn registers(&self) -> &[u64; 31] {
        &self.registers
    }
    /// The stack pointer PSTATE.SPSel selects.
    pub fn sp(&self) -> u64 {
        self.sp
    }
    pub fn pc(&self) -> u64 {
        self.pc
    }
    pub fn fpcr(&self) -> u32 {
        self.fpcr
    }
    pub fn fpsr(&self) -> u32 {
        self.fpsr
    }
    pub fn vectors(&self) -> &[[u8; 16]; 32] {
        &self.vectors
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
        // The active stack pointer comes last. An engine that keeps it apart
        // from the banked SP_EL0 and SP_EL1 registers (Unicorn does) can hold
        // a stale value for the active bank in them, which would otherwise
        // replace it.
        put64(cpu, Register::Sp, self.sp)?;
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

    // Portable engine transfer, adapted from justjake/fujimod#1147 (635e404bc5).
    fn el1_state(sctlr: u64, csselr: u64) -> State {
        let mut system = std::array::from_fn(|index| 0x1000 + index as u64);
        system[SYSTEM.iter().position(|&id| id == 0xc080).unwrap()] = sctlr;
        system[SYSTEM.iter().position(|&id| id == 0xd000).unwrap()] = csselr;
        State {
            midr: 0x410f_d034,
            pstate: 0x3c5,
            registers: std::array::from_fn(|i| (i as u64) << 40 | 0x1234),
            sp: 0xaa000,
            pc: 0x5847c,
            fpcr: 0,
            fpsr: 0x10,
            vectors: std::array::from_fn(|i| [i as u8; 16]),
            system,
            extra_system: BTreeMap::new(),
            interrupt_pins: Some((true, false)),
        }
    }

    fn model(selector: u64) -> crate::arm64::cortex_a53::State {
        use crate::arm64::cortex_a53::{CSSELR_EL1, Config, State};
        let mut model =
            State::with_affinity(Config::reference(), 0x30d0_1805, 0x8000_0001).unwrap();
        model.access(CSSELR_EL1, Some(selector)).unwrap();
        model
    }

    #[test]
    fn portable_core_roundtrips_with_its_model_and_ignores_other_formats() {
        let model = model(2);
        let state = el1_state(model.sctlr(), 2);
        let portable = Portable::new(state.clone(), Some(model.clone())).unwrap();
        let bytes = portable.encode().unwrap();
        assert!(bytes.starts_with(PORTABLE_MAGIC));
        let decoded = Portable::decode(&bytes).unwrap().unwrap();
        assert_eq!((decoded.state(), decoded.model()), (&state, Some(&model)));
        assert_eq!(Portable::decode(b"FMHVF002").unwrap(), None);
        let unmodeled = Portable::new(state.clone(), None)
            .unwrap()
            .encode()
            .unwrap();
        assert_eq!(Portable::decode(&unmodeled).unwrap().unwrap().model(), None);
        assert_eq!(state.sp(), 0xaa000);
        assert_eq!(state.pc(), 0x5847c);
        assert_eq!(state.registers()[1], 1 << 40 | 0x1234);
        assert_eq!((state.fpcr(), state.fpsr()), (0, 0x10));
        assert_eq!(state.vectors()[3], [3; 16]);
    }

    #[test]
    fn portable_core_refuses_levels_above_el1_on_encode_and_decode() {
        for pstate in [0x3c9, 0x3cd] {
            let mut state = el1_state(0x30d0_1805, 0);
            state.pstate = pstate;
            assert!(Portable::new(state.clone(), None).is_err());
            let mut forged = PORTABLE_MAGIC.to_vec();
            serde_json::to_writer(
                &mut forged,
                &serde_json::json!({"state": state, "model": null}),
            )
            .unwrap();
            assert!(Portable::decode(&forged).is_err());
        }
    }

    #[test]
    fn portable_model_must_agree_with_the_carried_registers() {
        let model = model(1);
        // SCTLR differs from the model's.
        assert!(Portable::new(el1_state(model.sctlr() ^ 4, 1), Some(model.clone())).is_err());
        // CSSELR differs from the model's selector.
        assert!(Portable::new(el1_state(model.sctlr(), 2), Some(model.clone())).is_err());
        // The modeled cache/control registers are an EL1 contract.
        let mut el0 = el1_state(model.sctlr(), 1);
        el0.pstate = 0x3c0;
        assert!(Portable::new(el0, Some(model.clone())).is_err());
        // A forged noncanonical model is refused, as are unknown fields.
        let state = el1_state(model.sctlr(), 1);
        let mut value = serde_json::json!({"state": state, "model": model});
        value["model"]["mpidr"] = 0x1u64.into();
        let mut forged = PORTABLE_MAGIC.to_vec();
        serde_json::to_writer(&mut forged, &value).unwrap();
        assert!(Portable::decode(&forged).is_err());
        let mut value = serde_json::json!({"state": state, "model": null, "exclusive": 1});
        value["state"]["pc"] = 4.into();
        let mut forged = PORTABLE_MAGIC.to_vec();
        serde_json::to_writer(&mut forged, &value).unwrap();
        assert!(Portable::decode(&forged).is_err());
    }
}
