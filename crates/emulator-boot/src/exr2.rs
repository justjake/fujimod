//! Catalog-driven EXR II plan assembly.
//!
//! A body's board exports its native construction: the node identities,
//! register windows, dependencies and model wiring, and each node's startup
//! options by node identity. This module joins them into the plan the EXR II
//! board builds. Body differences
//! stay in catalog data; no identity or device value is chosen here.

use fujimod_catalog::ResolvedSelection;
use fujimod_catalog::profiles::{BodyBoard, Radiometry};
use fujimod_catalog::reference::PartModel;
use fujimod_catalog_configuration::{Exr2RunScene, RunVirtualCard};
use fujimod_catalog_resolution::ResolvedConfiguration;
use fujimod_catalog_run_inputs::{RunAudioInputProfile, RunFaceResultProfile, RunSensorFrameClock};
use fujimod_emulator_exr2_plan::{BootEntry, Model, Plan};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The body's board, when it exports a native construction.
pub(super) fn construction_board(
    resolved: &ResolvedConfiguration,
) -> Option<&fujimod_catalog::profiles::BodyBoard> {
    resolved
        .board()
        .filter(|board| board.construction.is_some())
}

/// Whether the body's board exports a native construction.
pub(super) fn available(resolved: &ResolvedConfiguration) -> bool {
    construction_board(resolved).is_some()
}

/// The scene input, and the asset of its initial exposure, of a connected sensor.
pub(super) const SENSOR_FRAMES: &str = "capture_sensor";

/// Build the closed EXR II plan the body's board exports, with the initial
/// RGB exposure of its sensor scene input when the run connects the sensor.
pub(super) fn assemble(
    resolved: &ResolvedConfiguration,
    scene_input: &Exr2RunScene,
) -> Result<(Plan, Value, Value, Option<Vec<u8>>), String> {
    let configuration = &resolved.configuration;
    let selection = &resolved.reference;
    let preset = configuration.preset.as_ref();
    let virtual_card = preset.and_then(|preset| preset.virtual_card.as_ref());
    let board = construction_board(resolved).ok_or_else(|| {
        format!(
            "body {} board declares no exported native construction",
            selection.body.id
        )
    })?;
    let construction = board
        .construction
        .as_ref()
        .expect("construction_board checks the construction");
    let mut nodes = Vec::with_capacity(construction.nodes.len());
    for node in &construction.nodes {
        let mut model = serde_json::to_value(&node.model)
            .map_err(|error| format!("node {}: {error}", node.name))?;
        let kind = model.get("kind").cloned().unwrap_or(Value::Null);
        let kind_name = kind.as_str().unwrap_or_default();
        // A construction's `hardware` facts are part of the plan model's
        // startup options: the I2C node keeps its registers and parts there.
        let mut options = match model.get("hardware").cloned() {
            Some(hardware) => {
                model
                    .as_object_mut()
                    .ok_or_else(|| format!("node {} model is not an object", node.name))?
                    .remove("hardware");
                hardware
                    .as_object()
                    .cloned()
                    .ok_or_else(|| format!("node {} hardware is not an object", node.name))?
            }
            None => serde_json::Map::new(),
        };
        let mut configured = !options.is_empty();
        if let Some(inputs) = board.native_device_inputs.get(&node.name) {
            configured = true;
            let inputs = serde_json::to_value(inputs)
                .map_err(|error| format!("node {} inputs: {error}", node.name))?;
            if inputs.get("kind") != Some(&kind) {
                return Err(format!(
                    "node {} inputs select {} but its construction is {kind}",
                    node.name,
                    inputs.get("kind").unwrap_or(&Value::Null)
                ));
            }
            let inputs = inputs
                .as_object()
                .cloned()
                .ok_or_else(|| format!("node {} inputs are not an object", node.name))?;
            options.extend(inputs.into_iter().filter(|(key, _)| key != "kind"));
        }
        if configured {
            if Model::carries_options(kind_name) {
                model["options"] = Value::Object(options);
            } else if !options.is_empty() {
                return Err(format!(
                    "node {} inputs declare options but its {kind_name} model reads none",
                    node.name
                ));
            }
        }
        nodes.push(json!({
            "name": node.name,
            "boot_entries": node.boot_entries,
            "windows": node.windows,
            "dependencies": node.dependencies,
            "model": model,
        }));
    }
    for node in &mut nodes {
        if node["model"]["kind"] == "contact-cam" {
            node["model"]["options"] = contact_cam(selection, board)?;
        }
    }
    if let Some((options, wiring)) = super::x70::usb_endpoints(selection, board)? {
        let usb = node_named(&mut nodes, "usb", &selection.body.id)?;
        usb["model"]["options"]["endpoints"] = options;
        usb["model"]["endpoints"] = wiring;
    }
    for node in &mut nodes {
        if node["model"]["kind"] == "hdmi-sink" {
            super::x70::hdmi_display(&mut node["model"]["options"])?;
        }
    }
    // The HDMI cable is unplugged at power-on: its contacts read inactive.
    for connection in
        selection.body.connections.iter().filter(|connection| {
            connection.kind == fujimod_catalog::reference::ConnectionKind::Hdmi
        })
    {
        for signal in &connection.signals {
            if let fujimod_catalog::reference::ConnectionSignal::Gpio {
                port,
                pin,
                active_level,
            } = signal
            {
                set_contact_level(&mut nodes, (*port, *pin), false, *active_level)?;
            }
        }
    }
    if let Some(card) = virtual_card {
        let high_speed = preset.and_then(|preset| preset.factory_options.sd_card_profile.clone())
            == Some(
                fujimod_catalog_run_inputs::RunSdCardProfile::DeclaredBlankSdhcHighSpeedUnmeasured,
            );
        card_node(selection, card, high_speed, &mut nodes)?;
    }
    let mut wires = serde_json::to_value(&construction.wires)
        .map_err(|error| format!("body {} board wires: {error}", selection.body.id))?
        .as_object()
        .cloned()
        .ok_or_else(|| "construction wires are not an object".to_string())?;

    let mut names = BTreeSet::new();
    for node in &nodes {
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("run {} plan node has no name", configuration.id))?;
        if !names.insert(name.to_owned()) {
            return Err(format!(
                "run {} construction repeats node {name}",
                configuration.id
            ));
        }
    }

    if let Some(profile) =
        preset.and_then(|preset| preset.factory_options.face_result_profile.as_ref())
    {
        declare_face_results(&mut nodes, profile);
    }
    if let Some(ticks) = preset.and_then(|preset| preset.factory_options.image_work_data_ticks) {
        // The run's output DMA latency replaces the body's, as on the X70.
        for node in nodes
            .iter_mut()
            .filter(|node| node["model"]["kind"] == "output-channel")
        {
            // The declared ticks time continuous live-view frames. A still's
            // one-shot readout keeps the body's latency, which stock waits for
            // before it programs the still pipeline.
            node["model"]["options"]["still_clock"] = node["model"]["options"]["clock"].clone();
            node["model"]["options"]["clock"] = json!({"kind": "fixed", "ticks": ticks});
        }
    }
    if let Some(ticks) = preset.and_then(|preset| preset.factory_options.raw_readback_ticks) {
        if ticks == 0 {
            return Err("RAW readback requires positive virtual transfer ticks".into());
        }
        node_named(&mut nodes, "image-input", &selection.body.id)?["model"]["options"]["readback_ticks"] =
            json!(ticks);
    }
    if let Some(ticks) = preset.and_then(|preset| preset.factory_options.display_frame_ticks) {
        // The run's display period replaces the body's declared one, as on the X70.
        node_named(&mut nodes, "display-timing", &selection.body.id)?["model"]["options"]["frame_ticks"] =
            json!(ticks);
    }
    if let Some(profile) =
        preset.and_then(|preset| preset.factory_options.audio_input_profile.as_ref())
    {
        declare_audio_input(&mut nodes, profile, &selection.body.id)?;
    }
    let browser = configuration.browser_camera.is_some();
    let sensor_clock = preset.and_then(|preset| preset.factory_options.sensor_frame_clock.as_ref());
    let initial_rgb = match sensor_clock {
        Some(clock) => Some(connect_sensor(selection, board, clock, &mut nodes)?),
        None => None,
    };
    if browser || initial_rgb.is_some() {
        wires.insert("sensor_exposure".into(), json!("exposure"));
        wires.insert("sensor_frame_period".into(), json!("frame-period"));
        wires.insert("sensor_statistics_grid".into(), json!("image-grid"));
    }
    if initial_rgb.is_some() {
        wires.insert("lens_aperture".into(), json!("aperture"));
    }
    let plan_value = json!({
        "schema": 1,
        "boot_entry": "rom",
        "wires": wires,
        "nodes": nodes,
    });
    let plan: Plan = serde_json::from_value(plan_value.clone())
        .map_err(|error| format!("body {} plan: {error}", selection.body.id))?;
    plan.validate()?;
    debug_assert!(matches!(plan.boot_entry, BootEntry::Rom));

    let mut scene_value = scene(selection, scene_input)?;
    if virtual_card.is_some() {
        scene_value["files"] = json!({"virtual_card_files": {}});
    }
    if initial_rgb.is_some() {
        // The scene's white pixel has the body's declared scene luminance
        // (the radiometry the body was calibrated against), not daylight.
        let white_luminance = board
            .imaging
            .as_ref()
            .and_then(|imaging| imaging.capture_color.as_ref())
            .and_then(|color| color.radiometry.as_ref())
            .map(|radiometry| radiometry.white_luminance);
        scene_value["sensors"] = json!({SENSOR_FRAMES: {
            "width": 1, "height": 1, "pixels": "rgb24", "asset": SENSOR_FRAMES,
            "white_luminance": white_luminance}});
    }
    Ok((plan, plan_value, scene_value, initial_rgb))
}

/// Connect the body's declared sensor to the construction's image input and
/// live view: an xtrans16 exposure model fed by the scene's sensor input, with
/// its frame clock, statistics grid and shutter outputs wired. Every value is
/// the board's declared imaging facts. Returns the sensor's initial exposure.
fn connect_sensor(
    selection: &ResolvedSelection,
    board: &BodyBoard,
    clock: &RunSensorFrameClock,
    nodes: &mut [Value],
) -> Result<Vec<u8>, String> {
    let body = &selection.body.id;
    let imaging = board.imaging.as_ref();
    let capture = imaging
        .and_then(|imaging| imaging.sensor_capture.as_ref())
        .ok_or_else(|| format!("body {body} declares no sensor capture geometry"))?;
    let color = imaging
        .and_then(|imaging| imaging.capture_color.as_ref())
        .ok_or_else(|| format!("body {body} declares no capture color"))?;
    let radiometry = color
        .radiometry
        .as_ref()
        .ok_or_else(|| format!("body {body} capture color declares no radiometry"))?;
    // The command-window preview field is a fact of the attached sensor part.
    let preview_field = selection
        .body
        .sensor
        .as_ref()
        .and_then(|sensor| {
            selection
                .parts
                .iter()
                .find(|part| part.id == sensor.part_id)
        })
        .and_then(|part| match &part.model {
            PartModel::ImageSensor { radiometry, .. } => radiometry.as_ref(),
            _ => None,
        })
        .and_then(|radiometry| radiometry.preview_field);
    let input = node_named(nodes, "image-input", body)?;
    let input_name = input["name"].clone();
    let model = &mut input["model"];
    if let RunSensorFrameClock::Sensor = clock {
        model["options"]["clock"]
            .as_object_mut()
            .ok_or_else(|| {
                format!("body {body} image input has no phase clock for a sensor clock")
            })?
            .insert("source".into(), json!({"kind": "sensor"}));
    }
    model["options"]["sensor_period_ticks"] = json!(capture.period_ticks);
    model["options"]["raw_dma_ticks"] = json!(capture.dma_ticks);
    model["shutter_output"] = json!(radiometry.shutter_output);
    model["frame_period"] = json!("sensor_frame_period");
    model["statistics_grid"] = json!("sensor_statistics_grid");
    model["sensor"] = json!({
        "frames": SENSOR_FRAMES,
        "options": {
            "width": capture.width,
            "height": capture.height,
            "image_area": color.sensor_image_area,
            "cfa": color.sensor_cfa,
            "black": color.black,
            "full_scale": color.full_scale,
            "reference_white": color.reference_white,
        },
        "controls": {
            "kind": "xtrans16",
            "options": {
                "pixel_clock_hz": radiometry.pixel_clock_hz,
                "mode_change_frames": radiometry.mode_change_frames,
                "synced_modes": radiometry.synced_modes,
                "preview_field": preview_field,
                "shutter": radiometry.shutter,
                "curtains": radiometry.curtains,
                "rolling_references": radiometry.rolling_references,
            },
            "calibration": calibration(color.full_scale, &color.reference_white, &color.sensor_cfa,
                                       radiometry, false),
            "exposure": "sensor_exposure",
            "aperture": "lens_aperture",
            "projection": radiometry.projection,
            "frame_clock": {
                "output": "sensor_frame_period",
                "ticks_per_second": radiometry.ticks_per_second,
            },
        },
    });
    let parameters = node_named(nodes, "parameters", body)?["model"]["bank"].clone();
    let live = node_named(nodes, "external-frames", body)?;
    let dependencies = live["dependencies"]
        .as_array_mut()
        .ok_or_else(|| format!("body {body} live view declares no dependencies"))?;
    if !dependencies.contains(&input_name) {
        dependencies.push(input_name);
    }
    let live = &mut live["model"];
    live["sensor_clock"] = json!(SENSOR_FRAMES);
    live["frame_period"] = Value::Null;
    live["radiometric"] = json!({
        "frames": SENSOR_FRAMES,
        "exposure": "sensor_exposure",
        "aperture": "lens_aperture",
        "parameters": parameters,
        "calibration": calibration(color.full_scale, &color.reference_white, &color.sensor_cfa,
                                   radiometry, true),
        "projection": radiometry.projection,
    });
    for node in nodes.iter_mut() {
        if node["model"]["kind"] == "statistics" {
            node["model"]["grid"] = json!("sensor_statistics_grid");
        }
    }
    color
        .initial_rgb
        .iter()
        .map(|value| {
            u8::try_from(*value).map_err(|_| format!("body {body} initial RGB exceeds a byte"))
        })
        .collect()
}

/// The travel, pads and reset position of the body's one attached contact cam.
fn contact_cam(selection: &ResolvedSelection, board: &BodyBoard) -> Result<Value, String> {
    let body = &selection.body.id;
    let ids = board
        .attachments
        .as_ref()
        .and_then(|attachments| attachments.contact_cams.as_deref())
        .unwrap_or_default();
    let [id] = ids else {
        return Err(format!(
            "body {body} constructs a contact cam but attaches {} cams",
            ids.len()
        ));
    };
    let part = selection
        .parts
        .iter()
        .find(|part| &part.id == id)
        .ok_or_else(|| format!("body {body} contact cam {id} is not a selected part"))?;
    let PartModel::ContactCam {
        run_drive,
        hold_drives,
        release_drives,
        positions,
        latch_overrun_ticks,
        release_ticks,
    } = &part.model
    else {
        return Err(format!("part {id} is not a contact cam"));
    };
    let attachment = part
        .attachment
        .as_ref()
        .ok_or_else(|| format!("contact cam {id} declares no attachment"))?;
    Ok(json!({
        "drive": attachment.drive_pins,
        "contacts": attachment.contact_pins,
        "run_drive": run_drive,
        "hold_drives": hold_drives,
        "release_drives": release_drives,
        "positions": positions,
        "initial_run_ticks": attachment.initial_position,
        "latch_overrun_ticks": latch_overrun_ticks,
        "release_ticks": release_ticks,
    }))
}

/// Answer the body's face detector with the run's declared external results.
/// A configuration-mode detector completes its own ordered requests with empty
/// results; any other declared result replaces the detector bank. A
/// construction that models no face detector has no request to answer.
fn declare_face_results(nodes: &mut [Value], profile: &RunFaceResultProfile) {
    let Some(node) = nodes
        .iter_mut()
        .find(|node| node["model"]["kind"] == "face-detector")
    else {
        return;
    };
    let model = &mut node["model"];
    if *profile == RunFaceResultProfile::Empty && model["options"]["mode"] == "configuration" {
        model["options"]["results"] = json!(profile);
    } else {
        *model = json!({"kind": "face-results", "profile": profile, "routes": model["routes"]});
    }
}

/// A run's declared microphone input turns the body's audio transmitter into
/// a duplex channel whose receiver delivers that input at the given rate.
fn declare_audio_input(
    nodes: &mut [Value],
    profile: &RunAudioInputProfile,
    body: &str,
) -> Result<(), String> {
    // A body whose catalog already declares the duplex channel (the X100T,
    // with its silent 48 kHz receiver in native_device_inputs) has the input
    // the run asks for; only a transmit-only body is converted.
    let kind = |node: &Value, kind: &str| node["model"]["kind"] == kind;
    if !nodes
        .iter()
        .any(|node| kind(node, "serial-audio-transmitter"))
        && nodes
            .iter()
            .filter(|node| kind(node, "serial-audio-duplex"))
            .count()
            == 1
    {
        return Ok(());
    }
    let model = &mut node_named(nodes, "serial-audio-transmitter", body)?["model"];
    let transmit = model["options"].clone();
    let sinks: Vec<bool> = model["sinks"]
        .as_array()
        .ok_or_else(|| format!("body {body} audio transmitter declares no sinks"))?
        .iter()
        .map(|sink| sink["connected"] == true)
        .collect();
    let (sample_rate, sample) = match profile {
        RunAudioInputProfile::DeclaredSilentStereoPcm48000 => (48_000, 0),
    };
    *model = json!({"kind": "serial-audio-duplex", "routes": model["routes"], "options": {
        "receive": {"ram_bytes": transmit["ram_bytes"],
            "max_transfer_bytes": transmit["max_transfer_bytes"],
            "ticks_per_second": 12_000_000, "sample_rate": sample_rate, "sample": sample},
        "transmit": transmit, "sinks": sinks}});
    Ok(())
}

/// The one construction node of a model kind.
fn node_named<'a>(nodes: &'a mut [Value], kind: &str, body: &str) -> Result<&'a mut Value, String> {
    let mut matching = nodes
        .iter_mut()
        .filter(|node| node["model"]["kind"] == kind);
    match (matching.next(), matching.next()) {
        (Some(node), None) => Ok(node),
        _ => Err(format!(
            "body {body} construction needs exactly one {kind} node"
        )),
    }
}

/// The radiometric calibration of the still readout or, when the body
/// declares one, the separately calibrated live-view path.
fn calibration(
    full_scale: u64,
    reference_white: &[u64],
    cfa: &[u64],
    radiometry: &Radiometry,
    live: bool,
) -> Value {
    let (reference_white, saturation) = match radiometry.live_view.as_ref().filter(|_| live) {
        Some(live) => (live.reference_white.as_slice(), live.saturation_lux_seconds),
        None => (reference_white, radiometry.saturation_lux_seconds),
    };
    let weights: Vec<usize> = (0..3)
        .map(|color| cfa.iter().filter(|&&c| c == color).count())
        .collect();
    json!({
        "full_scale": full_scale,
        "reference_white": reference_white,
        "saturation_lux_seconds": saturation,
        "color_sample_weights": weights,
    })
}

/// The host of the body's card slot with the run's virtual card: the card
/// bridge on the SATA link when the body declares one, otherwise the SDHC
/// card host.
fn card_node(
    selection: &ResolvedSelection,
    card: &RunVirtualCard,
    high_speed: bool,
    nodes: &mut Vec<Value>,
) -> Result<(), String> {
    let slot = selection
        .body
        .card_slot
        .as_ref()
        .ok_or_else(|| format!("body {} declares no card slot", selection.body.id))?;
    let (detect, present_high) = card_contact(selection, &slot.detect_connection_id)?;
    let (protect, protected_high) = card_contact(selection, &slot.write_protect_connection_id)?;
    let present = true;
    let protected = false;
    let medium = json!({
        "kind": "formatted",
        "options": {
            "sectors": card.sectors,
            "max_dirty_sectors": 1 << 20,
            "label": card.label,
            "partition_start": card.partition_start,
            "sectors_per_cluster": card.sectors_per_cluster,
        },
        "files": "virtual_card_files",
    });
    let pins = json!({
        "gpio": "serial_gpio",
        "detect": {"port": detect.0, "pin": detect.1},
        "present_high": present_high,
        "protect": {"port": protect.0, "pin": protect.1},
        "protected_high": protected_high,
    });
    // A body whose slot sits behind a card bridge on its SATA link serves
    // the card there. Its SD host stays on the board with an empty slot: the
    // boot ROM drives the SD host at every power-on, and no card answers it.
    if let Some(bridge) = nodes.iter_mut().find(|node| {
        node["model"]["kind"] == "sata-host" && node["model"]["options"]["card_bridge"].is_object()
    }) {
        let model = &mut bridge["model"];
        model["card"] = medium;
        model["pins"] = pins;
        model["present"] = json!(present);
        model["protected"] = json!(protected);
        let dependencies = bridge["dependencies"]
            .as_array_mut()
            .ok_or("the SATA host node declares no dependency list")?;
        if !dependencies.iter().any(|name| name == "serial_gpio") {
            dependencies.push(json!("serial_gpio"));
        }
        set_contact_level(nodes, detect, present, present_high)?;
        set_contact_level(nodes, protect, protected, protected_high)?;
        let empty = json!({
            "kind": "blank",
            "options": {"sectors": EMPTY_SD_SLOT_SECTORS, "max_dirty_sectors": 1},
        });
        let host = sd_host_node(selection, high_speed, empty, Value::Null, false)?;
        nodes.retain(|node| node.get("name").and_then(Value::as_str) != Some("sd_clocks"));
        nodes.push(host);
        return Ok(());
    }
    let host = sd_host_node(selection, high_speed, medium, pins, present)?;
    set_contact_level(nodes, detect, present, present_high)?;
    set_contact_level(nodes, protect, protected, protected_high)?;
    nodes.retain(|node| node.get("name").and_then(Value::as_str) != Some("sd_clocks"));
    nodes.push(host);
    Ok(())
}

/// Sectors of the medium an empty SD host slot holds (2 GiB), never presented.
const EMPTY_SD_SLOT_SECTORS: u32 = 0x40_0000;

/// The SDHC card host node holding `card` in its slot. It replaces any
/// clock-only node: it owns the SDHCI clock and reset windows.
fn sd_host_node(
    selection: &ResolvedSelection,
    high_speed: bool,
    card: Value,
    pins: Value,
    present: bool,
) -> Result<Value, String> {
    let windows = ["sdhci-card-0", "sdhci-card-2", "sdhci-card-1"]
        .iter()
        .map(|id| {
            let block = soc_block(selection, id)?;
            Ok(json!({"base": block.base, "size": block.size}))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let host = soc_block(selection, "sdhci-card-0")?;
    let interrupt = host
        .interrupts
        .iter()
        .find(|interrupt| interrupt.output == "host")
        .ok_or_else(|| format!("SoC {} card host has no interrupt", selection.soc.id))?;
    let core = interrupt
        .core
        .as_ref()
        .ok_or_else(|| format!("SoC {} card host interrupt names no core", selection.soc.id))?;
    let core = selection
        .soc
        .processors
        .iter()
        .position(|processor| &processor.id == core)
        .ok_or_else(|| format!("SoC {} has no processor core {core}", selection.soc.id))?;
    Ok(json!({
        "name": "sd",
        "boot_entries": ["rom", "loader"],
        "windows": windows,
        "dependencies": ["serial_gpio"],
        "model": {
            "kind": "sd-host",
            "options": {
                "base": host.base,
                "protocol": "sdhc",
                "transfer_ticks": 100,
                "clock_ticks": 2,
                "rca": 4660,
                "ram_bytes": selection.body.dram_bytes,
                "high_speed": high_speed,
            },
            "card": card,
            "pins": pins,
            "present": present,
            "protected": false,
            "irq": {"Core": {"core": core, "line": interrupt.line}},
        },
    }))
}

/// Set one body contact's reset pad level in the constructed GPIO model.
fn set_contact_level(
    nodes: &mut [Value],
    (port, pin): (u8, u8),
    asserted: bool,
    active_high: bool,
) -> Result<(), String> {
    let node = nodes
        .iter_mut()
        .find(|node| node.get("name").and_then(Value::as_str) == Some("serial_gpio"))
        .ok_or("a body contact needs the body's serial GPIO node")?;
    let levels = node["model"]["options"]["input_levels"]
        .as_array_mut()
        .ok_or("the serial GPIO node declares no input levels")?;
    let word = levels
        .get_mut(usize::from(port))
        .ok_or("a body contact names a port outside the GPIO input levels")?;
    let mut value = u32::try_from(word.as_u64().unwrap_or(0))
        .map_err(|_| "the GPIO input level exceeds one port word")?;
    if asserted == active_high {
        value |= 1 << pin;
    } else {
        value &= !(1 << pin);
    }
    *word = json!(value);
    Ok(())
}

fn soc_block<'a>(
    selection: &'a ResolvedSelection,
    id: &str,
) -> Result<&'a fujimod_catalog::reference::SocBlock, String> {
    selection
        .soc
        .blocks
        .iter()
        .find(|block| block.id == id)
        .ok_or_else(|| format!("SoC {} has no block {id}", selection.soc.id))
}

/// One GPIO contact of a card slot connection and its active level.
fn card_contact(selection: &ResolvedSelection, id: &str) -> Result<((u8, u8), bool), String> {
    let connection = selection
        .body
        .connections
        .iter()
        .find(|connection| connection.id == id)
        .ok_or_else(|| format!("body {} has no connection {id}", selection.body.id))?;
    match connection.signals.as_slice() {
        [
            fujimod_catalog::reference::ConnectionSignal::Gpio {
                port,
                pin,
                active_level,
            },
        ] => Ok(((*port, *pin), *active_level)),
        _ => Err(format!(
            "card contact {id} must declare exactly one GPIO signal"
        )),
    }
}

/// The declared scene: its images, statistics spans and NAND medium.
pub(super) fn scene(selection: &ResolvedSelection, scene: &Exr2RunScene) -> Result<Value, String> {
    let nand = selection
        .body
        .nand
        .ok_or_else(|| format!("body {} declares no NAND geometry", selection.body.id))?;
    let image = &scene.images.live_image;
    let statistics = scene
        .statistics
        .live_statistics
        .iter()
        .map(|span| json!({"destination":span.destination,"offset":span.offset,"asset":span.asset}))
        .collect::<Vec<_>>();
    Ok(json!({
        "images": { "live_image": {
            "width": image.width,
            "height": image.height,
            "stride": image.stride,
            "asset": image.asset,
        }},
        "statistics": { "live_statistics": statistics },
        "nands": { "nand": {
            "kind": "raw",
            "options": {
                "bytes": nand.bytes,
                "page_bytes": nand.page_bytes,
                "pages_per_block": nand.pages_per_block,
                "spare_bytes": nand.spare_bytes,
            },
            "base": "nand_base",
            "overlays": [],
            "spare": [],
        }},
    }))
}
