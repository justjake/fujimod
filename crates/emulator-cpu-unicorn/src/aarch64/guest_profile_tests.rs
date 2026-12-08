use super::*;

fn core() -> Core {
    let cpu = crate::test_support::library()
        .open(Model::ArmV8A, 1 << 20)
        .unwrap();
    cpu.map_zeroed(0x1000, 0x3000, 7).unwrap();
    cpu.write_register(Register::Pstate, &0x3cdu64.to_le_bytes())
        .unwrap();
    cpu
}

fn write(cpu: &Core, address: u64, code: &[u32]) {
    let bytes: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
    cpu.write_memory(address, &bytes).unwrap();
}

fn run(cpu: &Core, instructions: usize) {
    cpu.run(Run {
        begin: 0x1000,
        until: None,
        instructions: Some(instructions),
        watchdog_us: 1_000_000,
    })
    .unwrap();
}

#[test]
fn block_entries_are_counted_by_phase_and_removed_with_the_profile() {
    let cpu = core();
    // Four ADDs and a backward branch to the start: one block, entered each iteration.
    write(
        &cpu,
        0x1000,
        &[0x91000400, 0x91000400, 0x91000400, 0x91000400, 0x17fffffc],
    );
    cpu.start_guest_profile().unwrap();
    assert!(cpu.start_guest_profile().is_err());
    run(&cpu, 15);
    cpu.guest_profile_phase(GuestProfilePhase::Key).unwrap();
    run(&cpu, 15);
    let blocks = cpu.finish_guest_profile().unwrap().unwrap();
    let entry = blocks
        .iter()
        .find(|block| block.address == 0x1000)
        .expect("the loop block is profiled");
    assert!(entry.entries >= 2);
    assert!(entry.idle_instructions > 0);
    assert!(entry.key_instructions > 0);
    assert!(cpu.finish_guest_profile().unwrap().is_none());
    // The hook is gone: a later run adds nothing.
    cpu.start_guest_profile().unwrap();
    assert!(cpu.finish_guest_profile().unwrap().unwrap().is_empty());
}
