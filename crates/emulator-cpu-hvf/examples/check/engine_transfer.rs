//! Move a stopped board from Unicorn to Hypervisor.framework vCPUs and compare
//! it with the same board left running on Unicorn. Adapted from
//! justjake/fujimod#1147 (635e404bc5).
use fujimod_catalog_configuration::RunEngine;
use fujimod_emulator::board::{
    Board, InterruptMap,
    bus::{Bus, Mode},
    factory::*,
    keyframe::Keyframe,
};
use fujimod_emulator_cpu::{
    Model, Register, arm,
    arm64::checkpoint::{Portable, SYSTEM, State},
    timeline::Ratio,
};
use fujimod_emulator_devices::gic::SecurityStates;
use fujimod_emulator_ip_arm::gicv3::Gic;
use std::sync::Arc;

/// SPI 40, held pending at the distributor across the transfer.
const SPI: u32 = 40;
const CNTKCTL_EL1: u16 = 0xc708;
const SCTLR_EL1: u16 = 0xc080;
const PAR_EL1: u16 = 0xc3a0;
/// Bits an HVF vCPU reads back as set once it has run, where Unicorn reads
/// them clear: SCTLR_EL1.ITD and SED (bits 7 and 8), RES1 on a host without
/// AArch32 at EL0, and PAR_EL1 bit 11, RES1 in its no-fault format.
const HOST_RES1: [(u16, u128); 2] = [(SCTLR_EL1, 0x180), (PAR_EL1, 0x800)];

fn board(engine: RunEngine) -> Result<Board, String> {
    let mut board = Graph {
        processors: vec![Processor {
            cpu_backend: Default::default(),
            model: Model::ArmV8A,
            released: true,
            parked_until_sgi: false,
            registers: vec![
                (Register::Pc, 0x10000),
                (Register::Pstate, 0x3c5),
                (Register::X(1), 0x11000),
                (Register::X(2), 0x12000),
            ],
            mprofile: None,
            rprofile: None,
        }],
        ram: vec![Ram {
            base: 0x10000,
            size: 0x4000,
        }],
        mappings: vec![MemoryMap {
            core: 0,
            address: 0x10000,
            physical: 0x10000,
            size: 0x4000,
            permissions: 7,
        }],
        peripherals: vec![],
        dma_mappings: vec![],
        decoders: vec![],
        instructions_per_tick: Ratio::new(7, 3)?,
    }
    .build(
        Options::new(engine).with_translation_cache_size_bytes(1 << 20),
        Bus::new(Mode::Strict),
        Some(InterruptMap {
            cores: 1,
            gic: Box::new(Gic::new(vec![0], 128, SecurityStates::One)?),
            registers: fujimod_emulator::board::InterruptRegisters::GicV3 {
                distributor: 0x8000000,
                redistributor: 0x80a0000,
                stride: 0x20000,
            },
        }),
    )?;
    // loop: add x0,x0,#1; str w0,[x1]; ldr x3,[x2]; add x3,x3,x0; str x3,[x2];
    //       fmov d9,x3; msr tpidr_el0,x0; b loop
    let code = [
        0x91000400u32,
        0xb9000020,
        0xf9400043,
        0x8b000063,
        0xf9000043,
        0x9e670069,
        0xd51bd040,
        0x17fffff9,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect::<Vec<_>>();
    board.write_memory(0, 0x10000, &code)?;
    board.write_memory(0, 0x12000, &0x1234_5678_9abcu64.to_le_bytes())?;
    board.cpu(0)?.write_register(Register::V(9), &[0xa7; 16])?;
    board.cpu(0)?.write_register(
        Register::Arm64System(arm::SystemRegister::from_encoding(0xc600)),
        &0x10800u64.to_le_bytes(),
    )?;
    // The engines reset SCTLR_EL1 to different values; firmware sets its own.
    board.cpu(0)?.write_register(
        Register::Arm64System(arm::SystemRegister::from_encoding(SCTLR_EL1)),
        &0x30d0_0800u64.to_le_bytes(),
    )?;
    // CPACR_EL1.FPEN: FP and SIMD enabled at EL0/EL1, as firmware sets it
    // before using them. With it clear, HVF traps the FMOV and Unicorn does not.
    board.cpu(0)?.write_register(
        Register::Arm64System(arm::SystemRegister::from_encoding(0xc082)),
        &(0b11u64 << 20).to_le_bytes(),
    )?;
    Ok(board)
}

/// Every architectural value the portable form carries, read from the board.
fn architecture(board: &Board) -> Result<Vec<(String, Vec<u8>)>, String> {
    let cpu = board.cpu(0)?;
    let mut registers = (0..31u8)
        .map(Register::X)
        .chain([Register::Sp, Register::Pc, Register::Pstate])
        .chain([Register::Fpcr, Register::Fpsr])
        .chain((0..32u8).map(Register::V))
        // CNTKCTL_EL1 transfers, but HVF keeps it with the framework's timer
        // and refuses a register read, so it cannot be compared here.
        .chain(
            SYSTEM
                .iter()
                .filter(|&&id| id != CNTKCTL_EL1)
                .map(|&id| Register::Arm64System(arm::SystemRegister::from_encoding(id))),
        )
        .collect::<Vec<_>>();
    registers.dedup();
    registers
        .into_iter()
        .map(|register| {
            let mut bytes = [0; 16];
            // Engines report some registers at different widths; compare values.
            cpu.read_register(register, &mut bytes)?;
            Ok((format!("{register:?}"), bytes.to_vec()))
        })
        .collect()
}

/// The whole board except each engine's own processor encoding.
fn board_state(board: &Board) -> Result<fujimod_emulator::board::BoardState, String> {
    let mut state = board.complete_state()?;
    state.processors.clear();
    Ok(state)
}

/// What two engines must agree on: time, instruction counts, architectural
/// registers, RAM and the rest of the board.
#[derive(Clone)]
struct Observed {
    now: u64,
    instructions: Vec<u64>,
    architecture: Vec<(String, Vec<u8>)>,
    ram: Vec<u8>,
    board: fujimod_emulator::board::BoardState,
}

fn observe(board: &Board) -> Result<Observed, String> {
    let mut ram = vec![0; 0x4000];
    board.read_memory(0, 0x10000, &mut ram)?;
    Ok(Observed {
        now: board.now(),
        instructions: board.instruction_counts(),
        architecture: architecture(board)?,
        ram,
        board: board_state(board)?,
    })
}

/// Compare `ours` with `theirs`. A register in `host_res1` may differ only by
/// its listed bits, set in `ours` and clear in `theirs`; those are returned.
fn compare(
    stage: &str,
    ours: &Observed,
    theirs: &Observed,
    host_res1: &[(u16, u128)],
) -> Result<Vec<String>, String> {
    if ours.now != theirs.now {
        return Err(format!("{stage}: tick {} != {}", ours.now, theirs.now));
    }
    if ours.instructions != theirs.instructions {
        return Err(format!(
            "{stage}: instructions {:?} != {:?}",
            ours.instructions, theirs.instructions
        ));
    }
    let allowed = |name: &str| {
        host_res1.iter().find_map(|&(id, bits)| {
            (format!(
                "{:?}",
                Register::Arm64System(arm::SystemRegister::from_encoding(id))
            ) == name)
                .then_some(bits)
        })
    };
    let mut extra = Vec::new();
    for ((name, a), (_, b)) in ours.architecture.iter().zip(&theirs.architecture) {
        if a == b {
            continue;
        }
        let value = |bytes: &[u8]| u128::from_le_bytes(bytes.try_into().unwrap());
        let (a_value, b_value) = (value(a), value(b));
        let host = allowed(name).unwrap_or(0);
        if (a_value ^ b_value) & !host != 0 || b_value & !a_value != 0 {
            return Err(format!("{stage}: {name} {a:02x?} != {b:02x?}"));
        }
        extra.push(format!("{name} {:#x}", a_value & !b_value));
    }
    if ours.ram != theirs.ram {
        return Err(format!("{stage}: RAM differs"));
    }
    if ours.board != theirs.board {
        return Err(format!(
            "{stage}: board state differs\nours {:#?}\ntheirs {:#?}",
            ours.board, theirs.board
        ));
    }
    Ok(extra)
}

/// Set `bits` in `register` of a copy of `observed`.
fn with_bits(observed: &Observed, register: u16, bits: u128) -> Observed {
    let name = format!(
        "{:?}",
        Register::Arm64System(arm::SystemRegister::from_encoding(register))
    );
    let mut changed = observed.clone();
    let (_, bytes) = changed
        .architecture
        .iter_mut()
        .find(|(entry, _)| *entry == name)
        .unwrap();
    let value = u128::from_le_bytes(bytes[..].try_into().unwrap()) | bits;
    *bytes = value.to_le_bytes().to_vec();
    changed
}

/// Only the known host bits may differ, and only set on HVF.
fn unexpected_bits_are_rejected(hvf: &Observed, unicorn: &Observed) -> Result<(), String> {
    for (register, bits) in [(SCTLR_EL1, 1 << 9), (SCTLR_EL1, 1 << 0), (PAR_EL1, 1 << 0)] {
        if compare(
            "probe",
            &with_bits(hvf, register, bits),
            unicorn,
            &HOST_RES1,
        )
        .is_ok()
        {
            return Err(format!(
                "an unexpected bit {bits:#x} in {register:#x} on HVF was accepted"
            ));
        }
    }
    // A bit set on Unicorn alone is never a host bit.
    if compare(
        "probe",
        hvf,
        &with_bits(unicorn, SCTLR_EL1, 1 << 9),
        &HOST_RES1,
    )
    .is_ok()
    {
        return Err("a bit set only on Unicorn was accepted".into());
    }
    Ok(())
}

pub fn run() -> Result<(), String> {
    let mut unicorn = board(RunEngine::Unicorn)?;
    unicorn.raise_irq(0, SPI)?;
    unicorn.run_until(13, 17)?;
    if unicorn.exclusive_reservation_live()? {
        return Err("the transfer point holds an exclusive reservation".into());
    }
    if unicorn.cpu(0)?.aarch64_model_state()?.is_some() {
        return Err("the source core unexpectedly runs a reference model".into());
    }
    let encoded = unicorn.checkpoint(None)?.export()?;
    let states = vec![Some(Arc::<[u8]>::from(
        Portable::new(State::capture(unicorn.cpu(0)?)?, None)?.encode()?,
    ))];

    let (at_transfer, transferred) = {
        let mut hvf = board(RunEngine::Hypervisor)?;
        let rebound = Keyframe::for_engine(&encoded, &states, &hvf)?;
        let imported = hvf.import_keyframe(&rebound)?;
        hvf.restore_keyframe(&imported)?;
        let at_transfer = observe(&hvf)?;
        hvf.run_until(120, 17)?;
        (at_transfer, observe(&hvf)?)
    };
    let extra = compare("at the transfer", &at_transfer, &observe(&unicorn)?, &[])?;
    assert!(extra.is_empty());
    unicorn.run_until(120, 17)?;
    let unicorn = observe(&unicorn)?;
    if unicorn.instructions.iter().sum::<u64>() <= encoded_instructions(&encoded)? {
        return Err("the continuation ran no instructions".into());
    }
    // The same board run on HVF from reset, with no transfer, must match the
    // transferred one exactly. HVF permits one VM per process, so it runs
    // after the first is gone.
    let straight = {
        let mut straight = board(RunEngine::Hypervisor)?;
        straight.raise_irq(0, SPI)?;
        straight.run_until(120, 17)?;
        observe(&straight)?
    };
    compare(
        "against HVF from reset at tick 120",
        &transferred,
        &straight,
        &[],
    )?;
    unexpected_bits_are_rejected(&transferred, &unicorn)?;
    let extra = compare(
        "against uninterrupted Unicorn at tick 120",
        &transferred,
        &unicorn,
        &HOST_RES1,
    )?;
    println!(
        "PASS: a Unicorn board moved to fresh HVF vCPUs matches Unicorn at the transfer, \
         HVF from reset exactly through tick 120, and Unicorn through tick 120 except \
         host RES1 bits [{}]",
        extra.join(", ")
    );
    Ok(())
}

fn encoded_instructions(
    encoded: &fujimod_emulator_devices::checkpoint::Checkpoint,
) -> Result<u64, String> {
    Ok(Keyframe::portable_metadata(encoded)?.1.iter().sum())
}
