//! Held spins on a board of AArch64 processors in ordered slices.
use super::*;
use fujimod_catalog_configuration::RunEngine;
use fujimod_emulator_cpu::Model;

const CODE: u64 = 0x14000;
const FLAGS: u64 = 0x11000;
const GO: u64 = 0x11100;
const PROGRESS: u64 = 0x11200;

/// `cores` AArch64 processors that start at `entries[core]` with
/// `registers`, plus an unreleased Cortex-M4 companion as on XP5 boards,
/// whose presence gives the A-profile processors on-demand store hooks.
fn board(entries: &[u64], registers: impl Fn(usize) -> Vec<(Register, u64)>) -> Board {
    use factory::*;
    let mut processors: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(core, &pc)| {
            let mut values = vec![(Register::Pc, pc), (Register::Pstate, 0x3c5)];
            values.extend(registers(core));
            Processor {
                cpu_backend: Default::default(),
                model: Model::ArmV8A,
                registers: values,
                released: true,
                parked_until_sgi: false,
                rprofile: None,
                mprofile: None,
            }
        })
        .collect();
    processors.push(Processor {
        cpu_backend: Default::default(),
        model: Model::CortexM4,
        registers: vec![],
        released: false,
        parked_until_sgi: false,
        rprofile: None,
        mprofile: Some(super::mprofile::Config {
            clock_hz: 1_000_000_000,
            board_ticks_per_second: 1_000_000_000,
            vector_base: 0x10000,
        }),
    });
    let graph = Graph {
        decoders: vec![],
        mappings: (0..processors.len())
            .map(|core| MemoryMap {
                core,
                address: 0x10000,
                physical: 0x10000,
                size: 0x8000,
                permissions: 7,
            })
            .collect(),
        processors,
        dma_mappings: vec![crate::board::memory::BusMapping::ram(0x10000, 0x8000)],
        ram: vec![Ram {
            base: 0x10000,
            size: 0x8000,
        }],
        peripherals: vec![],
        instructions_per_tick: Ratio::new(1, 1).unwrap(),
    };
    graph
        .build(
            Options::new(RunEngine::Unicorn).with_translation_cache_size_bytes(1024 * 1024),
            Bus::new(bus::Mode::Strict),
            None,
        )
        .unwrap()
}

fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Three processors meet at a barrier over and over. Processor 0 leads each
/// round: it clears the flags, publishes the round in `GO` and joins; the
/// others wait for the round, set their flag and wait for every flag. The
/// leader clears the flags for its next round a few instructions after it
/// sees them all, which on hardware every waiting peer has seen by then.
fn barrier(enabled: bool) -> Board {
    let board = board(&[CODE; 3], |core| {
        vec![
            (Register::X(19), FLAGS),
            (Register::X(20), GO),
            (Register::X(21), core as u64),
            (Register::X(22), 1),
            (Register::X(23), 3),
            (Register::X(24), PROGRESS + 4 * core as u64),
        ]
    });
    board
        .write_physical(
            CODE,
            &words(&[
                0xb500_00d5, // cbnz x21, wait
                0xb900_027f, // str wzr, [x19]
                0xb900_067f, // str wzr, [x19, #4]
                0xb900_0a7f, // str wzr, [x19, #8]
                0xb900_0296, // str w22, [x20]
                0x1400_0004, // b arrive
                0xb940_0280, // wait: ldr w0, [x20]
                0x6b16_001f, // cmp w0, w22
                0x54ff_ffc1, // b.ne wait
                0x5280_0021, // arrive: mov w1, #1
                0xb835_7a61, // str w1, [x19, x21, lsl #2]
                0xd280_0002, // scan: mov x2, #0
                0xb862_7a61, // ldr w1, [x19, x2, lsl #2]
                0x34ff_ffc1, // cbz w1, scan
                0x9100_0442, // add x2, x2, #1
                0xeb17_005f, // cmp x2, x23
                0x54ff_ff81, // b.ne scan + 4
                0x1100_06d6, // add w22, w22, #1
                0xb900_0316, // str w22, [x24]
                0x17ff_ffed, // b start
            ]),
        )
        .unwrap();
    board.set_spin_waits(enabled);
    board
}

fn progress(board: &Board) -> Vec<u32> {
    (0..3)
        .map(|core| {
            let mut word = [0; 4];
            board.read_physical(PROGRESS + 4 * core, &mut word).unwrap();
            u32::from_le_bytes(word)
        })
        .collect()
}

#[test]
fn a_reused_barrier_strands_no_processor() {
    let mut held = barrier(true);
    held.run_until(400_000, 1000).unwrap();
    let rounds = progress(&held);
    assert!(
        rounds.iter().all(|&round| round > 100),
        "every processor keeps meeting the barrier: {rounds:?}"
    );
    let statistics = held.loop_statistics().unwrap();
    assert!(statistics[1]["loop_spin_wakes"].as_u64().unwrap() > 0);
    // Without held spins the leader clears the flags before a peer that
    // already ran its slice looks again, and the peer waits forever.
    let mut plain = barrier(false);
    plain.run_until(400_000, 1000).unwrap();
    let stranded = progress(&plain);
    assert!(
        stranded.iter().any(|&round| round < 10),
        "ordered slices strand a peer without held spins: {stranded:?}"
    );
}

#[test]
fn disabling_polling_also_disables_scheduler_spin_holding() {
    let mut configured = barrier(true);
    configured.set_poll_loops(false).unwrap();
    let mut reference = barrier(false);
    reference.set_poll_loops(false).unwrap();
    configured.run_until(4_000, 64).unwrap();
    reference.run_until(4_000, 64).unwrap();
    assert_eq!(
        configured.complete_state().unwrap(),
        reference.complete_state().unwrap()
    );
    for stats in configured.loop_statistics().unwrap().as_array().unwrap() {
        assert_eq!(stats["loop_spin_holds"].as_u64().unwrap_or(0), 0);
    }
}

#[test]
fn a_portable_checkpoint_preserves_pending_spin_accounting() {
    let mut source = barrier(true);
    let mut observed_debt = false;
    for tick in (100..10_000).step_by(63) {
        source.run_until(tick, 64).unwrap();
        if source.state.borrow().spins.debt.iter().all(|&n| n == 0) {
            continue;
        }
        observed_debt = true;
        let local = source.checkpoint(None).unwrap();
        let encoded = local.export().unwrap();
        let mut restored = barrier(true);
        let point = restored.import_keyframe(&encoded).unwrap();
        restored.restore_keyframe(&point).unwrap();
        for offset in [1, 2, 3, 7, 64, 200] {
            source.run_until(tick + offset, 64).unwrap();
            restored.run_until(tick + offset, 64).unwrap();
            assert_eq!(
                source.complete_state().unwrap(),
                restored.complete_state().unwrap()
            );
        }
        source.restore_keyframe(&local).unwrap();
        for offset in [1, 2, 3, 7, 64, 200] {
            source.run_until(tick + offset, 64).unwrap();
        }
        assert_eq!(
            source.complete_state().unwrap(),
            restored.complete_state().unwrap()
        );
        break;
    }
    assert!(
        observed_debt,
        "the checkpoint must cross deferred spin accounting"
    );
}

/// Processor 0 spins until processor 1 sets a flag after a counted delay.
fn flag(enabled: bool) -> Board {
    let board = board(&[CODE + 0x100, CODE + 0x200], |_| {
        vec![(Register::X(19), FLAGS)]
    });
    board
        .write_physical(
            CODE + 0x100,
            &words(&[
                0xb940_0260, // ldr w0, [x19]
                0x34ff_ffe0, // cbz w0, . - 4
                0xd280_0aa5, // mov x5, #0x55
                0x1400_0000, // b .
            ]),
        )
        .unwrap();
    board
        .write_physical(
            CODE + 0x200,
            &words(&[
                0xd280_0500, // mov x0, #40
                0xf100_0400, // subs x0, x0, #1
                0x54ff_ffe1, // b.ne . - 4
                0x5280_0021, // mov w1, #1
                0xb900_0261, // str w1, [x19]
                0x1400_0000, // b .
            ]),
        )
        .unwrap();
    board.set_spin_waits(enabled);
    board
}

#[test]
fn a_held_spin_leaves_where_running_it_would() {
    for quantum in [1, 3, 7, 50, 1000] {
        let mut held = flag(true);
        let mut plain = flag(false);
        for tick in [5, 40, 90, 120, 200, 5000] {
            held.run_until(tick, quantum).unwrap();
            plain.run_until(tick, quantum).unwrap();
            let left = held.complete_state().unwrap();
            let right = plain.complete_state().unwrap();
            if let Some(message) = left.diff(&right) {
                panic!("quantum={quantum} tick={tick}: {message}");
            }
        }
        assert_eq!(scalar(held.cpu(0).unwrap(), Register::X(5)).unwrap(), 0x55);
    }
}

/// A run can end while a processor still owes entries from a walk out of a
/// held spin: its registers are past them, but they are not yet on its
/// counter. A keyframe carries that debt, so a board that goes back to it
/// pays the same debt and ends where a board that never left does.
#[test]
fn a_keyframe_carries_the_debt_of_a_walk_out_of_a_spin() {
    let end = 60_000;
    let mut owed = 0;
    for tick in (1_000..end).step_by(1_337) {
        let mut stayed = barrier(true);
        stayed.run_until(tick, 1000).unwrap();
        stayed.run_until(end, 1000).unwrap();
        let mut returned = barrier(true);
        returned.run_until(tick, 1000).unwrap();
        let saved = returned.checkpoint(None).unwrap();
        if returned
            .state
            .borrow()
            .spins
            .debt
            .iter()
            .any(|&debt| debt != 0)
        {
            owed += 1;
        }
        // Run on, so the board's own debt moves, then go back.
        returned.run_until(tick + 777, 1000).unwrap();
        returned.restore_keyframe(&saved).unwrap();
        returned.run_until(end, 1000).unwrap();
        let expected = stayed.complete_state().unwrap();
        if let Some(message) = returned.complete_state().unwrap().diff(&expected) {
            panic!("restored at tick {tick}: {message}");
        }
    }
    assert!(owed > 0, "some keyframe is taken while a debt is owed");
}

#[test]
fn a_board_with_a_held_processor_neither_saves_nor_restores_a_keyframe() {
    let mut board = flag(true);
    board.run_until(5, 1000).unwrap();
    let saved = board.checkpoint(None).unwrap();
    // Core 0 waits for the flag core 1 has not written yet.
    board.spin_hold(0, true).unwrap();
    assert!(board.state.borrow().spins.any_held());
    let error = board.checkpoint(None).err().unwrap();
    assert!(error.contains("held in a spin"), "{error}");
    let error = board.restore_keyframe(&saved).err().unwrap();
    assert!(error.contains("held in a spin"), "{error}");
    assert!(board.state.borrow().spins.any_held());
}

#[test]
fn a_keyframe_with_the_wrong_number_of_spin_debts_is_refused_before_anything_changes() {
    let mut board = barrier(true);
    board
        .set_execution_policy(ExecutionPolicy::Interactive)
        .unwrap();
    board.run_until(5_000, 1000).unwrap();
    let mut saved = board.checkpoint(None).unwrap();
    board.set_execution_policy(ExecutionPolicy::Exact).unwrap();
    board.run_until(6_000, 1000).unwrap();
    let before = board.complete_state().unwrap();
    saved.spin_debt_mut().pop();
    let error = board.restore_keyframe(&saved).err().unwrap();
    assert!(error.contains("spin debt"), "{error}");
    assert_eq!(
        board.state.borrow().execution_policy,
        ExecutionPolicy::Exact
    );
    if let Some(message) = board.complete_state().unwrap().diff(&before) {
        panic!("a refused keyframe changed the board: {message}");
    }
    saved.spin_debt_mut().push(0);
    board.restore_keyframe(&saved).unwrap();
    assert_eq!(
        board.state.borrow().execution_policy,
        ExecutionPolicy::Interactive
    );
}

#[test]
fn diagnostic_state_export_carries_pending_spin_accounting() {
    use fujimod_emulator_devices::state::export::{Encoding, Reference, Sink};
    struct Discard;
    impl Sink for Discard {
        fn store(&mut self, encoding: Encoding, bytes: &[u8]) -> Result<Reference, String> {
            Ok(Reference {
                path: "state.bin".into(),
                offset: 0,
                length: bytes.len(),
                encoding,
            })
        }
    }
    let mut board = barrier(true);
    for tick in (100..10_000).step_by(63) {
        board.run_until(tick, 64).unwrap();
        let debt = board.state.borrow().spins.debt.clone();
        if debt.iter().all(|&n| n == 0) {
            continue;
        }
        let exported = board.export_state(&mut Discard).unwrap();
        assert_eq!(exported["spin_debt"], serde_json::json!(debt));
        return;
    }
    panic!("the export must cross deferred spin accounting");
}
