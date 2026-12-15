#![cfg(all(
    feature = "a64-system",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos")
))]

use fujimod_emulator_cpu::{Cpu, Exit, GuestProfilePhase, Register, Run};
use fujimod_emulator_cpu_dynarmic::a64::Core;
use fujimod_emulator_cpu_unicorn::memory::SharedMemory;
use fujimod_emulator_cpu_unicorn::worker::spawn_external_window_aprofile;

/// Two ADDs and a backward branch: a three-instruction block entered once per
/// pass.
const LOOP: [u32; 3] = [0x11000400, 0x11000400, 0x17fffffe];
const ENTRY: u64 = 0x400;

fn run(cpu: &dyn Cpu, instructions: usize) {
    let exit = cpu
        .run(Run {
            begin: ENTRY,
            instructions: Some(instructions),
            watchdog_us: 0,
            until: None,
        })
        .unwrap();
    assert!(matches!(exit, Exit::Stopped));
}

#[test]
fn a_worker_forwards_the_guest_profile_to_the_a64_core() {
    if !Core::supports_guest_profiling() {
        eprintln!("skipped: Dynarmic's A64 guest profiling requires the x86-64 host backend");
        return;
    }
    let cpu = spawn_external_window_aprofile(0, SharedMemory::default(), |pins, _pause| {
        let core = Core::new(Default::default(), pins)?;
        core.map_zeroed(0, 0x2000, 7)?;
        let bytes: Vec<u8> = LOOP.iter().flat_map(|word| word.to_le_bytes()).collect();
        core.write_memory(ENTRY, &bytes)?;
        core.write_register(Register::Pstate, &4_u64.to_le_bytes())?;
        Ok(Box::new(core))
    })
    .unwrap();
    cpu.watch_guest_entries(&[ENTRY]).unwrap();
    cpu.start_guest_profile().unwrap();
    run(&cpu, 3_000);
    cpu.guest_profile_phase(GuestProfilePhase::Key).unwrap();
    run(&cpu, 300);
    let blocks = cpu.finish_guest_profile().unwrap().unwrap();
    let block = blocks.iter().find(|b| b.address == ENTRY).unwrap();
    assert_eq!(block.entries, 1_100);
    assert_eq!(block.idle_instructions, 3_000);
    assert_eq!(block.key_instructions, 300);
    let samples = cpu.take_guest_entry_samples().unwrap();
    assert_eq!(samples.first().map(|sample| sample.address), Some(ENTRY));
    assert!(cpu.finish_guest_profile().unwrap().is_none());
}
