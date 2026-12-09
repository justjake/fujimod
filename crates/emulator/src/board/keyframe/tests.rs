use super::*;
use crate::board::{factory::*, memory::BusMapping};
use fujimod_catalog_configuration::RunEngine;
use fujimod_emulator_cpu::{Model, arm};
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};

#[test]
fn polling_choice_is_per_board_and_restored_from_portable_keyframes() {
    let mut source = board();
    let mut other = board();
    source.set_poll_loops(false).unwrap();
    assert!(!source.poll_loops.get());
    assert!(other.poll_loops.get());
    let saved = source.checkpoint(None).unwrap();
    source.set_poll_loops(true).unwrap();
    source.restore_keyframe(&saved).unwrap();
    assert!(
        !source.poll_loops.get(),
        "restore must retain the caller's polling choice"
    );
    let encoded = saved.export().unwrap();
    let imported = other.import_keyframe(&encoded).unwrap();
    other.restore_keyframe(&imported).unwrap();
    assert!(
        !other.poll_loops.get(),
        "portable restore must retain the polling choice"
    );
}

// Engine rebinding, adapted from justjake/fujimod#1147 (635e404bc5).
#[test]
fn a_portable_keyframe_rebinds_processor_states_and_monitors_to_a_receiver() {
    let mut source = board();
    let mut receiver = board();
    source.run_until(13, 17).unwrap();
    let encoded = source.checkpoint(None).unwrap().export().unwrap();
    let counts = source.instruction_counts();
    // Carrying every state as saved is an identity rebind.
    let rebound = Keyframe::for_engine(&encoded, &[None, None], &receiver).unwrap();
    let exclusive = receiver
        .state
        .borrow()
        .exclusive
        .lock()
        .unwrap()
        .export_checkpoint();
    assert_eq!(&*rebound.blobs()[2], exclusive.as_slice());
    let boundary = source.complete_state().unwrap();
    assert!(
        source
            .inspect_device::<PendingDma, _>(0, |d| Ok(d.due.is_some()))
            .unwrap(),
        "the transfer must cross a pending device deadline"
    );
    let imported = receiver.import_keyframe(&rebound).unwrap();
    receiver.restore_keyframe(&imported).unwrap();
    assert_eq!(receiver.instruction_counts(), counts);
    // RAM, clock, instruction counts, interrupt state, scheduled events and
    // device deadlines all arrive, and both boards continue identically.
    assert_eq!(receiver.complete_state().unwrap(), boundary);
    source.run_until(120, 17).unwrap();
    receiver.run_until(120, 17).unwrap();
    assert_eq!(
        receiver.complete_state().unwrap(),
        source.complete_state().unwrap()
    );
    assert_eq!(
        receiver
            .inspect_device::<PendingDma, _>(0, |d| Ok(d.completions.clone()))
            .unwrap()
            .len(),
        2
    );
    // The replacement count must match the processors, and a replaced state is
    // what the receiver imports.
    assert!(Keyframe::for_engine(&encoded, &[None], &receiver).is_err());
    let garbage: std::sync::Arc<[u8]> = std::sync::Arc::from(&b"not a processor state"[..]);
    let replaced =
        Keyframe::for_engine(&encoded, &[Some(garbage.clone()), None], &receiver).unwrap();
    assert_eq!(replaced.blobs()[0], garbage);
    assert_eq!(replaced.blobs()[1], encoded.blobs()[1]);
    assert!(board().import_keyframe(&replaced).is_err());
}

#[test]
fn a_portable_keyframe_refuses_a_live_exclusive_reservation() {
    // The receiver's monitors cannot hold the source engine's reservation, so a
    // transfer across a load-exclusive would change whether the guest's next
    // store-exclusive succeeds. It refuses instead.
    let mut source = board();
    let receiver = board();
    source.run_until(13, 17).unwrap();
    {
        let state = source.state.borrow();
        let mut monitors = state.exclusive.lock().unwrap();
        let owner = monitors.register(64).unwrap();
        monitors.load(owner, 0x1000, 8);
    }
    assert!(source.exclusive_reservation_live().unwrap());
    assert!(!receiver.exclusive_reservation_live().unwrap());
    let encoded = source.checkpoint(None).unwrap().export().unwrap();
    let error = Keyframe::for_engine(&encoded, &[None, None], &receiver)
        .err()
        .unwrap();
    assert!(error.contains("exclusive reservation"), "{error}");
}

#[test]
fn a_portable_keyframe_refuses_a_live_receiver_reservation_without_mutating_either_board() {
    let mut source = board();
    let mut receiver = board();
    source.run_until(13, 17).unwrap();
    receiver.run_until(27, 17).unwrap();
    {
        let state = receiver.state.borrow();
        let mut monitors = state.exclusive.lock().unwrap();
        let owner = monitors.register(64).unwrap();
        monitors.load(owner, 0x1000, 8);
    }
    assert!(!source.exclusive_reservation_live().unwrap());
    assert!(receiver.exclusive_reservation_live().unwrap());
    let encoded = source.checkpoint(None).unwrap().export().unwrap();
    let before_source = source.complete_state().unwrap();
    let before_receiver = receiver.complete_state().unwrap();
    let monitor_state = |board: &Board| {
        board
            .state
            .borrow()
            .exclusive
            .lock()
            .unwrap()
            .export_checkpoint()
    };
    let source_monitors = monitor_state(&source);
    let receiver_monitors = monitor_state(&receiver);
    let result = Keyframe::for_engine(&encoded, &[None, None], &receiver);
    assert!(
        result.is_err(),
        "transfer must not import the receiver's unrelated live reservation"
    );
    let error = result.err().unwrap();
    assert!(
        error.contains("receiver") && error.contains("exclusive reservation"),
        "{error}"
    );
    assert_eq!(source.complete_state().unwrap(), before_source);
    assert_eq!(receiver.complete_state().unwrap(), before_receiver);
    assert_eq!(monitor_state(&source), source_monitors);
    assert_eq!(monitor_state(&receiver), receiver_monitors);
}

#[derive(Default, Serialize, Deserialize)]
struct PendingDma {
    due: Option<u64>,
    value: u32,
    completions: Vec<(u64, u64)>,
}
impl Device for PendingDma {
    fn name(&self) -> &'static str {
        "test-pending-dma"
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(serde_json::to_value(self).unwrap())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        let _: Self = saved.decode(self.name())?;
        Ok(())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        *self = saved.decode(self.name())?;
        Ok(())
    }
    fn read(&mut self, _: &mut Cx<'_>, _: u64, _: u8) -> u64 {
        self.value.into()
    }
    fn write(&mut self, cx: &mut Cx<'_>, _: u64, _: u8, value: u64) {
        self.value = value as u32;
        self.due = Some(cx.now() + 25);
        cx.schedule(cx.now() + 25, 17);
    }
    fn next_deadline(&self, _: u64) -> Option<u64> {
        self.due
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        if self.due.is_some_and(|at| at <= cx.now()) {
            self.due = None;
            cx.ram_write(0x3000, &self.value.to_le_bytes()).unwrap();
            self.completions.push((cx.now(), 0));
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, token: u64) {
        self.completions.push((cx.now(), token));
    }
}
pub(super) fn board() -> Board {
    board_mode(bus::Mode::Strict)
}
pub(super) fn board_mode(mode: bus::Mode) -> Board {
    let processors = (0..2)
        .map(|core| Processor {
            cpu_backend: Default::default(),
            model: Model::CortexR5F,
            released: true,
            parked_until_sgi: false,
            mprofile: None,
            rprofile: Some(fujimod_emulator_cpu_unicorn::rprofile::core::Options {
                cp14_identity: 0x55aa,
                tcm: fujimod_emulator_cpu::armv7r::tcm::Options {
                    btcm: fujimod_emulator_cpu::armv7r::tcm::BankOptions {
                        bytes: 4096,
                        reset: 0x70000001,
                    },
                    atcm: fujimod_emulator_cpu::armv7r::tcm::BankOptions {
                        bytes: 8192,
                        reset: 0xffff8001,
                    },
                },
                ..Default::default()
            }),
            registers: vec![
                (Register::Pc, 0x1000 + core * 0x100),
                (Register::Pstate, 0xd3),
                (arm::CORE[1], 0x8000000),
                (arm::CORE[3], 0x8000),
                (arm::CORE[6], 0x40003800),
            ],
        })
        .collect();
    let mappings = (0..2)
        .flat_map(|core| {
            [
                MemoryMap {
                    core,
                    address: 0,
                    physical: 0,
                    size: 0x4000,
                    permissions: 7,
                },
                MemoryMap {
                    core,
                    address: 0x40000000,
                    physical: 0,
                    size: 0x4000,
                    permissions: 7,
                },
                MemoryMap {
                    core,
                    address: 0x8000,
                    physical: 0x8000,
                    size: 0x1000,
                    permissions: 7,
                },
                MemoryMap {
                    core,
                    address: 0x10000,
                    physical: 0x10000,
                    size: 0x1000,
                    permissions: 5,
                },
            ]
        })
        .collect();
    let graph = Graph {
        processors,
        ram: vec![
            Ram {
                base: 0,
                size: 0x4000,
            },
            Ram {
                base: 0x8000,
                size: 0x1000,
            },
            Ram {
                base: 0x10000,
                size: 0x1000,
            },
        ],
        dma_mappings: vec![
            BusMapping::ram(0, 0x4000),
            BusMapping::ram(0x8000, 0x1000),
            BusMapping::ram(0x10000, 0x1000),
        ],
        mappings,
        peripherals: (0..2)
            .map(|core| Peripheral {
                core,
                address: 0x8000000,
                physical: 0x8000000,
                size: 0x1000,
            })
            .collect(),
        decoders: vec![],
        instructions_per_tick: Ratio::new(3, 2).unwrap(),
    };
    let mut bus = Bus::new(mode);
    bus.register(0x8000000, 4, Box::<PendingDma>::default())
        .unwrap();
    let mut board = graph
        .build(
            Options::new(RunEngine::Unicorn).with_translation_cache_size_bytes(1 << 20),
            bus,
            None,
        )
        .unwrap();
    let code = |words: &[u32]| {
        words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<_>>()
    };
    board
        .write_physical(
            0x1000,
            &code(&[0xe3a00007, 0xe5810000, 0xe2822001, 0xe5832000, 0xeafffffc]),
        )
        .unwrap();
    board
        .write_physical(0x1100, &code(&[0xe2855001, 0xe5865000, 0xeafffffc]))
        .unwrap();
    board
        .write_physical(0x10000, b"immutable boot bytes")
        .unwrap();
    board
        .write_memory(0, 0xffff8000, b"private first core")
        .unwrap();
    board
        .write_memory(1, 0x70000000, b"private second core")
        .unwrap();
    board.watch_pcs(&[0x1008, 0x1100]).unwrap();
    board
}
#[test]
fn both_execution_policies_restore_the_whole_board_and_pending_events() {
    for policy in [ExecutionPolicy::Exact, ExecutionPolicy::Interactive] {
        let mut board = board();
        board.set_execution_policy(policy).unwrap();
        board.run_until(13, 17).unwrap();
        let before = board.complete_state().unwrap();
        let saved = board.checkpoint(None).unwrap();
        assert_eq!(before, board.complete_state().unwrap());
        board.run_until(120, 17).unwrap();
        board.set_execution_policy(ExecutionPolicy::Exact).unwrap();
        board.write_physical(0x3000, &99u32.to_le_bytes()).unwrap();
        board.restore_keyframe(&saved).unwrap();
        assert_eq!(board.execution_policy(), policy);
        assert_eq!(before, board.complete_state().unwrap());
        board.run_until(120, 17).unwrap();
        assert!(
            board
                .inspect_device::<PendingDma, _>(0, |d| Ok(
                    d.due.is_none() && d.completions.len() == 2
                ))
                .unwrap()
        );
    }
}

#[test]
fn a_pc_witness_stays_in_front_of_later_hooks_when_earlier_ones_leave() {
    let stub = |name: &str, address| crate::board::discovery::CalleeStub {
        name: name.into(),
        core: 0,
        address,
        value: 0,
    };
    let mut board = board_mode(bus::Mode::Discovery);
    board
        .install_discovery_callee_stubs(&[stub("earlier", 0x1120)])
        .unwrap();
    let earlier = *board.hooks.last().unwrap();
    board.watch_pcs(&[0x1010]).unwrap();
    board
        .install_discovery_callee_stubs(&[stub("later", 0x1200)])
        .unwrap();
    let later = *board.hooks.last().unwrap();
    let wiring = board.hook_wiring();
    let at = |wiring: &[(usize, Option<HookId>)], hook: (usize, HookId)| {
        wiring
            .iter()
            .position(|&(core, id)| (core, id) == (hook.0, Some(hook.1)))
            .unwrap()
    };
    // Both witnesses sit between the two stubs.
    assert_eq!(at(&wiring, later) - at(&wiring, earlier), 3);

    // Removing the earlier stub keeps the witnesses in front of the later one.
    board.cpus[earlier.0].remove_hook(earlier.1).unwrap();
    super::super::observe::forget_hooks(&mut board.hooks, &mut board.watch_hooks, |core, hook| {
        (core, hook) == earlier
    });
    let mut expected = wiring.clone();
    expected.remove(at(&wiring, earlier));
    assert_eq!(board.hook_wiring(), expected);

    // A hook installed afterwards still comes after them.
    board
        .install_discovery_callee_stubs(&[stub("last", 0x1300)])
        .unwrap();
    let last = *board.hooks.last().unwrap();
    expected.push((last.0, Some(last.1)));
    assert_eq!(board.hook_wiring(), expected);
}

#[test]
fn recorded_pc_witnesses_drop_their_hooks_and_a_keyframe_installs_them_again() {
    let mut board = board();
    let watched = |board: &Board| {
        board
            .watch_hooks
            .iter()
            .map(observe::WatchHook::watched)
            .collect::<Vec<_>>()
    };
    let installed = watched(&board);
    assert!(installed.iter().all(Option::is_some));
    let wiring = board.hook_wiring();
    let saved = board.checkpoint(None).unwrap();
    board.run_until(120, 17).unwrap();
    let entries = board.pc_entries();
    assert_eq!(entries.len(), 2);
    // Each core entered one of the two addresses: its hooks now watch only
    // the other one, and the wiring keyframes bind to is unchanged.
    assert_ne!(watched(&board), installed);
    assert!(
        watched(&board)
            .iter()
            .flatten()
            .all(|(begin, end)| begin == end)
    );
    assert_eq!(board.hook_wiring(), wiring);
    board.restore_keyframe(&saved).unwrap();
    assert!(board.pc_entries().is_empty());
    assert_eq!(watched(&board), installed);
    board.run_until(120, 17).unwrap();
    assert_eq!(board.pc_entries(), entries);
}

#[test]
fn replay_restores_pending_dma_deadlines_aliases_private_ram_and_partial_scheduler_slices() {
    let mut board = board();
    board.run_until(13, 17).unwrap();
    let before = board.complete_state().unwrap();
    let saved = board.checkpoint(None).unwrap();
    assert_eq!(before, board.complete_state().unwrap());
    assert!(
        board
            .inspect_device::<PendingDma, _>(0, |d| Ok(d.due.is_some()))
            .unwrap()
    );
    board.run_until(120, 17).unwrap();
    let straight = board.complete_state().unwrap();
    assert_eq!(
        board
            .inspect_device::<PendingDma, _>(0, |d| Ok(d.completions.clone()))
            .unwrap()
            .len(),
        2
    );
    let later = board.checkpoint(Some(&saved)).unwrap();
    board.write_physical(0x10000, b"changed host ROM").unwrap();
    board
        .write_memory(0, 0xffff8000, b"changed private")
        .unwrap();
    board
        .write_memory(1, 0x70000000, b"changed private")
        .unwrap();
    board
        .write_memory(0, 0x40003000, &123u32.to_le_bytes())
        .unwrap();
    for _ in 0..3 {
        board.restore_keyframe(&saved).unwrap();
        assert_eq!(before, board.complete_state().unwrap());
        board.run_until(120, 17).unwrap();
        assert_eq!(straight, board.complete_state().unwrap());
        board.write_physical(0x3000, &99u32.to_le_bytes()).unwrap();
    }
    board.restore_keyframe(&later).unwrap();
    assert_eq!(straight, board.complete_state().unwrap());
    let other = self::board();
    assert!(
        other
            .checkpoint(Some(&saved))
            .err()
            .unwrap()
            .contains("different board")
    );
}
#[test]
fn the_first_keyframe_reads_only_written_pages_and_still_holds_every_write() {
    let mut board = board();
    board.run_until(13, 17).unwrap();
    let saved = board.checkpoint(None).unwrap();
    assert_eq!(saved.memory, board.complete_state().unwrap().memory);
}
#[test]
fn independent_cpu_allocations_refuse_instead_of_omitting_live_ram() {
    let mut board = board();
    let saved = board.checkpoint(None).unwrap();
    board
        .cpu(0)
        .unwrap()
        .map_zeroed(0x20000, 0x1000, 7)
        .unwrap();
    assert!(
        board
            .checkpoint(None)
            .err()
            .unwrap()
            .contains("outside whole-board")
    );
    assert!(
        board
            .restore_keyframe(&saved)
            .unwrap_err()
            .contains("outside whole-board")
    );
}

#[test]
fn a_keyframe_with_another_spin_debt_length_is_refused_before_restoring() {
    for grow in [false, true] {
        let mut board = board();
        board.run_until(13, 17).unwrap();
        let mut saved = board.checkpoint(None).unwrap();
        board.run_until(120, 17).unwrap();
        let before = board.complete_state().unwrap();
        if grow {
            saved.saved.spin_debt.push(0);
        } else {
            saved.saved.spin_debt.pop();
        }
        let error = board.restore_keyframe(&saved).unwrap_err();
        assert!(error.contains("spin"), "{error}");
        assert_eq!(board.complete_state().unwrap(), before);
        board.run_until(200, 17).unwrap();
    }
}
