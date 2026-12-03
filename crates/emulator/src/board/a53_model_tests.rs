use super::{Board, ExecutionPolicy, Register, arm64, bus, factory, memory};
use fujimod_catalog_configuration::RunEngine;
use fujimod_emulator_cpu::{Model, timeline::Ratio};

fn board() -> Board {
    graph()
        .build(
            factory::Options::new(RunEngine::Unicorn),
            bus::Bus::new(bus::Mode::Strict),
            None,
        )
        .unwrap()
}

fn graph() -> factory::Graph {
    factory::Graph {
        processors: (0..2)
            .map(|_| factory::Processor {
                cpu_backend: Default::default(),
                model: Model::ArmV8A,
                registers: vec![
                    (Register::Pc, 0x1000),
                    (Register::Pstate, 0x3c5),
                    (
                        Register::Arm64System(arm64::system_register("SCTLR_EL1").unwrap()),
                        0x30d00800,
                    ),
                ],
                released: true,
                parked_until_sgi: false,
                mprofile: None,
                rprofile: None,
            })
            .collect(),
        ram: vec![factory::Ram {
            base: 0,
            size: 0x4000,
        }],
        dma_mappings: vec![memory::BusMapping::ram(0, 0x4000)],
        decoders: vec![],
        mappings: (0..2)
            .map(|core| factory::MemoryMap {
                core,
                address: 0,
                physical: 0,
                size: 0x4000,
                permissions: 7,
            })
            .collect(),
        peripherals: vec![],
        instructions_per_tick: Ratio::new(1, 1).unwrap(),
    }
}

fn serialized_exclusive_cases(workers: bool) {
    const NOP: u32 = 0xd503201f;
    const STORE_W2: u32 = 0xb9000022;
    const STORE_W3: u32 = 0xb9000023;
    let mut failures = Vec::new();
    for (name, stores, offset, written, fails) in [
        ("no write", [NOP, NOP], 0, 9, false),
        ("changed value", [STORE_W2, NOP], 0, 9, true),
        ("same value", [STORE_W2, NOP], 0, 7, true),
        ("ABA", [STORE_W2, STORE_W3], 0, 9, true),
        ("neighboring word", [STORE_W2, NOP], 4, 9, true),
        ("disjoint granule", [STORE_W2, NOP], 64, 9, false),
    ] {
        let mut graph = graph();
        // The worker option applies to A53 boards with one M4 companion.
        // Keep that companion in reset; all accesses below are authored A64.
        graph.processors.push(factory::Processor {
            cpu_backend: Default::default(),
            model: Model::CortexM4,
            registers: vec![],
            released: false,
            parked_until_sgi: false,
            mprofile: Some(super::mprofile::Config {
                clock_hz: 1_000_000_000,
                board_ticks_per_second: 1_000_000_000,
                vector_base: 0,
            }),
            rprofile: None,
        });
        graph.mappings.push(factory::MemoryMap {
            core: 2,
            address: 0,
            physical: 0,
            size: 0x4000,
            permissions: 7,
        });
        let mut board = graph
            .build(
                factory::Options::new(RunEngine::Unicorn).with_unicorn_workers(workers),
                bus::Bus::new(bus::Mode::Strict),
                None,
            )
            .unwrap();
        for core in 0..2 {
            assert_eq!(
                board.cpu(core).unwrap().features().asynchronous_runs,
                workers
            );
        }
        let code = |address, words: &[u32]| {
            board
                .write_memory(
                    0,
                    address,
                    &words
                        .iter()
                        .flat_map(|word| word.to_le_bytes())
                        .collect::<Vec<_>>(),
                )
                .unwrap();
        };
        // Quantum one interleaves LDAXR, peer store, NOP, peer store, STXR.
        code(0x1000, &[0x885ffc20, NOP, 0x88057c23]);
        code(0x1100, &[stores[0], stores[1], NOP]);
        for (core, register, value) in [
            (0, Register::X(1), 0x2000),
            (0, Register::X(3), 42),
            (1, Register::Pc, 0x1100),
            (1, Register::X(1), 0x2000 + offset),
            (1, Register::X(2), written),
            (1, Register::X(3), 7),
        ] {
            board.write_register(core, register, value).unwrap();
        }
        let mut expected = [0u8; 68];
        expected[..4].copy_from_slice(&7u32.to_le_bytes());
        board.write_memory(0, 0x2000, &expected).unwrap();
        if stores[0] != NOP {
            expected[offset as usize..offset as usize + 4]
                .copy_from_slice(&(written as u32).to_le_bytes());
        }
        if stores[1] != NOP {
            expected[..4].copy_from_slice(&7u32.to_le_bytes());
        }
        if !fails {
            expected[..4].copy_from_slice(&42u32.to_le_bytes());
        }
        board.run_for_instructions(6, 1).unwrap();
        assert_eq!(board.instruction_counts(), [3, 3, 0]);
        assert_eq!(board.read_register(0, Register::X(0)).unwrap(), 7);
        let status = board.read_register(0, Register::X(5)).unwrap();
        let mut actual = [0; 68];
        board.read_memory(0, 0x2000, &mut actual).unwrap();
        if status != u64::from(fails) || actual != expected {
            failures.push(format!(
                "{name}: STXR={status}, expected {}; memory matches={}",
                u8::from(fails),
                actual == expected
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "workers={workers}: {}",
        failures.join("; ")
    );
}

#[test]
fn serialized_a64_exclusives_inline_factory_observes_intervening_writes() {
    serialized_exclusive_cases(false);
}

#[test]
#[cfg(not(target_os = "emscripten"))]
fn serialized_a64_exclusives_worker_factory_observes_intervening_writes() {
    serialized_exclusive_cases(true);
}

#[test]
fn a53_model_requires_exact_before_any_core_executes() {
    let mut board = board();
    board
        .set_execution_policy(ExecutionPolicy::Interactive)
        .unwrap();
    assert!(
        board
            .configure_aarch64_model(0, arm64::cortex_a53::Config::reference())
            .is_err()
    );
    board.set_execution_policy(ExecutionPolicy::Exact).unwrap();
    board
        .configure_aarch64_model(0, arm64::cortex_a53::Config::reference())
        .unwrap();
    assert!(
        board
            .set_execution_policy(ExecutionPolicy::Interactive)
            .is_err()
    );
    assert_eq!(board.execution_policy(), ExecutionPolicy::Exact);
    // MRS x0, CLIDR_EL1: verifies execution consumes the declared model.
    board
        .write_memory(0, 0x1000, &0xd5390020u32.to_le_bytes())
        .unwrap();
    board.run_for_instructions(1, 1000).unwrap();
    assert_eq!(board.read_register(0, Register::X(0)).unwrap(), 0x0a200023);
    assert_eq!(board.instruction_counts(), [1, 0]);
    assert!(
        board
            .configure_aarch64_model(1, arm64::cortex_a53::Config::reference())
            .is_err()
    );
}

#[test]
fn a53_model_refuses_absent_core_and_duplicate_configuration() {
    let mut board = board();
    assert!(
        board
            .configure_aarch64_model(2, arm64::cortex_a53::Config::reference())
            .is_err()
    );
    board
        .configure_aarch64_model(0, arm64::cortex_a53::Config::reference())
        .unwrap();
    assert!(
        board
            .configure_aarch64_model(0, arm64::cortex_a53::Config::reference())
            .is_err()
    );
    board
        .configure_aarch64_model(1, arm64::cortex_a53::Config::reference())
        .unwrap();
}
