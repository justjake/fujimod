//! Stock EXR II firmware powers a fitted X-mount lens and leaves an empty
//! mount unpowered, and its shutter button takes a picture through that lens.
//!
//! Set `FUJIMOD_FIRMWARE_LIBRARY` to a firmware library. A body whose update
//! the library lacks is skipped.
use fujimod_emulator_camera::{ExecutionPolicy, FirmwareChoice, Library, Request, open};
use std::path::PathBuf;

use crate::support;

/// Bodies whose lens node is the X-E2S X-mount lens on SPI2, with their card slot and the
/// model name their pictures carry.
const BODIES: [(&str, &str, &str, &str); 2] = [
    ("xe2", "xe2-411", "sd", "X-E2"),
    ("xt1", "xt1-552", "satahost", "X-T1"),
];
/// The lens supplies, then the serial clock, transmit and receive pads.
const SUPPLIES: [(u8, u8); 2] = [(2, 14), (2, 15)];
const SERIAL: [(u8, u8); 3] = [(13, 8), (13, 2), (13, 5)];
/// Long enough after REC for stock to detect, power and query the lens.
const AFTER_REC_TICKS: u64 = 2 * 12_000_000;
const QUANTUM: usize = 1000;
const TICKS_PER_SECOND: u64 = 12_000_000;

fn opened(body: &str, firmware: &str, lens: bool) -> fujimod_emulator_camera::Opened {
    let library = Library::from_env().expect("firmware library");
    let mut request = Request::new(body, FirmwareChoice::Named(firmware.into()));
    request.policy = ExecutionPolicy::Interactive;
    request.lens = lens.then(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog/parts/xf23mmf1.4-r-lens")
    });
    let mut opened = open(&library, &support::state(), request)
        .unwrap_or_else(|error| panic!("{firmware}: {error}"));
    let board = &mut opened.session_mut().board;
    let until = board.now() + AFTER_REC_TICKS;
    board
        .run_until(until, QUANTUM)
        .unwrap_or_else(|error| panic!("{firmware}: {error}"));
    opened
}

fn pad(
    opened: &fujimod_emulator_camera::Opened,
    (port, pin): (u8, u8),
) -> fujimod_emulator_devices::exr2::gpio::PadState {
    opened
        .session()
        .gpio_pad_state("serial_gpio", port, pin)
        .unwrap()
}

#[test]
fn stock_powers_a_fitted_x_mount_lens_and_not_an_empty_mount() {
    let library = Library::from_env().expect("firmware library");
    for (body, firmware, _, _) in BODIES {
        if library.source_record_path(firmware).is_none() {
            eprintln!("skipped: firmware library has no {firmware} update");
            continue;
        }
        let fitted = opened(body, firmware, true);
        for supply in SUPPLIES {
            let state = pad(&fitted, supply);
            assert_eq!(
                (state.direction, state.latch),
                (Some(1), Some(1)),
                "{firmware}: supply {supply:?} is not driven on with a lens fitted"
            );
        }
        for serial in SERIAL {
            assert_eq!(
                pad(&fitted, serial).mux,
                Some(1),
                "{firmware}: pad {serial:?} is not on its serial function with a lens fitted"
            );
        }
        let empty = opened(body, firmware, false);
        for supply in SUPPLIES {
            assert_ne!(
                pad(&empty, supply).latch,
                Some(1),
                "{firmware}: supply {supply:?} is on with an empty mount"
            );
        }
        for serial in SERIAL {
            assert_eq!(
                pad(&empty, serial).mux,
                Some(0),
                "{firmware}: pad {serial:?} left its GPIO function with an empty mount"
            );
        }
    }
}

fn run_for(opened: &mut fujimod_emulator_camera::Opened, firmware: &str, ticks: u64) {
    let board = &mut opened.session_mut().board;
    let until = board.now() + ticks;
    board
        .run_until(until, QUANTUM)
        .unwrap_or_else(|error| panic!("{firmware}: {error}"));
}

#[test]
fn the_shutter_button_takes_a_picture_through_a_fitted_lens() {
    let library = Library::from_env().expect("firmware library");
    for (body, firmware, slot, model) in BODIES {
        if library.source_record_path(firmware).is_none() {
            eprintln!("skipped: firmware library has no {firmware} update");
            continue;
        }
        let mut camera = opened(body, firmware, true);
        for (position, ticks) in [
            ("half", TICKS_PER_SECOND * 6 / 10),
            ("full", TICKS_PER_SECOND * 4 / 10),
            ("released", 4 * TICKS_PER_SECOND),
        ] {
            camera
                .session_mut()
                .set_position("shutter_button", position)
                .unwrap_or_else(|error| panic!("{firmware}: shutter {position}: {error}"));
            run_for(&mut camera, firmware, ticks);
        }
        let jpeg = camera
            .session()
            .card_read(slot, "/DCIM/100_FUJI/DSCF0001.JPG", None, 16 << 20)
            .unwrap_or_else(|error| panic!("{firmware}: {error}"));
        assert_eq!(jpeg[..2], [0xff, 0xd8], "{firmware}: not a JPEG");
        let exif = &jpeg[..jpeg.len().min(64 << 10)];
        for name in [model.as_bytes(), b"XF23mmF1.4 R"] {
            assert!(
                exif.windows(name.len()).any(|w| w == name),
                "{firmware}: the picture does not name {}",
                String::from_utf8_lossy(name)
            );
        }
    }
}
