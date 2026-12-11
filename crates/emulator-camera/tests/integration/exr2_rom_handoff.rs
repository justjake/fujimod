//! Internal-flash startup with and without the captured EXR II mask ROM.

use crate::support::state;
use fujimod_catalog_configuration::RunCpuBackend;
use fujimod_emulator_boot::{self as boot, BootRomUse};
use fujimod_emulator_camera::{
    BootCache, ExecutionPolicy, FirmwareChoice, Library, Opened, Request, Stage, Start, open,
    open_unbooted, plan,
};
use fujimod_emulator_cpu::Register;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
    let request = Request::new(body, FirmwareChoice::Named(firmware.into()));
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

type Write = (usize, u64, u64, u8, u64, bool);

fn through_rec(mut opened: Opened) -> (Vec<Write>, Value) {
    let session = opened.session_mut();
    session
        .board
        .transaction_watch_begin(vec![(0, 1 << 32)], 2_000_000)
        .unwrap();
    let report = boot::to_rec(session, 400_000_000).unwrap();
    let batch = session.board.transaction_watch_end().unwrap();
    assert_eq!(batch.omitted, 0, "incomplete device transaction trace");
    assert_eq!(report.status, "rec", "{report:?}");
    assert!(report.scanout_instance.is_some());
    let writes = batch
        .transactions
        .into_iter()
        .filter(|row| row.operation == "write")
        .map(|row| {
            (
                row.cpu,
                row.pc,
                row.address,
                row.size,
                row.value,
                row.accepted,
            )
        })
        .collect();
    let mut rec = serde_json::to_value(report).unwrap();
    let fields = rec.as_object_mut().unwrap();
    // REC readiness is guest state. The two starts have different executed
    // instruction counts and can stop at different scheduler window ends.
    for key in [
        "instructions",
        "virtual_ticks",
        "translation_cache_size_bytes",
    ] {
        fields.remove(key);
    }
    let frames = session
        .board
        .display_frames()
        .into_iter()
        .map(|frame| {
            json!([
                frame.output,
                frame.width,
                frame.height,
                format!("{:x}", Sha256::digest(&frame.rgba))
            ])
        })
        .collect();
    fields.insert("display_frames".into(), Value::Array(frames));
    (writes, rec)
}

#[test]
fn x70_110_rom_and_handoff_have_identical_device_writes_and_rec() {
    let Some(library) = library_for("x70-110") else {
        return;
    };
    if library
        .files_with_available_rom("x70-110")
        .unwrap()
        .boot_rom
        .is_none()
    {
        eprintln!("skipped: equivalence requires the X70 1.10 boot ROM");
        return;
    }
    let update_only = update_only(&library, "x70-110", "1.10", "x70-rom-equivalence");
    let held = Request {
        start: Start::Held {
            combination: "sd".into(),
        },
        ..request("x70", "x70-110")
    };
    assert_eq!(
        plan(&update_only, &held).unwrap().boot_rom,
        BootRomUse::Required
    );

    let start = Instant::now();
    let mut rom = open_unbooted(&library, request("x70", "x70-110")).unwrap();
    assert_eq!(
        rom.session().definition["inputs"]["boot_rom_selected"],
        true
    );
    let quantum = rom.camera.quantum;
    let board = &mut rom.session_mut().board;
    board.run_for_instructions(1, quantum).unwrap();
    let mut point = board.instruction_points_begin(0, vec![0]).unwrap();
    board.run_for_instructions(1_000_000, quantum).unwrap();
    let stop = point.event();
    board.instruction_points_end(0, &mut point).unwrap();
    assert_eq!(stop, Some(0), "ROM did not jump to stage 1");
    assert_eq!(board.read_register(0, Register::Pc).unwrap(), 0);

    let handoff = open_unbooted(&update_only, request("x70", "x70-110")).unwrap();
    assert_eq!(
        handoff.session().definition["inputs"]["boot_rom_selected"],
        false
    );
    let rom_schedule = rom.session().board.state();
    let handoff_schedule = handoff.session().board.state();
    for key in ["next_core", "slice_left", "quantum"] {
        assert_eq!(
            rom_schedule[key], handoff_schedule[key],
            "CPU scheduler {key}"
        );
    }
    eprintln!(
        "ROM completed at tick {} with {} instructions left in its turn",
        rom.session().board.now(),
        rom_schedule["slice_left"]
    );
    assert_eq!(rom.session().board.now(), handoff.session().board.now());
    let rom_nand = rom.session().nand_state("nand").unwrap();
    let handoff_nand = handoff.session().nand_state("nand").unwrap();
    for offset in [0, 0x50, 0x58, 0x78, 0x98] {
        assert_eq!(
            rom_nand["registers"][offset / 4],
            handoff_nand["registers"][offset / 4],
            "NAND controller register {offset:#x} that stage 1 saves"
        );
    }
    let mut rom_image = vec![0; 0x40000];
    let mut handoff_image = vec![0; rom_image.len()];
    rom.session()
        .board
        .inspect_physical(0, &mut rom_image)
        .unwrap();
    handoff
        .session()
        .board
        .inspect_physical(0, &mut handoff_image)
        .unwrap();
    assert!(rom_image == handoff_image, "stage-1 images differ");

    let (rom_writes, rom_rec) = through_rec(rom);
    let (handoff_writes, handoff_rec) = through_rec(handoff);
    for (index, (expected, actual)) in rom_writes.iter().zip(&handoff_writes).enumerate() {
        assert_eq!(expected, actual, "device write {}", index + 1);
    }
    assert_eq!(rom_writes.len(), handoff_writes.len(), "device write count");
    assert_eq!(rom_rec, handoff_rec);
    assert_eq!(rom_rec["status"], json!("rec"));
    eprintln!(
        "X70 ROM and hand-off matched {} device writes and REC in {:?}",
        rom_writes.len(),
        start.elapsed()
    );
}
