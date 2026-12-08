//! Hypervisor counterpart of Unicorn's
//! `modeled_sctlr_writes_change_native_address_translation`. The Exact A53
//! model completes MSR SCTLR_EL1 in the worker and projects the value to the
//! native vCPU, so the next natively executed load must use the new regime.
use fujimod_emulator_cpu::{arm, arm64::cortex_a53::Config, *};
use fujimod_emulator_cpu_hvf::Vm;

fn system(encoding: u16) -> Register {
    Register::Arm64System(arm::SystemRegister::from_encoding(encoding))
}
fn set(cpu: &dyn Cpu, register: Register, value: u64) -> Result<(), String> {
    cpu.write_register(register, &value.to_le_bytes())
}
fn get(cpu: &dyn Cpu, register: Register) -> Result<u64, String> {
    let mut bytes = [0; 8];
    cpu.read_register(register, &mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}
fn run(cpu: &dyn Cpu, begin: u64, instructions: usize) -> Result<(), String> {
    let exit = cpu
        .run(Run {
            begin,
            until: None,
            watchdog_us: 2_000_000,
            instructions: Some(instructions),
        })
        .map_err(|error| error.to_string())?;
    if !matches!(exit, Exit::Stopped) {
        return Err(format!("unexpected modeled translation exit: {exit:?}"));
    }
    Ok(())
}

pub fn run_checks() -> Result<(), String> {
    const ALIAS: u64 = 0x21_1800;
    const PHYSICAL: u64 = 0x1_1800;
    const ALIAS_VALUE: u64 = 0xfedc_ba98_7654_3210;
    const PHYSICAL_VALUE: u64 = 0x1234_5678_9abc_def0;
    const ENABLED: u64 = 0x30d0_0801;
    const DISABLED: u64 = 0x30d0_0800;
    let msr_sctlr = |rt: u32| 0xd500_0000 | (0xc080 << 5) | rt;
    let ldr_x1 = |rt: u32| 0xf940_0020 | rt;

    let vm = Vm::new()?;
    let cpu = vm.cpu(Model::ArmV8A)?;
    cpu.configure_aarch64_model(Config::reference())?;
    cpu.map_zeroed(0x10000, 0x8000, 7)?;
    cpu.map_zeroed(0x21_0000, 0x4000, 7)?;
    cpu.write_memory(PHYSICAL, &PHYSICAL_VALUE.to_le_bytes())?;
    cpu.write_memory(ALIAS, &ALIAS_VALUE.to_le_bytes())?;
    // Level 1 points at a level 2 table that identity-maps the first 2 MiB
    // and aliases the next 2 MiB to it.
    cpu.write_memory(0x14000, &0x15003u64.to_le_bytes())?;
    for entry in [0x15000, 0x15008] {
        cpu.write_memory(entry, &0x701u64.to_le_bytes())?;
    }
    set(&cpu, system(0xc100), 0x14000)?; // TTBR0_EL1.
    set(&cpu, system(0xc102), 0x1_a59c_251c)?; // TCR_EL1.
    set(&cpu, system(0xc510), 0xff)?; // MAIR_EL1.
    set(&cpu, Register::X(1), ALIAS)?;
    set(&cpu, Register::X(4), ENABLED)?;
    set(&cpu, Register::X(5), DISABLED)?;
    let words = [
        ldr_x1(6),    // Disabled: warm any translation of the flat address.
        msr_sctlr(4), // Enable translation.
        ldr_x1(0),    // Through the alias.
        msr_sctlr(5), // Disable translation.
        ldr_x1(2),    // Through the physical address.
        msr_sctlr(4), // Enable translation again.
        ldr_x1(3),    // Through the alias.
    ];
    for (index, word) in words.into_iter().enumerate() {
        cpu.write_memory(0x10000 + index as u64 * 4, &word.to_le_bytes())?;
    }
    assert_eq!(cpu.translate(ALIAS, Access::Read)?, ALIAS);
    run(&cpu, 0x10000, 1)?;
    assert_eq!(get(&cpu, Register::X(6))?, ALIAS_VALUE);
    run(&cpu, 0x10004, 2)?;
    assert_eq!(get(&cpu, Register::X(0))?, PHYSICAL_VALUE);
    assert_eq!(get(&cpu, system(0xc080))?, ENABLED);
    assert_eq!(cpu.translate(ALIAS, Access::Read)?, PHYSICAL);
    run(&cpu, 0x1000c, 2)?;
    assert_eq!(get(&cpu, Register::X(2))?, ALIAS_VALUE);
    assert_eq!(get(&cpu, system(0xc080))?, DISABLED);
    assert_eq!(cpu.translate(ALIAS, Access::Read)?, ALIAS);
    run(&cpu, 0x10014, 2)?;
    assert_eq!(get(&cpu, Register::X(3))?, PHYSICAL_VALUE);
    assert_eq!(get(&cpu, system(0xc080))?, ENABLED);
    assert_eq!(cpu.translate(ALIAS, Access::Read)?, PHYSICAL);
    println!("PASS: modeled SCTLR_EL1 writes change native address translation");
    Ok(())
}
