use super::*;
use fujimod_emulator_cpu::Model;
use fujimod_emulator_cpu::arm::{Coprocessor, Register as ArmRegister};
use fujimod_emulator_cpu_unicorn::Library;

const RAM: u64 = 0x10000;
const RAM_SIZE: usize = 0x1000;
const QUANTUM: usize = 64;
const MCR_WFI: u32 = 0xee07_0f90; // MCR p15,0,r0,c7,c0,4
const MOV_R1_1: u32 = 0xe3a0_1001;
const LOOP: u32 = 0xeaff_fffe;
const LOW_VECTOR: u64 = 0x18;
const HIGH_VECTOR: u64 = 0xffff_0018;

fn arm926(code: &[u32], cpsr: u32, high_vectors: bool) -> Board {
    arm9(Model::Arm926EjS, code, cpsr, high_vectors)
}

fn arm9(model: Model, code: &[u32], cpsr: u32, high_vectors: bool) -> Board {
    let library = Library::linked().unwrap();
    let raw = library.open(model, 1024 * 1024).unwrap();
    let cpu: Box<dyn Cpu> = Box::new(raw);
    cpu.map_zeroed(RAM, RAM_SIZE, 7).unwrap();
    cpu.map_zeroed(0, 0x1000, 7).unwrap();
    cpu.map_zeroed(0xffff_0000, 0x1000, 7).unwrap();
    cpu.write_memory(
        RAM,
        &code
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    cpu.write_memory(LOW_VECTOR, &LOOP.to_le_bytes()).unwrap();
    cpu.write_memory(HIGH_VECTOR, &LOOP.to_le_bytes()).unwrap();
    let sctlr = Coprocessor {
        cp: 15,
        opc1: 0,
        crn: 1,
        crm: 0,
        opc2: 0,
        secure: 0,
        wide: false,
    };
    let sctlr_value = cpu.coprocessor(sctlr, None).unwrap();
    cpu.coprocessor(
        sctlr,
        Some(if high_vectors {
            sctlr_value | (1 << 13)
        } else {
            sctlr_value & !(1 << 13)
        }),
    )
    .unwrap();
    set(&*cpu, Register::Pc, RAM).unwrap();
    set(&*cpu, Register::Arm32(ArmRegister::Cpsr), cpsr as u64).unwrap();
    Board::new(
        vec![cpu],
        Bus::new(bus::Mode::Strict),
        Ratio::new(1, 1).unwrap(),
        None,
        vec![true],
        memory::Memory::default(),
    )
    .unwrap()
}

fn reg(board: &Board, register: Register) -> u64 {
    scalar(board.cpu(0).unwrap(), register).unwrap()
}

fn cpsr(board: &Board) -> u32 {
    reg(board, Register::Arm32(ArmRegister::Cpsr)) as u32
}

#[test]
fn arm926_wfi_waits_without_irq_and_masked_irq_wakes_without_exception() {
    let mut board = arm926(&[MCR_WFI, MOV_R1_1, LOOP], 0x0000_00d3, false);
    board.run_until(8, QUANTUM).unwrap();
    assert_eq!(reg(&board, Register::Pc), RAM + 4);
    assert_eq!(reg(&board, Register::Arm32(ArmRegister::R(1))), 0);

    // The I bit masks exception entry, not the pending line's WFI wakeup.
    board.set_core_irq(0, 0, true).unwrap();
    board.run_until(12, QUANTUM).unwrap();
    assert_eq!(reg(&board, Register::Arm32(ArmRegister::R(1))), 1);
    assert_eq!(cpsr(&board) & 0x1f, 0x13);
    assert_eq!(reg(&board, Register::Pc), RAM + 8);
}

#[test]
fn arm926_unmasked_irq_enters_irq_mode_with_saved_state_and_vector() {
    let old_cpsr = 0xa000_0013; // SVC, IRQ unmasked, N and C set.
    for (high_vectors, vector) in [(false, LOW_VECTOR), (true, HIGH_VECTOR)] {
        let mut board = arm926(&[MCR_WFI, LOOP], old_cpsr, high_vectors);
        board.run_until(4, QUANTUM).unwrap();
        assert_eq!(reg(&board, Register::Pc), RAM + 4);

        board.set_core_irq(0, 0, true).unwrap();
        board.run_until(16, QUANTUM).unwrap();
        assert_eq!(reg(&board, Register::Pc), vector);
        assert_eq!(cpsr(&board) & 0x1f, 0x12);
        assert_eq!(cpsr(&board) & 0x80, 0x80);
        assert_eq!(reg(&board, Register::Arm32(ArmRegister::R(14))), RAM + 8);
        assert_eq!(
            reg(&board, Register::Arm32(ArmRegister::Spsr)),
            old_cpsr as u64
        );

        board.set_core_irq(0, 0, false).unwrap();
        board.run_until(24, QUANTUM).unwrap();
        assert_eq!(reg(&board, Register::Pc), vector);
    }
}

#[test]
fn arm926_conditional_wfi_is_skipped_when_condition_fails() {
    // EQ fails because Z=0, so the following MOV executes normally.
    let mut board = arm926(&[0x0e07_0f90, MOV_R1_1, LOOP], 0x0000_00d3, false);
    board.run_until(4, QUANTUM).unwrap();
    assert_eq!(reg(&board, Register::Arm32(ArmRegister::R(1))), 1);
    assert!(reg(&board, Register::Pc) >= RAM + 8);
}

#[test]
fn arm946_mpu_region_programming_and_irq_wakeup_execute_in_the_guest() {
    // Program protection region 1, then execute the same architectural WFI.
    let mut board = arm9(
        Model::Arm946Es,
        &[0xe3a0_3037, 0xee06_3f11, MCR_WFI, MOV_R1_1, LOOP],
        0xd3,
        false,
    );
    board.run_until(16, QUANTUM).unwrap();
    assert_eq!(reg(&board, Register::Pc), RAM + 12);
    assert_eq!(reg(&board, Register::Arm32(ArmRegister::R(1))), 0);
    let region = Coprocessor {
        cp: 15,
        opc1: 0,
        crn: 6,
        crm: 1,
        opc2: 0,
        secure: 0,
        wide: false,
    };
    assert_eq!(
        board.cpu(0).unwrap().coprocessor(region, None).unwrap(),
        0x37
    );
    board.set_core_irq(0, 0, true).unwrap();
    board.run_until(32, QUANTUM).unwrap();
    assert_eq!(reg(&board, Register::Arm32(ArmRegister::R(1))), 1);
    assert_eq!(cpsr(&board) & 0x1f, 0x13);
}

#[test]
fn arm9_user_mode_cannot_execute_privileged_cp15_wfi() {
    for model in [Model::Arm926EjS, Model::Arm946Es] {
        let mut board = arm9(model, &[MCR_WFI, MOV_R1_1, LOOP], 0x10, false);
        assert!(board.run_until(8, QUANTUM).is_err());
        assert_eq!(reg(&board, Register::Arm32(ArmRegister::R(1))), 0);
    }
}
