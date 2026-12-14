use super::*;
use arm64::cortex_a53::Config;

fn system(encoding: u16) -> Register {
    Register::Arm64System(arm::SystemRegister::from_encoding(encoding))
}

fn value(cpu: &dyn Cpu, register: Register) -> u64 {
    let mut bytes = [0; 8];
    cpu.read_register(register, &mut bytes).unwrap();
    u64::from_le_bytes(bytes)
}

fn cpu() -> Core {
    let raw = crate::test_support::library()
        .open(Model::ArmV8A, 1 << 20)
        .unwrap();
    let cpu = Core::new(raw, Memory::default()).unwrap();
    cpu.map_zeroed(0x1000, 0x4000, 7).unwrap();
    cpu.write_register(Register::Pstate, &0x3c4u64.to_le_bytes())
        .unwrap();
    cpu.write_register(system(0xc080), &0x30d00800u64.to_le_bytes())
        .unwrap();
    cpu
}

fn code(cpu: &Core, words: &[u32]) {
    cpu.write_memory(
        0x1000,
        &words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
}

fn run(cpu: &Core, budget: usize) -> Result<Exit, ExecutionError> {
    cpu.run(Run {
        begin: 0x1000,
        until: None,
        instructions: Some(budget),
        watchdog_us: 0,
    })
}

#[test]
fn explicit_poll_option_is_per_instance_and_controls_a64_loop_proofs() {
    let make = || {
        let cpu = cpu();
        // SUBS x1,x1,#1; B.NE back. Both modes retire the same 1000 entries.
        code(&cpu, &[0xf1000421, 0x54ffffe1]);
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .unwrap();
        cpu.set_loop_mode(loops::LoopMode::Accelerate).unwrap();
        cpu
    };
    let ordinary = make();
    let accelerated = make();
    ordinary.set_poll_loops(false).unwrap();
    let execute = |cpu: &Core| {
        cpu.write_register(Register::X(1), &10000u64.to_le_bytes())
            .unwrap();
        cpu.set_loop_window(true).unwrap();
        run(cpu, 1000).unwrap();
        assert_eq!(cpu.instruction_progress(), Some(1000));
        [Register::Pc, Register::X(1), Register::Pstate].map(|r| value(cpu, r))
    };
    assert_eq!(execute(&ordinary), execute(&accelerated));
    assert_eq!(ordinary.execution.proofs.accelerated_instructions.get(), 0);
    assert!(accelerated.execution.proofs.accelerated_instructions.get() > 0);
    ordinary.set_poll_loops(true).unwrap();
    assert_eq!(execute(&ordinary), execute(&accelerated));
    assert!(ordinary.execution.proofs.accelerated_instructions.get() > 0);
    let before = accelerated.execution.proofs.accelerated_instructions.get();
    accelerated.set_poll_loops(false).unwrap();
    assert_eq!(execute(&ordinary), execute(&accelerated));
    assert_eq!(
        accelerated.execution.proofs.accelerated_instructions.get(),
        before
    );
}

#[test]
fn modeled_register_instructions_preserve_every_exact_boundary() {
    let mrs = |encoding: u32, rt| 0xd5200000 | encoding << 5 | rt;
    let msr = |encoding: u32, rt| 0xd5000000 | encoding << 5 | rt;
    let words = [
        mrs(0xc801, 0),
        msr(0xd000, 1),
        mrs(0xc800, 2),
        mrs(0xd801, 3),
        msr(0xc080, 4),
        mrs(0xc080, 5),
        0x910004c6,
    ];
    for budget in 0..=words.len() {
        let cpu = cpu();
        cpu.configure_aarch64_model(Config::reference()).unwrap();
        code(&cpu, &words);
        cpu.write_register(Register::X(1), &2u64.to_le_bytes())
            .unwrap();
        cpu.write_register(Register::X(4), &0x30d00804u64.to_le_bytes())
            .unwrap();
        run(&cpu, budget).unwrap();
        assert_eq!(cpu.instruction_progress(), Some(budget as u64));
        assert_eq!(
            value(&cpu, Register::Pc),
            if budget == 0 {
                0
            } else {
                0x1000 + budget as u64 * 4
            }
        );
        if budget >= 1 {
            assert_eq!(value(&cpu, Register::X(0)), 0x0a200023);
        }
        if budget >= 2 {
            assert_eq!(value(&cpu, system(0xd000)), 2);
        }
        if budget >= 3 {
            assert_eq!(value(&cpu, Register::X(2)), 0x707fe07a);
        }
        if budget >= 4 {
            assert_eq!(value(&cpu, Register::X(3)), value(&cpu, system(0xd801)));
        }
        if budget >= 5 {
            assert_eq!(value(&cpu, system(0xc080)), 0x30d00804);
            assert_eq!(value(&*cpu.execution.cpu, system(0xc080)), 0x30d00804);
        }
        if budget >= 6 {
            assert_eq!(value(&cpu, Register::X(5)), 0x30d00804);
        }
        if budget >= 7 {
            assert_eq!(value(&cpu, Register::X(6)), 1);
        }
    }
}

#[test]
fn modeled_register_host_access_and_failed_write_are_consistent() {
    let cpu = cpu();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    cpu.write_register(system(0xd000), &2u64.to_le_bytes())
        .unwrap();
    let mut values = [0; 3];
    cpu.read_scalars(
        &[system(0xd000), system(0xc800), system(0xc080)],
        &mut values,
    )
    .unwrap();
    assert_eq!(values, [2, 0x707fe07a, 0x30d00800]);
    assert!(
        cpu.write_register(system(0xc801), &0u64.to_le_bytes())
            .is_err()
    );
    assert_eq!(value(&cpu, system(0xc801)), 0x0a200023);
    assert_eq!(value(&cpu, system(0xd000)), 2);
}

#[test]
fn modeled_identity_uses_configured_affinity_for_guest_debugger_and_snapshots() {
    use arm64::cortex_a53::{MIDR_EL1, MPIDR_EL1};
    let cpu = cpu();
    cpu.write_register(system(MPIDR_EL1), &0x0002_0103_u64.to_le_bytes())
        .unwrap();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    assert_eq!(value(&cpu, system(MIDR_EL1)), 0x410f_d034);
    assert_eq!(value(&cpu, system(MPIDR_EL1)), 0x8002_0103);
    code(&cpu, &[0xd538_000a, 0xd538_00ab, 0x9100_056c]);
    run(&cpu, 3).unwrap();
    assert_eq!(cpu.instruction_progress(), Some(3));
    assert_eq!(value(&cpu, Register::Pc), 0x100c);
    assert_eq!(value(&cpu, Register::X(10)), 0x410f_d034);
    assert_eq!(value(&cpu, Register::X(11)), 0x8002_0103);
    assert_eq!(value(&cpu, Register::X(12)), 0x8002_0104);
    for register in [MIDR_EL1, MPIDR_EL1] {
        let before = value(&cpu, system(register));
        assert!(
            cpu.write_register(system(register), &before.to_le_bytes())
                .is_err()
        );
        assert_eq!(value(&cpu, system(register)), before);
    }
    let bytes = cpu.snapshot(None).unwrap().export().unwrap();
    let wrong = self::cpu();
    wrong
        .write_register(system(MPIDR_EL1), &0x0002_0102_u64.to_le_bytes())
        .unwrap();
    wrong.configure_aarch64_model(Config::reference()).unwrap();
    let before = wrong.snapshot(None).unwrap().export().unwrap();
    assert!(
        wrong
            .import_snapshot(&bytes)
            .err()
            .unwrap()
            .contains("affinity differs")
    );
    assert_eq!(wrong.snapshot(None).unwrap().export().unwrap(), before);
    let matching = self::cpu();
    matching
        .write_register(system(MPIDR_EL1), &0x0002_0103_u64.to_le_bytes())
        .unwrap();
    matching
        .configure_aarch64_model(Config::reference())
        .unwrap();
    let saved = matching.import_snapshot(&bytes).unwrap();
    assert_eq!(value(&matching, Register::Pc), 0);
    matching.restore(&*saved).unwrap();
    assert_eq!(value(&matching, Register::Pc), 0x100c);
    assert_eq!(value(&matching, system(MPIDR_EL1)), 0x8002_0103);
    for register in [MIDR_EL1, MPIDR_EL1] {
        code(&cpu, &[0xd500_0000 | u32::from(register) << 5]);
        assert!(run(&cpu, 1).unwrap_err().to_string().contains("read-only"));
        assert_eq!(value(&cpu, Register::Pc), 0x1000);
    }
}

#[test]
fn caller_geometry_drives_guest_reads_and_rejects_mismatched_snapshots() {
    let mut config = Config::reference();
    config.l2.sets = 512;
    let cpu = cpu();
    cpu.configure_aarch64_model(config).unwrap();
    cpu.write_register(system(0xd000), &2u64.to_le_bytes())
        .unwrap();
    code(&cpu, &[0xd5200000 | 0xc800 << 5]); // MRS x0,CCSIDR_EL1.
    run(&cpu, 1).unwrap();
    assert_eq!(value(&cpu, Register::X(0)), 0x703fe07a);
    let bytes = cpu.snapshot(None).unwrap().export().unwrap();
    let fresh = self::cpu();
    fresh.configure_aarch64_model(Config::reference()).unwrap();
    assert!(
        fresh
            .import_snapshot(&bytes)
            .err()
            .unwrap()
            .contains("configuration differs")
    );
    assert_eq!(value(&fresh, Register::Pc), 0);
    assert_eq!(value(&fresh, system(0xd000)), 0);
}

#[test]
fn modeled_snapshot_preserves_cache_selection_without_mutating_on_import() {
    let cpu = cpu();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    cpu.write_register(system(0xd000), &2u64.to_le_bytes())
        .unwrap();
    let saved = cpu.snapshot(None).unwrap();
    let bytes = saved.export().unwrap();
    cpu.write_register(system(0xd000), &0u64.to_le_bytes())
        .unwrap();
    cpu.restore(&*saved).unwrap();
    assert_eq!(value(&cpu, system(0xd000)), 2);
    let fresh = self::cpu();
    fresh.configure_aarch64_model(Config::reference()).unwrap();
    let imported = fresh.import_snapshot(&bytes).unwrap();
    assert_eq!(value(&fresh, system(0xd000)), 0);
    fresh.restore(&*imported).unwrap();
    assert_eq!(value(&fresh, system(0xd000)), 2);
    assert_eq!(value(&fresh, system(0xc800)), 0x707fe07a);
    let unmodeled = self::cpu();
    assert!(unmodeled.import_snapshot(&bytes).is_err());
    assert_eq!(value(&unmodeled, Register::Sp), 0);
}

#[test]
fn malformed_raw_model_snapshots_are_rejected_before_mutating_the_cpu() {
    let cpu = cpu();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    let bytes = cpu.snapshot(None).unwrap().export().unwrap();
    for corrupt_sctlr in [false, true] {
        let mut wrapper: serde_json::Value = crate::durable::decode(&bytes).unwrap();
        let raw: Vec<u8> = serde_json::from_value(wrapper["raw"].clone()).unwrap();
        let mut document: serde_json::Value = crate::durable::decode(&raw).unwrap();
        if corrupt_sctlr {
            document["architecture"]["armv8a"]["core"]["system"][0] = 0x30d00804u64.into();
        } else {
            document["architecture"]["armv8a"]["core"]["pstate"] = 0x3c0u64.into();
        }
        wrapper["raw"] = serde_json::to_value(crate::durable::encode(&document).unwrap()).unwrap();
        let malformed = crate::durable::encode(&wrapper).unwrap();
        assert!(cpu.import_snapshot(&malformed).is_err());
        assert_eq!(value(&cpu, Register::Pc), 0);
        assert_eq!(value(&cpu, Register::Pstate), 0x3c4);
        assert_eq!(value(&cpu, system(0xc080)), 0x30d00800);
    }
    cpu.execution
        .cpu
        .write_register(system(0xc080), &0x30d00804u64.to_le_bytes())
        .unwrap();
    assert!(cpu.snapshot(None).is_err());
}

#[test]
fn modeled_execution_refuses_other_policies_and_exception_levels() {
    let cpu = cpu();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    assert!(
        cpu.set_execution_policy(ExecutionPolicy::Interactive)
            .is_err()
    );
    assert!(cpu.configure_aarch64_model(Config::reference()).is_err());
    code(&cpu, &[0xd503201f]);
    cpu.write_register(Register::Pstate, &0x3c0u64.to_le_bytes())
        .unwrap();
    assert!(run(&cpu, 1).is_err());
    let other = self::cpu();
    other
        .set_execution_policy(ExecutionPolicy::Interactive)
        .unwrap();
    assert!(other.configure_aarch64_model(Config::reference()).is_err());
}

#[test]
fn model_configuration_is_refused_after_a_previous_run() {
    let cpu = cpu();
    code(&cpu, &[0xd503201f]);
    run(&cpu, 1).unwrap();
    assert!(
        cpu.configure_aarch64_model(Config::reference())
            .unwrap_err()
            .contains("before execution")
    );
}

#[test]
fn modeled_eret_cannot_execute_the_following_el0_instruction() {
    for budget in [1, 2] {
        let cpu = cpu();
        cpu.configure_aarch64_model(Config::reference()).unwrap();
        code(&cpu, &[0xd69f03e0, 0x91000400]); // ERET; ADD x0,x0,#1.
        cpu.write_register(system(0xc200), &0x3c0u64.to_le_bytes())
            .unwrap(); // SPSR_EL1.
        cpu.write_register(system(0xc201), &0x1004u64.to_le_bytes())
            .unwrap(); // ELR_EL1.
        assert!(run(&cpu, budget).is_err());
        assert_eq!(value(&cpu, Register::X(0)), 0);
        assert_eq!(value(&cpu, Register::Pc), 0x1004);
        assert_eq!(cpu.instruction_progress(), Some(1));
    }
}

#[test]
fn exact_irq_entry_waits_for_budget_after_the_last_unmasking_instruction() {
    for modeled in [false, true] {
        // DAIFClr #2; MSR DAIF,x0; ERET to unmasked EL1h; NOP stays masked.
        for instruction in [0xd50342ffu32, 0xd51b4220, 0xd69f03e0, 0xd503201f] {
            for asserted in [false, true] {
                let cpu = cpu();
                cpu.write_register(Register::Pstate, &0x3c5u64.to_le_bytes())
                    .unwrap();
                if modeled {
                    cpu.configure_aarch64_model(Config::reference()).unwrap();
                }
                code(&cpu, &[instruction, 0x91000529]); // ADD x9,x9,#1.
                cpu.write_memory(0x1100, &0x91000529u32.to_le_bytes())
                    .unwrap();
                cpu.write_memory(0x2280, &0x9100054au32.to_le_bytes())
                    .unwrap(); // IRQ handler: ADD x10,x10,#1.
                for (register, initial) in [
                    (Register::Pc, 0x1000u64),
                    (Register::X(0), 0x340),
                    (system(0xc600), 0x2000), // VBAR_EL1.
                    (system(0xc200), 0x345),  // SPSR_EL1.
                    (system(0xc201), 0x1100), // ELR_EL1.
                ] {
                    cpu.write_register(register, &initial.to_le_bytes())
                        .unwrap();
                }
                cpu.set_interrupt(Interrupt::Irq, asserted).unwrap();
                let context =
                    format!("modeled={modeled} instruction={instruction:#x} irq={asserted}");
                let step = |begin, budget| {
                    cpu.run(Run {
                        begin,
                        until: None,
                        instructions: Some(budget),
                        watchdog_us: 0,
                    })
                    .unwrap();
                };
                step(0x1000, 0);
                assert_eq!(value(&cpu, Register::Pc), 0x1000, "{context}");
                assert_eq!(value(&cpu, Register::Pstate), 0x3c5, "{context}");
                step(0x1000, 1);
                let next = if instruction == 0xd69f03e0 {
                    0x1100
                } else {
                    0x1004
                };
                let pstate = if instruction == 0xd503201f {
                    0x3c5
                } else {
                    0x345
                };
                assert_eq!(cpu.instruction_progress(), Some(1), "{context}");
                assert_eq!(value(&cpu, Register::Pc), next, "{context}");
                assert_eq!(value(&cpu, Register::Pstate), pstate, "{context}");
                assert_eq!(value(&cpu, system(0xc201)), 0x1100, "{context}");
                assert_eq!(value(&cpu, system(0xc200)), 0x345, "{context}");
                assert_eq!(value(&cpu, Register::X(9)), 0, "{context}");
                assert_eq!(value(&cpu, Register::X(10)), 0, "{context}");
                // A zero budget must not deliver a pending, unmasked IRQ.
                step(next, 0);
                assert_eq!(cpu.instruction_progress(), Some(0), "{context}");
                assert_eq!(value(&cpu, Register::Pc), next, "{context}");
                assert_eq!(value(&cpu, Register::Pstate), pstate, "{context}");
                step(next, 1);
                if asserted && pstate & 0x80 == 0 {
                    // Entry itself is uncounted and returns control to the owner.
                    assert_eq!(cpu.instruction_progress(), Some(0), "{context}");
                    assert_eq!(value(&cpu, Register::Pc), 0x2280, "{context}");
                    assert_eq!(value(&cpu, system(0xc201)), next, "{context}");
                    assert_eq!(value(&cpu, system(0xc200)), 0x345, "{context}");
                    step(0x2280, 1);
                    assert_eq!(value(&cpu, Register::X(10)), 1, "{context}");
                    assert_eq!(value(&cpu, Register::X(9)), 0, "{context}");
                } else {
                    assert_eq!(value(&cpu, Register::X(9)), 1, "{context}");
                    assert_eq!(value(&cpu, Register::X(10)), 0, "{context}");
                }
                assert_eq!(cpu.instruction_progress(), Some(1), "{context}");
            }
        }
    }
}

#[test]
fn modeled_sctlr_writes_change_native_address_translation() {
    let cpu = cpu();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    cpu.map_zeroed(0x8000, 0x2000, 7).unwrap();
    cpu.map_zeroed(0x201000, 0x1000, 7).unwrap();
    cpu.write_memory(0x201800, &0xfedcba9876543210u64.to_le_bytes())
        .unwrap();
    cpu.write_memory(0x8000, &0x9003u64.to_le_bytes()).unwrap();
    // Identity-map the first 2 MiB and alias the next 2 MiB to it.
    for entry in [0x9000, 0x9008] {
        cpu.write_memory(entry, &0x701u64.to_le_bytes()).unwrap();
    }
    cpu.write_register(system(0xc100), &0x8000u64.to_le_bytes())
        .unwrap();
    cpu.write_register(system(0xc102), &0x1a59c251cu64.to_le_bytes())
        .unwrap();
    cpu.write_register(system(0xc510), &0xffu64.to_le_bytes())
        .unwrap();
    cpu.write_memory(0x1800, &0x123456789abcdef0u64.to_le_bytes())
        .unwrap();
    cpu.write_register(Register::X(1), &0x201800u64.to_le_bytes())
        .unwrap();
    cpu.write_register(Register::X(4), &0x30d00801u64.to_le_bytes())
        .unwrap();
    cpu.write_register(Register::X(5), &0x30d00800u64.to_le_bytes())
        .unwrap();
    code(
        &cpu,
        &[
            0xd5000000 | 0xc080 << 5 | 4, // MSR SCTLR_EL1,x4: enable translation.
            0xf9400020,                   // LDR x0,[x1] through the alias.
            0xd5000000 | 0xc080 << 5 | 5, // MSR SCTLR_EL1,x5: disable translation.
            0xf9400022,                   // LDR x2,[x1] through the physical address.
        ],
    );
    assert_eq!(cpu.translate(0x201800, Access::Read).unwrap(), 0x201800);
    run(&cpu, 2).unwrap();
    assert_eq!(value(&cpu, Register::X(0)), 0x123456789abcdef0);
    assert_eq!(cpu.translate(0x201800, Access::Read).unwrap(), 0x1800);
    cpu.run(Run {
        begin: 0x1008,
        until: None,
        instructions: Some(2),
        watchdog_us: 0,
    })
    .unwrap();
    assert_eq!(value(&cpu, Register::X(2)), 0xfedcba9876543210);
    assert_eq!(value(&cpu, system(0xc080)), 0x30d00800);
    assert_eq!(value(&*cpu.execution.cpu, system(0xc080)), 0x30d00800);
    assert_eq!(cpu.translate(0x201800, Access::Read).unwrap(), 0x201800);
}

#[test]
fn modeled_cache_geometry_drives_the_complete_set_way_loop() {
    let cpu = cpu();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    cpu.write_register(Register::X(9), &0x3000u64.to_le_bytes())
        .unwrap();
    // Keep this source-authored sequence identical to the Hypervisor a53_model
    // example. CCSIDR determines both loops and the DC CISW operand geometry.
    let words = [
        0xd51a001f, // MSR CSSELR_EL1,XZR.
        0xd5033fdf, // ISB.
        0xd5390000, // MRS X0,CCSIDR_EL1.
        0x53033001, // UBFX W1,W0,#3,#10: maximum way.
        0x5ac01022, // CLZ W2,W1: way operand shift.
        0x12000803, // AND W3,W0,#7.
        0x11001063, // ADD W3,W3,#4: line operand shift.
        0x530d6c04, // UBFX W4,W0,#13,#15: maximum set.
        0xd2800007, // MOV X7,#0.
        0x2a0403e5, // outer: MOV W5,W4.
        0x1ac22026, // inner: LSL W6,W1,W2.
        0x1ac320a8, // LSL W8,W5,W3.
        0x2a0800c6, // ORR W6,W6,W8.
        0xd5087e46, // DC CISW,X6.
        0x910004e7, // ADD X7,X7,#1.
        0x710004a5, // SUBS W5,W5,#1.
        0x54ffff45, // B.PL inner.
        0x71000421, // SUBS W1,W1,#1.
        0x54fffee5, // B.PL outer.
        0xd5033f9f, // DSB SY.
        0xf9000127, // STR X7,[X9].
    ];
    code(&cpu, &words);
    let instructions = 9 + 4 * (3 + 7 * 128) + 2;
    run(&cpu, instructions).unwrap();
    assert_eq!(cpu.instruction_progress(), Some(instructions as u64));
    assert_eq!(value(&cpu, Register::Pc), 0x1000 + words.len() as u64 * 4);
    for (register, expected) in [
        (Register::X(0), 0x700fe01a),
        (Register::X(1), 0xffff_ffff),
        (Register::X(2), 30),
        (Register::X(3), 6),
        (Register::X(4), 127),
        (Register::X(5), 0xffff_ffff),
        (Register::X(6), 0),
        (Register::X(7), 512),
        (system(0xd000), 0),
    ] {
        assert_eq!(value(&cpu, register), expected, "{register:?}");
    }
    let mut bytes = [0; 8];
    cpu.read_memory(0x3000, &mut bytes).unwrap();
    assert_eq!(u64::from_le_bytes(bytes), 512);
}

#[test]
fn a_modeled_core_reports_its_model_for_a_portable_engine_transfer() {
    use fujimod_emulator_cpu::arm64::checkpoint::{Portable, State};
    let plain = cpu();
    assert_eq!(plain.aarch64_model_state().unwrap(), None);
    let cpu = cpu();
    cpu.configure_aarch64_model(Config::reference()).unwrap();
    cpu.write_register(system(0xd000), &2u64.to_le_bytes())
        .unwrap();
    let model = cpu.aarch64_model_state().unwrap().unwrap();
    assert_eq!(model.config(), Config::reference());
    let mut probe = model.clone();
    assert_eq!(probe.access(0xd000, None).unwrap(), Some(2));
    // The captured registers and the model agree, so the core can travel.
    let state = State::capture(&cpu).unwrap();
    let bytes = Portable::new(state, Some(model)).unwrap().encode().unwrap();
    assert!(Portable::decode(&bytes).unwrap().unwrap().model().is_some());
}

#[test]
fn a_stopped_core_reports_its_interrupt_levels_for_a_portable_engine_transfer() {
    use fujimod_emulator_cpu::arm64::checkpoint::State;
    let cpu = cpu();
    assert_eq!(cpu.interrupt_levels().unwrap(), Some((false, false)));
    cpu.set_interrupt(Interrupt::Irq, true).unwrap();
    assert_eq!(cpu.interrupt_levels().unwrap(), Some((true, false)));
    // The levels travel with the core instead of being unknown to the receiver.
    assert_eq!(
        State::capture(&cpu).unwrap().interrupt_pins(),
        Some((true, false))
    );
    cpu.set_interrupt(Interrupt::Irq, false).unwrap();
    cpu.set_interrupt(Interrupt::Fiq, true).unwrap();
    assert_eq!(
        State::capture(&cpu).unwrap().interrupt_pins(),
        Some((false, true))
    );
}
