use super::*;
use std::sync::atomic::fence;

const CSSELR: u16 = 0xd000;
const CCSIDR: u16 = 0xc800;
const CLIDR: u16 = 0xc801;
// CCSIDR values for the Cortex-A53, selected by CSSELR's level and InD fields.
const A53_CCSIDR: [u64; 3] = [0x700fe01a, 0x201fe00a, 0x707fe07a];

pub(super) enum Effect {
    Retired,
    Reschedule,
    Retry,
    Framework,
}

impl Core {
    pub(super) fn execute_system(&self, pc: u64, word: u32) -> Result<Effect, String> {
        if let Some(exclusive) = arm64::decode_exclusive(word)? {
            self.execute_exclusive(exclusive)?;
        } else if word & 0xfffff0ff == 0xd503305f {
            self.clear_reservation()?;
        } else {
            match word {
                0xd508751f => self.invalidate_code(None)?,    // IC IALLU
                0xd508871f => self.invalidate_translation()?, // TLBI VMALLE1
                0xd508831f => {
                    // TLBI VMALLE1IS
                    let epoch = self.state.cluster.tlb_epoch.fetch_add(1, Ordering::AcqRel) + 1;
                    self.state.tlb_epoch.set(epoch);
                    self.invalidate_translation()?;
                }
                _ if word & 0xffd00000 == 0xd5100000 => {
                    let effect = self.execute_system_register(word)?;
                    match effect {
                        Effect::Retired => (),
                        Effect::Reschedule => {
                            self.write_register(Register::Pc, &pc.wrapping_add(4).to_le_bytes())?;
                            return Ok(effect);
                        }
                        _ => return Ok(effect),
                    }
                }
                _ => {
                    return Err(format!(
                        "unsupported Dynarmic A64 system instruction {word:#010x} at {pc:#x}"
                    ));
                }
            }
        }
        self.write_register(Register::Pc, &pc.wrapping_add(4).to_le_bytes())?;
        Ok(Effect::Retired)
    }

    fn execute_system_register(&self, word: u32) -> Result<Effect, String> {
        let encoding = ((word >> 5) & 0xffff) as u16;
        let rt = (word & 31) as u8;
        let read = word & (1 << 21) != 0;
        if arm64::interrupt_controller_register(encoding) {
            let port = self.interrupt_port.borrow();
            let Some(port) = port.as_ref() else {
                return Ok(Effect::Framework);
            };
            let pstate = unsafe { ffi::dynarmic_a64_get_reg(self.state.jit(), 33) };
            arm64::validate_framework_register_access(encoding, pstate)?;
            let source = (!read).then(|| self.x_or_zero(rt));
            let Some((value, changed)) =
                port.access(encoding, source, false, self.system_read(0xf088)? & 1 != 0)?
            else {
                return Ok(Effect::Retry);
            };
            if read {
                self.set_x_or_zero(rt, value);
            }
            if changed {
                return Ok(Effect::Reschedule);
            }
        } else if arm64::framework_instruction(word) {
            return Ok(Effect::Framework);
        } else if read {
            let value = match encoding {
                CCSIDR => A53_CCSIDR
                    .get(self.state.control(CSSELR) as usize)
                    .copied()
                    .unwrap_or(0),
                CLIDR => 0x0a200023,
                0xd801 => 0x84448004,                            // CTR_EL0
                0xc000 => 0x410fd034,                            // MIDR_EL1
                0xc005 => self.state.control(0xc005),            // MPIDR_EL1
                0xc681 | CSSELR => self.state.control(encoding), // CONTEXTIDR_EL1, CSSELR_EL1
                SCTLR | TTBR0 | TTBR1 | TCR | MAIR => self.state.control(encoding),
                _ => {
                    return Err(format!(
                        "unsupported Dynarmic A64 read of system register {encoding:#06x}"
                    ));
                }
            };
            self.set_x_or_zero(rt, value);
        } else {
            let value = self.x_or_zero(rt);
            match encoding {
                SCTLR | TTBR0 | TTBR1 | TCR | MAIR | 0xc681 => {
                    self.system_write(encoding, value)?
                }
                CSSELR => self.system_write(encoding, value & 15)?,
                _ => {
                    return Err(format!(
                        "unsupported Dynarmic A64 write of system register {encoding:#06x}"
                    ));
                }
            }
        }
        Ok(Effect::Retired)
    }

    fn x_or_zero(&self, index: u8) -> u64 {
        if index == 31 {
            0
        } else {
            unsafe { ffi::dynarmic_a64_get_reg(self.state.jit(), u32::from(index)) }
        }
    }

    fn set_x_or_zero(&self, index: u8, value: u64) {
        if index != 31 {
            unsafe { ffi::dynarmic_a64_set_reg(self.state.jit(), u32::from(index), value) };
        }
    }

    pub(super) fn clear_reservation(&self) -> Result<(), String> {
        self.state.monitors()?.clear(self.state.reservation);
        Ok(())
    }

    fn execute_exclusive(&self, op: arm64::Exclusive) -> Result<(), String> {
        let address = unsafe { ffi::dynarmic_a64_get_reg(self.state.jit(), u32::from(op.base)) };
        let width = usize::from(op.bytes);
        let bytes = if op.pair { width * 2 } else { width };
        if !address.is_multiple_of(bytes as u64) {
            return Err(format!("unaligned A64 exclusive transfer at {address:#x}"));
        }
        let access = if op.load { Access::Read } else { Access::Write };
        let physical = self.state.physical(address, access)?;
        let (pointer, physical) = self.state.ram(physical, bytes, Some(access))?;
        let mut monitors = self.state.monitors()?;
        let mut value = [0; 16];
        if op.load {
            unsafe { memory::read_shared(pointer, &mut value[..width]) };
            let mut first = [0; 8];
            first[..width].copy_from_slice(&value[..width]);
            self.set_x_or_zero(op.first, u64::from_le_bytes(first));
            if op.pair {
                let mut second = [0; 8];
                unsafe { memory::read_shared(pointer.add(width), &mut second[..width]) };
                self.set_x_or_zero(op.second, u64::from_le_bytes(second));
            }
            monitors.load(self.state.reservation, physical, bytes);
            if op.acquire_release {
                fence(Ordering::Acquire);
            }
        } else if monitors.store(self.state.reservation, physical, bytes) {
            value[..width].copy_from_slice(&self.x_or_zero(op.first).to_le_bytes()[..width]);
            if op.pair {
                value[width..bytes]
                    .copy_from_slice(&self.x_or_zero(op.second).to_le_bytes()[..width]);
            }
            if op.acquire_release {
                fence(Ordering::Release);
            }
            monitors.written(Some((physical, bytes)))?;
            // A monitor-protected pair must retain its two element widths.
            unsafe {
                self.state.store(pointer, &value[..width]);
                if op.pair {
                    self.state.store(pointer.add(width), &value[width..bytes]);
                }
            }
            self.set_x_or_zero(op.status, 0);
        } else {
            self.set_x_or_zero(op.status, 1);
        }
        Ok(())
    }
}
