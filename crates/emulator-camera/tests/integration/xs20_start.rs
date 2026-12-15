//! Open the X-S20 3.30 from its catalog record: stock to REC, and held into
//! service with the USB cable the combination needs.
//!
//! Set `FUJIMOD_FIRMWARE_LIBRARY` to a firmware library. Without it, or
//! without this firmware in it, the tests return without opening a camera.
use fujimod_catalog_configuration::RunEngine;
use fujimod_emulator_boot as boot;
use fujimod_emulator_camera::{
    BootCache, Cards, ExecutionPolicy, FirmwareChoice, Library, Request, Stage, Start, open,
};

const FIRMWARE: &str = "xs20-330";

fn library() -> Option<Library> {
    let library = Library::from_env().unwrap_or_else(|error| panic!("firmware library: {error}"));
    library
        .firmwares()
        .iter()
        .any(|firmware| firmware.id == FIRMWARE)
        .then_some(library)
}

fn request(start: Start, run_to_rec: bool) -> Request {
    Request {
        start,
        run_to_rec,
        cards: Cards::default(),
        policy: ExecutionPolicy::Interactive,
        cache: BootCache::Bypass,
        // The catalog's default engine is macOS-only.
        engine: Some(RunEngine::Unicorn),
        ..Request::new("xs20", FirmwareChoice::Named(FIRMWARE.into()))
    }
}

#[test]
fn stock_boots_to_rec() {
    let Some(library) = library() else {
        eprintln!("skipped: set FUJIMOD_FIRMWARE_LIBRARY to a firmware library");
        return;
    };
    // The open itself observes the catalog's REC facts with a presented
    // frame and the panel the board built, and refuses otherwise.
    let opened = open(
        &library,
        &super::support::state(),
        request(Start::Rom, true),
    )
    .unwrap_or_else(|error| panic!("open: {error}"));
    assert_eq!(opened.stage, Stage::Rec);
    assert!(opened.session().controls.is_some(), "the board's panel");
}

#[test]
fn service_start_has_the_usb_cable_plugged_in() {
    let Some(library) = library() else {
        eprintln!("skipped: set FUJIMOD_FIRMWARE_LIBRARY to a firmware library");
        return;
    };
    let start = Start::Held {
        combination: "service".into(),
    };
    let mut opened = open(&library, &super::support::state(), request(start, false))
        .unwrap_or_else(|error| panic!("open: {error}"));
    assert!(
        opened.holds.usb(),
        "the catalog's service entry needs the cable"
    );
    let readiness = opened
        .resolved
        .reference
        .rec_readiness
        .clone()
        .expect("REC readiness");
    let (quantum, ticks) = (opened.camera.quantum, opened.camera.ticks_per_second);
    let report = boot::xp5_rec::to_rec(
        &mut opened.camera.session,
        &readiness,
        quantum,
        ticks,
        3_000_000_000,
    )
    .expect("run");
    // Service is a different system mode than the shooting mode REC observes.
    assert_eq!(report.status, "instruction-limit", "{report:?}");
    assert_ne!(report.system_mode, readiness.rec_system_mode, "{report:?}");
    assert_ne!(report.ui_mode, readiness.rec_ui_mode, "{report:?}");
}
