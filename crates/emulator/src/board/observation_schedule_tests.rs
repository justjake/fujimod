use super::*;
use fujimod_emulator_cpu::Model;
use fujimod_emulator_cpu::memory::Backing;
use fujimod_emulator_cpu_unicorn::Library;

const SHARED: u64 = 0x3000;

/// Two released Cortex-R5F cores sharing RAM. Core 0 counts down, then
/// stores an increasing counter at SHARED; core 1 keeps loading SHARED, so
/// the value core 1 last saw records how the two cores interleaved.
fn board(policy: ExecutionPolicy) -> Board {
    let library = Library::linked().unwrap();
    let backing = Backing::aligned_zeros(0x4000, 4096).unwrap();
    let cpus = (0..2)
        .map(|core| {
            let cpu: Box<dyn Cpu> = Box::new(library.open(Model::CortexR5F, 1024 * 1024).unwrap());
            unsafe {
                cpu.map_backing(
                    0,
                    0x4000,
                    7,
                    std::ptr::NonNull::new(backing.as_ptr()).unwrap(),
                )
                .unwrap();
            }
            set(&*cpu, Register::Pc, 0x1000 + core as u64 * 0x1000).unwrap();
            set(&*cpu, Register::Pstate, 0xd3).unwrap();
            set(&*cpu, fujimod_emulator_cpu::arm::CORE[6], SHARED).unwrap();
            cpu
        })
        .collect();
    let mut board = Board::new(
        cpus,
        Bus::new(bus::Mode::Strict),
        Ratio::new(1, 1).unwrap(),
        None,
        vec![true, true],
        memory::Memory::new(vec![(0, backing)], vec![memory::BusMapping::ram(0, 0x4000)]).unwrap(),
    )
    .unwrap();
    for (address, code) in [
        // mov r0, #0x43; 1: subs r0, r0, #1; bne 1b
        // 2: add r3, r3, #1; str r3, [r6]; b 2b
        (
            0x1000u64,
            vec![
                0xe3a00043u32,
                0xe2500001,
                0x1afffffd,
                0xe2833001,
                0xe5863000,
                0xeafffffc,
            ],
        ),
        // 1: ldr r5, [r6]; add r4, r4, #1; b 1b
        (0x2000, vec![0xe5965000, 0xe2844001, 0xeafffffc]),
    ] {
        let bytes = code
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        board.write_memory(0, address, &bytes).unwrap();
    }
    board.set_execution_policy(policy).unwrap();
    board
}

type Outcome = (Vec<u64>, u64, u64);

fn outcome(board: &Board) -> Outcome {
    (
        board.instruction_counts(),
        board
            .read_register(0, fujimod_emulator_cpu::arm::CORE[3])
            .unwrap(),
        board
            .read_register(1, fujimod_emulator_cpu::arm::CORE[5])
            .unwrap(),
    )
}

fn plain(policy: ExecutionPolicy, total: u64, quantum: usize) -> Outcome {
    let mut board = board(policy);
    board.run_for_instructions(total, quantum).unwrap();
    outcome(&board)
}

/// Stop once at core 0's store loop entry (0x100c) through an instruction
/// point, then resume to the same total.
fn observed(policy: ExecutionPolicy, total: u64, quantum: usize) -> Outcome {
    let mut board = board(policy);
    let mut points = board.instruction_points_begin(0, vec![0x100c]).unwrap();
    board.run_for_instructions(total, quantum).unwrap();
    assert_eq!(points.event(), Some(0x100c), "the point was not hit");
    board
        .instruction_points_update(0, &mut points, vec![])
        .unwrap();
    let done = board.instruction_counts().iter().sum::<u64>();
    board.run_for_instructions(total - done, quantum).unwrap();
    board.instruction_points_end(0, &mut points).unwrap();
    outcome(&board)
}

/// Return to the host after `first` instructions, then resume.
fn split(policy: ExecutionPolicy, first: u64, total: u64, quantum: usize) -> Outcome {
    let mut board = board(policy);
    board.run_for_instructions(first, quantum).unwrap();
    board.run_for_instructions(total - first, quantum).unwrap();
    outcome(&board)
}

/// Stopping and resuming a run, by an instruction point or at the end of a
/// host budget, never changes how the processors interleave. Interactive
/// runs once ended the running processor's turn at every return to the host,
/// so an observer that only watched changed the guest's result.
#[test]
fn host_stops_leave_the_processor_schedule_unchanged() {
    for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
        for quantum in [7, 50, 1000] {
            let expected = plain(policy, 3000, quantum);
            assert_eq!(
                observed(policy, 3000, quantum),
                expected,
                "{policy:?} quantum {quantum}: point"
            );
            for first in [205, 1234] {
                assert_eq!(
                    split(policy, first, 3000, quantum),
                    expected,
                    "{policy:?} quantum {quantum}: split {first}"
                );
            }
        }
    }
}
