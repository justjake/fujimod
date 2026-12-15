//! Signed checks that board restores keep scheduler and CPU policies together.
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn main() {
    panic!("restore_policy requires macOS ARM64");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn main() -> Result<(), String> {
    use fujimod_catalog_configuration::RunEngine;
    use fujimod_emulator::board::{
        Board,
        bus::{Bus, Mode},
        factory::{Graph, MemoryMap, Options, Processor, Ram},
    };
    use fujimod_emulator_cpu::{ExecutionPolicy, Model, Register, timeline::Ratio};

    const CODE: u64 = 0x10000;
    const RESULT: u64 = 0x11000;

    fn board() -> Result<Board, String> {
        let board = Graph {
            processors: (0..2)
                .map(|core| Processor {
                    cpu_backend: Default::default(),
                    model: Model::ArmV8A,
                    released: true,
                    parked_until_sgi: false,
                    registers: vec![
                        (Register::Pc, CODE),
                        (Register::Pstate, 0x3c5),
                        (Register::X(1), RESULT + 4 * core),
                    ],
                    mprofile: None,
                    rprofile: None,
                })
                .collect(),
            ram: vec![Ram {
                base: CODE,
                size: 0x4000,
            }],
            mappings: (0..2)
                .map(|core| MemoryMap {
                    core,
                    address: CODE,
                    physical: CODE,
                    size: 0x4000,
                    permissions: 7,
                })
                .collect(),
            peripherals: vec![],
            dma_mappings: vec![],
            decoders: vec![],
            instructions_per_tick: Ratio::new(1, 1)?,
        }
        .build(
            Options::new(RunEngine::Hypervisor),
            Bus::new(Mode::Strict),
            None,
        )?;
        // mov x0,#7; str w0,[x1]; wfi; b .
        let words = [0xd28000e0_u32, 0xb9000020, 0xd503207f, 0x14000000];
        let code: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
        board.write_memory(0, CODE, &code)?;
        Ok(board)
    }

    fn execute(board: &mut Board, policy: ExecutionPolicy) -> Result<(), String> {
        assert_eq!(board.execution_policy(), policy);
        match policy {
            ExecutionPolicy::Exact => {
                board.run_for_instructions(1, 64)?;
                assert_eq!(board.read_register(0, Register::Pc)?, CODE + 4);
                assert_eq!(board.read_register(0, Register::X(0))?, 7);
                assert_eq!(board.instruction_counts(), [1, 0]);
            }
            ExecutionPolicy::Interactive => {
                board.run_until(1_000_000, 100_000)?;
                let mut result = [0; 8];
                board.read_memory(0, RESULT, &mut result)?;
                assert_eq!(result, [7, 0, 0, 0, 7, 0, 0, 0]);
                assert!(board.quiescent());
            }
        }
        Ok(())
    }

    let mut failures = Vec::new();
    for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
        let other = match policy {
            ExecutionPolicy::Exact => ExecutionPolicy::Interactive,
            ExecutionPolicy::Interactive => ExecutionPolicy::Exact,
        };
        let mut source = board()?;
        source.set_execution_policy(policy)?;
        let saved = source.checkpoint(None)?;
        let portable = saved.export()?;
        execute(&mut source, policy)?;

        source.set_execution_policy(other)?;
        source.restore_keyframe(&saved)?;
        if let Err(error) = execute(&mut source, policy) {
            failures.push(format!("in-process {policy:?}: {error}"));
        }
        drop(saved);
        drop(source);

        let mut target = board()?;
        target.set_execution_policy(other)?;
        let imported = target.import_keyframe(&portable)?;
        assert_eq!(target.execution_policy(), other);
        target.restore_keyframe(&imported)?;
        if let Err(error) = execute(&mut target, policy) {
            failures.push(format!("portable {policy:?}: {error}"));
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("\n"));
    }
    println!("PASS: Exact and Interactive resume after in-process and portable restore");
    Ok(())
}
