//! The measured internal-flash entry of the shared EXR II mask ROM.

use fujimod_emulator::board::StartupDeviceWrite;
use fujimod_emulator_cpu::arm;
use fujimod_emulator_session::Session;
use serde::Deserialize;
use std::collections::BTreeMap;

const SOURCE: &str = include_str!("../../../catalog/soc/exr2/rom-handoff.toml");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Handoff {
    pub rom_sha256: String,
    tick: u64,
    phase: u64,
    retired_instructions: usize,
    nand_readback: Vec<(u64, u64)>,
    writes: Vec<(u64, u64, u8, u64)>,
    write_overrides: BTreeMap<String, BTreeMap<String, u64>>,
    core0: Processor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Processor {
    cpsr: u32,
    registers: [u32; 16],
    sctlr: u32,
    mpu_selected: u32,
    mpu: Vec<[u32; 3]>,
}

impl Handoff {
    pub(crate) fn bundled() -> Result<Self, String> {
        toml::from_str(SOURCE).map_err(|error| format!("EXR II rom-handoff.toml: {error}"))
    }

    pub(crate) fn apply(&self, session: &mut Session) -> Result<(), String> {
        let body = session.definition["body_id"]
            .as_str()
            .ok_or("EXR II ROM hand-off needs a body")?;
        let overrides = self.write_overrides.get(body);
        let nand = session.nand_medium("nand")?;
        let geometry = if nand.options().page_bytes == 512 {
            4
        } else {
            1
        };
        let writes =
            self.writes
                .iter()
                .enumerate()
                .map(
                    |(index, &(tick, address, size, value))| StartupDeviceWrite {
                        tick,
                        address,
                        size,
                        value: overrides
                            .and_then(|values| values.get(&index.to_string()))
                            .copied()
                            .unwrap_or(value),
                    },
                );
        let nand_state = std::iter::once((0xfff5_2000, geometry))
            .chain(self.nand_readback.iter().copied())
            .map(|(address, value)| StartupDeviceWrite {
                tick: self.tick,
                address,
                size: 4,
                value,
            });
        session
            .board
            .initialize_device_bus(0, writes.chain(nand_state), self.tick, self.phase)?;
        load_stage_one(session)?;

        let cpu = session.board.cpu(0)?;
        let cp15 = |crn, crm, opc2, value: u32| {
            cpu.coprocessor(
                arm::Coprocessor {
                    cp: 15,
                    opc1: 0,
                    crn,
                    crm,
                    opc2,
                    secure: 0,
                    wide: false,
                },
                Some(u64::from(value)),
            )
        };
        for (index, &[base, size, access]) in self.core0.mpu.iter().enumerate() {
            cp15(6, 2, 0, index as u32)?;
            cp15(6, 1, 0, base)?;
            cp15(6, 1, 2, size)?;
            cp15(6, 1, 4, access)?;
        }
        cp15(6, 2, 0, self.core0.mpu_selected)?;
        cp15(1, 0, 0, self.core0.sctlr)?;
        session
            .board
            .write_register(0, arm::CPSR, u64::from(self.core0.cpsr))?;
        for (register, value) in arm::CORE.into_iter().zip(self.core0.registers) {
            session
                .board
                .write_register(0, register, u64::from(value))?;
        }
        let quantum = super::session_quantum(session)?;
        session
            .board
            .initialize_processor_turn(0, self.retired_instructions, quantum)
    }
}

pub(crate) fn load_stage_one(session: &mut Session) -> Result<(), String> {
    const FIRST_STAGE_BLOCK: usize = 2;
    const STAGE_BLOCKS: usize = 2;
    const MARKER_PAGES: u32 = 6;
    const MARKER_BYTE: usize = 5;

    if !session.board.epoch_is_unexecuted() {
        return Err("EXR II stage 1 requires an unexecuted board".into());
    }
    let nand = session.nand_medium("nand")?;
    let pages = nand.options().pages_per_block;
    let block_bytes = nand.options().page_bytes * pages as usize;
    let mut spare = [0; MARKER_BYTE + 1];
    let mut image = vec![0; STAGE_BLOCKS * block_bytes];
    let mut good = 0_usize;
    for block in 0..nand.options().bytes / block_bytes as u64 {
        let mut usable = true;
        for page in 0..MARKER_PAGES.min(pages) {
            nand.read_spare(block as u32 * pages + page, &mut spare)?;
            if spare[MARKER_BYTE] != 0xff {
                usable = false;
                break;
            }
        }
        if !usable {
            continue;
        }
        if let Some(index) = good.checked_sub(FIRST_STAGE_BLOCK) {
            let offset = index * block_bytes;
            nand.read(
                block * block_bytes as u64,
                &mut image[offset..offset + block_bytes],
            )?;
            if index + 1 == STAGE_BLOCKS {
                return session.board.write_physical(0, &image);
            }
        }
        good += 1;
    }
    Err("internal flash does not contain both EXR II stage-1 blocks".into())
}
