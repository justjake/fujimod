//! Fixed architectural fields; no vCPU IDs, pointers, hooks or host clock state.
use super::*;
const MAGIC: &[u8; 8] = b"FMHVF001";
const LENGTH: usize = 8 + 35 * 8 + 32 * 16 + SYSTEM.len() * 10 + 2 + 40;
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
        let mut out = Vec::with_capacity(LENGTH);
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
        Ok(out)
    }
    pub fn import(bytes: &[u8]) -> Result<Self, String> {
        if let Some(state) = fujimod_emulator_cpu::arm64::checkpoint::State::decode_portable(bytes)?
        {
            return Self::from_portable(&state);
        }
        if bytes.len() != LENGTH || &bytes[..8] != MAGIC {
            return Err("invalid HVF CPU snapshot schema/extent".into());
        }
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
        let exclusive = exclusive::Saved::from_bytes(&bytes[cursor + 2..])?;
        Ok(Self {
            core,
            vectors,
            system,
            interrupts,
            exclusive,
        })
    }
}
impl Registers {
    /// Install a core another engine stopped at EL0 or EL1. Registers this
    /// engine keeps that the other did not capture (AFSR0/1, AMAIR) read as
    /// zero, and no exclusive reservation survives the switch.
    fn from_portable(
        state: &fujimod_emulator_cpu::arm64::checkpoint::State,
    ) -> Result<Self, String> {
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
        // The banked stack PSTATE.SPSel selects is the captured SP.
        let selected = if pstate & 1 != 0 { 0xe208 } else { 0xc208 };
        let system = SYSTEM
            .iter()
            .map(|&id| {
                let value = if id == selected {
                    state.sp()
                } else {
                    state.system_register(id).unwrap_or(0)
                };
                (id, value)
            })
            .collect();
        let (irq, fiq) = state.interrupt_pins().unwrap_or((false, false));
        let mut none = b"FJEXCL01".to_vec();
        none.resize(40, 0);
        Ok(Self {
            core,
            vectors: *state.vectors(),
            system,
            interrupts: [irq, fiq],
            exclusive: exclusive::Saved::from_bytes(&none)?,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
    #[test]
    fn a_portable_el1_core_from_another_engine_installs_with_its_selected_stack() {
        let system: Vec<u64> = fujimod_emulator_cpu::arm64::checkpoint::SYSTEM
            .iter()
            .map(|&id| u64::from(id) << 8)
            .collect();
        let json = serde_json::json!({
            "midr": 0x410f_d034u32,
            "pstate": 0x3c4,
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
        bytes.extend(serde_json::to_vec(&json).unwrap());
        let registers = Registers::import(&bytes).unwrap();
        assert_eq!(registers.core[0], 100);
        assert_eq!(registers.core[ffi::PC as usize], 0x5847c);
        assert_eq!(registers.core[ffi::PSTATE as usize], 0x3c4);
        let value = |id| registers.system.iter().find(|(r, _)| *r == id).unwrap().1;
        // EL1t: the captured SP is SP_EL0; SP_EL1 keeps its own value.
        assert_eq!(value(0xc208), 0xaa000);
        assert_eq!(value(0xe208), 0xe208 << 8);
        assert_eq!(value(0xc600), 0xc600 << 8);
        assert_eq!(value(0xc288), 0);
        assert_eq!(registers.interrupts, [true, false]);
        // The result exports as this engine's own format.
        let native = registers.export().unwrap();
        assert!(native.starts_with(MAGIC));
        let mut el3 = json;
        el3["pstate"] = 0x3cd.into();
        let mut bytes = fujimod_emulator_cpu::arm64::checkpoint::PORTABLE_MAGIC.to_vec();
        bytes.extend(serde_json::to_vec(&el3).unwrap());
        assert!(Registers::import(&bytes).is_err());
    }
}
