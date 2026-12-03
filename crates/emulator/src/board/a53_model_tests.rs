use super::{Board, ExecutionPolicy, Register, arm64, bus, factory, memory};
use fujimod_catalog_configuration::RunEngine;
use fujimod_emulator_cpu::{Model, timeline::Ratio};

fn board() -> Board {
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
    .build(
        factory::Options::new(RunEngine::Unicorn),
        bus::Bus::new(bus::Mode::Strict),
        None,
    )
    .unwrap()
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
