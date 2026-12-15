use super::*;
use crate::{
    contact_driver::{Actuator, Pose, Scheduled, Spec as DriverSpec},
    power_cycle::{ColdBoot, ColdEpoch, PowerCycle},
};
use fujimod_emulator_cpu::arm;
use fujimod_emulator_devices::{
    exr2::{clock, wake_alarm::WakeAlarm},
    parts::{
        nand::Nand,
        switch_panel::{Case, Circuit, Control, Signal, Spec},
    },
};
use std::sync::{Arc, Mutex};

fn switched_board(epoch: Option<(u64, Vec<u64>)>, packet: [u8; 16]) -> Result<Session, String> {
    let mut power = WakeAlarm::new(1_000_000, clock::POWER_HOLD_RELEASE_LIMIT_TICKS)?;
    power.initialize_packet(packet)?;
    let medium = Nand::new(
        fujimod_emulator_devices::parts::nand::Options {
            bytes: 32 * 512,
            page_bytes: 512,
            pages_per_block: 32,
            spare_bytes: 16,
        },
        Arc::from([]),
        vec![],
        BTreeMap::new(),
    )?;
    Ok(card_session_with_media(
        epoch,
        Some(Arc::new(Mutex::new(power))),
        false,
        None,
        Some(medium),
    ))
}

struct Restart;

impl ColdBoot for Restart {
    fn build(&mut self, tick: u64, counts: Vec<u64>, packet: Vec<u8>) -> Result<ColdEpoch, String> {
        let session = switched_board(
            Some((tick, counts)),
            packet.try_into().map_err(|_| "packet length")?,
        )?;
        let supply = session.resources.power_supply("clocks")?;
        Ok(ColdEpoch { session, supply })
    }
}

#[test]
fn switch_wakes_an_idle_board_with_its_card_and_nand() {
    for scheduled in [false, true] {
        let mut session = switched_board(None, [0x5a; 16]).unwrap();
        session
            .configure_power_cycle(
                PowerCycle::new(
                    session.resources.power_supply("clocks").unwrap(),
                    durable::Spec {
                        cards: vec!["sd".into()],
                        nands: vec!["nand".into()],
                        flash: vec![],
                    },
                    Box::new(Restart),
                )
                .with_switch("power".into(), "ON".into()),
            )
            .unwrap();
        let positions = vec!["ON".to_owned(), "OFF".to_owned()];
        let switches = ["power", "flash"];
        session
            .configure_controls(Spec {
                controls: switches
                    .into_iter()
                    .map(|id| Control {
                        id: id.into(),
                        label: id.into(),
                        kind: "switch".into(),
                        positions: positions.clone(),
                        initial: "ON".into(),
                        unavailable: None,
                    })
                    .collect(),
                circuits: switches
                    .into_iter()
                    .enumerate()
                    .map(|(channel, id)| Circuit {
                        controls: vec![id.into()],
                        cases: positions
                            .iter()
                            .map(|position| Case {
                                positions: vec![position.clone()],
                                signals: vec![Signal::Analog {
                                    node: "adc".into(),
                                    channel,
                                    value: if position == "ON" { 1023 } else { 0 },
                                }],
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .unwrap();
        session
            .configure_contact_driver(DriverSpec {
                poll_ticks: 100,
                max_phase_ticks: 1000,
                catalog: session.control_state().unwrap().inputs,
                actuators: switches
                    .into_iter()
                    .map(|id| Actuator {
                        id: id.into(),
                        momentary: false,
                        states: positions
                            .iter()
                            .cloned()
                            .map(|position| Pose {
                                position,
                                ready: vec![],
                                expected: vec![],
                                hold_ticks: 0,
                            })
                            .collect(),
                    })
                    .collect(),
                interfaces: vec![],
            })
            .unwrap();
        assert_eq!(
            session.control_state().unwrap().inputs[0]
                .power_on_position
                .as_deref(),
            Some("ON")
        );
        assert!(!session.power_switch_is_open());
        let path = "/DCIM/100_FUJI/B.JPG";
        let changed = fat::merge(
            &session.card_medium("sd").unwrap(),
            &[(path.into(), b"picture".to_vec())],
        )
        .unwrap();
        session.retain_card("sd", changed, true, false).unwrap();
        let page = [0x31; 512];
        let mut medium = session.nand_medium("nand").unwrap();
        medium.program(0, &page, &[]).unwrap();
        session.retain_nand("nand", medium).unwrap();

        let before = session.checkpoint(None).unwrap();
        session.set_position("flash", "OFF").unwrap();

        // The switch changes the external input. A synthetic guest store
        // releases the supply hold and a self-loop runs until power drops.
        session.set_position("power", "OFF").unwrap();
        assert_eq!(session.adc_samples("adc").unwrap()[0], 0);
        assert!(session.power_switch_is_open());
        assert!(!session.powered_off());
        for (address, instruction) in [(0, 0xe5801000u32), (4, 0xeafffffe)] {
            session
                .board
                .write_physical(address, &instruction.to_le_bytes())
                .unwrap();
        }
        session
            .board
            .write_register(0, arm::CORE[0], clock::BASE + 0x84)
            .unwrap();
        session.board.write_register(0, arm::CORE[1], 0).unwrap();
        session
            .run_with_limits(10_000_000, 128, None, None)
            .unwrap();
        assert!(session.board.is_powered_off());
        assert!(session.powered_off());
        let off_tick = session.board.now();
        let counts = session.board.instruction_counts();
        session
            .run_with_limits(10_000_000, 128, None, None)
            .unwrap();
        assert!(session.board.is_powered_off());
        assert_eq!(session.board.now(), off_tick);
        assert_eq!(session.board.instruction_counts(), counts);

        let wake_tick = if scheduled {
            let at = off_tick + 100;
            session
                .schedule_input(
                    at,
                    Scheduled::Position {
                        id: "power".into(),
                        position: "ON".into(),
                    },
                )
                .unwrap();
            session
                .run_with_limits(10_000_000, 128, None, Some(at))
                .unwrap();
            at
        } else {
            session.set_position("power", "ON").unwrap();
            off_tick
        };
        assert!(!session.board.is_powered_off());
        assert!(session.board.epoch_is_unexecuted());
        assert_eq!(session.board.now(), wake_tick);
        assert_eq!(session.board.instruction_counts(), counts);
        assert_eq!(session.control_state().unwrap().positions["power"], "ON");
        assert!(!session.power_switch_is_open());
        assert!(!session.powered_off());
        assert_eq!(session.adc_samples("adc").unwrap()[0], 1023);
        let revision = session.card_state("sd").unwrap().revision;
        assert_eq!(
            session.card_read("sd", path, revision, 100).unwrap(),
            b"picture"
        );
        let mut retained = [0; 512];
        session
            .nand_medium("nand")
            .unwrap()
            .read(0, &mut retained)
            .unwrap();
        assert_eq!(retained, page);

        // The second switch keeps its level, while the panel retains the
        // same identity for restoring a checkpoint taken before shutdown.
        assert_eq!(session.control_state().unwrap().positions["flash"], "OFF");
        assert_eq!(session.adc_samples("adc").unwrap()[1], 0);
        assert_eq!(session.control_wiring().unwrap().controls[1].initial, "ON");
        // A cold start replaces the board that owned the original keyframe.
        let imported = session
            .import_checkpoint(&before.export_checkpoint().unwrap())
            .unwrap();
        session.restore(&imported).unwrap();
        assert_eq!(session.control_state().unwrap().positions["flash"], "ON");
        assert_eq!(session.adc_samples("adc").unwrap()[1], 1023);
    }
}

fn switch_cycle(session: &Session) -> PowerCycle {
    PowerCycle::new(
        session.resources.power_supply("clocks").unwrap(),
        durable::Spec {
            cards: vec!["sd".into()],
            nands: vec!["nand".into()],
            flash: vec![],
        },
        Box::new(Restart),
    )
    .with_switch("power".into(), "ON".into())
}

fn switch_panel(session: &mut Session) {
    let positions = vec!["ON".to_owned(), "OFF".to_owned()];
    session
        .configure_controls(Spec {
            controls: vec![Control {
                id: "power".into(),
                label: "Power".into(),
                kind: "switch".into(),
                positions: positions.clone(),
                initial: "ON".into(),
                unavailable: None,
            }],
            circuits: vec![Circuit {
                controls: vec!["power".into()],
                cases: positions
                    .iter()
                    .map(|position| Case {
                        positions: vec![position.clone()],
                        signals: vec![Signal::Analog {
                            node: "adc".into(),
                            channel: 0,
                            value: if position == "ON" { 1023 } else { 0 },
                        }],
                    })
                    .collect(),
            }],
        })
        .unwrap();
}

fn switch_driver(catalog: Vec<crate::contact_driver::ControlInput>) -> DriverSpec {
    DriverSpec {
        poll_ticks: 100,
        max_phase_ticks: 1000,
        catalog,
        actuators: vec![Actuator {
            id: "power".into(),
            momentary: false,
            states: ["ON", "OFF"]
                .into_iter()
                .map(|position| Pose {
                    position: position.into(),
                    ready: vec![],
                    expected: vec![],
                    hold_ticks: 0,
                })
                .collect(),
        }],
        interfaces: vec![],
    }
}

#[test]
fn installed_driver_catalog_is_the_reported_catalog() {
    // A catalog compiled from the body's controls knows nothing of the supply;
    // the installed driver reports the same catalog as control_state, whichever
    // of the driver and the power cycle is configured first.
    for cycle_first in [true, false] {
        let mut session = switched_board(None, [0x5a; 16]).unwrap();
        switch_panel(&mut session);
        let mut compiled = session.control_state().unwrap().inputs;
        compiled[0].power_on_position = None;
        if cycle_first {
            let cycle = switch_cycle(&session);
            session.configure_power_cycle(cycle).unwrap();
        }
        session
            .configure_contact_driver(switch_driver(compiled))
            .unwrap();
        if !cycle_first {
            let cycle = switch_cycle(&session);
            session.configure_power_cycle(cycle).unwrap();
        }
        let reported = session.control_state().unwrap().inputs;
        assert_eq!(reported[0].power_on_position.as_deref(), Some("ON"));
        assert_eq!(session.contact_driver_spec().unwrap().catalog, reported);
    }
}

#[test]
fn driver_catalog_cannot_contradict_the_power_switch() {
    let mut session = switched_board(None, [0x5a; 16]).unwrap();
    switch_panel(&mut session);
    let cycle = switch_cycle(&session);
    session.configure_power_cycle(cycle).unwrap();
    let mut catalog = session.control_state().unwrap().inputs;
    catalog[0].power_on_position = Some("OFF".into());
    assert!(
        session
            .configure_contact_driver(switch_driver(catalog))
            .is_err()
    );
}
