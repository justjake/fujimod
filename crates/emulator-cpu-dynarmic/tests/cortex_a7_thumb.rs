//! Cortex-A7 Thumb on Dynarmic against Unicorn: each sequence starts in ARM
//! state, enters Thumb with BX and runs to an ARM `until` address.
#![cfg(all(
    feature = "jit",
    any(target_arch = "aarch64", target_arch = "x86_64"),
    any(target_os = "linux", target_os = "macos")
))]

use fujimod_emulator_cpu::{Cpu, Hook, HookRange, Mmio, Model, Register, Run, arm, exclusive};
use fujimod_emulator_cpu_dynarmic::Core;
use fujimod_emulator_cpu_unicorn::Library;
use std::ffi::c_void;

const CODE: u32 = 0x1000;
const RAM: u32 = 0x2000;
const DEVICE: u32 = 0x8000_0000;

/// ARM prologue, then Thumb: 16- and 32-bit instructions, IT blocks (both
/// outcomes), device loads and stores (one inside an IT block), multiple
/// transfers, BLX to an ARM function that returns with BX LR, CBZ and a
/// loop, and a BX back to ARM.
const SEQUENCE: &[u16] = &[
    0x6000, 0xe300, // movw r6, #0
    0x6000, 0xe348, // movt r6, #0x8000
    0x7000, 0xe302, // movw r7, #0x2000
    0x0001, 0xe28f, // add r0, pc, #1
    0xff10, 0xe12f, // bx r0
    0x2105, // 0x1014: movs r1, #5
    0xf04f, 0x0207, // mov.w r2, #7
    0x1888, // adds r0, r1, r2
    0x2a07, // cmp r2, #7
    0xbf0c, // ite eq
    0x2311, // moveq r3, #0x11
    0x2322, // movne r3, #0x22
    0xbf1c, // itt ne
    0x3301, // addne r3, #1
    0x3302, // addne r3, #2
    0xfb01, 0xf402, // mul r4, r1, r2
    0x6835, // ldr r5, [r6]
    0x6074, // str r4, [r6, #4]
    0xf8a6, 0x300a, // strh.w r3, [r6, #10]
    0xf896, 0xc003, // ldrb.w r12, [r6, #3]
    0xe8a7, 0x001e, // stmia.w r7!, {r1-r4}
    0xe917, 0x0f00, // ldmdb r7, {r8-r11}
    0x2c23, // cmp r4, #35
    0xbf14, // ite ne
    0x60f4, // strne r4, [r6, #12]
    0xf8d6, 0xb010, // ldreq.w r11, [r6, #16]
    0xf000, 0xe80a, // blx arm_fn (0x1064)
    0xf108, 0x0803, // add.w r8, r8, #3
    0x3901, // subs r1, #1
    0xd1ff, // bne 0x1058
    0xb109, // 0x1058: cbz r1, 0x105e
    0x3901, // subs r1, #1
    0xe7fc, // b 0x1058
    0xa003, // 0x105e: adr r0, end_arm (0x106c)
    0x4700, // bx r0
    0x0000, // padding
    0x9001, 0xe289, // 0x1064 arm_fn: add r9, r9, #1
    0xff1e, 0xe12f, // bx lr
    0xa001, 0xe28a, // 0x106c end_arm: add r10, r10, #1
    0xf000, 0xe320, // 0x1070: nop
];
const SEQUENCE_END: u32 = 0x1070;
/// Instructions of SEQUENCE up to SEQUENCE_END.
const SEQUENCE_ENTRIES: usize = 48;
/// The CBZ that the loop enters five times.
const LOOP_HEAD: u32 = 0x1058;

/// CPS, MRS and MSR of CPSR and SPSR, MRS in a passing and a failing IT
/// block, then SUBS PC, LR, #0 returning to Thumb through the SPSR.
const SYSTEM: &[u16] = &[
    0x0001, 0xe28f, // add r0, pc, #1
    0xff10, 0xe12f, // bx r0
    0xb662, // cpsie i
    0xf3ef, 0x8100, // mrs r1, cpsr
    0xb673, // cpsid if
    0xf3ef, 0x8200, // mrs r2, cpsr
    0xf240, 0x13f3, // movw r3, #0x1f3
    0xf393, 0x8f00, // msr spsr_fsxc, r3
    0xf3ff, 0x8400, // mrs r4, spsr
    0x4289, // cmp r1, r1
    0xbf08, // it eq
    0xf3ef, 0x8500, // mrseq r5, cpsr
    0xbf18, // it ne
    0xf3ef, 0x8600, // mrsne r6, cpsr
    0xa003, // adr r0, back (0x103c)
    0x4686, // mov lr, r0
    0x2000, // movs r0, #0
    0xf3de, 0x8f00, // subs pc, lr, #0
    0xbf00, 0xbf00, // nop; nop
    0x2701, // 0x103c back: movs r7, #1
    0xf3ef, 0x8800, // mrs r8, cpsr
    0xbf00, // 0x1042: nop
];
const SYSTEM_END: u32 = 0x1042;
const SYSTEM_ENTRIES: usize = 20;

/// Exclusives of every width, CLREX between a load and a store.
const EXCLUSIVE: &[u16] = &[
    0x0001, 0xe28f, // add r0, pc, #1
    0xff10, 0xe12f, // bx r0
    0xe852, 0x1f01, // ldrex r1, [r2, #4]
    0x3101, // adds r1, #1
    0xe842, 0x1301, // strex r3, r1, [r2, #4]
    0xe8d2, 0x4f4f, // ldrexb r4, [r2]
    0xf3bf, 0x8f2f, // clrex
    0xe8c2, 0x4f45, // strexb r5, r4, [r2]
    0xe8d2, 0x677f, // ldrexd r6, r7, [r2]
    0xe8c2, 0x6778, // strexd r8, r6, r7, [r2]
    0xe8d2, 0x9f5f, // ldrexh r9, [r2]
    0xf119, 0x0901, // adds.w r9, r9, #1
    0xe8c2, 0x9f5a, // strexh r10, r9, [r2]
    0xbf00, // 0x1032: nop
];
const EXCLUSIVE_END: u32 = 0x1032;

/// Instruction entries and device accesses a run made.
#[derive(Default)]
struct Log {
    cpu: Option<*const dyn Cpu>,
    entries: Vec<(u32, u32, [u32; 16], u32)>,
    device: Vec<(bool, u64, u32, u64)>,
}

fn get(cpu: &dyn Cpu, register: Register) -> u32 {
    let mut bytes = [0; 4];
    assert_eq!(cpu.read_register(register, &mut bytes).unwrap(), 4);
    u32::from_le_bytes(bytes)
}

fn put(cpu: &dyn Cpu, register: Register, value: u32) {
    cpu.write_register(register, &value.to_le_bytes()).unwrap();
}

fn registers(cpu: &dyn Cpu) -> [u32; 16] {
    std::array::from_fn(|r| get(cpu, if r == 15 { Register::Pc } else { arm::CORE[r] }))
}

unsafe fn entered(pc: u64, bytes: u32, data: *mut c_void) {
    let log = unsafe { &mut *data.cast::<Log>() };
    let cpu = unsafe { &*log.cpu.unwrap() };
    log.entries
        .push((pc as u32, bytes, registers(cpu), get(cpu, arm::CPSR)));
}

unsafe fn device_read(offset: u64, size: u32, data: *mut c_void) -> u64 {
    let value =
        0x8877_6655_4433_2211u64.rotate_left(offset as u32 * 8) & (u64::MAX >> (64 - size * 8));
    unsafe { &mut *data.cast::<Log>() }
        .device
        .push((false, offset, size, value));
    value
}

unsafe fn device_write(offset: u64, size: u32, value: u64, data: *mut c_void) {
    unsafe { &mut *data.cast::<Log>() }
        .device
        .push((true, offset, size, value));
}

/// Unicorn, then Dynarmic, with `program` at CODE in Supervisor mode, RAM
/// at RAM and a logging device at DEVICE.
fn backends(program: &[u16], log: &mut [Box<Log>; 2]) -> [Box<dyn Cpu>; 2] {
    let cpus: [Box<dyn Cpu>; 2] = [
        Box::new(
            Library::linked()
                .unwrap()
                .open(Model::CortexA7, 1 << 20)
                .unwrap(),
        ),
        Box::new(Core::new(Model::CortexA7).unwrap()),
    ];
    let code: Vec<u8> = program.iter().flat_map(|half| half.to_le_bytes()).collect();
    for (cpu, log) in cpus.iter().zip(log.iter_mut()) {
        log.cpu = Some(&raw const **cpu);
        cpu.map_zeroed(0, 0x4000, 7).unwrap();
        cpu.write_memory(CODE.into(), &code).unwrap();
        cpu.write_memory(RAM.into(), &0x0807_0605_0403_0201u64.to_le_bytes())
            .unwrap();
        unsafe {
            cpu.map_mmio(
                DEVICE.into(),
                0x1000,
                Mmio {
                    read: device_read,
                    write: device_write,
                    data: (&raw mut **log).cast(),
                },
            )
        }
        .unwrap();
        put(&**cpu, arm::CPSR, 0x1d3);
        put(&**cpu, arm::CORE[2], RAM);
    }
    cpus
}

/// Run `entries` instructions from CODE, which end before `end`. Without
/// an `until` address, Dynarmic may batch between observed entries.
fn run(cpu: &dyn Cpu, entries: usize, end: u32) {
    cpu.run(Run {
        begin: CODE.into(),
        until: None,
        watchdog_us: 0,
        instructions: Some(entries),
    })
    .unwrap();
    assert_eq!(get(cpu, Register::Pc), end);
}

fn assert_same_state(unicorn: &dyn Cpu, dynarmic: &dyn Cpu) {
    assert_eq!(registers(dynarmic), registers(unicorn));
    assert_eq!(get(dynarmic, arm::CPSR), get(unicorn, arm::CPSR));
    assert_eq!(get(dynarmic, arm::SPSR), get(unicorn, arm::SPSR));
    let memory = |cpu: &dyn Cpu| {
        let mut bytes = vec![0; 0x40];
        cpu.read_memory(RAM.into(), &mut bytes).unwrap();
        bytes
    };
    assert_eq!(memory(dynarmic), memory(unicorn));
}

/// Run `program` on both backends with `range` observed; returns the logs.
fn compare(program: &[u16], entries: usize, end: u32, range: HookRange) -> [Box<Log>; 2] {
    let mut logs = [Box::default(), Box::default()];
    let cpus = backends(program, &mut logs);
    for (cpu, log) in cpus.iter().zip(logs.iter_mut()) {
        // Native batches run between the observed entries.
        cpu.set_loop_window(true).unwrap();
        unsafe {
            cpu.install_hook(Hook::Instruction {
                callback: entered,
                data: (&raw mut **log).cast(),
                range,
            })
        }
        .unwrap();
        run(&**cpu, entries, end);
    }
    assert_same_state(&*cpus[0], &*cpus[1]);
    let [unicorn, dynarmic] = &logs;
    assert_eq!(dynarmic.entries, unicorn.entries);
    assert_eq!(dynarmic.device, unicorn.device);
    logs
}

#[test]
fn thumb_matches_unicorn_instruction_for_instruction() {
    let [unicorn, _] = compare(SEQUENCE, SEQUENCE_ENTRIES, SEQUENCE_END, HookRange::All);
    assert_eq!(unicorn.entries.len(), SEQUENCE_ENTRIES);
    // Both Thumb widths and both instruction sets ran.
    let lengths: Vec<_> = unicorn.entries.iter().map(|entry| entry.1).collect();
    assert!(lengths.contains(&2) && lengths.contains(&4));
    assert_eq!(unicorn.entries[5].3 & 0x20, 0x20);
    assert_eq!(unicorn.entries[SEQUENCE_ENTRIES - 1].3 & 0x20, 0);
    // ldr, str, strh, ldrb, then the IT block's passing load.
    assert_eq!(
        unicorn
            .device
            .iter()
            .map(|access| (access.0, access.1))
            .collect::<Vec<_>>(),
        [(false, 0), (true, 4), (true, 10), (false, 3), (false, 16)]
    );
}

#[test]
fn watched_thumb_entries_match_unicorn_between_native_batches() {
    let [unicorn, _] = compare(
        SEQUENCE,
        SEQUENCE_ENTRIES,
        SEQUENCE_END,
        HookRange::Inclusive {
            begin: (LOOP_HEAD - 2).into(),
            end: LOOP_HEAD.into(),
        },
    );
    // Five CBZ entries at the loop head and the BNE before it.
    assert_eq!(
        unicorn
            .entries
            .iter()
            .map(|entry| entry.0)
            .collect::<Vec<_>>(),
        [
            LOOP_HEAD - 2,
            LOOP_HEAD,
            LOOP_HEAD,
            LOOP_HEAD,
            LOOP_HEAD,
            LOOP_HEAD
        ]
    );
}

#[test]
fn thumb_system_operations_match_unicorn() {
    let [unicorn, _] = compare(SYSTEM, SYSTEM_ENTRIES, SYSTEM_END, HookRange::All);
    let at = |entry: usize, r: usize| unicorn.entries[entry].2[r];
    // MRS after CPSIE i and CPSID if (T reads as zero), then of the SPSR.
    assert_eq!([at(4, 1), at(6, 2), at(9, 4)], [0x153, 0x1d3, 0x1f3]);
    // The exception return landed in Thumb with the saved status.
    assert_eq!(unicorn.entries.last().unwrap().3, 0x1f3);
}

#[test]
fn thumb_exclusives_use_the_cluster_monitor_like_unicorn() {
    let mut logs = [Box::default(), Box::default()];
    let cpus = backends(EXCLUSIVE, &mut logs);
    let monitors = exclusive::Shared::default();
    let owner = monitors.lock().unwrap().register(64).unwrap();
    cpus[1].set_armv7a_owner_exclusives(true).unwrap();
    cpus[1].set_armv7a_exclusive_context(monitors.clone(), owner);
    for cpu in &cpus {
        // Through the first LDREX.
        cpu.run(Run {
            begin: CODE.into(),
            until: None,
            watchdog_us: 0,
            instructions: Some(3),
        })
        .unwrap();
    }
    let reservation = monitors.lock().unwrap().reservation(owner);
    assert!(reservation.is_some());
    for cpu in &cpus {
        cpu.run(Run {
            begin: (get(&**cpu, Register::Pc) | 1).into(),
            until: Some(EXCLUSIVE_END.into()),
            watchdog_us: 0,
            instructions: Some(100),
        })
        .unwrap();
    }
    assert_same_state(&*cpus[0], &*cpus[1]);
    // STREX succeeded, STREXB after CLREX failed, STREXD and STREXH succeeded.
    let status = |r: usize| get(&*cpus[1], arm::CORE[r]);
    assert_eq!([status(3), status(5), status(8), status(10)], [0, 1, 0, 0]);
    assert_eq!(monitors.lock().unwrap().reservation(owner), None);
}

#[test]
fn thumb_snapshot_inside_an_it_block_round_trips() {
    let mut logs = [Box::default(), Box::default()];
    let cpus = backends(SEQUENCE, &mut logs);
    let [unicorn, dynarmic] = &cpus;
    dynarmic.set_armv7a_owner_exclusives(true).unwrap();
    run(&**unicorn, SEQUENCE_ENTRIES, SEQUENCE_END);
    // Stop after the ITT at 0x1024: both of its instructions are pending.
    dynarmic
        .run(Run {
            begin: CODE.into(),
            until: None,
            watchdog_us: 0,
            instructions: Some(13),
        })
        .unwrap();
    let cpsr = get(&**dynarmic, arm::CPSR);
    assert_eq!(
        (get(&**dynarmic, Register::Pc), cpsr & 0x0600_fc20),
        (0x1026, 0x1c20)
    );
    let bytes = dynarmic.snapshot(None).unwrap().export().unwrap();
    let finish = || {
        dynarmic
            .run(Run {
                begin: 0x1027,
                until: None,
                watchdog_us: 0,
                instructions: Some(SEQUENCE_ENTRIES - 13),
            })
            .unwrap();
        assert_same_state(&**unicorn, &**dynarmic);
    };
    finish();
    // Restore into the same core and finish the sequence again.
    let saved = dynarmic.import_snapshot(&bytes).unwrap();
    dynarmic.restore(&*saved).unwrap();
    assert_eq!(
        (get(&**dynarmic, Register::Pc), get(&**dynarmic, arm::CPSR)),
        (0x1026, cpsr)
    );
    // The first pass stored r1-r4 here; the second stores them again.
    dynarmic.write_memory(RAM.into(), &[0; 16]).unwrap();
    finish();
    assert_eq!(logs[1].device[5..], logs[0].device[..]);
}

#[test]
fn irq_entry_from_an_it_block_saves_and_restores_thumb_state() {
    const PROGRAM: &[u16] = &[
        0x0001, 0xe28f, // add r0, pc, #1
        0xff10, 0xe12f, // bx r0
        0x2101, // 0x1008: movs r1, #1
        0x2901, // cmp r1, #1
        0xbf04, // itt eq
        0x3101, // 0x100e: addeq r1, #1
        0x3102, // addeq r1, #2
        0xe7fe, // 0x1012: b .
    ];
    const ARM_HANDLER: [u32; 3] = [
        0xe14f_4000, // mrs r4, spsr
        0xe1a0_500e, // mov r5, lr
        0xe25e_f004, // subs pc, lr, #4
    ];
    const THUMB_HANDLER: [u16; 5] = [
        0xf3ff, 0x8400, // mrs r4, spsr
        0x4675, // mov r5, lr
        0xf3de, 0x8f04, // subs pc, lr, #4
    ];
    for thumb_handler in [false, true] {
        let cpu = Core::new(Model::CortexA7).unwrap();
        cpu.map_zeroed(0, 0x4000, 7).unwrap();
        let code: Vec<u8> = PROGRAM.iter().flat_map(|half| half.to_le_bytes()).collect();
        cpu.write_memory(CODE.into(), &code).unwrap();
        let handler: Vec<u8> = if thumb_handler {
            THUMB_HANDLER
                .iter()
                .flat_map(|half| half.to_le_bytes())
                .collect()
        } else {
            ARM_HANDLER
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect()
        };
        cpu.write_memory(0x18, &handler).unwrap();
        let sctlr = arm::Coprocessor {
            cp: 15,
            opc1: 0,
            crn: 1,
            crm: 0,
            opc2: 0,
            secure: 0,
            wide: false,
        };
        let value = cpu.coprocessor(sctlr, None).unwrap();
        cpu.coprocessor(sctlr, Some(value | u64::from(thumb_handler) << 30))
            .unwrap();
        put(&cpu, arm::CPSR, 0x153); // Supervisor, IRQs unmasked.
        let run = |begin: u32, instructions| {
            cpu.run(Run {
                begin: begin.into(),
                until: None,
                watchdog_us: 0,
                instructions: Some(instructions),
            })
            .unwrap();
        };
        // Up to the ITT's first conditional instruction.
        run(CODE, 5);
        let interrupted = get(&cpu, arm::CPSR);
        assert_eq!(
            (get(&cpu, Register::Pc), interrupted),
            (0x100e, 0x6000_0573)
        );
        cpu.set_interrupt(fujimod_emulator_cpu::Interrupt::Irq, true)
            .unwrap();
        // The entry ends the run; then MRS and MOV in the handler.
        run(0x100f, 2);
        assert_eq!(get(&cpu, Register::Pc), 0x18);
        run(0x18 | u32::from(thumb_handler), 2);
        assert_eq!(
            get(&cpu, Register::Pc),
            0x18 + if thumb_handler { 6 } else { 8 }
        );
        assert_eq!(
            get(&cpu, arm::CPSR) & 0x3f,
            0x12 | u32::from(thumb_handler) << 5
        );
        assert_eq!(
            (get(&cpu, arm::CORE[4]), get(&cpu, arm::CORE[5])),
            (interrupted, 0x1012)
        );
        cpu.set_interrupt(fujimod_emulator_cpu::Interrupt::Irq, false)
            .unwrap();
        // The return resumes the IT block: both additions execute.
        run(get(&cpu, Register::Pc) | u32::from(thumb_handler), 3);
        assert_eq!(get(&cpu, Register::Pc), 0x1012);
        assert_eq!(
            (get(&cpu, arm::CORE[1]), get(&cpu, arm::CPSR)),
            (4, 0x6000_0173)
        );
    }
}
