use super::*;
use fujimod_catalog_configuration::Exr2RunScene;
use fujimod_catalog_controls::{ElectricalInput, InputTarget};

impl Prepared {
    fn plan(&self) -> Plan {
        Plan::parse(&serde_json::to_vec(&self.devices_value).unwrap()).unwrap()
    }
}

/// The reference X70's NAND sections in the catalog.
fn reference_camera() -> CameraSections {
    CameraSections::Directory(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../catalog/bodies/x70/cameras/reference"
    )))
}

#[test]
#[cfg(all(feature = "xp5-startup", not(target_arch = "wasm32")))]
fn xp4_camera_requests_use_application_startup() {
    let resolved = ResolvedConfiguration::bundled("xt3-511").unwrap();
    assert_eq!(startup_path(&resolved).unwrap(), StartupPath::Application);
}

#[test]
#[cfg(all(feature = "xp5-startup", not(target_arch = "wasm32")))]
fn xp5_power_cycle_rom_is_optional_for_loader_startup() {
    let mut resolved = ResolvedConfiguration::bundled("xt5-432").unwrap();
    assert_eq!(resolved.start, RunStart::Loader);
    assert_eq!(boot_rom_use(&resolved).unwrap(), BootRomUse::Optional);

    resolved.start = RunStart::Rom;
    assert_eq!(boot_rom_use(&resolved).unwrap(), BootRomUse::Required);
}

#[test]
fn clock_override_updates_the_device_clock_and_requires_one_rtc() {
    let mut plan = json!({"nodes":[{"endpoint":{"clock":{
        "initial_seconds": 0, "maximum_seconds": u32::MAX,
        "ticks_per_second": 12_000_000, "started": false
    }}}]});
    apply_clock(&mut plan, 845_000_000).unwrap();
    assert_eq!(
        plan["nodes"][0]["endpoint"]["clock"]["initial_seconds"],
        845_000_000
    );
    assert_eq!(plan["nodes"][0]["endpoint"]["clock"]["started"], false);
    assert!(apply_clock(&mut json!({}), 1).is_err());
    let mut two = json!([plan.clone(), plan]);
    assert!(apply_clock(&mut two, 1).is_err());
}

fn exr2_inputs(resolved: &mut ResolvedConfiguration) -> &mut Exr2RunInputs {
    match resolved.inputs.as_mut().unwrap() {
        RunInputs::Exr2(inputs) => inputs,
        RunInputs::Xp4(_) | RunInputs::Xp5(_) => panic!("unexpected input model"),
    }
}

fn run_scene(resolved: &mut ResolvedConfiguration) -> &mut Exr2RunScene {
    match resolved.configuration.scene.as_mut().unwrap() {
        RunScene::Exr2(scene) => scene,
        RunScene::Xp4(_) | RunScene::Xp5(_) => panic!("unexpected scene model"),
    }
}

fn model<'a>(prepared: &'a Prepared, name: &str) -> &'a serde_json::Value {
    prepared.devices_value["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["name"] == name)
        .unwrap_or_else(|| panic!("missing prepared node {name}"))
        .get("model")
        .unwrap()
}

#[test]
fn startup_presentation_uses_active_outputs_and_rejects_inactive_buffers() {
    let mut state = json!({"instances":[
        {"instance":0,"graphics":[]},
        {"instance":1,"graphics":[{"channels":[
            {"enabled":true,"configured":true,"width":720,"height":480}
        ]}]}
    ]});
    assert_eq!(presented_instances(&state), [1]);
    state["instances"][1]["graphics"][0]["channels"][0]["enabled"] = json!(false);
    assert!(presented_instances(&state).is_empty());
    state["instances"][1]["graphics"][0]["channels"][0]["enabled"] = json!(true);
    state["instances"][1]["graphics"][0]["channels"][0]["configured"] = json!(false);
    assert!(presented_instances(&state).is_empty());
}

#[test]
fn x70_movie_start_reaches_the_avc_codec_and_isp_diagnostics() {
    let prepared = prepare("x70-110-rec", &[]).unwrap();
    // Stock movie start writes the AVC codec at 0xfff60c00, reads output
    // register 0xd0 (PC 0x11fa274) and statistics global register 0x58.
    for core in [0, 1] {
        assert!(
            prepared.execution_value["peripherals"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["core"] == core
                    && p["address"].as_u64().unwrap() <= 0xfff6_0c00
                    && 0xfff6_0c00 < p["address"].as_u64().unwrap() + p["size"].as_u64().unwrap()),
            "core{core} maps no AVC codec page"
        );
    }
    for output in ["image_output_0", "image_output_1"] {
        assert_eq!(
            model(&prepared, output)["options"]["diagnostic_reads"],
            true
        );
    }
    assert_eq!(
        model(&prepared, "statistics")["options"]["diagnostic_reads"],
        true
    );
}

#[test]
fn display_timing_does_not_publish_an_output_hold_wire() {
    let prepared = prepare("x70-110-rec", &[]).unwrap();
    assert!(
        prepared.devices_value["wires"]
            .get("display_output_hold")
            .is_none()
    );
    assert!(
        model(&prepared, "display_timing")["options"]
            .get("output_hold")
            .is_none()
    );
}

#[test]
fn runtime_catalog_builds_checked_graph_without_language_adapters() {
    let spec = prepare("x70-110-rec", &[]).unwrap();
    let graph = &spec.execution;
    graph.validate().unwrap();
    let plan = Plan::parse(&serde_json::to_vec(&spec.devices_value).unwrap()).unwrap();
    plan.validate_reset_outputs(
        &graph
            .processors
            .iter()
            .map(|p| p.released)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    plan.validate_memory_outputs(
        &graph
            .decoders
            .iter()
            .map(|d| MemoryChoices {
                initial: d.initial,
                choices: d.choices.len(),
            })
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let mut assets = BTreeMap::from([("nand_base".into(), vec![255; 128 << 20])]);
    for asset in &spec.generated_assets {
        assets.insert(
            asset.name.clone(),
            asset.pattern.repeat(asset.size / asset.pattern.len()),
        );
    }
    fujimod_emulator_exr2_board::register_board_builder();
    fujimod_emulator_models::register();
    let resources = serde_json::from_value::<preparation::Spec>(spec.scene.clone())
        .unwrap()
        .build(&assets)
        .unwrap();
    plan.build(resources, 0, &mut RefuseAdapters).unwrap();
    assert!(prepare("unknown", &[]).is_err());
}

#[test]
fn checked_run_configuration_selects_runtime_and_supplies_scene_and_quantum() {
    let spec = prepare("x70-110-rec", &[]).unwrap();
    let configuration = &spec.resolved.configuration;
    assert_eq!(spec.resolved.reference.body.id, configuration.body_id);
    assert_eq!(
        spec.resolved.reference.firmware.id,
        configuration.firmware_id
    );
    let execution = configuration.execution.unwrap();
    let scene = match configuration.scene.as_ref().unwrap() {
        RunScene::Exr2(scene) => scene,
        RunScene::Xp4(_) | RunScene::Xp5(_) => panic!("unexpected scene model"),
    };
    assert_eq!(spec.quantum, execution.quantum);
    assert_eq!(
        spec.execution_value["instructions_per_tick"],
        serde_json::json!([
            execution.instructions_per_tick.numerator,
            execution.instructions_per_tick.denominator
        ])
    );
    assert_eq!(spec.generated_assets.len(), scene.generated_assets.len());
    assert_eq!(
        spec.scene["images"]["live_image"]["asset"],
        scene.images.live_image.asset
    );
    assert_eq!(
        spec.scene["statistics"]["live_statistics"][0]["asset"],
        scene.statistics.live_statistics[0].asset
    );
    let live_frames = spec.devices_value["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["name"] == "live_frames")
        .unwrap();
    assert_eq!(
        live_frames["model"]["options"]["period_ticks"],
        scene.frame_period_ticks
    );
    let json = spec.to_json();
    assert_eq!(json["configuration_id"], "x70-110-rec");
    assert_eq!(json["overlays"], serde_json::json!([]));
    assert_eq!(json["resolved"]["reference"]["body"]["id"], "x70");
    assert!(json["inputs"]["mcu"]["route"].is_number());
    let settings = &json["resolved"]["inputs"]["settings"];
    assert_eq!(settings["camera"], "reference");
    assert_eq!(settings["requested"]["setup"], "done");
}

#[test]
fn rec_configuration_starts_with_manual_lever_and_normal_lcd() {
    let spec = prepare("x70-110-rec", &[]).unwrap();
    let levels = &model(&spec, "serial_gpio")["options"]["input_levels"];
    // The manual lever is asserted (low); the LCD tilt switch is released (high).
    assert_eq!(levels[2].as_u64().unwrap() & (1 << 11), 0);
    assert_ne!(levels[1].as_u64().unwrap() & (1 << 1), 0);
    let controls: fujimod_catalog_controls::FirmwareControlIds =
        serde_json::from_value(spec.resolved.reference.control_ids.clone().unwrap()).unwrap();
    for (control, key, connection) in [
        (
            "auto_mode_selector_lever",
            "KEY_RECL_MANUAL",
            "controls-gpio-2-11",
        ),
        ("lcd_tilt_switch", "KEY_LCD_TILT", "controls-gpio-1-1"),
    ] {
        assert!(controls.inputs.iter().any(|input| {
            input.target == InputTarget::Control { control_id: control.into() }
                && input.debug_key.is_none()
                && controls.native_key_names.as_ref().unwrap().rows.iter().any(|name| name.name == key && name.event == input.event)
                && matches!(&input.electrical, Some(ElectricalInput::Gpio { connection_id, expected_level: false, .. }) if connection_id == connection)
        }));
    }
}

#[test]
fn unsupported_run_configuration_start_is_refused_and_usb_overlay_is_applied() {
    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved.start = RunStart::Loader;
    assert!(prepared(resolved).err().unwrap().contains("loader-start"));

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved.start = RunStart::SdCard;
    assert!(prepared(resolved).err().unwrap().contains("SD-card-start"));

    for (purpose, expected) in [
        (RunPurpose::ServiceSession, "service-session"),
        (RunPurpose::Rehearsal, "rehearsal"),
        (RunPurpose::BootAccess, "boot-access"),
        (RunPurpose::Shutdown, "shutdown"),
    ] {
        let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
        resolved.configuration.purpose = purpose;
        assert!(prepared(resolved).err().unwrap().contains(expected));
    }

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved.inputs = None;
    assert!(
        prepared(resolved)
            .err()
            .unwrap()
            .contains("requires declared startup inputs")
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved.configuration.scene = None;
    assert!(
        prepared(resolved)
            .err()
            .unwrap()
            .contains("requires a declared generated scene")
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved.configuration.execution = None;
    assert!(
        prepared(resolved)
            .err()
            .unwrap()
            .contains("requires a declared execution policy")
    );

    let spec = prepare("x70-110-rec", &["x70-110-rec-usb".into()]).unwrap();
    assert_eq!(spec.resolved.configuration.overlays, ["x70-110-rec-usb"]);
    assert_eq!(
        spec.devices_value["wires"]["usb_cable"]["logic-level"],
        true
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved.configuration.execution.as_mut().unwrap().quantum = 0;
    assert!(prepared(resolved).is_err());
}

#[test]
fn settings_validate_marker_checksum_and_route_extent() {
    let mut spec = prepare("x70-110-rec", &[]).unwrap();
    let mut input = vec![0; 16];
    input[14] = 0xaa;
    input[15] = 0x56;
    let mcu = spec.mcu.clone();
    settings_packet(&mut spec.devices_value, mcu.as_ref(), &input).unwrap();
    input[0] = 1;
    assert!(settings_packet(&mut spec.devices_value, mcu.as_ref(), &input).is_err());
    input[0] = 0;
    input[14] = 0;
    input[15] = 0;
    assert!(packet(&input).is_err());
    assert!(packet(&input[..15]).is_err());
    input[14] = 0xaa;
    input[15] = 0x56;
    assert!(settings_packet(&mut json!({}), mcu.as_ref(), &input).is_err());
}

#[test]
fn selected_files_are_bounded_and_size_checked() {
    let path = std::env::temp_dir().join(format!("fujimod-boot-input-{}", std::process::id()));
    std::fs::write(&path, b"abc").unwrap();
    assert_eq!(
        checked_update(path.clone().into(), &Content::identify(b"abc")).unwrap(),
        b"abc"
    );
    assert!(read(&path, 2).is_err());
    // Loading checks the declared byte count; the digest is a build/cache key.
    assert_eq!(
        checked_update(path.clone().into(), &Content::identify(b"abd")).unwrap(),
        b"abc"
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn zstd_update_and_boot_rom_inputs_are_decoded_by_their_magic_number() {
    let directory = std::env::temp_dir().join(format!("fujimod-boot-zstd-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let update = directory.join("update.DAT.zst");
    let boot_rom = directory.join("rom.bin.zst");
    let update_bytes = b"the update payload";
    let rom_bytes = b"a boot ROM capture, longer than the ROM itself";
    std::fs::write(
        &update,
        zstd::stream::encode_all(update_bytes.as_slice(), 1).unwrap(),
    )
    .unwrap();
    std::fs::write(
        &boot_rom,
        zstd::stream::encode_all(rom_bytes.as_slice(), 1).unwrap(),
    )
    .unwrap();
    assert_eq!(
        checked_update(update.into(), &Content::identify(update_bytes)).unwrap(),
        update_bytes
    );
    assert_eq!(
        checked_boot_rom(boot_rom.into(), &Content::identify(&rom_bytes[..14])).unwrap(),
        &rom_bytes[..14]
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn configured_start_inputs_change_prepared_devices_or_refuse() {
    let base = prepare("x70-110-rec", &[]).unwrap();

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).adc.samples[0] = 1;
    let adc = prepared(resolved).unwrap();
    assert_eq!(model(&adc, "adc")["options"]["samples"][0], 1);

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).mcu.packet[0] = 1;
    {
        let inputs = exr2_inputs(&mut resolved);
        let last = inputs.mcu.packet.len() - 1;
        inputs.mcu.packet[last] = inputs.mcu.packet[last].wrapping_sub(1);
    }
    let packet = prepared(resolved).unwrap();
    let mcu = packet.mcu.as_ref().unwrap();
    let packet_value =
        model(&packet, "serial_spi1")["routes"][mcu.route]["endpoint"]["options"]["registers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[0] == mcu.first_register)
            .unwrap()[1]
            .as_u64()
            .unwrap();
    assert_eq!(packet_value, 1);

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).mcu.rtc.ticks_per_second = 24_000_000;
    exr2_inputs(&mut resolved).mcu.rtc.maximum_seconds = 999_999_999;
    exr2_inputs(&mut resolved).mcu.rtc.started = 17;
    let rtc = prepared(resolved).unwrap();
    let rtc_route = usize::from(
        rtc.resolved
            .reference
            .body
            .microcontroller
            .as_ref()
            .unwrap()
            .channel,
    );
    let clock = &model(&rtc, "serial_spi1")["routes"][rtc_route]["endpoint"]["options"]["clock"];
    assert_eq!(
        clock["initial_seconds"],
        fujimod_catalog_configuration::DEFAULT_CLOCK_SECONDS_2000
    );
    assert_eq!(clock["ticks_per_second"], 24_000_000);
    assert_eq!(clock["maximum_seconds"], 999_999_999);
    assert_eq!(clock["started"], 17);

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved)
        .gpio
        .keys
        .iter_mut()
        .find(|state| state.connection_id == "s1")
        .unwrap()
        .pressed = true;
    let pressed = prepared(resolved).unwrap();
    let s1 = pressed
        .resolved
        .reference
        .body
        .connections
        .iter()
        .find(|connection| connection.id == "s1")
        .unwrap();
    let (port, pin, active) = s1
        .signals
        .iter()
        .find_map(|signal| match signal {
            fujimod_catalog::reference::ConnectionSignal::Gpio {
                port,
                pin,
                active_level,
            } => Some((usize::from(*port), *pin, *active_level)),
            _ => None,
        })
        .unwrap();
    let input_level = model(&pressed, "serial_gpio")["options"]["input_levels"][port]
        .as_u64()
        .unwrap();
    assert_eq!(input_level & (1 << pin) != 0, active);
    assert_ne!(
        model(&base, "serial_gpio")["options"]["input_levels"][port],
        model(&pressed, "serial_gpio")["options"]["input_levels"][port]
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).gpio.outputs[0].high = false;
    let output = prepared(resolved).unwrap();
    assert_ne!(
        model(&base, "serial_gpio")["options"]["output_levels"],
        model(&output, "serial_gpio")["options"]["output_levels"]
    );

    let usb = prepare("x70-110-rec", &["x70-110-rec-usb".into()]).unwrap();
    assert_eq!(usb.devices_value["wires"]["usb_cable"]["logic-level"], true);

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).encoders[0].phase = 3;
    let encoder = prepared(resolved).unwrap();
    assert_eq!(
        model(&encoder, "encoder_control_ring")["options"]["rest_phase"],
        3
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    run_scene(&mut resolved).frame_period_ticks = 432_100;
    let scene = prepared(resolved).unwrap();
    assert_eq!(
        model(&scene, "live_frames")["options"]["period_ticks"],
        432_100
    );
    // PDAF extraction latency is a per-block hardware time, not a frame period.
    assert_eq!(
        model(&scene, "phase_detection")["options"]["data_ticks"],
        1_800
    );
    // RAW channel DMA latency is the measured transfer time, not a frame period.
    assert_eq!(
        model(&scene, "image_input")["options"]["raw_dma_ticks"],
        153_600
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved)
        .gpio
        .connections
        .iter_mut()
        .find(|state| state.connection_id == "power")
        .unwrap()
        .connected = false;
    let power = prepared(resolved).unwrap();
    assert_ne!(
        model(&base, "serial_gpio")["options"]["input_levels"],
        model(&power, "serial_gpio")["options"]["input_levels"]
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).power.powered_on = false;
    assert!(
        prepared(resolved)
            .err()
            .unwrap()
            .contains("powered-off supply")
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved
        .configuration
        .execution
        .as_mut()
        .unwrap()
        .instructions_per_tick
        .numerator = 11;
    resolved
        .configuration
        .execution
        .as_mut()
        .unwrap()
        .instructions_per_tick
        .denominator = 3;
    let rate = prepared(resolved).unwrap();
    assert_eq!(
        rate.execution_value["instructions_per_tick"],
        serde_json::json!([11, 3])
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).power.boot_reply = 1;
    assert!(
        prepared(resolved)
            .err()
            .unwrap()
            .contains("boot reply zero")
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).power.spi_status.push(
        fujimod_catalog_configuration::RunRegisterValue {
            register: 9,
            value: 1,
        },
    );
    assert!(
        prepared(resolved)
            .err()
            .unwrap()
            .contains("SPI status inputs")
    );

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    exr2_inputs(&mut resolved).card.present = true;
    assert!(prepared(resolved).is_err());
}

/// Boots the same run through `open` and through a serialized preparation, then
/// compares retired instructions, guest time, the kernel image and the board
/// fingerprint. Requires the selected files: FUJIMOD_TEST_UPDATE (the update
/// container) and FUJIMOD_TEST_BOOT_ROM (the ROM dump).
#[test]
fn shipped_preparation_opens_the_same_board_as_selected_files() {
    let (Some(update), Some(boot_rom)) = (
        std::env::var_os("FUJIMOD_TEST_UPDATE"),
        std::env::var_os("FUJIMOD_TEST_BOOT_ROM"),
    ) else {
        eprintln!("skipped: set FUJIMOD_TEST_UPDATE and FUJIMOD_TEST_BOOT_ROM");
        return;
    };
    const CONFIGURATION: &str = "x70-110-rec";
    const INSTRUCTIONS: u64 = 5_000_000;
    // Kernel 0 occupies 0x40000..0x40000 + 0xdba0 in the mapped update image.
    const KERNEL0: (u64, usize) = (0x40000, 0xdba0);

    let quantum = prepare(CONFIGURATION, &[]).unwrap().quantum;
    let snapshot = |mut session: Session| {
        session
            .board
            .run_for_instructions(INSTRUCTIONS, quantum)
            .unwrap();
        let mut kernel = vec![0; KERNEL0.1];
        session.board.read_physical(KERNEL0.0, &mut kernel).unwrap();
        (
            session.definition.clone(),
            session.board.instruction_counts(),
            session.board.now(),
            Content::identify(&kernel).sha256,
            session.board.complete_state().unwrap(),
        )
    };

    let direct = snapshot(
        open_exr2(
            ResolvedConfiguration::with_overlays(CONFIGURATION, &[]).unwrap(),
            Options {
                update: PathBuf::from(&update).into(),
                boot_rom: Some(PathBuf::from(&boot_rom).into()),
                nand: None,
                settings: None,
                clock_seconds_2000: None,
                preferred_languages: vec![],
                camera: Some(reference_camera()),
                access_point: None,
                lens: None,
                capability_reply: None,
                phone: None,
                sd_card_transfer_ticks: None,
                card_layout: None,
                card_initialization_fault: None,
                data_cache_checked: Vec::new(),
                data_cache_timing: false,
            },
            Mode::Strict,
        )
        .unwrap(),
    );
    assert!(direct.1.iter().sum::<u64>() >= INSTRUCTIONS);

    let document = prepare(CONFIGURATION, &[]).unwrap().to_json();
    let text = serde_json::to_string(&document).unwrap();
    let restored = Prepared::from_json(&serde_json::from_str(&text).unwrap()).unwrap();
    let inputs = InputBytes {
        update: std::fs::read(&update).unwrap(),
        boot_rom: Some(std::fs::read(&boot_rom).unwrap()),
        nand: None,
        settings: None,
        clock_seconds_2000: None,
        preferred_languages: vec![],
        camera: camera_sections(&restored, &reference_camera()).unwrap(),
    };
    let shipped = snapshot(open_prepared(restored, inputs).unwrap());
    assert_eq!(shipped, direct);
}

#[test]
fn restart_payload_reconstructs_the_rom_board_after_wake() {
    use fujimod_emulator_cpu::arm;
    let (Some(update), Some(boot_rom), Some(payload)) = (
        std::env::var_os("FUJIMOD_TEST_UPDATE"),
        std::env::var_os("FUJIMOD_TEST_BOOT_ROM"),
        std::env::var_os("FUJIMOD_TEST_RESTART_IMAGE"),
    ) else {
        return;
    };
    let mut session = open_exr2(
        ResolvedConfiguration::with_overlays("x70-110-rec", &[]).unwrap(),
        Options {
            update: PathBuf::from(update).into(),
            boot_rom: Some(PathBuf::from(boot_rom).into()),
            nand: None,
            settings: None,
            clock_seconds_2000: None,
            preferred_languages: vec![],
            camera: Some(reference_camera()),
            access_point: None,
            lens: None,
            capability_reply: None,
            phone: None,
            sd_card_transfer_ticks: None,
            card_layout: None,
            card_initialization_fault: None,
            data_cache_checked: Vec::new(),
            data_cache_timing: false,
        },
        Mode::Strict,
    )
    .unwrap();
    session
        .run_with_limits(5_000_000, 1000, None, None)
        .unwrap();
    session.logic_input("usb_cable", true).unwrap();
    let image = std::fs::read(payload).unwrap();
    session.board.write_physical(0x20000, &image).unwrap();
    session
        .board
        .write_physical(0x22000, &0xe320f003u32.to_le_bytes())
        .unwrap();
    session
        .board
        .write_register(1, arm::CORE[15], 0x22000)
        .unwrap();
    let entry = std::env::var("FUJIMOD_TEST_RESTART_ENTRY")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    session
        .board
        .write_register(0, arm::CORE[15], entry)
        .unwrap();
    session
        .board
        .write_register(0, arm::CORE[13], 0x2e000)
        .unwrap();
    session.run_with_limits(20_000, 1000, None, None).unwrap();
    let alarm = session
        .resources
        .clock("clocks")
        .unwrap()
        .power_alarm()
        .unwrap()
        .unwrap();
    let due = alarm.lock().unwrap().next_deadline().unwrap();
    session.run_window(u64::MAX, 1000, None, Some(due)).unwrap();
    assert!(session.board.is_powered_off());
    let wake = alarm.lock().unwrap().next_deadline().unwrap();
    let counts = session.board.instruction_counts();
    session
        .run_window(u64::MAX, 1000, None, Some(wake))
        .unwrap();
    assert_eq!(session.board.instruction_counts(), counts);
    assert!(session.board.epoch_is_unexecuted());
    assert!(session.resources.logic_level("usb_cable").unwrap().high());
    assert_eq!(session.board.read_register(0, arm::CORE[15]).unwrap(), 0);
    let packet = session
        .resources
        .clock("clocks")
        .unwrap()
        .power_alarm()
        .unwrap()
        .unwrap()
        .lock()
        .unwrap()
        .packet()
        .unwrap();
    assert_eq!(&packet[..4], &[1, 0, 0, 0]);
    assert_eq!(packet[13], 0);
    assert_eq!(
        packet.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        0
    );
    let mut memory = vec![0; image.len()];
    session.board.read_physical(0x20000, &mut memory).unwrap();
    assert_ne!(memory, image);
    session.run_with_limits(1000, 100, None, None).unwrap();
    assert!(!session.board.epoch_is_unexecuted());
}

#[test]
fn prepared_document_must_match_the_bundled_catalog_and_its_own_preparation() {
    let document = prepare("x70-110-rec", &[]).unwrap().to_json();
    assert!(Prepared::from_json(&document).is_ok());

    let mut moved = document.clone();
    moved["quantum"] = json!(1);
    assert!(
        Prepared::from_json(&moved)
            .err()
            .unwrap()
            .contains("/quantum")
    );

    let mut missing = document.clone();
    missing.as_object_mut().unwrap().remove("resolved");
    assert!(Prepared::from_json(&missing).is_err());

    let mut renamed = document;
    renamed["resolved"]["configuration"]["id"] = json!("x70-110-other");
    assert!(Prepared::from_json(&renamed).is_err());
}

#[test]
fn input_bytes_are_refused_before_any_board_when_they_differ_from_the_prepared_identity() {
    let prepared = prepare("x70-110-rec", &[]).unwrap();
    let inputs = InputBytes {
        update: vec![0; 4],
        boot_rom: Some(vec![0; 4]),
        nand: None,
        settings: None,
        clock_seconds_2000: None,
        preferred_languages: vec![],
        camera: BTreeMap::new(),
    };
    let error = open_prepared(prepared, inputs).err().unwrap();
    assert!(error.starts_with("update:"), "{error}");
}

#[test]
fn browser_camera_overlay_declares_a_virtual_card_host_on_the_native_plan() {
    let base = prepare("x70-110-rec", &[]).unwrap();
    assert!(
        base.devices_value["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["name"] != "sd"),
        "the base run has no card host"
    );

    let prepared = prepare("x70-110-rec", &["x70-110-browser-camera".into()]).unwrap();
    assert_eq!(
        model(&prepared, "avc_codec")["options"]["backend"],
        "software"
    );
    assert_eq!(
        prepared
            .resolved
            .configuration
            .preset
            .as_ref()
            .unwrap()
            .factory_options
            .video_encoder_backend,
        Some(fujimod_catalog_construction::VideoEncoderBackend::Software)
    );
    let text = serde_json::to_string(&prepared.to_json()).unwrap();
    assert!(Prepared::from_json(&serde_json::from_str(&text).unwrap()).is_ok());
    assert_eq!(prepared.resolved.start, RunStart::Rom);
    let sd = model(&prepared, "sd");
    assert_eq!(sd["kind"], "sd-host");
    assert_eq!(sd["options"]["protocol"], "sdhc");
    assert_eq!(sd["card"]["kind"], "formatted");
    assert_eq!(sd["card"]["options"]["sectors"], 16777216);
    assert_eq!(sd["card"]["options"]["label"], "CAMERA");
    assert_eq!(sd["card"]["options"]["partition_start"], 8192);
    assert_eq!(sd["card"]["options"]["sectors_per_cluster"], 64);
    assert_eq!(sd["card"]["options"]["max_dirty_sectors"], 1 << 20);
    assert_eq!(sd["card"]["files"], "virtual_card_files");
    assert_eq!(sd["pins"]["detect"], json!({"port": 12, "pin": 7}));
    assert_eq!(sd["pins"]["protect"], json!({"port": 12, "pin": 6}));
    assert_eq!(sd["present"], true);
    assert_eq!(sd["protected"], false);
    assert_eq!(sd["irq"]["Core"]["line"], 78);
    assert_eq!(prepared.scene["files"], json!({"virtual_card_files": {}}));
}

#[test]
fn a_card_bridge_body_serves_its_card_on_the_bridge_and_keeps_an_empty_sd_host() {
    let prepared = prepare("xt1-552", &[]).unwrap();
    let bridge = model(&prepared, "satahost");
    assert_eq!(bridge["card"]["kind"], "formatted");
    assert_eq!(bridge["card"]["files"], "virtual_card_files");
    assert_eq!(bridge["present"], true);
    // The boot ROM drives the SD host at every power-on; no card answers it.
    let sd = model(&prepared, "sd");
    assert_eq!(sd["kind"], "sd-host");
    assert_eq!(sd["card"]["kind"], "blank");
    assert_eq!(sd["present"], false);
    assert!(sd["pins"].is_null());
    let nodes = prepared.devices_value["nodes"].as_array().unwrap();
    assert!(nodes.iter().all(|node| node["name"] != "sd_clocks"));

    // Both cores reach the bridge's registers, and the identity view covers
    // all of the body's DRAM, which is larger than its siblings'.
    let dram = prepared.resolved.reference.body.dram_bytes.unwrap();
    assert_eq!(dram, 0x3fff_0000);
    for core in 0..2 {
        assert!(prepared.execution.peripherals.iter().any(|aperture| {
            aperture.core == core
                && aperture.address <= 0x9fec_0000
                && 0x9fed_0000 <= aperture.address + aperture.size as u64
        }));
        assert!(prepared.execution.mappings.iter().any(|view| {
            view.core == core
                && view.address == 0x4000
                && view.physical == 0x4000
                && view.size as u64 == dram - 0x4000
        }));
    }
}

#[test]
fn browser_card_can_store_boot_files_and_a_raw_jpeg_pair() {
    use fujimod_emulator_devices::parts::sd_card::{Card, Options, SECTOR};

    let prepared = prepare("x70-110-rec", &["x70-110-browser-camera".into()]).unwrap();
    let options = &model(&prepared, "sd")["card"]["options"];
    let mut card = Card::new(Options {
        sectors: options["sectors"].as_u64().unwrap() as u32,
        max_dirty_sectors: options["max_dirty_sectors"].as_u64().unwrap() as usize,
    })
    .unwrap();
    // Boot media and captured photos occupy the same sparse sector budget.
    // Exercise real reservations and writes, including a full sensor RAW and
    // a 16 MiB JPEG, rather than only checking the configured numeric limit.
    let block = vec![0x46; 2048 * SECTOR];
    let mut sector = 8192;
    for bytes in [32 * 1024 * 1024usize, 33 * 1024 * 1024, 16 * 1024 * 1024] {
        let mut remaining = bytes.div_ceil(SECTOR);
        while remaining > 0 {
            let count = remaining.min(block.len() / SECTOR);
            card.reserve_write(sector, count as u32).unwrap();
            card.write_bytes(sector as u64 * SECTOR as u64, &block[..count * SECTOR])
                .unwrap();
            remaining -= count;
            sector += count as u32;
        }
    }
    assert_eq!(card.dirty_sectors(), sector as usize - 8192);
    assert_eq!(card.sector(sector - 1).unwrap(), &block[..SECTOR]);
}

#[test]
fn capture_chain_uses_catalog_windows_interrupts_and_sensor_phase() {
    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    let block = resolved
        .reference
        .soc
        .blocks
        .iter_mut()
        .find(|block| block.id == "jpeg-encoder")
        .unwrap();
    let interrupt = block
        .interrupts
        .iter_mut()
        .find(|interrupt| interrupt.output == "complete")
        .unwrap();
    interrupt.line = 78;
    let prepared = prepared(resolved).unwrap();
    assert_eq!(model(&prepared, "jpeg_encoder")["irq"]["line"], 78);
    assert_eq!(
        model(&prepared, "still_processor")["options"]["cfa"],
        model(&prepared, "image_input")["options"]["cfa"]
    );
    assert_eq!(
        model(&prepared, "jpeg_encoder")["stream"],
        model(&prepared, "warp")["stream"]
    );
    for aperture in &prepared.execution.peripherals {
        assert_eq!(aperture.address % 4096, 0);
        assert_eq!(aperture.physical % 4096, 0);
        assert_eq!(aperture.size % 4096, 0);
    }
    let nodes = prepared.devices_value["nodes"].as_array().unwrap();
    let still = nodes
        .iter()
        .find(|node| node["name"] == "still_processor")
        .unwrap();
    let windows = still["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 8);
    assert!(
        windows
            .iter()
            .any(|window| window["base"] == 0xfff44000u64 && window["size"] == 0x2080)
    );
    for node in nodes {
        for window in node["windows"].as_array().unwrap() {
            let base = window["base"].as_u64().unwrap();
            let end = base + window["size"].as_u64().unwrap();
            // The capture chain must not claim the unmapped gap after the prefilter.
            assert!(!(base <= 0xfff1a230 && end > 0xfff1a230));
        }
    }
}

#[test]
fn sensor_sync_acquisition_uses_the_declared_part_readouts() {
    let mut resolved =
        ResolvedConfiguration::with_overlays("x70-110-rec", &["x70-110-browser-camera".into()])
            .unwrap();
    let mut sensors = 0;
    for part in &mut resolved.reference.parts {
        if let fujimod_catalog::reference::PartModel::ImageSensor {
            radiometry: Some(radiometry),
            ..
        } = &mut part.model
        {
            radiometry.mode_change_frames = 4;
            sensors += 1;
        }
    }
    assert_eq!(sensors, 1);
    let prepared = prepared(resolved).unwrap();
    assert_eq!(
        model(&prepared, "image_input")["sensor"]["controls"]["options"]["mode_change_frames"],
        4
    );
}

#[test]
fn iris_motor_uses_the_body_mechanical_stops_beyond_the_optical_table() {
    let base = prepare("x70-110-rec", &[]).unwrap();
    let iris = &model(&base, "lens_serial")["routes"][0]["endpoint"]["options"]["motors"][1];
    assert_eq!(iris["travel_limits"], json!([0, 78]));
    assert_eq!(iris["boundary"], "end_stop");

    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved
        .reference
        .body
        .lens
        .as_mut()
        .unwrap()
        .iris
        .as_mut()
        .unwrap()
        .travel_limits = [0, 90];
    let changed = prepared(resolved).unwrap();
    assert_eq!(
        model(&changed, "lens_serial")["routes"][0]["endpoint"]["options"]["motors"][1]["travel_limits"],
        json!([0, 90])
    );
}

/// Builds only a run's GPIO and SPI1 nodes, writes `gpio` (port, register
/// value) pairs, programs SPI1's control and configuration words and shifts
/// `word`, returning the SPI controller's refusal.
fn spi1_shift(
    spec: &Prepared,
    gpio: &[(u64, u64)],
    control: u64,
    configuration: u64,
    word: u64,
) -> Option<String> {
    use fujimod_emulator_devices::{Cx, Host, Record};
    struct Clock(u64);
    impl Host for Clock {
        fn now(&self) -> u64 {
            self.0
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {}
        fn set_irq(&mut self, _: u32, _: bool) {}
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            Ok(())
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            Err("no RAM".into())
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            Err("no RAM".into())
        }
        fn record(&mut self, _: Record) {}
    }
    const GPIO: u64 = 0xfff89000;
    const SPI1: u64 = 0xfff84040;
    let mut document = spec.devices_value.clone();
    document["nodes"].as_array_mut().unwrap().retain(|n| {
        ["irq0", "irq1", "clocks", "serial_gpio", "serial_spi1"]
            .contains(&n["name"].as_str().unwrap())
    });
    fujimod_emulator_exr2_board::register_board_builder();
    fujimod_emulator_models::register();
    let mut built = Plan::parse(&serde_json::to_vec(&document).unwrap())
        .unwrap()
        .build(
            fujimod_emulator_exr2_resources::Resources::default(),
            0,
            &mut RefuseAdapters,
        )
        .unwrap();
    let (gpio_id, spi) = (built.node_ids["serial_gpio"], built.node_ids["serial_spi1"]);
    let mut host = Clock(0);
    let mut access = |id: usize, address: u64, value: u64| {
        let mut cx = Cx::new(&mut host, 0, 0, id);
        built.graph.nodes[id]
            .device
            .write(&mut cx, address, 4, value);
        cx.take_refusal()
    };
    for &(port, value) in gpio {
        assert_eq!(access(gpio_id, GPIO + port * 0x40, value), None);
    }
    assert_eq!(access(spi, SPI1, control), None);
    assert_eq!(access(spi, SPI1 + 4, configuration), None);
    access(spi, SPI1 + 0x1c, word)
}

#[test]
fn serial_spi1_refuses_a_shift_with_both_chip_selects_low() {
    let spec = prepare("x70-110-rec", &[]).unwrap();
    // Drive the panel select (GPIO11/3) and the shared register-endpoint
    // select (GPIO12/3), then shift a word in one endpoint's transport.
    let shift = |panel_high: bool, configuration: u64, word: u64| {
        spi1_shift(
            &spec,
            &[(11, 1 << 19 | u64::from(panel_high) << 3), (12, 1 << 19)],
            0xe0,
            configuration,
            word,
        )
    };
    // Calibrated-register write and MCU register read.
    for (configuration, word) in [(0x30004, 0x8000), (6, 0x4100)] {
        assert_eq!(shift(true, configuration, word), None);
        assert!(
            shift(false, configuration, word)
                .unwrap()
                .contains("no attached SPI route")
        );
    }
}

#[test]
fn xe2s_viewfinder_panel_accepts_stock_eye_sensor_switch_words() {
    // X-E2S 1.11 stock's switch to the viewfinder (USB debug key EYE_SEN ON)
    // selects GPIO11/1 low and shifts 16-bit words with control 0xe0 and
    // configuration 0x18.
    let spec = prepare("xe2s-111", &[]).unwrap();
    assert_eq!(
        spi1_shift(&spec, &[(11, 1 << 17)], 0xe0, 0x18, 0x1234),
        None
    );
    assert!(
        spi1_shift(&spec, &[(11, 1 << 17 | 1 << 1)], 0xe0, 0x18, 0x1234)
            .unwrap()
            .contains("no attached SPI route")
    );
}

#[test]
fn video_encoder_backend_is_selected_in_the_prepared_graph() {
    use fujimod_catalog_construction::VideoEncoderBackend;
    let base = prepare("x70-110-rec", &[]).unwrap();
    assert_eq!(model(&base, "avc_codec")["options"]["backend"], "software");
    for (backend, name) in [
        (VideoEncoderBackend::Software, "software"),
        (VideoEncoderBackend::Videotoolbox, "videotoolbox"),
    ] {
        let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
        resolved
            .configuration
            .preset
            .as_mut()
            .unwrap()
            .factory_options
            .video_encoder_backend = Some(backend);
        let run = prepared(resolved).unwrap();
        assert_eq!(model(&run, "avc_codec")["options"]["backend"], name);
        assert_eq!(model(&run, "avc_codec")["irq"], json!({"core":0,"line":75}));
        assert_eq!(
            run.plan()
                .nodes
                .iter()
                .find(|n| n.name == "avc_codec")
                .unwrap()
                .windows
                .len(),
            2
        );
    }
}

#[test]
fn declared_pcm_input_selects_one_duplex_audio_channel_in_the_prepared_graph() {
    use fujimod_catalog_run_inputs::RunAudioInputProfile;
    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved
        .configuration
        .preset
        .as_mut()
        .unwrap()
        .factory_options
        .audio_input_profile = Some(RunAudioInputProfile::DeclaredSilentStereoPcm48000);
    let run = prepared(resolved).unwrap();
    assert!(!run.plan().nodes.iter().any(|node| node.name == "audio_dma"));
    assert_eq!(
        model(&run, "audio_registers")["kind"],
        "serial-audio-duplex"
    );
    assert_eq!(
        model(&run, "audio_registers")["options"]["receive"]["sample_rate"],
        48000
    );
    assert_eq!(
        model(&run, "audio_registers")["options"]["receive"]["sample"],
        0
    );
    assert_eq!(
        run.plan()
            .nodes
            .iter()
            .find(|node| node.name == "audio_registers")
            .unwrap()
            .windows
            .len(),
        3
    );
}

#[test]
fn raw_readback_duration_is_an_explicit_prepared_input() {
    let mut resolved = ResolvedConfiguration::bundled("x70-110-rec").unwrap();
    resolved
        .configuration
        .preset
        .as_mut()
        .unwrap()
        .factory_options
        .raw_readback_ticks = Some(100000);
    let run = prepared(resolved.clone()).unwrap();
    assert_eq!(
        model(&run, "image_input")["options"]["readback_ticks"],
        100000
    );
    resolved
        .configuration
        .preset
        .as_mut()
        .unwrap()
        .factory_options
        .raw_readback_ticks = Some(0);
    assert!(
        prepared(resolved)
            .err()
            .unwrap()
            .contains("positive virtual transfer ticks")
    );
}

#[test]
fn browser_graphs_select_portable_encoding_on_every_host() {
    use fujimod_catalog_construction::VideoEncoderBackend;
    for overlay in ["x70-110-browser-camera", "x70-110-browser-usb"] {
        let mut resolved =
            ResolvedConfiguration::with_overlays("x70-110-rec", &[overlay.into()]).unwrap();
        if resolved.configuration.browser_camera.is_some() {
            resolved
                .configuration
                .preset
                .as_mut()
                .unwrap()
                .factory_options
                .video_encoder_backend = Some(VideoEncoderBackend::Videotoolbox);
        }
        let run = prepared(resolved).unwrap();
        assert_eq!(model(&run, "avc_codec")["options"]["backend"], "software");
    }
}

#[test]
fn browser_camera_captures_movie_audio() {
    // Simulator report (issue 76): starting a movie programs the audio
    // channel for capture, which a transmit-only channel refuses.
    let run = prepare("x70-110-rec", &["x70-110-browser-camera".into()]).unwrap();
    assert_eq!(
        model(&run, "audio_registers")["kind"],
        "serial-audio-duplex"
    );
}

#[path = "tests/pwic.rs"]
mod pwic;

#[test]
fn statistics_dma_uses_its_selected_latency_instead_of_the_scene_frame_period() {
    // Owner report (2026-10-26): restarted X70 live view washes out before
    // AE recovers. A transfer longer than the sensor frame skips metering
    // samples and breaks the exposure command/readout pipeline's cadence.
    for (latency, frame) in [(1024, 400000), (321, 480000)] {
        let mut resolved =
            ResolvedConfiguration::with_overlays("x70-110-rec", &["x70-110-browser-camera".into()])
                .unwrap();
        resolved
            .configuration
            .preset
            .as_mut()
            .unwrap()
            .factory_options
            .producer_data_ticks = Some(latency);
        run_scene(&mut resolved).frame_period_ticks = frame;
        let run = prepared(resolved).unwrap();
        assert_eq!(
            model(&run, "statistics")["options"]["clock"]["ticks"],
            latency
        );
        assert_eq!(model(&run, "live_frames")["options"]["period_ticks"], frame);
    }
    let base = prepare("x70-110-rec", &[]).unwrap();
    assert_eq!(
        model(&base, "statistics")["options"]["clock"]["ticks"],
        400000
    );
}

#[path = "tests/output_timing.rs"]
mod output_timing;

#[test]
fn exr2_recipes_use_the_calibrated_gpu_without_a_run_profile() {
    for id in ["x70-110-rec", "xe2s-111"] {
        let spec = prepare(id, &[]).unwrap();
        let gpu = &model(&spec, "graphics")["options"];
        assert_eq!(gpu["copy_bytes_per_tick"], 61);
        assert_eq!(gpu["gles_base_ticks"], 340);
        assert_eq!(gpu["gles_draw_ticks"], 23);
        assert_eq!(gpu["gles_blended_pixel_microticks"], 121_153);
        assert_eq!(gpu["gles_filled_pixel_microticks"], 158_400);
    }
}

#[test]
fn x70_rec_lcd_uses_the_measured_output_cadence() {
    let lcd = prepare("x70-110", &["x70-110-display-rec-lcd".into()]).unwrap();
    assert_eq!(
        model(&lcd, "display_timing")["options"]["frame_ticks"],
        219_993
    );
}

#[test]
fn exr2_display_overlay_changes_only_the_display_period() {
    let base = prepare("xe2s-111", &[]).unwrap();
    let lcd = prepare("xe2s-111", &["xe2s-111-display-lcd".into()]).unwrap();
    assert_eq!(
        model(&base, "display_timing")["options"]["frame_ticks"],
        400_000
    );
    assert_eq!(
        model(&lcd, "display_timing")["options"]["frame_ticks"],
        220_000
    );
    let mut changed = lcd.devices_value.clone();
    for node in changed["nodes"].as_array_mut().unwrap() {
        if node["name"] == "display_timing" {
            node["model"]["options"]["frame_ticks"] = json!(400_000);
        }
    }
    assert_eq!(changed, base.devices_value);
}

#[test]
fn x70_display_profile_changes_only_the_display_clock() {
    let base = prepare("x70-110", &[]).unwrap();
    let fast = prepare("x70-110", &["x70-110-display-60hz".into()]).unwrap();
    assert_eq!(
        model(&base, "display_timing")["options"]["frame_ticks"],
        400_000
    );
    assert_eq!(
        model(&fast, "display_timing")["options"]["frame_ticks"],
        200_000
    );
    for name in [
        "live_frames",
        "image_input",
        "image_output_0",
        "image_output_1",
        "statistics",
    ] {
        assert_eq!(model(&fast, name), model(&base, name), "{name}");
    }
}

#[test]
fn x70_camera_ui_rate_changes_only_the_instruction_rate() {
    // An X70 camera's PMU counted 0.40 instructions per cycle at 307 MHz
    // across user-interface work: about 10 instructions per 12 MHz tick.
    let base = prepare("x70-110", &[]).unwrap();
    let camera = prepare("x70-110", &["x70-110-camera-ui-rate".into()]).unwrap();
    assert_eq!(
        base.execution_value["instructions_per_tick"],
        json!([24, 1])
    );
    assert_eq!(
        camera.execution_value["instructions_per_tick"],
        json!([10, 1])
    );
    for name in ["display_timing", "live_frames", "image_input", "statistics"] {
        assert_eq!(model(&camera, name), model(&base, name), "{name}");
    }
}

#[test]
fn exr2_image_transfer_maps_cpu_pages_and_keeps_device_register_bounds() {
    // The image-transfer block occupies 32 bytes, smaller than a CPU page.
    let prepared = crate::prepare("x70-110-rec", &[]).unwrap();
    for core in 0..2 {
        let aperture = prepared
            .execution
            .peripherals
            .iter()
            .find(|p| {
                p.core == core && p.address <= 0xfff64000 && p.address + p.size as u64 >= 0xfff65000
            })
            .expect("both CPUs must map the image-transfer page");
        assert_eq!(aperture.address % 0x1000, 0);
        assert_eq!(aperture.physical % 0x1000, 0);
        assert_eq!(aperture.size % 0x1000, 0);
    }
    let window = prepared.devices_value["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|node| node["windows"].as_array().unwrap())
        .find(|window| window["base"] == 0xfff64000u64)
        .unwrap();
    assert_eq!(window["size"], 0x20);
}

#[cfg(all(feature = "xp5-startup", not(target_arch = "wasm32")))]
#[test]
fn common_open_checks_generation_before_loading_startup_files() {
    let resolved = ResolvedConfiguration::with_overlays("x70-110-rec", &[]).unwrap();
    let inputs = StartupInputs::Xp5(xp5::Startup {
        update: std::path::PathBuf::from("unavailable.dat").into(),
        manifest: None,
        boot_rom: None,
        cards: Default::default(),
        scene: None,
        output: None,
        mode: Mode::Strict,
        quantum: None,
        execution_policy: fujimod_emulator_cpu::ExecutionPolicy::Exact,
        camera_settings: Default::default(),
        flash_seeds: Vec::new(),
        handover: None,
    });
    assert_eq!(
        open(resolved, inputs).err().unwrap(),
        "startup inputs do not match configuration x70-110-rec"
    );
}

#[test]
fn exr2_construction_connects_the_declared_sensor_to_a_physical_scene() {
    for firmware in ["xe2-411", "xe2s-111"] {
        let prepared = prepare(firmware, &[]).unwrap();
        let sensor = exr2::SENSOR_FRAMES;
        assert_eq!(prepared.scene["sensors"][sensor]["pixels"], "rgb24");
        let rgb = prepared
            .generated_assets
            .iter()
            .find(|asset| asset.name == sensor)
            .unwrap();
        assert_eq!(rgb.pattern, [128, 128, 128]);
        let nodes = prepared.devices_value["nodes"].as_array().unwrap();
        let kind = |kind: &str| {
            nodes
                .iter()
                .find(|node| node["model"]["kind"] == kind)
                .unwrap()
        };
        let input = &kind("image-input")["model"];
        assert_eq!(input["options"]["clock"]["source"]["kind"], "sensor");
        assert_eq!(input["options"]["sensor_period_ticks"], 1_200_000);
        assert_eq!(input["sensor"]["frames"], sensor);
        let controls = &input["sensor"]["controls"];
        assert_eq!(controls["kind"], "xtrans16");
        assert_eq!(controls["options"]["curtains"]["second_output"], 1);
        assert_eq!(controls["options"]["preview_field"], json!([2496, 3344]));
        assert!(controls["projection"].is_null());
        let live = kind("external-frames");
        assert_eq!(live["model"]["radiometric"]["frames"], sensor);
        assert!(
            live["dependencies"]
                .as_array()
                .unwrap()
                .contains(&kind("image-input")["name"])
        );
        assert_eq!(
            kind("statistics")["model"]["grid"],
            "sensor_statistics_grid"
        );
        assert_eq!(
            prepared.devices_value["wires"]["sensor_exposure"],
            "exposure"
        );
    }
}

#[test]
fn exr2_construction_connects_the_x100t_leaf_shutter_sensor() {
    let prepared = prepare("x100t-111", &[]).unwrap();
    let sensor = exr2::SENSOR_FRAMES;
    assert_eq!(prepared.scene["sensors"][sensor]["pixels"], "rgb24");
    let nodes = prepared.devices_value["nodes"].as_array().unwrap();
    let kind = |kind: &str| {
        nodes
            .iter()
            .find(|node| node["model"]["kind"] == kind)
            .unwrap()
    };
    let input = &kind("image-input")["model"];
    assert_eq!(input["options"]["clock"]["source"]["kind"], "sensor");
    assert_eq!(input["sensor"]["frames"], sensor);
    let controls = &input["sensor"]["controls"];
    assert_eq!(controls["kind"], "xtrans16");
    // A fixed 23 mm lens projects the scene; a leaf shutter has no curtains.
    assert_eq!(controls["projection"]["focal_length_mm"], 23.0);
    assert!(controls["options"]["curtains"].is_null());
    assert_eq!(
        kind("external-frames")["model"]["radiometric"]["frames"],
        sensor
    );
}

#[test]
fn exr2_x_trans_bodies_declare_the_avc_codec() {
    let x70 = prepare("x70-110-rec", &[]).unwrap();
    for firmware in ["xe2-411", "xe2s-111"] {
        let run = prepare(firmware, &[]).unwrap();
        assert_eq!(
            model(&run, "avc_codec"),
            model(&x70, "avc_codec"),
            "{firmware}"
        );
    }
}

#[test]
fn xe2_declares_the_xe2s_x_mount_lens() {
    let xe2 = prepare("xe2-411", &[]).unwrap();
    let xe2s = prepare("xe2s-111", &[]).unwrap();
    assert_eq!(model(&xe2, "lens"), model(&xe2s, "lens"));
}

#[test]
fn xt1_declares_the_xe2s_x_mount_lens() {
    // Stock X-T1 5.52 switches on the same two supplies, reads the same ready and contact pads
    // and moves the same SPI2 pads to their serial function as the X-E2S when a lens is fitted.
    let xt1 = prepare("xt1-552", &[]).unwrap();
    let xe2s = prepare("xe2s-111", &[]).unwrap();
    assert_eq!(model(&xt1, "lens"), model(&xe2s, "lens"));
}

#[test]
fn xe2_bodies_leave_the_lens_frame_sync_line_out_of_lens_power() {
    // Port 2 pin 12 is the lens frame-sync strobe: a timer callback drives it low and high again
    // on consecutive writes, and the body talks to the lens about 150 us later without waiting
    // for ready. A pulse that short cannot be a lens reset, so the supplies alone start the lens.
    for firmware in ["xe2-411", "xe2s-111"] {
        let run = prepare(firmware, &[]).unwrap();
        let pins = &model(&run, "lens")["pins"];
        assert!(
            pins.get("reset").is_none_or(|reset| reset.is_null()),
            "{firmware}"
        );
        let sync = serde_json::json!({"port": 2, "pin": 12});
        assert!(
            pins.as_object()
                .unwrap()
                .values()
                .flat_map(|v| v.as_array().cloned().unwrap_or_else(|| vec![v.clone()]))
                .all(|pad| pad["pin"] != sync),
            "{firmware}"
        );
    }
}

#[test]
fn exr2_construction_declares_the_xe2s_still_chain() {
    let prepared = prepare("xe2s-111", &[]).unwrap();
    let readback = &model(&prepared, "peripheral_13_image_input")["memory_outputs"];
    for output in ["image_output_0", "image_output_1"] {
        assert_eq!(&model(&prepared, output)["memory_outputs"], readback);
    }
    let stream = &model(&prepared, "peripheral_29_warp")["stream"];
    assert_eq!(
        &model(&prepared, "peripheral_31_jpeg_encoder")["stream"],
        stream
    );
    let wires = &prepared.devices_value["wires"];
    assert_eq!(wires[readback.as_str().unwrap()], "memory-outputs");
    assert_eq!(wires[stream.as_str().unwrap()], "stream");
    for (name, line) in [
        ("peripheral_26_prefilter", 49),
        ("peripheral_27_raw_statistics", 50),
        ("peripheral_28_still_processor", 61),
        ("image_combination", 68),
    ] {
        assert_eq!(model(&prepared, name)["irq"]["line"], line, "{name}");
    }
    assert_eq!(
        model(&prepared, "peripheral_28_still_processor")["options"]["cfa"],
        model(&prepared, "peripheral_13_image_input")["options"]["cfa"]
    );
    // The shutter charge cam takes its travel from the attached part and is
    // released by comparator 0 (X-E2S card 46: pin 6 opens after its edge).
    let cam = model(&prepared, "acquisition_contacts");
    assert_eq!(cam["kind"], "contact-cam");
    assert_eq!(cam["options"]["initial_run_ticks"], 525_000);
    assert_eq!(cam["options"]["release_ticks"], 75_000);
    let release = cam["release"].as_str().unwrap();
    assert_eq!(
        model(&prepared, "peripheral_13_image_input")["comparator_outputs"][0],
        release
    );
    assert_eq!(wires[release], json!({"logic-level": false}));
    // X-E2S cards 62 (probe-only build, 0x2c) and 49 (full build, 0x0c): the
    // still-prep drive mode keeps sync and a source selection starts its frame
    // at once.
    let input = model(&prepared, "peripheral_13_image_input");
    assert_eq!(input["options"]["clock"]["gate_start_edges"], true);
    assert_eq!(
        input["sensor"]["controls"]["options"]["synced_modes"],
        json!([0x0c, 0x2c])
    );
}

#[test]
fn exr2_construction_declares_the_xe2_still_chain() {
    let prepared = prepare("xe2-411", &[]).unwrap();
    let readback = &model(&prepared, "peripheral_13_image_input")["memory_outputs"];
    for output in ["image_output_0", "image_output_1"] {
        assert_eq!(&model(&prepared, output)["memory_outputs"], readback);
    }
    let stream = &model(&prepared, "peripheral_29_warp")["stream"];
    assert_eq!(
        &model(&prepared, "peripheral_31_jpeg_encoder")["stream"],
        stream
    );
    let wires = &prepared.devices_value["wires"];
    assert_eq!(wires[readback.as_str().unwrap()], "memory-outputs");
    assert_eq!(wires[stream.as_str().unwrap()], "stream");
    for (name, line) in [
        ("peripheral_26_prefilter", 49),
        ("peripheral_27_raw_statistics", 50),
        ("peripheral_28_still_processor", 61),
        ("image_combination", 68),
    ] {
        assert_eq!(model(&prepared, name)["irq"]["line"], line, "{name}");
    }
    assert_eq!(
        model(&prepared, "peripheral_28_still_processor")["options"]["cfa"],
        model(&prepared, "peripheral_13_image_input")["options"]["cfa"]
    );
    // The X-E2 shares the X-E2S's shutter contacts, so its charge cam takes
    // the same attached part and is released by comparator 0.
    let cam = model(&prepared, "acquisition_contacts");
    assert_eq!(cam["kind"], "contact-cam");
    assert_eq!(cam["options"]["initial_run_ticks"], 525_000);
    assert_eq!(cam["options"]["release_ticks"], 75_000);
    let release = cam["release"].as_str().unwrap();
    assert_eq!(
        model(&prepared, "peripheral_13_image_input")["comparator_outputs"][0],
        release
    );
    assert_eq!(wires[release], json!({"logic-level": false}));
    // The still-prep drive mode 0x2c keeps sync, as on the X-E2S.
    let input = model(&prepared, "peripheral_13_image_input");
    assert_eq!(input["options"]["clock"]["gate_start_edges"], true);
    assert_eq!(
        input["sensor"]["controls"]["options"]["synced_modes"],
        json!([0x2c])
    );
}

#[test]
fn exr2_construction_answers_its_face_detector_with_declared_results() {
    for firmware in ["xe2-411", "xe2s-111"] {
        face_results(firmware);
    }
}

fn face_results(firmware: &str) {
    use fujimod_catalog_run_inputs::RunFaceResultProfile;
    let face = |profile: Option<RunFaceResultProfile>| {
        let mut resolved = ResolvedConfiguration::bundled(firmware).unwrap();
        resolved
            .configuration
            .preset
            .as_mut()
            .unwrap()
            .factory_options
            .face_result_profile = profile;
        model(&prepared(resolved).unwrap(), "face_detector").clone()
    };
    let passive = face(None);
    assert_eq!(passive["kind"], "face-detector");
    assert_eq!(passive["options"]["mode"], "configuration");
    assert!(passive["options"].get("results").is_none());
    assert_eq!(
        face(Some(RunFaceResultProfile::Empty))["options"]["results"],
        "empty"
    );
    let boxed = face(Some(RunFaceResultProfile::Box64x20));
    assert_eq!(
        (&boxed["kind"], &boxed["profile"]),
        (&json!("face-results"), &json!("box64x20"))
    );
}

#[test]
fn every_exr2_body_has_its_usb_endpoints_and_an_unplugged_hdmi_display() {
    let display = fujimod_catalog_configuration::bundled_asset("synthetic-hdmi-1080p60").unwrap();
    assert_eq!(display.len(), 256);
    for run in ["x70-110-rec", "xe2-411", "xe2s-111"] {
        let prepared = prepared(ResolvedConfiguration::bundled(run).unwrap()).unwrap();
        // The endpoint engine is hardware; the cable stays unplugged.
        let usb = model(&prepared, "usb");
        assert_eq!(usb["options"]["endpoints"]["packet_bytes"], 512, "{run}");
        assert!(usb["endpoints"]["irq"].is_object(), "{run}");
        assert_eq!(
            prepared.devices_value["wires"]["usb_cable"]["logic-level"], false,
            "{run}"
        );
        let sink = model(&prepared, "hdmisink");
        assert_eq!(sink["options"]["connected"], false, "{run}");
        assert_eq!(sink["options"]["edid"], json!(display), "{run}");
    }
    // The X-E2 bodies' active-low HDMI cable contact reads unplugged.
    for run in ["xe2-411", "xe2s-111"] {
        let prepared = prepared(ResolvedConfiguration::bundled(run).unwrap()).unwrap();
        let port0 = model(&prepared, "serial_gpio")["options"]["input_levels"][0]
            .as_u64()
            .unwrap();
        assert_ne!(port0 & 0b10, 0, "{run}");
    }
}

#[test]
fn exr2_construction_receives_the_declared_microphone_input() {
    use fujimod_catalog_run_inputs::RunAudioInputProfile;
    let audio = |profile: Option<RunAudioInputProfile>| {
        let mut resolved = ResolvedConfiguration::bundled("xe2s-111").unwrap();
        resolved
            .configuration
            .preset
            .as_mut()
            .unwrap()
            .factory_options
            .audio_input_profile = profile;
        model(&prepared(resolved).unwrap(), "serial_audio_transmitter").clone()
    };
    let stills = audio(None);
    assert_eq!(stills["kind"], "serial-audio-transmitter");
    let movie = audio(Some(RunAudioInputProfile::DeclaredSilentStereoPcm48000));
    assert_eq!(movie["kind"], "serial-audio-duplex");
    assert_eq!(movie["routes"], stills["routes"]);
    assert_eq!(movie["options"]["transmit"], stills["options"]);
    assert_eq!(movie["options"]["sinks"], json!([true, true]));
    assert_eq!(
        (
            &movie["options"]["receive"]["sample_rate"],
            &movie["options"]["receive"]["sample"]
        ),
        (&json!(48_000), &json!(0))
    );
}

#[test]
fn exr2_construction_keeps_a_declared_duplex_microphone_input() {
    use fujimod_catalog_run_inputs::RunAudioInputProfile;
    // The X100T catalog declares its audio channel as a duplex with a silent
    // receiver, so a movie run keeps that node as it is.
    let audio = |profile: Option<RunAudioInputProfile>| {
        let mut resolved = ResolvedConfiguration::bundled("x100t-111").unwrap();
        resolved
            .configuration
            .preset
            .as_mut()
            .unwrap()
            .factory_options
            .audio_input_profile = profile;
        model(&prepared(resolved).unwrap(), "serial_audio_duplex").clone()
    };
    let stills = audio(None);
    assert_eq!(stills["kind"], "serial-audio-duplex");
    let movie = audio(Some(RunAudioInputProfile::DeclaredSilentStereoPcm48000));
    assert_eq!(movie, stills);
}

#[test]
fn xe2s_still_raw_transfer_lasts_its_readout() {
    // X-E2S kit 65: a single still's RAW, latched at its phase-0 edge,
    // completed 13 ms after it. Stock enables the RAW interrupt about 10.8 ms
    // after that edge, so a shorter transfer completes unseen.
    let prepared = prepared(ResolvedConfiguration::bundled("xe2s-111").unwrap()).unwrap();
    assert_eq!(
        model(&prepared, "peripheral_13_image_input")["options"]["raw_dma_ticks"],
        153_600
    );
}

#[test]
fn exr2_construction_takes_declared_movie_readout_timings() {
    let mut resolved = ResolvedConfiguration::bundled("xe2s-111").unwrap();
    let options = &mut resolved
        .configuration
        .preset
        .as_mut()
        .unwrap()
        .factory_options;
    options.raw_readback_ticks = Some(100_000);
    options.image_work_data_ticks = None;
    let stills = prepared(resolved.clone()).unwrap();
    assert_eq!(
        model(&stills, "image_output_0")["options"]["clock"]["ticks"],
        400_000
    );
    resolved
        .configuration
        .preset
        .as_mut()
        .unwrap()
        .factory_options
        .image_work_data_ticks = Some(100_000);
    let timed = prepared(resolved).unwrap();
    assert_eq!(
        model(&timed, "peripheral_13_image_input")["options"]["readback_ticks"],
        100_000
    );
    for bank in ["image_output_0", "image_output_1"] {
        assert_eq!(model(&timed, bank)["options"]["clock"]["ticks"], 100_000);
        assert_eq!(
            model(&timed, bank)["options"]["still_clock"]["ticks"],
            400_000
        );
    }
}

/// A camera on a one-core synthetic board whose resources wire `usb_cable`
/// when `wired`.
fn cable_camera(wired: bool) -> Camera {
    let graph: factory::Graph = serde_json::from_value(json!({
        "processors":[{"model":"cortex-r5f","registers":[],"released":true,"mprofile":null,"rprofile":{"cp14_identity":21930,"tcm":{"btcm":{"bytes":4096,"reset":1879048193},"atcm":{"bytes":8192,"reset":4294934529u32}}}}],
        "ram":[{"base":0,"size":4096}],"dma_mappings":[],
        "mappings":[{"core":0,"address":0,"physical":0,"size":4096,"permissions":7}],
        "peripherals":[],"decoders":[],"instructions_per_tick":[24,1]
    }))
    .unwrap();
    let board = graph
        .build(
            factory::Options::new(fujimod_catalog_configuration::RunEngine::Unicorn),
            Bus::new(Mode::Strict),
            None,
        )
        .unwrap();
    let mut resources = fujimod_emulator_exr2_resources::Resources::default();
    if wired {
        resources.wires.insert(
            "usb_cable".into(),
            fujimod_emulator_exr2_resources::Wire::logic_level(false),
        );
        resources
            .users
            .insert("usb_cable".into(), Default::default());
    }
    Camera {
        session: Session {
            definition: json!({"fixture":"usb-cable"}),
            board,
            controls: None,
            contact_driver: None,
            initial_positions: Default::default(),
            resources,
            nodes: BTreeMap::new(),
            contacts: BTreeMap::new(),
            power_cycle: None,
            window_action: None,
            recording_frames: Default::default(),
        },
        read_limit: 4096,
        ticks_per_second: 1_000_000,
        quantum: 1000,
        #[cfg(all(feature = "xp5-startup", not(target_arch = "wasm32")))]
        xp5: None,
    }
}

#[test]
fn a_camera_plugs_its_usb_cable_through_the_wired_level_and_refuses_without_one() {
    let mut camera = cable_camera(true);
    camera.usb_cable(true).unwrap();
    assert!(
        camera
            .session
            .resources
            .logic_level("usb_cable")
            .unwrap()
            .high()
    );
    camera.usb_cable(false).unwrap();
    assert!(
        !camera
            .session
            .resources
            .logic_level("usb_cable")
            .unwrap()
            .high()
    );
    let refused = cable_camera(false).usb_cable(true).unwrap_err();
    assert!(refused.contains("no USB cable input"), "{refused}");
}
