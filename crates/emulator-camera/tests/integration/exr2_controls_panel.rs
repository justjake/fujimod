//! Regression lock on the X-T1 physical control panel, driven end to end
//! through the production panel path (`fujimod_emulator_controls`), the same
//! surface the CLI (`fujimod-emulator keys`) and the MCP camera drive. No xt1
//! test exercised this surface before.
//!
//! WHAT THIS PROVES, and the honest limits.
//!
//! The emulator models a full control surface -- ADC ladders, GPIO buttons, a
//! selector pad and command dials. Which of those a RUNNING camera can actually
//! drive depends on two facts beyond the catalog `controls.json` wiring:
//!
//!   1. The located firmware input the control's key names must be CLAIMED to
//!      that control in `control-ids.generated.json` (`target: control/<id>`).
//!      The wiring resolver (`catalog-wiring::input`) refuses to bind a control
//!      to an input the facts leave `unclaimed`. Adding a `behavior` to
//!      `controls.json` is the catalog INPUT that makes the (private) facts
//!      generator claim those keys on its next run -- but until the facts are
//!      regenerated, a newly wired control stays unbindable.
//!   2. Every ADC-ladder position must resolve to a non-empty band against the
//!      firmware's LOADED calibration (read through the cfgdata pointer at REC).
//!      A position whose calibrated band is empty makes its whole dial
//!      unavailable.
//!
//! So this test splits the surface into what is drivable in-tree today and what
//! is blocked, and asserts BOTH -- a false "it works" is caught, and so is a
//! silent change in either direction (e.g. a future facts regen that claims the
//! top dials will flip them out of the blocked set and fail here, which is the
//! signal to promote them to real drive assertions).
//!
//! DRIVABLE TODAY (claimed + realizable): the selector pad + OK, the Q and
//! DISP rear ADC keys, the AE-L / AF-L / Fn1 / PLAY / DELETE GPIO buttons,
//! and the metering and focus-mode switches (asserted supported). These are driven through the panel's own `set_key` resolution and asserted
//! accepted; PLAY is driven to an OBSERVABLE firmware state change (the UI
//! mode leaves REC, or a mode change is latched), proving the panel path reaches the firmware.
//!
//! BLOCKED TODAY, asserted with its reason:
//!   * `shutter_speed_dial` (ADC ch3), `exposure_compensation_dial` (ADC ch4)
//!     and `focus_assist_button` (`FOCUS`, ADC ch9) -- wired in
//!     `controls.json`, but their located inputs stay `unclaimed` until the
//!     control-ids facts are regenerated from these inputs.
//!   * `view_mode_button` -- claimed, but its key `EVF_LCD` has no electrical
//!     source in the scanner (debug-only input), so the panel cannot compile
//!     it.
//!   * `sensitivity_dial` (ISO) and `drive_dial` -- claimed, but a position
//!     (`H1` / `CL`) has no non-empty band against the stock loaded
//!     calibration, so the dial is unavailable at default config.
use fujimod_emulator_camera::{ExecutionPolicy, FirmwareChoice, Library, Request, open_unbooted};

const BODY: &str = "xt1";
const FIRMWARE: &str = "xt1-552";
/// The record UI mode the base boots into.
const REC_MODE: u32 = 3;
/// Instructions to reach REC; the base presents its first frame near 202M.
const TO_REC_INSTRUCTIONS: u64 = 600_000_000;
/// A no-press control window: long enough for several kernel ticks to scan.
const CONTROL_INSTRUCTIONS: u64 = 30_000_000;
/// A settle window after a press for the scan to register it and the firmware
/// to react.
const SETTLE_INSTRUCTIONS: u64 = 30_000_000;

fn request() -> Request {
    Request {
        policy: ExecutionPolicy::Interactive,
        ..Request::new(BODY, FirmwareChoice::Named(FIRMWARE.into()))
    }
}

/// A passive state snapshot without driving the loader.
fn snapshot(opened: &mut fujimod_emulator_camera::Opened) -> fujimod_emulator_boot::RecReport {
    fujimod_emulator_boot::to_rec(opened.session_mut(), 1).expect("passive snapshot")
}

#[test]
fn xt1_control_panel_surface_is_wired_and_drivable_from_rec() {
    let Ok(library) = Library::from_env() else {
        eprintln!("skipped: set FUJIMOD_FIRMWARE_LIBRARY");
        return;
    };
    if library.firmware(FIRMWARE).is_err() || library.source_record_path(FIRMWARE).is_none() {
        eprintln!("skipped: firmware library has no {FIRMWARE} update");
        return;
    }

    // Boot the stock firmware to REC with open_unbooted + release_holds +
    // to_rec; a rom start holds nothing, so the session has no pre-calibration boot panel to shadow the real connect.
    let mut opened = open_unbooted(&library, request()).expect("open xt1");
    opened.release_holds().expect("release holds");
    let before = fujimod_emulator_boot::to_rec(opened.session_mut(), TO_REC_INSTRUCTIONS)
        .expect("run stock loader");
    eprintln!(
        "BEFORE: status={} ui_mode={} pending_mode={} scanout={:?} instr={}",
        before.status,
        before.ui_mode,
        before.pending_mode,
        before.scanout_instance,
        before.instructions
    );
    assert_eq!(
        before.status,
        "rec",
        "base did not reach REC: {}",
        before.failure.as_deref().unwrap_or("no failure recorded")
    );
    assert_eq!(before.ui_mode, REC_MODE, "REC baseline is not ui_mode 3");
    assert_eq!(
        before.pending_mode, 0,
        "REC baseline already has a pending mode"
    );
    assert!(
        before.scanout_instance.is_some(),
        "REC baseline presents no frame"
    );

    // The catalog resolution the camera was built from; connect and locate both
    // read it.
    let selection = opened.resolved.reference.clone();
    let ticks_per_second = opened.camera.ticks_per_second;
    let quantum = opened.session_mut().definition["quantum"]
        .as_u64()
        .expect("session declares a scheduler quantum") as usize;

    // Connect the panel the running firmware loads. This reads the firmware's
    // loaded ADC calibration to decode every analog ladder. Controls it cannot
    // compile are returned as problems; the rest of the panel still installs.
    let problems =
        fujimod_emulator_controls::connect(opened.session_mut(), &selection, ticks_per_second)
            .expect("connect the control panel at REC");
    for problem in &problems {
        eprintln!("panel problem: {} -- {}", problem.control, problem.reason);
    }

    // The located controls, for the panel's own key-name resolution.
    let located = fujimod_catalog_wiring::locate(&selection).expect("locate xt1 controls");

    let state = opened
        .session_mut()
        .control_state()
        .expect("control state after connect");
    for input in &state.inputs {
        eprintln!(
            "control {:<24} supported={} unavailable={:?}",
            input.id, input.supported, input.unavailable
        );
    }
    let input = |id: &str| {
        state
            .inputs
            .iter()
            .find(|input| input.id == id)
            .unwrap_or_else(|| panic!("panel lists no control {id}"))
    };

    // DRIVABLE TODAY: claimed + realizable. The panel must report each
    // supported; a catalog or facts regression that unwires one fails here.
    let drivable = [
        "selector.press",
        "selector.up",
        "selector.down",
        "selector.left",
        "selector.right",
        "quick_menu_button",
        "disp_back_button",
        "ae_lock_button",
        "af_lock_button",
        "fn1_button",
        "playback_button",
        "delete_button",
        "metering_dial",
        "focus_mode_selector",
    ];
    for id in drivable {
        assert!(
            input(id).supported,
            "control {id} must be drivable but the panel reports it unsupported: {:?}",
            input(id).unavailable
        );
    }

    // BLOCKED until the facts are regenerated: wired, but unclaimed.
    for id in [
        "shutter_speed_dial",
        "exposure_compensation_dial",
        "focus_assist_button",
    ] {
        let control = input(id);
        assert!(
            !control.supported,
            "control {id} is now supported -- its facts appear to have been \
             claimed; promote it to the drivable set with real drive assertions"
        );
        let reason = control.unavailable.clone().unwrap_or_default();
        assert!(
            reason.contains("No electronic action or position is established"),
            "control {id} blocked for an unexpected reason: {reason}"
        );
    }

    // BLOCKED: view_mode_button is claimed but its key (EVF_LCD) has no
    // electrical source -- it is a debug-only input with no scanner row.
    {
        let control = input("view_mode_button");
        assert!(
            !control.supported,
            "view_mode_button is now supported -- wire its electrical source \
             and promote it to the drivable set"
        );
        let reason = control.unavailable.clone().unwrap_or_default();
        assert!(
            reason.contains("no electrical source"),
            "view_mode_button blocked for an unexpected reason: {reason}"
        );
    }
    for (id, position) in [("sensitivity_dial", "H1"), ("drive_dial", "CL")] {
        let control = input(id);
        assert!(
            !control.supported,
            "dial {id} is now fully supported -- the stock calibration now \
             realizes {position}; promote it to the drivable set"
        );
        let reason = control.unavailable.clone().unwrap_or_default();
        assert!(
            reason.contains("no electrical realization") && reason.contains(position),
            "dial {id} blocked for an unexpected reason: {reason}"
        );
    }
    drop(state);

    // FIRMWARE-SIDE PROOF THROUGH THE PANEL. Driving PLAY from the REC baseline
    // moves the UI out of REC (or latches a mode change), reached through the
    // panel's set_key -> located control -> wiring path. First a no-press control window proves
    // elapsed time alone does not move the firmware.
    opened
        .session_mut()
        .board
        .run_for_instructions(CONTROL_INSTRUCTIONS, quantum)
        .expect("control settle");
    let control = snapshot(&mut opened);
    eprintln!(
        "CONTROL(no press): ui_mode={} pending_mode={}",
        control.ui_mode, control.pending_mode
    );
    assert_eq!(
        control.pending_mode, before.pending_mode,
        "the firmware changed mode without any press"
    );

    drive(
        &mut opened,
        &selection,
        &located,
        ticks_per_second,
        "K_PLAY",
        true,
    );
    opened
        .session_mut()
        .board
        .run_for_instructions(SETTLE_INSTRUCTIONS, quantum)
        .expect("press settle");
    let after_play = snapshot(&mut opened);
    eprintln!(
        "AFTER PLAY (panel): ui_mode={} pending_mode={} failure={:?}",
        after_play.ui_mode, after_play.pending_mode, after_play.failure
    );
    assert!(
        after_play.failure.is_none(),
        "guest faulted after the panel PLAY: {:?}",
        after_play.failure
    );
    assert!(
        after_play.ui_mode != before.ui_mode || after_play.pending_mode != before.pending_mode,
        "driving PLAY through the panel changed no observable firmware state"
    );
    // Release PLAY again through the panel.
    drive(
        &mut opened,
        &selection,
        &located,
        ticks_per_second,
        "K_PLAY",
        false,
    );

    // Drive the rest of the drivable momentary surface through the panel: the
    // selector pad + OK, the Q and DISP rear ADC keys, the AE-L / AF-L / Fn1
    // GPIO buttons, and DELETE. Each must accept a press and a release.
    let momentary = [
        "UP",
        "DOWN",
        "LEFT",
        "RIGHT",     // selector pad, ADC ch8
        "EXE_M",     // OK / MENU, ADC ch9
        "K_Q",       // Q button, ADC ch9
        "DISP_B",    // DISP/BACK, ADC ch9
        "AE-LOCK",   // AE-L, GPIO 0-10
        "AF-LOCK",   // AF-L, GPIO 8-3
        "FUNCTION2", // Fn1, GPIO 0-11
        "DELETE",    // DELETE, GPIO 3-6
    ];
    for key in momentary {
        drive(
            &mut opened,
            &selection,
            &located,
            ticks_per_second,
            key,
            true,
        );
        drive(
            &mut opened,
            &selection,
            &located,
            ticks_per_second,
            key,
            false,
        );
    }

    // The firmware is still alive and presenting after the whole surface was
    // driven: the panel applied real electrical levels on shared ADC ladders
    // and GPIO pads without faulting the guest or stopping the scanout.
    opened
        .session_mut()
        .board
        .run_for_instructions(SETTLE_INSTRUCTIONS, quantum)
        .expect("final settle");
    let end = snapshot(&mut opened);
    eprintln!(
        "END: ui_mode={} scanout={:?} failure={:?}",
        end.ui_mode, end.scanout_instance, end.failure
    );
    assert!(
        end.failure.is_none(),
        "guest faulted under the driven surface: {:?}",
        end.failure
    );
    assert!(
        end.scanout_instance.is_some(),
        "firmware stopped presenting under the driven surface"
    );
}

/// Press or release one key through the panel's `set_key` resolution.
fn drive(
    opened: &mut fujimod_emulator_camera::Opened,
    selection: &fujimod_catalog::reference::ResolvedSelection,
    located: &fujimod_catalog_wiring::Located,
    ticks_per_second: u64,
    key: &str,
    pressed: bool,
) {
    fujimod_emulator_controls::set_key(
        opened.session_mut(),
        selection,
        located,
        key,
        pressed,
        ticks_per_second,
    )
    .unwrap_or_else(|error| {
        let verb = if pressed { "press" } else { "release" };
        panic!("{verb} {key} through the panel: {error}")
    });
}
