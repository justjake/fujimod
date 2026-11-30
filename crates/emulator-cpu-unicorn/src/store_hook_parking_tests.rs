//! A removed store hook over every address is parked: it stays installed,
//! watched, with its callback skipped. Installing the same hook again, with no
//! hook installed since, takes it back. Callers see it removed and installed.
use crate::test_support;
use fujimod_emulator_cpu::{Access, Cpu, Hook, HookRange, Model, Run, arm, code::CodeTracker};
use std::cell::Cell;
use std::ffi::c_void;

unsafe fn count(_: Access, _: u64, _: i32, _: i64, data: *mut c_void) {
    let calls = unsafe { &*data.cast::<Cell<u32>>() };
    calls.set(calls.get() + 1);
}
unsafe fn instruction(_: u64, _: u32, _: *mut c_void) {}

#[test]
fn removed_store_hook_is_parked_until_installed_again() {
    let cpu = test_support::library()
        .open(Model::CortexA7, 1 << 20)
        .unwrap()
        .with_code_tracker(CodeTracker::default())
        .unwrap();
    cpu.map_zeroed(0, 0x4000, 7).unwrap();
    cpu.write_register(arm::CPSR, &0xd3u32.to_le_bytes())
        .unwrap();
    // 0x0: str r0, [r1] with r1 = 0x2000
    cpu.write_memory(0, &0xe581_0000u32.to_le_bytes()).unwrap();
    cpu.write_register(arm::CORE[1], &0x2000u32.to_le_bytes())
        .unwrap();
    let calls = Cell::new(0u32);
    let hook = Hook::Memory {
        callback: count,
        data: (&calls as *const Cell<u32>).cast_mut().cast(),
        read: false,
        write: true,
        range: HookRange::All,
    };
    let store = || {
        cpu.run(Run {
            begin: 0,
            until: None,
            instructions: Some(1),
            watchdog_us: 0,
        })
        .unwrap();
        calls.get()
    };

    let first = unsafe { cpu.install_hook(hook) }.unwrap();
    assert_eq!(store(), 1);
    cpu.remove_hook(first).unwrap();
    assert!(cpu.parked_store_hook.borrow().is_some());
    assert_eq!(cpu.hook_count(), Some(0));
    assert!(cpu.remove_hook(first).is_err());
    assert_eq!(store(), 1);

    let second = unsafe { cpu.install_hook(hook) }.unwrap();
    assert!(cpu.parked_store_hook.borrow().is_none());
    assert_ne!(second, first);
    assert_eq!(cpu.hook_count(), Some(1));
    assert_eq!(store(), 2);

    // Any other installation discards a parked hook, so a store hook installed
    // after it is called after it, as it would be without parking.
    cpu.remove_hook(second).unwrap();
    unsafe {
        cpu.install_hook(Hook::Instruction {
            callback: instruction,
            data: std::ptr::null_mut(),
            range: HookRange::All,
        })
    }
    .unwrap();
    assert!(cpu.parked_store_hook.borrow().is_none());
    assert_eq!(store(), 2);
    unsafe { cpu.install_hook(hook) }.unwrap();
    assert_eq!(store(), 3);
}
