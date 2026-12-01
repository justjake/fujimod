//! Host access to banked Cortex-A7 CP15 registers (ARM DDI0406C B1.5.3).
//!
//! `secure: 0` reaches the copy the guest's own MRC and MCR reach, so host
//! code reads the guest's translation table base, vectors and SCTLR whether
//! the core still runs in its Secure reset state or has entered Non-secure
//! state. `secure: 1` always names the Secure copy.
use crate::{Core, test_support};
use fujimod_emulator_cpu::{Cpu, Model, Run, arm};

const READ_TTBR0: u32 = 0xee12_0f10; // MRC p15,0,r0,c2,c0,0
const SECURE: u64 = 0x4000;
const NON_SECURE: u64 = 0x8000;

fn ttbr0(secure: u32) -> arm::Coprocessor {
    arm::Coprocessor {
        cp: 15,
        opc1: 0,
        crn: 2,
        crm: 0,
        opc2: 0,
        secure,
        wide: false,
    }
}

fn scr() -> arm::Coprocessor {
    arm::Coprocessor {
        cp: 15,
        opc1: 0,
        crn: 1,
        crm: 1,
        opc2: 0,
        secure: 1,
        wide: false,
    }
}

fn core() -> Core {
    let cpu = test_support::library()
        .open(Model::CortexA7, 1 << 20)
        .unwrap();
    cpu.map_zeroed(0x1000, 0x1000, 7).unwrap();
    cpu.write_memory(0x1000, &READ_TTBR0.to_le_bytes()).unwrap();
    cpu
}

fn cpsr(cpu: &Core, value: u32) {
    cpu.write_register(arm::CPSR, &value.to_le_bytes()).unwrap();
}

/// What the guest's own MRC of TTBR0 returns.
fn guest_ttbr0(cpu: &Core) -> u64 {
    cpu.run(Run {
        begin: 0x1000,
        until: Some(0x1004),
        instructions: Some(1),
        watchdog_us: 1_000_000,
    })
    .unwrap();
    let mut bytes = [0; 4];
    cpu.read_register(arm::CORE[0], &mut bytes).unwrap();
    u32::from_le_bytes(bytes).into()
}

/// Enter Non-secure SVC through Monitor, as a Secure boot stage would.
fn enter_non_secure(cpu: &Core) {
    cpsr(cpu, 0xd6);
    cpu.coprocessor(scr(), Some(1)).unwrap();
    cpsr(cpu, 0xd3);
}

#[test]
fn a7_host_access_follows_the_secure_reset_state() {
    let cpu = core();
    assert_eq!(cpu.coprocessor(scr(), None).unwrap() & 1, 0);
    cpu.coprocessor(ttbr0(0), Some(SECURE)).unwrap();
    assert_eq!(guest_ttbr0(&cpu), SECURE);
    assert_eq!(cpu.coprocessor(ttbr0(1), None).unwrap(), SECURE);
    assert_eq!(cpu.coprocessor(ttbr0(0), None).unwrap(), SECURE);
}

#[test]
fn a7_host_access_follows_the_guest_into_non_secure_state() {
    let cpu = core();
    cpu.coprocessor(ttbr0(0), Some(SECURE)).unwrap();
    enter_non_secure(&cpu);
    // The Non-secure copy is separate and still at its reset value.
    assert_eq!(cpu.coprocessor(ttbr0(0), None).unwrap(), 0);
    cpu.coprocessor(ttbr0(0), Some(NON_SECURE)).unwrap();
    assert_eq!(guest_ttbr0(&cpu), NON_SECURE);
    assert_eq!(cpu.coprocessor(ttbr0(1), None).unwrap(), SECURE);
    // In Monitor mode SCR.NS still selects the copy an MRC reaches.
    cpsr(&cpu, 0xd6);
    assert_eq!(guest_ttbr0(&cpu), NON_SECURE);
    assert_eq!(cpu.coprocessor(ttbr0(0), None).unwrap(), NON_SECURE);
    cpu.coprocessor(scr(), Some(0)).unwrap();
    assert_eq!(guest_ttbr0(&cpu), SECURE);
    assert_eq!(cpu.coprocessor(ttbr0(0), None).unwrap(), SECURE);
}
