//! Internal-flash startup with and without the captured EXR II mask ROM.

use crate::support::state;
use fujimod_catalog_configuration::RunCpuBackend;
use fujimod_emulator_boot::{self as boot, BootRomUse};
use fujimod_emulator_camera::{
    BootCache, ExecutionPolicy, FirmwareChoice, Library, Request, Stage, open, plan,
};
use serde_json::Value;
use std::{fs, time::Instant};

fn library_for(firmware: &str) -> Option<Library> {
    let library = Library::from_env().expect("firmware library");
    let installed = library.source_record_path(firmware).is_some();
    if !installed {
        eprintln!("skipped: FUJIMOD_FIRMWARE_LIBRARY does not hold {firmware}");
    }
    installed.then_some(library)
}

/// Make an update-only library even when the test's source library holds the ROM.
fn update_only(library: &Library, firmware: &str, version: &str, test: &str) -> Library {
    let root = std::env::temp_dir().join(format!("fujimod-{test}-{}", std::process::id()));
    let record = library.source_record_path(firmware).unwrap();
    let mut contents: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
    contents.as_object_mut().unwrap().remove("boot_rom");
    let source = contents["source"]["path"].as_str().expect("update source");
    let destination = root.join(source);
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    if !destination.exists() && fs::hard_link(library.path().join(source), &destination).is_err() {
        fs::copy(library.path().join(source), &destination).unwrap();
    }
    let body = &library.firmware(firmware).unwrap().body_id;
    let record_dir = root.join("firmware").join(body).join(version);
    fs::create_dir_all(&record_dir).unwrap();
    fs::write(record_dir.join("firmware.json"), contents.to_string()).unwrap();
    let update_only = Library::new(root).unwrap();
    assert!(
        update_only
            .files_with_available_rom(firmware)
            .unwrap()
            .boot_rom
            .is_none()
    );
    update_only
}

fn request(body: &str, firmware: &str) -> Request {
    Request {
        cache: BootCache::Bypass,
        policy: ExecutionPolicy::Exact,
        cpu_backend: Some(RunCpuBackend::Unicorn),
        ..Request::new(body, FirmwareChoice::Named(firmware.into()))
    }
}

fn stock_reaches_rec(body: &str, firmware: &str, version: &str) {
    let Some(library) = library_for(firmware) else {
        return;
    };
    let library = update_only(&library, firmware, version, firmware);
    let request = request(body, firmware);
    assert_eq!(
        plan(&library, &request).unwrap().boot_rom,
        BootRomUse::Optional
    );
    let start = Instant::now();
    let opened = open(&library, &state(), request).expect("stock open with update only");
    let report = boot::status(opened.session()).unwrap();
    assert_eq!(opened.stage, Stage::Rec);
    assert_eq!(report.status, "rec");
    assert!(report.scanout_instance.is_some());
    assert_eq!(
        opened.session().definition["inputs"]["boot_rom_selected"],
        false
    );
    eprintln!(
        "{firmware} update-only REC at tick {} in {:?}",
        report.virtual_ticks,
        start.elapsed()
    );
}

#[test]
fn x70_110_stock_reaches_rec_without_rom() {
    stock_reaches_rec("x70", "x70-110", "1.10");
}

#[test]
fn x100t_111_stock_reaches_rec_without_rom() {
    stock_reaches_rec("x100t", "x100t-111", "1.11");
}
