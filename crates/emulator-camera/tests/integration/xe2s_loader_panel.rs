//! A loader start still exposes the catalog's physical-controls panel.
//!
//! Set `FUJIMOD_FIRMWARE_LIBRARY` to a firmware library holding X-E2S 1.11.
use crate::support;

use fujimod_emulator_camera::{FirmwareChoice, Library, LoaderImage, Request, Stage, open};
use fujimod_emulator_devices::capability::LensApertureRing;
use std::path::PathBuf;

const IMAGE: &[u8] = b"fujimod loader image";
const IMAGE_SHA256: &str = "7bc8d50a5e07c084670132737321751a74a9f565ca0ee78b7b5bdcb2071b7339";

fn library() -> Option<Library> {
    let library = Library::from_env().unwrap_or_else(|error| panic!("firmware library: {error}"));
    library
        .firmwares()
        .iter()
        .any(|firmware| firmware.id == "xe2s-111")
        .then_some(library)
}

fn ring(opened: &fujimod_emulator_camera::Opened) -> u16 {
    opened
        .session()
        .board
        .inspect_capability::<dyn LensApertureRing, _>(
            opened.session().node("lens").unwrap(),
            |ring| ring.aperture_ring(),
        )
        .unwrap()
}

#[test]
fn a_loader_start_installs_the_catalog_panel_and_moves_the_lens_ring() {
    let Some(library) = library() else {
        eprintln!("skipped: set FUJIMOD_FIRMWARE_LIBRARY with X-E2S 1.11");
        return;
    };
    let lens =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../catalog/parts/xf23mmf1.4-r-lens");
    let mut request = Request::new("xe2s", FirmwareChoice::Named("xe2s-111".into()));
    request.start = fujimod_emulator_camera::Start::Loader(LoaderImage {
        bytes: IMAGE.to_vec(),
        sha256: IMAGE_SHA256.into(),
    });
    request.run_to_rec = false;
    request.lens = Some(lens);

    let mut opened = open(&library, &support::state(), request).unwrap();
    assert_eq!(opened.stage, Stage::BootRom);
    let controls = opened.session().control_state().unwrap();
    assert!(controls.positions.contains_key("aperture_ring"));
    let driver = opened.session().contact_driver_spec().unwrap();
    assert!(
        driver
            .catalog
            .iter()
            .any(|control| control.id == "aperture_ring")
    );
    let wiring = opened.session().control_wiring().unwrap();
    assert!(
        wiring
            .controls
            .iter()
            .any(|control| control.id == "aperture_ring")
    );
    assert_eq!(ring(&opened), 0);

    opened
        .session_mut()
        .set_position("aperture_ring", "1.4")
        .unwrap();
    assert_eq!(ring(&opened), 1);
    opened
        .session_mut()
        .set_position("aperture_ring", "A")
        .unwrap();
    assert_eq!(ring(&opened), 0);

    // Force a failure while rebuilding against live calibration. The loader
    // panel and driver must remain available for inspection and retry.
    opened.session_mut().definition["devices"]["nodes"] = serde_json::Value::Null;
    let error = opened.release_holds().unwrap_err();
    assert_eq!(error.stage, Stage::Rec);
    assert!(opened.holds_applied());
    assert!(opened.session().contact_driver_spec().is_ok());
    opened
        .session_mut()
        .set_position("aperture_ring", "1.4")
        .unwrap();
    assert_eq!(ring(&opened), 1);
}
