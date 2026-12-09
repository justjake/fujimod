//! Fixed architectural fields; no vCPU IDs, pointers, hooks or host clock state.
use super::*;
const MAGIC: &[u8; 8] = b"FMHVF002";
const FIXED_LENGTH: usize = 8 + 35 * 8 + 32 * 16 + SYSTEM.len() * 10 + 2 + 40;
const MODEL_LIMIT: usize = 4096;
/// MIDR_EL1, read to identify the source core.
const MIDR: u16 = 0xc000;
/// AFSR0_EL1, AFSR1_EL1 and AMAIR_EL1: registers this engine restores that the
/// portable form does not carry, because a Cortex-A53 implements them as RES0.
const A53_RES0: [u16; 3] = [0xc288, 0xc289, 0xc518];

impl Registers {
    pub fn export(&self) -> Result<Vec<u8>, String> {
        if self
            .system
            .iter()
            .map(|(id, _)| *id)
            .ne(SYSTEM.iter().copied())
        {
            return Err("HVF snapshot system-register layout differs".into());
        }
        self.validate_model(self.model.as_ref().map(|model| model.config()))?;
        let model = serde_json::to_vec(&self.model).map_err(|error| error.to_string())?;
        if model.len() > MODEL_LIMIT {
            return Err("HVF snapshot AArch64 model extent is too large".into());
        }
        let mut out = Vec::with_capacity(FIXED_LENGTH + 4 + model.len());
        out.extend_from_slice(MAGIC);
        for value in self.core {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for vector in self.vectors {
            out.extend_from_slice(&vector);
        }
        for (id, value) in &self.system {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend(self.interrupts.map(u8::from));
        out.extend_from_slice(&self.exclusive.to_bytes());
        out.extend_from_slice(&(model.len() as u32).to_le_bytes());
        out.extend_from_slice(&model);
        Ok(out)
    }
    pub fn import(bytes: &[u8]) -> Result<Self, String> {
        if let Some(portable) = arm64::checkpoint::Portable::decode(bytes)? {
            return Self::from_portable(&portable);
        }
        if bytes.len() < FIXED_LENGTH + 4 || &bytes[..8] != MAGIC {
            return Err("invalid HVF CPU snapshot schema/extent".into());
        }
        let model_length =
            u32::from_le_bytes(bytes[FIXED_LENGTH..FIXED_LENGTH + 4].try_into().unwrap()) as usize;
        if model_length > MODEL_LIMIT || bytes.len() != FIXED_LENGTH + 4 + model_length {
            return Err("invalid HVF CPU snapshot model extent".into());
        }
        let model: Option<arm64::cortex_a53::State> =
            serde_json::from_slice(&bytes[FIXED_LENGTH + 4..])
                .map_err(|error| format!("invalid HVF CPU snapshot model: {error}"))?;
        let mut cursor = 8;
        let mut core = [0; 35];
        for value in &mut core {
            *value = u64::from_le_bytes(bytes[cursor..cursor + 8].try_into().unwrap());
            cursor += 8;
        }
        if core[ffi::PSTATE as usize] & (1 << 21) != 0 {
            return Err("HVF snapshot contains backend single-step state".into());
        }
        let mut vectors = [[0; 16]; 32];
        for vector in &mut vectors {
            vector.copy_from_slice(&bytes[cursor..cursor + 16]);
            cursor += 16;
        }
        let mut system = Vec::with_capacity(SYSTEM.len());
        for &expected in SYSTEM {
            let id = u16::from_le_bytes(bytes[cursor..cursor + 2].try_into().unwrap());
            let value = u64::from_le_bytes(bytes[cursor + 2..cursor + 10].try_into().unwrap());
            if id != expected {
                return Err("HVF snapshot system-register layout differs".into());
            }
            system.push((id, value));
            cursor += 10;
        }
        if bytes[cursor] > 1 || bytes[cursor + 1] > 1 {
            return Err("HVF snapshot interrupt encoding differs".into());
        }
        let interrupts = [bytes[cursor] != 0, bytes[cursor + 1] != 0];
        let exclusive = exclusive::Saved::from_bytes(&bytes[cursor + 2..FIXED_LENGTH])?;
        let saved = Self {
            core,
            vectors,
            system,
            interrupts,
            exclusive,
            model,
        };
        saved.validate_model(saved.model.as_ref().map(|model| model.config()))?;
        Ok(saved)
    }
    /// Install a core another engine stopped at EL0 or EL1. Adapted from
    /// justjake/fujimod#1147 (635e404bc5). Registers this engine keeps that the
    /// portable form does not carry (AFSR0/1, AMAIR) read as zero, the stack
    /// PSTATE.SPSel selects is the captured SP, the explicit model travels as
    /// captured, and no exclusive reservation survives the switch. The receiving
    /// processor's model configuration and affinity are checked on restore.
    fn from_portable(portable: &arm64::checkpoint::Portable) -> Result<Self, String> {
        let state = portable.state();
        let pstate = u64::from(state.pstate());
        if pstate & (1 << 21) != 0 {
            return Err("portable ARMv8-A snapshot contains single-step state".into());
        }
        let mut core = [0; 35];
        core[..31].copy_from_slice(state.registers());
        core[ffi::PC as usize] = state.pc();
        core[ffi::FPCR as usize] = u64::from(state.fpcr());
        core[ffi::FPSR as usize] = u64::from(state.fpsr());
        core[ffi::PSTATE as usize] = pstate;
        let selected = if pstate & 1 != 0 { 0xe208 } else { 0xc208 };
        let midr = state.system_register(MIDR).unwrap_or(0);
        let cortex_a53 = midr >> 24 == 0x41 && (midr >> 4) & 0xfff == 0xd03;
        let system = SYSTEM
            .iter()
            .map(|&id| {
                let value = if id == selected {
                    Some(state.sp())
                } else {
                    state.system_register(id).or_else(|| {
                        // A Cortex-A53 implements these as RES0 (Cortex-A53
                        // TRM, AArch64 register summary), so zero is the
                        // source core's value, not a guess.
                        (cortex_a53 && A53_RES0.contains(&id)).then_some(0)
                    })
                };
                value.map(|value| (id, value)).ok_or_else(|| {
                    if A53_RES0.contains(&id) {
                        format!(
                            "portable ARMv8-A snapshot lacks {id:#x}, RES0 only on a \
                             Cortex-A53, and its MIDR is {midr:#x}"
                        )
                    } else {
                        format!("portable ARMv8-A snapshot lacks system register {id:#x}")
                    }
                })
            })
            .collect::<Result<_, String>>()?;
        let (irq, fiq) = state
            .interrupt_pins()
            .ok_or("portable ARMv8-A snapshot lacks its interrupt pin levels")?;
        let mut none = b"FJEXCL01".to_vec();
        none.resize(40, 0);
        let saved = Self {
            core,
            vectors: *state.vectors(),
            system,
            interrupts: [irq, fiq],
            exclusive: exclusive::Saved::from_bytes(&none)?,
            model: portable.model().cloned(),
        };
        saved.validate_model(saved.model.as_ref().map(|model| model.config()))?;
        Ok(saved)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modeled_checkpoint_preserves_selector_and_controls_and_refuses_inconsistency() {
        use arm64::cortex_a53::{CSSELR_EL1, Config, SCTLR_EL1, State};
        let mut model = State::new(Config::reference(), 0x180).unwrap();
        model.access(CSSELR_EL1, Some(2)).unwrap();
        let mut monitors = exclusive::Monitors::default();
        let owner = monitors.register(64).unwrap();
        let mut core = [0; 35];
        core[ffi::PSTATE as usize] = 0x3c5;
        let mut state = Registers {
            core,
            vectors: [[0; 16]; 32],
            system: SYSTEM
                .iter()
                .map(|&id| {
                    (
                        id,
                        match id {
                            SCTLR_EL1 => model.sctlr(),
                            CSSELR_EL1 => 2,
                            _ => 0,
                        },
                    )
                })
                .collect(),
            interrupts: [false; 2],
            exclusive: monitors.save(owner),
            model: Some(model.clone()),
        };
        let bytes = state.export().unwrap();
        let imported = Registers::import(&bytes).unwrap();
        assert_eq!(imported.model, Some(model));
        assert_eq!(imported.export().unwrap(), bytes);
        assert!(imported.validate_model(None).is_err());
        let mut different = Config::reference();
        different.l2.sets = 512;
        assert!(imported.validate_model(Some(different)).is_err());
        let mut bad = bytes.clone();
        bad[FIXED_LENGTH..FIXED_LENGTH + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Registers::import(&bad).is_err());
        let mut bad = bytes;
        let slot = SYSTEM.iter().position(|&id| id == CSSELR_EL1).unwrap();
        bad[8 + 35 * 8 + 32 * 16 + slot * 10 + 2] = 0;
        assert!(Registers::import(&bad).is_err());
        state.core[ffi::PSTATE as usize] = 0;
        assert!(state.export().is_err());
        state.core[ffi::PSTATE as usize] = 0x3c5;
        state
            .system
            .iter_mut()
            .find(|(id, _)| *id == SCTLR_EL1)
            .unwrap()
            .1 ^= 4;
        assert!(state.export().is_err());
    }
    #[test]
    fn architecture_roundtrip_preserves_bits_and_rejects_truncation_unknown_registers_and_debug_state()
     {
        let mut monitors = exclusive::Monitors::default();
        let owner = monitors.register(64).unwrap();
        monitors.load(owner, 0x12340, 8);
        let mut core = std::array::from_fn(|i| (i as u64) << 45 | i as u64);
        core[ffi::PSTATE as usize] = 0x3c5;
        let state = Registers {
            core,
            vectors: std::array::from_fn(|i| [i as u8; 16]),
            system: SYSTEM
                .iter()
                .map(|id| (*id, u64::from(*id) << 40))
                .collect(),
            interrupts: [true, false],
            exclusive: monitors.save(owner),
            model: None,
        };
        let bytes = state.export().unwrap();
        assert_eq!(Registers::import(&bytes).unwrap().export().unwrap(), bytes);
        for n in 0..bytes.len() {
            assert!(Registers::import(&bytes[..n]).is_err());
        }
        let mut bad = bytes.clone();
        bad[8 + 35 * 8 + 32 * 16] ^= 1;
        assert!(Registers::import(&bad).is_err());
        let mut bad = bytes;
        bad[8 + ffi::PSTATE as usize * 8 + 2] |= 1 << 5;
        assert!(Registers::import(&bad).is_err());
    }
    // Adapted from justjake/fujimod#1147 (635e404bc5), with the explicit model carried.
    fn portable(pstate: u32, model: Option<arm64::cortex_a53::State>) -> Vec<u8> {
        use fujimod_emulator_cpu::arm64::checkpoint::SYSTEM as PORTABLE_SYSTEM;
        let system: Vec<u64> = PORTABLE_SYSTEM
            .iter()
            .map(|&id| match (id, &model) {
                (0xc080, Some(model)) => model.sctlr(),
                (0xd000, Some(model)) => model.clone().access(0xd000, None).unwrap().unwrap(),
                _ => u64::from(id) << 8,
            })
            .collect();
        let state = serde_json::json!({
            "midr": 0x410f_d034u32,
            "pstate": pstate,
            "registers": (0..31u64).map(|i| i + 100).collect::<Vec<_>>(),
            "sp": 0xaa000,
            "pc": 0x5847c,
            "fpcr": 0,
            "fpsr": 0x10,
            "vectors": (0..32u8).map(|i| vec![i; 16]).collect::<Vec<_>>(),
            "system": system,
            "interrupt_pins": [true, false],
        });
        let mut bytes = fujimod_emulator_cpu::arm64::checkpoint::PORTABLE_MAGIC.to_vec();
        bytes.extend(
            serde_json::to_vec(&serde_json::json!({"state": state, "model": model})).unwrap(),
        );
        bytes
    }
    #[test]
    fn a_portable_core_from_another_engine_installs_with_its_stack_and_model() {
        use arm64::cortex_a53::{CSSELR_EL1, Config, State};
        let mut model =
            State::with_affinity(Config::reference(), 0x30d0_1805, 0x8000_0001).unwrap();
        model.access(CSSELR_EL1, Some(2)).unwrap();
        // EL1h: the captured SP is SP_EL1; SP_EL0 keeps its own value.
        let registers = Registers::import(&portable(0x3c5, Some(model.clone()))).unwrap();
        assert_eq!(registers.core[0], 100);
        assert_eq!(registers.core[ffi::PC as usize], 0x5847c);
        assert_eq!(registers.core[ffi::PSTATE as usize], 0x3c5);
        let value = |id| registers.system.iter().find(|(r, _)| *r == id).unwrap().1;
        assert_eq!(value(0xe208), 0xaa000);
        assert_eq!(value(0xc208), 0xc208 << 8);
        // Registers HVF keeps that the portable form does not carry read as zero.
        assert_eq!((value(0xc288), value(0xc289), value(0xc518)), (0, 0, 0));
        assert_eq!(registers.interrupts, [true, false]);
        assert_eq!(registers.model, Some(model.clone()));
        registers.validate_model(Some(Config::reference())).unwrap();
        registers.validate_affinity(Some(0x8000_0001)).unwrap();
        // The receiver's own configuration still decides: a different model refuses.
        let mut other = Config::reference();
        other.l2.sets = 512;
        assert!(registers.validate_model(Some(other)).is_err());
        assert!(registers.validate_model(None).is_err());
        // The result exports and reimports as this engine's own format.
        let native = registers.export().unwrap();
        assert!(native.starts_with(MAGIC));
        assert_eq!(Registers::import(&native).unwrap().model, Some(model));
        // An unmodeled EL1t core stays unmodeled; its captured SP is SP_EL0.
        let plain = Registers::import(&portable(0x3c4, None)).unwrap();
        assert_eq!(plain.model, None);
        assert_eq!(
            plain.system.iter().find(|(r, _)| *r == 0xc208).unwrap().1,
            0xaa000
        );
        // Above EL1, or with single-step state, the core does not install.
        assert!(Registers::import(&portable(0x3cd, None)).is_err());
        assert!(Registers::import(&portable(0x3c5 | 1 << 21, None)).is_err());
    }

    fn edited(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let bytes = portable(0x3c5, None);
        let magic = fujimod_emulator_cpu::arm64::checkpoint::PORTABLE_MAGIC.len();
        let mut value: serde_json::Value = serde_json::from_slice(&bytes[magic..]).unwrap();
        edit(&mut value["state"]);
        let mut bytes = bytes[..magic].to_vec();
        bytes.extend(serde_json::to_vec(&value).unwrap());
        bytes
    }

    #[test]
    fn a_portable_core_never_fills_unknown_state_with_zero() {
        // Every register HVF restores is carried, except the three a Cortex-A53
        // implements as RES0; nothing else may be invented.
        use fujimod_emulator_cpu::arm64::checkpoint::SYSTEM as PORTABLE_SYSTEM;
        for id in SYSTEM {
            assert!(
                PORTABLE_SYSTEM.contains(id) || A53_RES0.contains(id),
                "{id:#x} is neither carried nor RES0"
            );
        }
        // Unknown interrupt pin levels refuse instead of reading as low.
        let error = Registers::import(&edited(|state| {
            state.as_object_mut().unwrap().remove("interrupt_pins");
        }))
        .err()
        .unwrap();
        assert!(error.contains("interrupt"), "{error}");
        // The RES0 registers are zero only for a Cortex-A53; another core refuses.
        let error = Registers::import(&edited(|state| state["midr"] = 0x410f_d070u32.into()))
            .err()
            .unwrap();
        assert!(error.contains("Cortex-A53"), "{error}");
    }
}
