//! Build the EXR II emulator's SD-boot inputs from the public updates alone.
use fujimod_camera::Library;
use fujimod_recovery::Recipe;

fn check_update(id: &str) {
    let library = Library::from_env().expect("firmware library");
    if library.source_record_path(id).is_none() {
        eprintln!("skipped {id}: fetch the public update into FUJIMOD_FIRMWARE_LIBRARY");
        return;
    }
    let files = library.files(id, false).expect("verified public update");
    let recipe = Recipe::bundled(id)
        .expect("read catalog recipe")
        .expect("EXR II SD card recipe");
    let card = recipe
        .build_ota_stage1(files.update.bytes())
        .expect("build SD-boot inputs from the update");
    assert_eq!(card.len(), 2);
    for name in ["FFSYS.BIN", "FFBOOT.BIN"] {
        assert!(
            card.iter()
                .any(|file| file.name.eq_ignore_ascii_case(name) && !file.bytes.is_empty()),
            "{id}: generated card has no {name}"
        );
    }
}

#[test]
fn x70_110_builds_sd_boot_inputs_from_the_public_update() {
    check_update("x70-110");
}

#[test]
fn x100t_111_builds_sd_boot_inputs_from_the_public_update() {
    check_update("x100t-111");
}
