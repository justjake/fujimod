//! Entitled, source-authored check of the bounded Exact A53 model.
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    panic!("a53_model requires macOS ARM64");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> Result<(), String> {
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
    fn run(cpu: &dyn Cpu, at: u64, instructions: usize) -> Result<(), String> {
        let exit = cpu
            .run(Run {
                begin: at,
                until: None,
                watchdog_us: 2_000_000,
                instructions: Some(instructions),
            })
            .map_err(|error| error.to_string())?;
        if !matches!(exit, Exit::Stopped) {
            return Err(format!("unexpected model check exit: {exit:?}"));
        }
        assert_eq!(cpu.instruction_progress(), Some(instructions as u64));
        Ok(())
    }
    let mrs = |encoding: u16, rt: u32| 0xd520_0000 | (u32::from(encoding) << 5) | rt;
    let msr = |encoding: u16, rt: u32| 0xd500_0000 | (u32::from(encoding) << 5) | rt;
    let vm = Vm::new()?;
    let cpu = vm.cpu(Model::ArmV8A)?;
    cpu.map_zeroed(0x10000, 0x4000, 7)?;
    let words = [
        mrs(0xc801, 0), // CLIDR_EL1.
        msr(0xd000, 1), // CSSELR_EL1.
        mrs(0xc800, 2), // CCSIDR_EL1.
        mrs(0xc080, 3), // SCTLR_EL1.
        msr(0xc080, 4),
        0xd503_201f, // NOP: native entry must not change the guest SCTLR.
        mrs(0xc080, 5),
        mrs(0xc000, 10), // MIDR_EL1.
        mrs(0xc005, 11), // MPIDR_EL1.
    ];
    for (index, word) in words.into_iter().enumerate() {
        cpu.write_memory(0x10000 + index as u64 * 4, &word.to_le_bytes())?;
    }
    set(&cpu, system(0xc005), 0x0002_0103)?;
    cpu.configure_aarch64_model(Config::reference())?;
    assert!(
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .is_err()
    );
    set(&cpu, Register::X(1), 2)?;
    set(&cpu, Register::X(4), 0x30d0_0804)?;
    run(&cpu, 0x10000, 9)?;
    assert_eq!(get(&cpu, Register::X(0))?, 0x0a20_0023);
    assert_eq!(get(&cpu, Register::X(2))?, 0x707f_e07a);
    assert_eq!(get(&cpu, Register::X(3))?, 0x30d0_0800);
    assert_eq!(get(&cpu, Register::X(5))?, 0x30d0_0804);
    assert_eq!(get(&cpu, Register::X(10))?, 0x410f_d034);
    assert_eq!(get(&cpu, Register::X(11))?, 0x8002_0103);
    assert_eq!(get(&cpu, system(0xc000))?, 0x410f_d034);
    assert_eq!(get(&cpu, system(0xc005))?, 0x8002_0103);
    for register in [0xc000, 0xc005] {
        let before = get(&cpu, system(register))?;
        assert!(set(&cpu, system(register), before).is_err());
        assert_eq!(get(&cpu, system(register))?, before);
    }
    assert_eq!(get(&cpu, system(0xc080))?, 0x30d0_0804);
    assert_eq!(get(&cpu, system(0xd000))?, 2);
    assert_eq!(get(&cpu, system(0xc800))?, 0x707f_e07a);
    assert!(cpu.configure_aarch64_model(Config::reference()).is_err());
    let saved = cpu.snapshot(None)?.export()?;
    set(&cpu, system(0xd000), 0)?;
    set(&cpu, system(0xc080), 0x30d0_0800)?;
    let imported = cpu.import_snapshot(&saved)?;
    // Import validates the payload but does not apply it.
    assert_eq!(get(&cpu, system(0xd000))?, 0);
    cpu.restore(&*imported)?;
    assert_eq!(get(&cpu, system(0xd000))?, 2);
    assert_eq!(get(&cpu, system(0xc080))?, 0x30d0_0804);
    run(&cpu, 0x10008, 1)?;
    assert_eq!(get(&cpu, Register::X(2))?, 0x707f_e07a);
    let other = vm.cpu(Model::ArmV8A)?;
    assert!(other.import_snapshot(&saved).is_err());
    set(&other, system(0xc005), 0x0002_0103)?;
    other.configure_aarch64_model(Config::reference())?;
    let imported = other.import_snapshot(&saved)?;
    other.restore(&*imported)?;
    assert_eq!(get(&other, system(0xd000))?, 2);
    assert_eq!(get(&other, system(0xc005))?, 0x8002_0103);
    run(&other, 0x10018, 1)?;
    assert_eq!(get(&other, Register::X(5))?, 0x30d0_0804);
    // Source-authored cache maintenance, matching Unicorn's model test.
    // Derive all set/way operands from CCSIDR rather than assuming geometry.
    let cache_loop = [
        0xd51a_001f_u32, // MSR CSSELR_EL1, XZR: L1 data.
        0xd503_3fdf,     // ISB.
        0xd539_0000,     // MRS X0, CCSIDR_EL1.
        0x5303_3001,     // UBFX W1, W0, #3, #10: maximum way.
        0x5ac0_1022,     // CLZ W2, W1: way shift.
        0x1200_0803,     // AND W3, W0, #7: encoded line size.
        0x1100_1063,     // ADD W3, W3, #4: line shift.
        0x530d_6c04,     // UBFX W4, W0, #13, #15: maximum set.
        0xd280_0007,     // MOV X7, #0: completed cache operations.
        0x2a04_03e5,     // outer: MOV W5, W4.
        0x1ac2_2026,     // inner: LSL W6, W1, W2.
        0x1ac3_20a8,     // LSL W8, W5, W3.
        0x2a08_00c6,     // ORR W6, W6, W8: set/way operand.
        0xd508_7e46,     // DC CISW, X6.
        0x9100_04e7,     // ADD X7, X7, #1.
        0x7100_04a5,     // SUBS W5, W5, #1.
        0x54ff_ff45,     // B.PL inner.
        0x7100_0421,     // SUBS W1, W1, #1.
        0x54ff_fee5,     // B.PL outer.
        0xd503_3f9f,     // DSB SY.
        0xf900_0127,     // STR X7, [X9].
    ];
    for (index, word) in cache_loop.into_iter().enumerate() {
        cpu.write_memory(0x10100 + index as u64 * 4, &word.to_le_bytes())?;
    }
    cpu.write_memory(0x13000, &[0xa5; 24])?;
    set(&cpu, Register::X(9), 0x13008)?;
    // Nine setup instructions, four ways with one setup/two branch controls
    // each and seven instructions per set, then barrier/store: 3607 retired.
    run(&cpu, 0x10100, 9 + 4 * (3 + 7 * 128) + 2)?;
    assert_eq!(get(&cpu, Register::Pc)?, 0x10154);
    for (register, expected) in [
        (0, 0x700f_e01a),
        (1, 0xffff_ffff),
        (2, 30),
        (3, 6),
        (4, 127),
        (5, 0xffff_ffff),
        (6, 0),
        (7, 512),
    ] {
        assert_eq!(get(&cpu, Register::X(register))?, expected);
    }
    let mut observed = [0; 24];
    cpu.read_memory(0x13000, &mut observed)?;
    let mut expected = [0xa5; 24];
    expected[8..16].copy_from_slice(&512_u64.to_le_bytes());
    assert_eq!(observed, expected);
    assert_eq!(get(&cpu, system(0xd000))?, 0);
    // Framework instructions are unentered exits. The owner observes the
    // pre-entry clock, completes the instruction, and charges it exactly once.
    // Exercise a timer read/write and every scheduler hint independently.
    for word in [
        mrs(0xdf01, 12), // CNTPCT_EL0.
        msr(0xdf22, 12), // CNTP_CVAL_EL0.
        0xd503_205f,     // WFE.
        0xd503_207f,     // WFI.
        0xd503_209f,     // SEV.
        0xd503_20bf,     // SEVL.
    ] {
        for (index, instruction) in [0xd503_201f, word, 0x9100_058c].into_iter().enumerate() {
            cpu.write_memory(0x10300 + index as u64 * 4, &instruction.to_le_bytes())?;
        }
        set(&cpu, Register::X(12), 40)?;
        run(&cpu, 0x10300, 1)?;
        assert_eq!(get(&cpu, Register::Pc)?, 0x10304);
        for (begin, expected_progress) in [(0x10300, 1), (0x10304, 0)] {
            let exit = cpu
                .run(Run {
                    begin,
                    until: None,
                    watchdog_us: 2_000_000,
                    instructions: Some(3),
                })
                .map_err(|error| error.to_string())?;
            assert!(
                matches!(exit, Exit::BeforeInstruction(observed) if observed == word),
                "framework instruction {word:#010x} entered early: {exit:?}"
            );
            assert_eq!(cpu.instruction_progress(), Some(expected_progress));
            assert_eq!(get(&cpu, Register::Pc)?, 0x10304);
            assert_eq!(get(&cpu, Register::X(12))?, 40);
        }
        // An owner can stop at the entry without consuming or completing it.
        let exit = cpu
            .run(Run {
                begin: 0x10304,
                until: Some(0x10304),
                watchdog_us: 2_000_000,
                instructions: Some(1),
            })
            .map_err(|error| error.to_string())?;
        assert!(matches!(exit, Exit::Stopped));
        assert_eq!(cpu.instruction_progress(), Some(0));
        assert_eq!(get(&cpu, Register::Pc)?, 0x10304);
        // Simulate owner completion; resumed native execution must neither
        // repeat the framework instruction nor charge it in backend progress.
        set(&cpu, Register::Pc, 0x10308)?;
        run(&cpu, 0x10308, 1)?;
        assert_eq!(get(&cpu, Register::Pc)?, 0x1030c);
        assert_eq!(get(&cpu, Register::X(12))?, 41);
    }
    let wrong_affinity = vm.cpu(Model::ArmV8A)?;
    set(&wrong_affinity, system(0xc005), 0x0002_0102)?;
    wrong_affinity.configure_aarch64_model(Config::reference())?;
    let before = wrong_affinity.snapshot(None)?.export()?;
    assert!(
        wrong_affinity
            .import_snapshot(&saved)
            .err()
            .unwrap()
            .contains("affinity differs")
    );
    assert_eq!(wrong_affinity.snapshot(None)?.export()?, before);
    for register in [0xc000, 0xc005] {
        cpu.write_memory(0x10200, &msr(register, 0).to_le_bytes())?;
        assert!(run(&cpu, 0x10200, 1).unwrap_err().contains("read-only"));
        assert_eq!(cpu.instruction_progress(), Some(0));
        assert_eq!(get(&cpu, Register::Pc)?, 0x10200);
    }
    let different = vm.cpu(Model::ArmV8A)?;
    let mut config = Config::reference();
    config.l2.sets = 512;
    different.configure_aarch64_model(config)?;
    assert!(different.import_snapshot(&saved).is_err());
    set(&different, Register::Pstate, 0)?;
    assert!(
        different
            .run(Run {
                begin: 0x10000,
                until: None,
                watchdog_us: 2_000_000,
                instructions: Some(1),
            })
            .is_err()
    );
    // A prefetch has no modeled store footprint. DC ZVA invalidates only
    // reservations overlapping its native, naturally aligned zero block.
    let reserved = vm.cpu(Model::ArmV8A)?;
    let writer = vm.cpu(Model::ArmV8A)?;
    reserved.map_zeroed(0x40000, 0x44000, 7)?;
    reserved.write_memory(0x80000, &0x401_u64.to_le_bytes())?;
    reserved.write_memory(0x80008, &0x401_u64.to_le_bytes())?; // VA alias of the same block.
    for (core, affinity) in [(&reserved, 0), (&writer, 1)] {
        set(core, system(0xc005), affinity)?;
        core.configure_aarch64_model(Config::reference())?;
        set(core, system(0xc100), 0x80000)?; // TTBR0_EL1: identity 1 GiB block.
        set(core, system(0xc102), 32)?; // TCR_EL1.
        set(core, system(0xc510), 0xff)?; // MAIR_EL1: Normal WB memory.
        set(core, system(0xc080), 0x30d0_0805)?;
    }
    for (index, word) in [0x885f_7c20_u32, 0x8802_7c20].into_iter().enumerate() {
        reserved.write_memory(0x10400 + index as u64 * 4, &word.to_le_bytes())?;
    }
    writer.write_memory(0x10430, &mrs(0xd807, 15).to_le_bytes())?;
    run(&writer, 0x10430, 1)?;
    let dczid = get(&writer, Register::X(15))?;
    assert_eq!(dczid & 16, 0, "native DC ZVA must be available");
    let zero_bytes = 4_usize << (dczid & 15);
    assert!(zero_bytes <= 0x10000);
    let mut failures = Vec::new();
    for (name, word, address, should_fail) in [
        ("PRFM literal", 0xd800_0000_u32, 0x60000, false),
        ("PRFM immediate", 0xf980_0020, 0x60000, false),
        ("PRFUM unscaled", 0xf880_0020, 0x60000, false),
        ("PRFM register", 0xf8a2_6820, 0x60000, false),
        ("DC ZVA disjoint", 0xd50b_7421, 0x60003, false),
        ("DC ZVA overlapping", 0xd50b_7421, 0x40003, true),
        ("DC ZVA disjoint alias", 0xd50b_7421, 0x4006_0003, false),
        ("DC ZVA overlapping alias", 0xd50b_7421, 0x4004_0003, true),
        ("STR disjoint", 0xb900_0020, 0x60000, false),
        ("STR overlapping", 0xb900_0020, 0x40000, true),
    ] {
        writer.write_memory(0x10420, &word.to_le_bytes())?;
        writer.write_memory(0x40000, &vec![0xa5; zero_bytes + 16])?;
        writer.write_memory(0x60000, &vec![0xa5; zero_bytes + 16])?;
        set(&reserved, Register::X(1), 0x40000)?;
        set(&writer, Register::X(1), address)?;
        set(&writer, Register::X(2), 0)?;
        set(&writer, Register::X(0), 99)?;
        run(&reserved, 0x10400, 1)?;
        run(&writer, 0x10420, 1)?;
        assert_eq!(get(&writer, Register::Pc)?, 0x10424);
        if word == 0xd50b_7421 {
            let mut actual = vec![0xff; zero_bytes + 16];
            writer.read_virtual(
                address & !(zero_bytes as u64 - 1),
                Access::Read,
                &mut actual,
            )?;
            assert!(
                actual[..zero_bytes].iter().all(|&byte| byte == 0),
                "{name} did not zero its block"
            );
            assert_eq!(
                &actual[zero_bytes..],
                &[0xa5; 16],
                "{name} exceeded its block"
            );
        }
        set(&reserved, Register::X(0), 42)?;
        run(&reserved, 0x10404, 1)?;
        let status = get(&reserved, Register::X(2))?;
        if status != u64::from(should_fail) {
            failures.push(format!(
                "{name}: STXR status {status}, expected {}",
                u8::from(should_fail)
            ));
        } else {
            let mut actual = [0; 4];
            reserved.read_memory(0x40000, &mut actual)?;
            let expected = if !should_fail {
                42
            } else if word == 0xd50b_7421 {
                0
            } else {
                99
            };
            assert_eq!(u32::from_le_bytes(actual), expected, "{name} memory result");
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("; "));
    println!(
        "PASS: Exact A53 identity/affinity, SCTLR projection, cache loop, before-entry timer/hints, reservation footprints and portable restore"
    );
    Ok(())
}
