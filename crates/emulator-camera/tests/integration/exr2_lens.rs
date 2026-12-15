//! Stock EXR II firmware powers a fitted X-mount lens and leaves an empty
//! mount unpowered.
//!
//! Set `FUJIMOD_FIRMWARE_LIBRARY` to a firmware library. A body whose update
//! the library lacks is skipped.
use fujimod_emulator_camera::{ExecutionPolicy, FirmwareChoice, Library, Request, open};
use std::path::PathBuf;

use crate::support;

/// Bodies whose lens node is the X-E2S X-mount lens on SPI2.
const BODIES: [(&str, &str); 2] = [("xe2", "xe2-411"), ("xt1", "xt1-552")];
/// The lens supplies, then the serial clock, transmit and receive pads.
const SUPPLIES: [(u8, u8); 2] = [(2, 14), (2, 15)];
const SERIAL: [(u8, u8); 3] = [(13, 8), (13, 2), (13, 5)];
/// Long enough after REC for stock to detect, power and query the lens.
const AFTER_REC_TICKS: u64 = 2 * 12_000_000;
const QUANTUM: usize = 1000;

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
    for (body, firmware) in BODIES {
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
