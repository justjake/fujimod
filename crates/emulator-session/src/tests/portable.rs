use super::*;
use crate::contact_driver::{Actuator, Check, ControlInput, Pose, Spec as DriverSpec};
use fujimod_emulator_cpu::{ExecutionPolicy, Register, arm};
use fujimod_emulator_devices::parts::switch_panel::{Case, Circuit, Control, Signal, Spec};
use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
use std::sync::{Arc, Mutex};

#[test]
fn an_export_for_a_receiver_restores_under_the_requested_policy() {
    let mut source = card_session();
    assert_eq!(source.board.execution_policy(), ExecutionPolicy::Exact);
    let saved = source
        .export_for_receiver(ExecutionPolicy::Interactive)
        .unwrap();
    let mut receiver = card_session();
    let point = receiver.import_checkpoint(&saved).unwrap();
    receiver.restore(&point).unwrap();
    assert_eq!(
        receiver.board.execution_policy(),
        ExecutionPolicy::Interactive
    );
}

#[test]
fn durable_media_can_be_installed_before_a_continuing_epoch_runs() {
    let source = card_session();
    let spec = crate::durable::Spec {
        cards: vec!["sd".into()],
        nands: vec![],
        flash: vec![],
    };
    let saved = crate::durable::Media::capture(&source, &spec).unwrap();
    let mut cold = card_session_with_epoch(Some((9000, vec![321])));
    assert_eq!(cold.board.instruction_counts(), [321]);
    saved.apply(&mut cold, &spec).unwrap();
    assert_eq!(cold.board.now(), 9000);
    cold.board.run_for_instructions(1, 8).unwrap();
    assert!(saved.apply(&mut cold, &spec).is_err());
}

#[test]
fn durable_card_uses_the_new_hosts_allocation_limit_without_changing_saved_files() {
    let mut source = card_session();
    let mut card = source.card_medium("sd").unwrap();
    let old_limit = card.dirty_sectors();
    card.set_allocation_limit(old_limit).unwrap();
    let revision = card.revision();
    let capacity = card.sectors();
    source.retain_card("sd", card, true, false).unwrap();
    let spec = crate::durable::Spec {
        cards: vec!["sd".into()],
        nands: vec![],
        flash: vec![],
    };
    let saved = crate::durable::Media::capture(&source, &spec).unwrap();
    let mut cold = card_session();
    let limit = cold.card_medium("sd").unwrap().allocation_limit();
    assert!(limit > old_limit);
    saved.apply(&mut cold, &spec).unwrap();
    let retained = cold.card_medium("sd").unwrap();
    assert_eq!(retained.allocation_limit(), limit);
    assert_eq!(retained.sectors(), capacity);
    assert_eq!(retained.revision(), revision);
    assert_eq!(
        cold.card_read("sd", "/DCIM/100_FUJI/A.JPG", Some(revision), 100)
            .unwrap(),
        b"card bytes"
    );
    retained
        .reserve_write(0x100000, old_limit as u32 + 1)
        .unwrap();
}

fn session() -> Session {
    let mut session = card_session();
    session
        .board
        .write_register(0, Register::Pstate, 0xd3)
        .unwrap();
    session.board.write_register(0, Register::Pc, 0).unwrap();
    session
        .board
        .write_physical(0, &[1, 0, 0x80, 0xe2, 0xfd, 0xff, 0xff, 0xea])
        .unwrap();
    session.board.write_physical(0x201, &[1]).unwrap();
    session
        .configure_controls(Spec {
            controls: vec![Control {
                id: "menu".into(),
                label: "MENU/OK".into(),
                kind: "button".into(),
                positions: vec!["released".into(), "pressed".into()],
                initial: "released".into(),
                unavailable: None,
            }],
            circuits: vec![Circuit {
                controls: vec!["menu".into()],
                cases: [("released", 1023), ("pressed", 21)]
                    .into_iter()
                    .map(|(position, value)| Case {
                        positions: vec![position.into()],
                        signals: vec![Signal::Analog {
                            node: "adc".into(),
                            channel: 8,
                            value,
                        }],
                    })
                    .collect(),
            }],
        })
        .unwrap();
    session
        .configure_contact_driver(DriverSpec {
            poll_ticks: 1,
            max_phase_ticks: 1000,
            catalog: vec![ControlInput {
                id: "menu".into(),
                label: "MENU/OK".into(),
                kind: "button".into(),
                supported: true,
                unavailable: None,
                positions: None,
                initial: None,
                power_on_position: None,
                relative: None,
                width: None,
                height: None,
                stages: None,
            }],
            actuators: vec![Actuator {
                id: "menu".into(),
                momentary: true,
                states: [("released", 0), ("pressed", 1)]
                    .into_iter()
                    .map(|(position, ack)| Pose {
                        position: position.into(),
                        ready: vec![Check {
                            address: 0x201,
                            bytes: vec![1],
                            pointer: None,
                        }],
                        expected: vec![Check {
                            address: 0x200,
                            bytes: vec![ack],
                            pointer: None,
                        }],
                        hold_ticks: 0,
                    })
                    .collect(),
            }],
            interfaces: vec![],
        })
        .unwrap();
    fujimod_emulator_exr2_images::images_mut(&mut session.resources)
        .unwrap()
        .sensors
        .insert(
            "scene".into(),
            Arc::new(Mutex::new(SensorFrames::new(
                Frame::new(1, 1, FramePixels::Rgb24(vec![1, 2, 3].into())).unwrap(),
            ))),
        );
    session
}
fn continue_session(session: &mut Session) {
    session.board.write_physical(0x200, &[1]).unwrap();
    session.pump_contacts().unwrap();
    assert_eq!(session.adc_samples("adc").unwrap()[8], 1023);
    session.board.write_physical(0x200, &[0]).unwrap();
    session.pump_contacts().unwrap();
    session.board.run_for_instructions(200, 17).unwrap();
    assert!(!session.contact_driver.as_ref().unwrap().busy());
}

#[test]
fn a_timed_press_and_release_each_wait_for_the_declared_guest_ticks() {
    let mut session = session();
    let mut spec = session.contact_driver.take().unwrap().spec;
    for pose in &mut spec.actuators[0].states {
        pose.ready.clear();
        pose.expected.clear();
        pose.hold_ticks = 5;
    }
    session.configure_contact_driver(spec).unwrap();
    let start = session.board.now();
    session.contact_input("menu", None, false).unwrap();
    session.contact_input("menu", None, true).unwrap();
    for (elapsed, expected, completed) in [(4, 21, 0), (5, 1023, 1), (9, 1023, 1), (10, 1023, 2)] {
        session
            .run_window(10000, 7, None, Some(start + elapsed))
            .unwrap();
        assert_eq!(session.adc_samples("adc").unwrap()[8], expected);
        assert_eq!(
            session.contact_driver.as_ref().unwrap().state().completed,
            completed
        );
    }
}

#[test]
fn a_full_contact_queue_still_accepts_the_held_buttons_release() {
    let mut session = session();
    for _ in 0..31 {
        session.contact_input("menu", None, false).unwrap();
        session.contact_input("menu", None, true).unwrap();
    }
    session.contact_input("menu", None, false).unwrap();
    session.contact_input("menu", None, true).unwrap();
    let error = session.contact_input("menu", None, false).unwrap_err();
    assert!(error.contains("queue is full"));
    assert!(
        session
            .contact_driver
            .as_ref()
            .unwrap()
            .state()
            .requested
            .is_empty()
    );
}

#[test]
fn watched_contact_queue_ends_a_window_after_its_change() {
    let mut session = session();
    let total = |session: &Session| -> u64 { session.board.instruction_counts().iter().sum() };
    session.contact_input("menu", None, false).unwrap();
    session.contact_driver.as_mut().unwrap().set_watched(true);
    // An unacknowledged press leaves the queue unchanged: the window ends at its limit.
    session.run_window(50, 7, None, None).unwrap();
    assert_eq!(total(&session), 50);
    assert!(session.contact_driver.as_ref().unwrap().busy());
    session.board.write_physical(0x200, &[1]).unwrap();
    session.run_window(1000, 7, None, None).unwrap();
    assert!(!session.contact_driver.as_ref().unwrap().busy());
    assert!(total(&session) < 1000);
    // Unwatched, the same queue change continues to the window's end.
    let mut unwatched = self::session();
    unwatched.contact_input("menu", None, false).unwrap();
    unwatched.board.write_physical(0x200, &[1]).unwrap();
    unwatched.run_window(1000, 7, None, None).unwrap();
    assert_eq!(total(&unwatched), 1000);
}

#[test]
fn durable_session_restores_media_sensor_inputs_contacts_and_queued_actions_then_resumes() {
    let (bytes, before, continued) = {
        let mut source = session();
        let mut card = source.card_medium("sd").unwrap();
        card.write_bytes(100000 * 512, b"captured card sector")
            .unwrap();
        source.retain_card("sd", card, false, true).unwrap();
        fujimod_emulator_exr2_images::images_mut(&mut source.resources)
            .unwrap()
            .sensors["scene"]
            .lock()
            .unwrap()
            .latch(0)
            .unwrap();
        source.sensor_rgb("scene", 1, 1, &[9, 8, 7], 1000.).unwrap();
        source.board.run_for_instructions(13, 17).unwrap();
        source.contact_input("menu", None, false).unwrap();
        source.contact_input("menu", None, true).unwrap();
        assert_eq!(source.adc_samples("adc").unwrap()[8], 21);
        assert!(source.contact_driver.as_ref().unwrap().busy());
        let saved = source.checkpoint(None).unwrap();
        let bytes = saved.export().unwrap();
        let before = source.complete_state().unwrap();
        assert_eq!(saved.export().unwrap(), bytes);
        assert_eq!(source.complete_state().unwrap(), before);
        continue_session(&mut source);
        (bytes, before, source.complete_state().unwrap())
    };
    let mut target = session();
    let sensor = fujimod_emulator_exr2_images::images_mut(&mut target.resources)
        .unwrap()
        .sensors["scene"]
        .clone();
    let initial = target.complete_state().unwrap();
    let saved = target.import_snapshot(&bytes).unwrap();
    assert_eq!(target.complete_state().unwrap(), initial);
    target.restore(&saved).unwrap();
    assert_eq!(target.complete_state().unwrap(), before);
    assert!(Arc::ptr_eq(
        &fujimod_emulator_exr2_images::images_mut(&mut target.resources)
            .unwrap()
            .sensors["scene"],
        &sensor
    ));
    let mut sector = [0; 20];
    target
        .card_medium("sd")
        .unwrap()
        .read_bytes(100000 * 512, &mut sector)
        .unwrap();
    assert_eq!(&sector, b"captured card sector");
    continue_session(&mut target);
    assert_eq!(target.complete_state().unwrap(), continued);
    assert_eq!(target.board.read_register(0, arm::CORE[0]).unwrap(), 107);
}

#[test]
fn incompatible_session_or_corrupt_archive_is_refused_without_changing_live_state() {
    let source = session();
    let bytes = source.checkpoint(None).unwrap().export().unwrap();
    let mut target = session();
    let before = target.complete_state().unwrap();
    let mut bad = bytes.clone();
    bad.push(0);
    assert!(target.import_snapshot(&bad).is_err());
    assert_eq!(target.complete_state().unwrap(), before);
    target.definition["fixture"] = serde_json::json!("different-constructor");
    let before = target.complete_state().unwrap();
    assert!(target.import_snapshot(&bytes).is_err());
    assert_eq!(target.complete_state().unwrap(), before);
    let mut target = session();
    target.nodes.remove("adc");
    let before = target.complete_state().unwrap();
    assert!(target.import_snapshot(&bytes).is_err());
    assert_eq!(target.complete_state().unwrap(), before);
}

// Engine rebinding, adapted from justjake/fujimod#1147 (635e404bc5).
#[test]
fn a_checkpoint_rebinds_to_a_session_that_differs_only_in_its_engine() {
    let definition = |engine: &str| {
        serde_json::json!({
            "engine": engine,
            "inputs": {"update": {"size": 8, "sha256": "1111111111111111111111111111111111111111111111111111111111111111"}},
            "execution": {"processors": [{"model": "test-core"}]},
            "devices": {"nodes": [{"id": "timer", "kind": "timer"}]},
            "scene": {"images": []}
        })
    };
    let (encoded, before) = {
        let mut source = session();
        source.definition = definition("unicorn");
        source.board.run_for_instructions(13, 17).unwrap();
        let encoded = source
            .checkpoint(None)
            .unwrap()
            .export_checkpoint()
            .unwrap();
        (encoded, source.complete_state().unwrap())
    };
    let mut receiver = session();
    receiver.definition = definition("hypervisor");
    assert!(
        receiver.import_checkpoint(&encoded).is_err(),
        "the saved engine differs"
    );
    let rebound = crate::checkpoint::Snapshot::rebind_engine(&encoded, &receiver, &[None]).unwrap();
    assert_eq!(
        crate::checkpoint::Snapshot::definition(&rebound).unwrap(),
        receiver.definition
    );
    let point = receiver.import_checkpoint(&rebound).unwrap();
    receiver.restore(&point).unwrap();
    let mut after = receiver.complete_state().unwrap();
    after.definition["engine"] = before.definition["engine"].clone();
    assert_eq!(after, before);
    // Only the engine is rebound; any other definition difference still refuses.
    let mut other = session();
    other.definition = definition("hypervisor");
    other.definition["devices"]["nodes"][0]["kind"] = serde_json::json!("other");
    let rebound = crate::checkpoint::Snapshot::rebind_engine(&encoded, &other, &[None]).unwrap();
    assert!(other.import_checkpoint(&rebound).is_err());
    assert!(crate::checkpoint::Snapshot::rebind_engine(&encoded, &other, &[None, None]).is_err());
}

#[test]
fn serialized_checkpoint_resumes_a_fresh_session_and_checks_image_and_graph_identity() {
    let definition = serde_json::json!({
        "inputs": {
            "update": {"size": 8, "sha256": "1111111111111111111111111111111111111111111111111111111111111111"},
            "boot_rom": {"content": {"size": 4, "sha256": "2222222222222222222222222222222222222222222222222222222222222222"}}
        },
        "execution": {"processors": [{"model": "test-core"}]},
        "devices": {"nodes": [{"id": "timer", "kind": "timer"}]},
        "scene": {"images": []}
    });
    let (bytes, before, after) = {
        let mut source = session();
        source.definition = definition.clone();
        source.board.run_for_instructions(13, 17).unwrap();
        let checkpoint = source.checkpoint(None).unwrap();
        let bytes = checkpoint.export().unwrap();
        let (ticks, counts) = crate::checkpoint::Snapshot::inspect(&bytes).unwrap();
        assert_eq!(
            (ticks, counts),
            (checkpoint.now(), checkpoint.instruction_counts().to_vec())
        );
        let before = source.complete_state().unwrap();
        source.board.run_for_instructions(200, 17).unwrap();
        (bytes, before, source.complete_state().unwrap())
    };

    let mut target = session();
    target.definition = definition.clone();
    let checkpoint = target.import_snapshot(&bytes).unwrap();
    target.restore(&checkpoint).unwrap();
    assert_eq!(target.complete_state().unwrap(), before);
    target.board.run_for_instructions(200, 17).unwrap();
    assert_eq!(target.complete_state().unwrap(), after);

    let mut different_image = session();
    different_image.definition = definition.clone();
    different_image.definition["inputs"]["update"]["sha256"] =
        serde_json::json!("3333333333333333333333333333333333333333333333333333333333333333");
    assert!(different_image.import_snapshot(&bytes).is_err());

    let mut different_graph = session();
    different_graph.definition = definition;
    different_graph.definition["devices"]["nodes"][0]["kind"] = serde_json::json!("other");
    assert!(different_graph.import_snapshot(&bytes).is_err());
}

#[test]
fn power_cycle_retains_card_and_packet_and_runs_no_instructions_while_off() {
    use crate::power_cycle::{ColdBoot, ColdEpoch, PowerCycle};
    use fujimod_emulator_devices::exr2::{clock, wake_alarm::WakeAlarm};
    struct Builder;
    impl ColdBoot for Builder {
        fn build(
            &mut self,
            tick: u64,
            counts: Vec<u64>,
            retained: Vec<u8>,
        ) -> Result<ColdEpoch, String> {
            let power = Arc::new(Mutex::new(WakeAlarm::new(
                1_000_000,
                clock::POWER_HOLD_RELEASE_LIMIT_TICKS,
            )?));
            power
                .lock()
                .unwrap()
                .initialize_packet(retained.try_into().map_err(|_| "packet length")?)?;
            Ok(ColdEpoch {
                session: card_session_with_power(Some((tick, counts)), Some(power.clone())),
                supply: power,
            })
        }
    }
    let power = Arc::new(Mutex::new(
        WakeAlarm::new(1_000_000, clock::POWER_HOLD_RELEASE_LIMIT_TICKS).unwrap(),
    ));
    {
        let mut p = power.lock().unwrap();
        p.initialize_packet([0x5a; 16]).unwrap();
        p.write(0, 0x69, 1).unwrap();
        p.write(0, 0x6a, 0).unwrap();
        p.write(0, 0x68, 1).unwrap();
    }
    let mut session = card_session_with_power(None, Some(power.clone()));
    session.logic_input("usb_cable", true).unwrap();
    session
        .configure_power_cycle(
            PowerCycle::new(
                power.clone(),
                crate::durable::Spec {
                    cards: vec!["sd".into()],
                    nands: vec![],
                    flash: vec![],
                },
                Box::new(Builder),
            )
            .with_logic_inputs(vec!["usb_cable".into()]),
        )
        .unwrap();
    // Guest store releases power hold, followed by a self-loop.
    session
        .board
        .write_physical(0, &0xe5801000u32.to_le_bytes())
        .unwrap();
    session
        .board
        .write_physical(4, &0xeafffffeu32.to_le_bytes())
        .unwrap();
    session
        .board
        .write_register(0, arm::CORE[0], 0xfff88084)
        .unwrap();
    session.board.write_register(0, arm::CORE[1], 0).unwrap();
    session
        .run_with_limits(10_000_000, 128, None, Some(200_000))
        .unwrap();
    assert!(session.board.is_powered_off());
    assert_eq!(session.board.now(), 200_000);
    let counts = session.board.instruction_counts();
    assert!(session.checkpoint(None).is_err());
    session
        .run_with_limits(10_000_000, 128, None, Some(1_000_000))
        .unwrap();
    assert!(!session.board.is_powered_off());
    assert_eq!(session.board.now(), 1_000_000);
    assert_eq!(session.board.instruction_counts(), counts);
    assert!(session.board.epoch_is_unexecuted());
    assert!(session.resources.logic_level("usb_cable").unwrap().high());
    assert_eq!(
        session
            .resources
            .clock("clocks")
            .unwrap()
            .power_alarm()
            .unwrap()
            .unwrap()
            .lock()
            .unwrap()
            .packet(),
        Some([0x5a; 16])
    );
    let revision = session.card_state("sd").unwrap().revision;
    assert_eq!(
        session
            .card_read("sd", "/DCIM/100_FUJI/A.JPG", revision, 100)
            .unwrap(),
        b"card bytes"
    );
}

#[test]
fn a_session_without_connected_controls_adopts_the_snapshots_contacts() {
    let source = session();
    let bytes = source.checkpoint(None).unwrap().export().unwrap();
    let mut target = card_session();
    fujimod_emulator_exr2_images::images_mut(&mut target.resources)
        .unwrap()
        .sensors
        .insert(
            "scene".into(),
            Arc::new(Mutex::new(SensorFrames::new(
                Frame::new(1, 1, FramePixels::Rgb24(vec![1, 2, 3].into())).unwrap(),
            ))),
        );
    assert!(target.controls.is_none() && target.contact_driver.is_none());
    let saved = target.import_snapshot(&bytes).unwrap();
    target.restore(&saved).unwrap();
    assert_eq!(
        target.controls.as_ref().map(|panel| panel.spec().clone()),
        source.controls.as_ref().map(|panel| panel.spec().clone())
    );
    assert!(target.contact_driver.is_some());

    // A connected session never drops its contacts for a snapshot without them.
    let bare = card_session().checkpoint(None).unwrap().export().unwrap();
    let connected = session();
    assert!(connected.import_snapshot(&bare).is_err());
}
