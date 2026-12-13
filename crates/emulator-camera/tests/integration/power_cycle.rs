//! Exercise the physical switch with the stock firmware and the host input queue.
use crate::support::{library_for, state};
use fujimod_emulator_camera::{
    ExecutionPolicy, FirmwareChoice, Opened, Request, Stage,
    input::{Button, Input},
    open, run_to_rec,
};
use fujimod_emulator_session::contact_driver::{Confirmation, Scheduled};

fn input(opened: &mut Opened) -> Input<'_> {
    let camera = &mut opened.camera;
    Input::new(
        &mut camera.session,
        &opened.resolved,
        camera.quantum,
        camera.ticks_per_second,
    )
}

#[test]
fn supply_switch_wakes_the_camera_with_an_interrupted_input_queue() {
    for (body, firmware) in [("xe2", "xe2-411"), ("xe2s", "xe2s-111")] {
        let Some(library) = library_for(firmware) else {
            eprintln!("skipped: firmware library has no {firmware} update");
            continue;
        };
        let request = Request {
            policy: ExecutionPolicy::Interactive,
            ..Request::new(body, FirmwareChoice::Named(firmware.into()))
        };
        let mut opened =
            open(&library, &state(), request).unwrap_or_else(|error| panic!("{firmware}: {error}"));
        assert_eq!(opened.stage, Stage::Rec);
        let switch = "power_switch";
        assert!(opened.session().is_power_switch(switch), "{firmware}");
        let before = opened.session().checkpoint(None).unwrap();
        let off = input(&mut opened).position(switch, "OFF").unwrap();
        assert_eq!(off.confirmation, Some(Confirmation::Device));
        assert_eq!(opened.session().board.now(), before.now());
        assert!(opened.session().power_switch_is_open());
        assert!(!opened.session().powered_off());

        // Firmware must release its supply hold before the board goes dark.
        let camera = &mut opened.camera;
        let report = run_to_rec(
            &mut camera.session,
            &opened.resolved,
            camera.quantum,
            camera.ticks_per_second,
            400_000_000,
        )
        .unwrap();
        assert_eq!(report.status, "powered-off", "{firmware}: {report:?}");
        assert!(opened.session().checkpoint(None).is_err());
        let tick = opened.session().board.now();
        let counts = opened.session().board.instruction_counts();
        let menu = "menu_ok_button";
        for action in [Button::Press(None), Button::Hold(None), Button::Release] {
            assert!(
                input(&mut opened)
                    .button(menu, action)
                    .is_err_and(|e| e.contains("powered off"))
            );
        }
        assert!(!opened.session().contact_driver.as_ref().unwrap().busy());
        assert_eq!(opened.session().board.now(), tick);

        // A host edge scheduled while off cannot complete. Wake must bypass
        // that queue and discard the missed edge when rebuilding the board.
        let session = opened.session_mut();
        session
            .schedule_input(
                tick,
                Scheduled::Press {
                    id: menu.into(),
                    stage: None,
                },
            )
            .unwrap();
        session
            .run_window(u64::MAX, 128, None, Some(tick + 1))
            .unwrap();
        assert!(session.contact_driver.as_ref().unwrap().busy());
        let on = input(&mut opened).position(switch, "ON").unwrap();
        assert_eq!(on.confirmation, Some(Confirmation::Device));
        let session = opened.session_mut();
        assert!(!session.powered_off());
        assert!(!session.power_switch_is_open());
        assert!(!session.contact_driver.as_ref().unwrap().busy());
        assert_eq!(session.board.instruction_counts(), counts);
        assert_eq!(session.board.now(), tick + 1);
        assert!(session.board.epoch_is_unexecuted());
        // A cold start replaces the board that owned the original keyframe.
        let imported = session
            .import_checkpoint(&before.export_checkpoint().unwrap())
            .unwrap();
        session.restore(&imported).unwrap();
        assert_eq!(session.board.now(), before.now());
        input(&mut opened)
            .button(menu, Button::Press(None))
            .unwrap();
    }
}
