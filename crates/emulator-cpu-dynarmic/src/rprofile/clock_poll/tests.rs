use super::*;
use fujimod_emulator_cpu::{Clock, Hook, HookRange, Interrupt, Model, Run, timeline::Ratio};
use std::{cell::Cell, ffi::c_void};

const START: u64 = 0x100;
const CMP: u32 = 0xe350_0014;

fn setup(mode: LoopMode, compare: u32, phase: u64, initial: u32, frozen: bool) -> Core {
    let cpu = Core::new(Model::CortexR5F).unwrap();
    cpu.set_armv7a_owner_exclusives(true).unwrap();
    cpu.map_zeroed(0, 4096, 7).unwrap();
    for (i, word) in [0xe1a0_0000, 0xee19_0f1d, compare, 0x3aff_fffc, 0xeaff_fffe]
        .into_iter()
        .enumerate()
    {
        cpu.write_memory(START - 4 + 4 * i as u64, &word.to_le_bytes())
            .unwrap();
    }
    cpu.set_reg(1, 20);
    cpu.set_cpsr(0x9800_00d3).unwrap();
    cpu.set_loop_mode(mode).unwrap();
    cpu.set_guest_clock(Clock {
        now: 100,
        phase,
        ratio: Ratio::new(4, 1).unwrap(),
    })
    .unwrap();
    let profile = cpu.shared.rprofile.as_ref().unwrap();
    let mut pmu = profile.pmu.get();
    pmu.access(12, 0, Some(1), 100).unwrap();
    if !frozen {
        pmu.access(12, 1, Some(1 << 31), 100).unwrap();
    }
    pmu.access(13, 0, Some(initial), 100).unwrap();
    profile.pmu.set(pmu);
    cpu
}

fn execute(cpu: &Core, begin: u64, budget: usize, until: Option<u64>, stable: bool) {
    cpu.set_loop_window(stable).unwrap();
    cpu.run(Run {
        begin,
        instructions: Some(budget),
        until,
        watchdog_us: 0,
    })
    .unwrap();
}

fn skipped(cpu: &Core) -> u64 {
    cpu.exit_counters().unwrap()["loop_clock_poll_instructions"]
}

fn assert_same(a: &Core, b: &Core) {
    assert_eq!(a.instruction_progress(), b.instruction_progress());
    assert_eq!(a.reg(15), b.reg(15));
    assert_eq!(a.reg(0), b.reg(0));
    assert_eq!(a.cpsr(), b.cpsr());
    assert_eq!(
        a.shared.rprofile.as_ref().unwrap().pmu.get(),
        b.shared.rprofile.as_ref().unwrap().pmu.get()
    );
    assert!(a.state().unwrap() == b.state().unwrap());
}

#[test]
fn exact_budgets_match_stepping_through_the_exit_and_partial_iterations() {
    for (phase, compare) in [(0, CMP), (3, 0xe150_0001)] {
        for budget in (1..=10).chain(75..=88) {
            let off = setup(LoopMode::Disabled, compare, phase, 0, false);
            let on = setup(LoopMode::Accelerate, compare, phase, 0, false);
            for cpu in [&off, &on] {
                execute(cpu, START - 4, budget, None, true);
            }
            assert_same(&on, &off);
            assert_eq!(skipped(&off), 0);
            assert_eq!(skipped(&on) > 0, budget >= 7);
        }
    }
}

#[test]
fn frozen_and_wrapping_counters_match_ordinary_pmu_reads() {
    for (initial, frozen) in [(0, true), (20, true), (u32::MAX - 2, false)] {
        let off = setup(LoopMode::Disabled, CMP, 1, initial, frozen);
        let on = setup(LoopMode::Accelerate, CMP, 1, initial, frozen);
        for cpu in [&off, &on] {
            execute(cpu, START, 120, None, true);
        }
        assert_same(&on, &off);
        assert_eq!(skipped(&on) > 0, initial == 0);
    }
}

#[test]
fn speculative_clock_overflow_does_not_fault_an_earlier_exit() {
    let off = setup(LoopMode::Disabled, CMP, 0, 0, false);
    let on = setup(LoopMode::Accelerate, CMP, 0, 0, false);
    for cpu in [&off, &on] {
        let profile = cpu.shared.rprofile.as_ref().unwrap();
        let now = u64::MAX - 10;
        cpu.set_guest_clock(Clock {
            now,
            phase: 0,
            ratio: Ratio::new(1, 1).unwrap(),
        })
        .unwrap();
        let mut pmu = profile.pmu.get();
        pmu.access(13, 0, Some(19), now).unwrap();
        profile.pmu.set(pmu);
        execute(cpu, START, 60, None, true);
    }
    assert_same(&on, &off);
    assert_eq!(skipped(&on), 0);
    assert_eq!(on.reg(0), 22);
}

#[test]
fn a_new_window_rechecks_code_and_services_unmasked_interrupts() {
    for irq in [false, true] {
        let off = setup(LoopMode::Disabled, CMP, 0, 0, false);
        let on = setup(LoopMode::Accelerate, CMP, 0, 0, false);
        for cpu in [&off, &on] {
            execute(cpu, START, 30, None, true);
            let clock = cpu.shared.rprofile.as_ref().unwrap().clock.get().unwrap();
            cpu.set_guest_clock(clock.after(30).unwrap()).unwrap();
            if irq {
                cpu.set_cpsr(cpu.cpsr() & !0x80).unwrap();
                cpu.set_interrupt(Interrupt::Irq, true).unwrap();
            } else {
                cpu.write_memory(START + 4, &0xe350_0001u32.to_le_bytes())
                    .unwrap();
            }
            execute(cpu, START, 12, None, true);
        }
        assert_same(&on, &off);
        assert_eq!(skipped(&on), 30);
        if irq {
            assert_eq!(on.exception_entries().unwrap().irq, 1);
        } else {
            assert_eq!(u64::from(on.reg(15)), START + 12);
        }
    }
}

#[test]
fn observers_explicit_stops_and_unstable_windows_keep_each_entry() {
    unsafe fn count(_: u64, _: u32, data: *mut c_void) {
        let hits = unsafe { &*data.cast::<Cell<usize>>() };
        hits.set(hits.get() + 1);
    }
    let hits = Cell::new(0usize);
    let cpu = setup(LoopMode::Accelerate, CMP, 0, 0, false);
    execute(&cpu, START, 12, None, false);
    execute(&cpu, START, 12, Some(START + 4), true);
    assert_eq!(cpu.instruction_progress(), Some(1));
    unsafe {
        cpu.install_hook(Hook::Instruction {
            callback: count,
            data: std::ptr::from_ref(&hits).cast_mut().cast(),
            range: HookRange::Inclusive {
                begin: START + 4,
                end: START + 4,
            },
        })
    }
    .unwrap();
    execute(&cpu, START, 12, None, true);
    assert_eq!(hits.get(), 4);
    assert_eq!(skipped(&cpu), 0);
}
