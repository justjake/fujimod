//! A board-installed panel is already complete before the first instruction.
use crate::support;
use fujimod_catalog_configuration::RunEngine;
use fujimod_emulator_camera::{FirmwareChoice, Request, Start, open, run_to_rec, status};

#[test]
fn releasing_boot_holds_keeps_the_board_panel_and_other_contacts() {
    let Some(library) = support::library_for("xt5-431") else {
        eprintln!("skipped: firmware library has no X-T5 4.31 update");
        return;
    };
    let mut request = Request::new("xt5", FirmwareChoice::Named("xt5-431".into()));
    request.engine = Some(RunEngine::Unicorn);
    request.run_to_rec = false;
    request.start = Start::Held {
        combination: "firmware_update".into(),
    };
    let mut opened = open(&library, &support::state(), request).expect("power-on combination");
    let positions = opened.session().control_state().unwrap().positions;
    assert_eq!(positions["disp_back_bluetooth_button"], "pressed");
    let driver = opened.session().contact_driver_spec().unwrap().clone();
    let wiring = opened.session().control_wiring().unwrap().clone();
    opened
        .session_mut()
        .set_position("shutter_button", "half")
        .unwrap();

    opened
        .release_holds()
        .expect("release the boot button only");
    let positions = opened.session().control_state().unwrap().positions;
    assert_eq!(positions["disp_back_bluetooth_button"], "released");
    assert_eq!(positions["shutter_button"], "half");
    assert_eq!(opened.session().control_wiring().unwrap(), &wiring);
    assert!(opened.session().contact_driver_spec().unwrap() == &driver);

    let checkpoint = opened.session().checkpoint(None).unwrap();
    opened
        .session_mut()
        .set_position("shutter_button", "released")
        .unwrap();
    opened.session_mut().restore(&checkpoint).unwrap();
    assert_eq!(
        opened.session().control_state().unwrap().positions,
        positions
    );
    assert!(opened.session().contact_driver_spec().unwrap() == &driver);

    let initial = status(opened.session(), &opened.resolved).expect("passive XP5 observation");
    assert_eq!(initial.status, "running");
    assert_eq!(initial.instructions, 0);
    assert!(initial.scanout_instance.is_none());
    let report = run_to_rec(
        &mut opened.camera.session,
        &opened.resolved,
        opened.camera.quantum,
        opened.camera.ticks_per_second,
        1,
    )
    .expect("bounded XP5 run");
    assert_eq!(report.status, "instruction-limit");
    assert!(report.scanout_instance.is_none());
}
