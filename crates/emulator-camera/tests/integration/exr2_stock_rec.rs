//! Open the installed EXR II bodies' stock firmware from its ROM boot.
//!
//! Set `FUJIMOD_FIRMWARE_LIBRARY` to a firmware library. Without it
//! each test returns without opening a camera.
use crate::support;
use support::state;

use fujimod_emulator_camera::{
    ExecutionPolicy, FirmwareChoice, Library, Request, Stage, open, open_unbooted,
};

/// The four EXR II bodies whose runtime profiles declare X70's hardware.
const BODIES: [(&str, &str); 4] = [
    ("xe2", "xe2-411"),
    ("xe2s", "xe2s-111"),
    ("xt1", "xt1-552"),
    ("xt10", "xt10-131"),
];
/// The catalog declares REC as this UI mode for each body.
const REC_MODE: u32 = 3;
/// Enough stock instructions to reach the record UI and settle there.
const INSTRUCTIONS: u64 = 400_000_000;

fn request((body, firmware): (&str, &str)) -> Request {
    Request {
        policy: ExecutionPolicy::Interactive,
        ..Request::new(body, FirmwareChoice::Named(firmware.into()))
    }
}

fn stock_open_reaches_rec(library: &Library, selection: (&str, &str)) {
    let firmware = selection.1;
    let opened = open(library, &state(), request(selection))
        .unwrap_or_else(|error| panic!("{firmware}: {error}"));
    assert_eq!(opened.stage, Stage::Rec, "{firmware} stopped short of REC");
}

fn check_stock(selection: (&str, &str)) {
    let library = Library::from_env().expect("firmware library");
    let firmware = selection.1;
    if !library.firmwares().iter().any(|entry| entry.id == firmware) {
        eprintln!("skipped: the firmware library lacks {firmware} or its boot ROM");
        return;
    }
    stock_open_reaches_rec(&library, selection);
}

#[test]
fn x70_110_stock_open_reaches_rec() {
    check_stock(("x70", "x70-110"));
}

#[test]
fn x100t_111_stock_open_reaches_rec() {
    check_stock(("x100t", "x100t-111"));
}

/// The stock firmware runs on the body's declared EXR II hardware into REC.
#[test]
fn stock_opens_boot_the_declared_hardware_to_rec_mode() {
    let library = Library::from_env().expect("firmware library");
    let available = library.firmwares();
    for selection in BODIES {
        let firmware = selection.1;
        if !available.iter().any(|entry| entry.id == firmware) {
            eprintln!("skipped: the firmware library lacks {firmware} or its boot ROM");
            continue;
        }
        let mut opened = open_unbooted(&library, request(selection))
            .unwrap_or_else(|error| panic!("{firmware}: {error}"));
        opened
            .release_holds()
            .unwrap_or_else(|error| panic!("{firmware}: {error}"));
        let report = fujimod_emulator_boot::to_rec(opened.session_mut(), INSTRUCTIONS)
            .unwrap_or_else(|error| panic!("{firmware}: {error}"));
        assert_eq!(
            report.ui_mode,
            REC_MODE,
            "{firmware} reported another UI mode: {}",
            report.failure.as_deref().unwrap_or("no failure recorded")
        );
        assert!(
            matches!(report.system_mode, 1 | 3),
            "{firmware} reported system mode {}",
            report.system_mode
        );
        assert_eq!(report.menu_active, 0, "{firmware} stopped with a menu open");
        // The strict REC gate requires a presented frame for every body. A run
        // that cannot present stops before REC with the observation that says
        // why, so the status and the scanout must agree.
        match report.status.as_str() {
            "rec" => assert!(
                report.scanout_instance.is_some(),
                "{firmware}: REC without a presented scanout"
            ),
            "instruction-limit" => {
                assert!(report.failure.is_none(), "{firmware}: {report:?}");
                assert!(report.scanout_instance.is_none(), "{firmware}: {report:?}");
            }
            other => panic!(
                "{firmware}: {other}: {}",
                report.failure.as_deref().unwrap_or("no failure recorded")
            ),
        }
        eprintln!(
            "{firmware}: {} at tick {} after {} instructions; pending {}, scanout {:?}",
            report.status,
            report.virtual_ticks,
            report.instructions,
            report.pending,
            report.scanout_instance
        );
    }
}

/// The camera API's stock open reaches REC on every sibling body.
#[test]
fn stock_open_through_the_camera_api_reaches_rec() {
    let library = Library::from_env().expect("firmware library");
    let available = library.firmwares();
    for selection in BODIES {
        let firmware = selection.1;
        if !available.iter().any(|entry| entry.id == firmware) {
            eprintln!("skipped: the firmware library lacks {firmware} or its boot ROM");
            continue;
        }
        stock_open_reaches_rec(&library, selection);
    }
}
