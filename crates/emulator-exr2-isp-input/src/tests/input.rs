use crate::*;
use fujimod_emulator_devices::Device;
use fujimod_emulator_devices::exr2::irq_routes::Irq;
use fujimod_emulator_devices::test_host::*;
use fujimod_emulator_exr2_isp_output::output::{self, OutputChannel};
use fujimod_emulator_imaging::exr2_isp::*;

#[test]
fn raw_readback_keeps_neutral_light_across_sensor_window_origins() {
    use fujimod_emulator_image_processing::raw::Cfa;
    let layout: Vec<u8> = (0..36).map(|i| ((i / 6 + i % 6) % 3) as u8).collect();
    let sensor = Cfa::new(layout.clone()).unwrap();
    let mut reference = None;
    // `image_origin` attaches a sensor whose image area starts there; the input
    // pattern is then the sensor pattern viewed at that origin, as the boot
    // recipe derives it for an X70 (image area top 62).
    for (left, top, captured_origin, image_origin) in [
        (0, 0, false, None),
        (0, 62, false, None),
        (4, 4, false, None),
        (0, 0, true, None),
        (0, 62, true, None),
        (4, 4, true, None),
        (0, 62, true, Some([0, 62])),
        (0, 64, true, Some([0, 62])),
        (6, 62, true, Some([0, 62])),
    ] {
        let mut h = TestHost::new();
        let outputs: fujimod_emulator_imaging::exr2_isp::memory_outputs::MemoryOutputHandle =
            Default::default();
        outputs
            .lock()
            .unwrap()
            .configure(
                0,
                Some(dma::Raster {
                    address: 0x9000,
                    width: 6,
                    height: 6,
                    pitch: 12,
                }),
            )
            .unwrap();
        for y in 0..6 {
            for x in 0..6 {
                let value = [100u16, 200, 400][sensor.color(left + x, top + y)];
                let at = 0x8000 + (y * 6 + x) * 2;
                h.ram[at..at + 2].copy_from_slice(&value.to_le_bytes());
            }
        }
        let bank: parameters::ParameterHandle = Default::default();
        let mut words = film_words();
        words[0x200 / 4] = 1024 | (512 << 16);
        words[0x204 / 4] = 256;
        bank.lock().unwrap().words[..words.len()].copy_from_slice(&words);
        let mut wiring = input_wiring();
        wiring.parameters = Some(bank);
        wiring.memory_outputs = Some(outputs.clone());
        let mut options = input_options();
        options.cfa = Some(layout.clone());
        if let Some([image_left, image_top]) = image_origin {
            use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
            use std::sync::{Arc, Mutex};
            options.cfa = Some(
                (0..36)
                    .map(|i| sensor.color(image_left + i % 6, image_top + i / 6) as u8)
                    .collect(),
            );
            let frames = Arc::new(Mutex::new(SensorFrames::new(
                Frame::new(2, 1, FramePixels::Raw16(vec![100, 200])).unwrap(),
            )));
            wiring.sensor = Some(
                fujimod_emulator_parts_sensor::sensor::Sensor::new(
                    fujimod_emulator_parts_sensor::sensor::Options {
                        width: 12,
                        height: 80,
                        image_area: [image_left, image_top, 12, 12],
                        cfa: layout.clone(),
                        black: 0,
                        full_scale: 4095,
                        reference_white: [256; 3],
                    },
                    frames,
                )
                .unwrap(),
            );
        }
        let mut device = ImageInput::new(options, wiring).unwrap();
        if captured_origin {
            let mut captured = device.save();
            captured[0]["raw_origins"] = serde_json::json!({"32768": [left, top]});
            device.restore(&captured).unwrap();
        }
        for (offset, value) in [
            (4, u32::from(!captured_origin)),
            (0x14, (left as u32) << 16 | 5),
            (0x18, (top as u32) << 16 | 5),
            (0x358, 0x8000),
            (0x35c, 1),
            (0x394, 0x1000000),
            (0x398, 6 << 16),
            (0x39c, 0x40000),
            (0x3a0, 6),
            (0x3a4, 12),
            (0x3a8, 0x40008000),
            (0x3ac, 0xc003),
            (0x3b8, 0xfb000000),
            (0x390, 1),
        ] {
            write(&mut device, &mut h, 0xfff10000 + offset, value);
        }
        h.now = 7;
        assert!(
            outputs.lock().unwrap().transfers[0]
                .write(&mut h.cx())
                .unwrap()
        );
        let pixels = h.ram[0x9000..0x9000 + 72].to_vec();
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] > 0 && p[0] < 255 && p[0] == p[1] && p[2..] == [128, 128])
        );
        if let Some(expected) = &reference {
            assert_eq!(&pixels, expected);
        } else {
            reference = Some(pixels);
        }
    }
}
fn input_options() -> fujimod_emulator_imaging::exr2_isp::options::input::Options {
    fujimod_emulator_imaging::exr2_isp::options::input::Options {
        reset_ticks: 2,
        command_ticks: 3,
        phase_ticks: 2,
        command: Some(fujimod_emulator_imaging::exr2_isp::options::input::Command::PackedWords),
        command_controls: vec![0],
        phase_ack: fujimod_emulator_imaging::exr2_isp::options::input::PhaseAck::Enabled,
        clock: None,
        sensor_period_ticks: None,
        raw_dma_ticks: 5,
        readback_ticks: 7,
        cfa: Some(cfa()),
    }
}
fn input_wiring() -> input::Wiring {
    input::Wiring {
        frame_period: None,
        statistics_grid: None,

        phase_irqs: [
            Irq { core: 0, line: 39 },
            Irq { core: 1, line: 41 },
            Irq { core: 0, line: 40 },
        ],
        raw_irq: Irq { core: 0, line: 36 },
        readback_irq: Irq { core: 0, line: 38 },
        shutter_output: None,
        sensor: None,
        parameters: None,
        memory_outputs: None,
        edges: Default::default(),
        comparator_outputs: Default::default(),
        start_tick: 0,
    }
}
#[test]
fn source_selection_reads_bits_1_and_9_exchanged_while_selected() {
    // Measured on an X-E2S: with bit 16 set,
    // 0x10002 read 0x10200 and 0x10003 read 0x10201; 0 and 1 read back as written.
    let mut h = TestHost::new();
    let mut d = ImageInput::new(input_options(), input_wiring()).unwrap();
    for (v, r) in [
        (0, 0),
        (1, 1),
        (0x10002, 0x10200),
        (0x10003, 0x10201),
        (0x10201, 0x10003),
    ] {
        write(&mut d, &mut h, 0xfff1038c, v);
        assert_eq!(read(&mut d, &mut h, 0xfff1038c), r, "{v:#x}");
    }
}
#[test]
fn the_enable_bit_alone_clocks_the_primary_source() {
    // Measured on an X-E2S: stock writes 0x1 then 0x10003 when its frame callbacks
    // register; the first group's callbacks need frames while only bit 0 is set.
    let mut h = TestHost::new();
    let mut o = input_options();
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Periodic {
            period_ticks: 10,
            first_delay_ticks: None,
        },
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, input_wiring()).unwrap();
    for (o, v) in [(0x48, 1), (0x38c, 0x2)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(0), None);
    write(&mut d, &mut h, 0xfff1038c, 1);
    assert_eq!(d.next_deadline(0), Some(10));
    advance(&mut d, &mut h, 10);
    assert_eq!(h.irqs, [(0, 39), (0, 40)]);
}
#[test]
fn input_reset_phase_and_arbitrary_relocated_command() {
    let mut h = TestHost::new();
    let mut d = ImageInput::new(input_options(), input_wiring()).unwrap();
    write(&mut d, &mut h, 0xfff10000, 0);
    advance(&mut d, &mut h, 1);
    assert_eq!(read(&mut d, &mut h, 0xfff10000), 0);
    advance(&mut d, &mut h, 2);
    assert_eq!(read(&mut d, &mut h, 0xfff10000), 1);
    for (o, v) in [(0x13c, 1), (0xc4, 3), (0xc4, 2)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    advance(&mut d, &mut h, 3);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 2);
    advance(&mut d, &mut h, 4);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 3);
    // Three-byte words have five ignored gap bytes, unlike opcode81 writes.
    h.ram[0x8a00..0x8a08].copy_from_slice(&[0xe7, 0x12, 0x34, 0xa5, 1, 2, 3, 4]);
    for (o, v) in [
        (0x170, 0x101000),
        (0x174, 0x8a00),
        (0x15c, 7),
        (0x9c, 2),
        (0x154, 0x10001),
        (0x94, 1),
    ] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    h.ram[0x8a00] = 0;
    advance(&mut d, &mut h, 6);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 1);
    advance(&mut d, &mut h, 7);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 0);
    assert!(h.irqs.is_empty());
}

#[test]
fn clearing_command_start_stops_the_transmitter_and_allows_rearm() {
    let mut h = TestHost::new();
    let mut d = ImageInput::new(input_options(), input_wiring()).unwrap();
    h.ram[0x8a00..0x8a08].copy_from_slice(&[0xe7, 0x12, 0x34, 0, 0, 0, 0, 0]);
    for (o, v) in [
        (0x170, 0x101000),
        (0x174, 0x8a00),
        (0x15c, 7),
        (0x9c, 2),
        (0x154, 0x10001),
        (0x94, 1),
    ] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(0), Some(3));
    advance(&mut d, &mut h, 1);
    write(&mut d, &mut h, 0xfff10094, 0);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 0);
    assert_eq!(d.next_deadline(1), None);
    // The stopped channel disarms and reports its idle DMA status.
    write(&mut d, &mut h, 0xfff10154, 0);
    assert_eq!(read(&mut d, &mut h, 0xfff10160), 0);
    for (o, v) in [(0x154, 0x10001), (0x94, 1)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(1), Some(4));
    advance(&mut d, &mut h, 4);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 0);
    assert!(h.irqs.is_empty());
}

/// X-E2S 1.11, first internal-flash boot after the SD boot v2 automatic
/// install (stock routine 0x123bde0, START at 0x921eb8): a second task ran
/// the command routine while the first held the channel, so it set START with
/// nothing armed, either before the first task armed or after its command
/// went out with the channel still enabled.
#[test]
fn command_start_with_nothing_armed_sends_nothing() {
    let mut h = TestHost::new();
    let mut d = ImageInput::new(input_options(), input_wiring()).unwrap();
    write(&mut d, &mut h, 0xfff10094, 1);
    assert_eq!(d.next_deadline(0), Some(3));
    advance(&mut d, &mut h, 3);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 0);
    h.ram[0x8a00..0x8a08].copy_from_slice(&[0xe7, 0x12, 0x34, 0, 0, 0, 0, 0]);
    for (o, v) in [
        (0x170, 0x101000),
        (0x174, 0x8a00),
        (0x15c, 7),
        (0x9c, 2),
        (0x154, 0x10001),
        (0x94, 1),
    ] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(3), Some(6));
    advance(&mut d, &mut h, 6);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 0);
    // The channel stays enabled after its command went out; another START
    // finds nothing armed and completes without a transfer.
    write(&mut d, &mut h, 0xfff10094, 1);
    assert_eq!(d.next_deadline(6), Some(9));
    advance(&mut d, &mut h, 9);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 0);
    assert!(h.irqs.is_empty());
}

#[test]
fn packed_opcode_writes_still_refuse_nonzero_padding() {
    let mut h = TestHost::new();
    let mut options = input_options();
    options.command =
        Some(fujimod_emulator_imaging::exr2_isp::options::input::Command::PackedWrites);
    let mut d = ImageInput::new(options, input_wiring()).unwrap();
    h.ram[0x8a00..0x8a08].copy_from_slice(&[0x81, 0x12, 0x34, 0xa5, 0, 0, 0, 0]);
    for (o, v) in [(0x170, 0x101000), (0x174, 0x8a00), (0x15c, 7), (0x9c, 2)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    let mut cx = h.cx();
    d.write(&mut cx, 0xfff10154, 4, 0x10001);
    assert_eq!(
        cx.refusal(),
        Some("input command opcode/padding is unsupported")
    );
    assert_eq!(d.next_deadline(0), None);
    assert!(h.irqs.is_empty());
}
#[test]
fn phase_clock_coalesces_irqs_but_preserves_physical_edges() {
    let mut h = TestHost::new();
    let mut o = input_options();
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Periodic {
            period_ticks: 10,
            first_delay_ticks: None,
        },
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let w = input_wiring();
    let edges = w.edges.clone();
    let mut d = ImageInput::new(o, w).unwrap();
    assert_eq!(d.next_deadline(0), None);
    for (o, v) in [(0x48, 1), (0x38c, 0x10003)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(0), Some(10));
    advance(&mut d, &mut h, 9);
    assert!(h.irqs.is_empty());
    advance(&mut d, &mut h, 10);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (0, 40)]);
    assert_eq!(edges.lock().unwrap()[0].unwrap().tick, 10);
    advance(&mut d, &mut h, 30);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (0, 40), (0, 40)]);
    assert_eq!(
        edges.lock().unwrap()[0],
        Some(fujimod_emulator_imaging::scene::FrameEdge { index: 3, tick: 30 })
    );
    write(&mut d, &mut h, 0xfff10388, 1);
    advance(&mut d, &mut h, 40);
    assert_eq!(
        h.irqs,
        [(0, 39), (1, 41), (0, 40), (0, 40), (0, 39), (0, 40)]
    );
    assert_eq!(edges.lock().unwrap()[0].unwrap().index, 4);
    write(&mut d, &mut h, 0xfff10048, 0);
    assert_eq!(d.next_deadline(40), None);
}
#[test]
fn another_source_joins_the_scan_edge_and_command_dma_does_not_pause_it() {
    let mut o = input_options();
    o.command_ticks = 20;
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Periodic {
            period_ticks: 10,
            first_delay_ticks: None,
        },
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let w = input_wiring();
    let edges = w.edges.clone();
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    for (o, v) in [(0x48, 1), (0x38c, 0x10201)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    advance(&mut d, &mut h, 5);
    write(&mut d, &mut h, 0xfff1038c, 0x10203);
    h.ram[0x8a00..0x8a08].copy_from_slice(&[0xe7, 0x12, 0x34, 0, 0, 0, 0, 0]);
    for (o, v) in [
        (0x170, 0x101000),
        (0x174, 0x8a00),
        (0x15c, 7),
        (0x9c, 2),
        (0x154, 0x10001),
        (0x94, 1),
    ] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(5), Some(10));
    advance(&mut d, &mut h, 10);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (0, 40)]);
    assert!(edges.lock().unwrap().iter().all(|e| e.unwrap().tick == 10));
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 1);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 20);
    assert_eq!(edges.lock().unwrap()[1].unwrap().tick, 20);
    advance(&mut d, &mut h, 25);
    assert_eq!(read(&mut d, &mut h, 0xfff10094), 0);
}
#[test]
fn physical_sensor_latch_and_both_input_sources_share_one_edge() {
    use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
    use std::sync::{Arc, Mutex};
    let frames = Arc::new(Mutex::new(SensorFrames::new(
        Frame::new(2, 1, FramePixels::Raw16(vec![100, 200])).unwrap(),
    )));
    let mut w = input_wiring();
    w.frame_period = Some(Arc::new(Mutex::new(10)));
    w.sensor = Some(
        fujimod_emulator_parts_sensor::sensor::Sensor::new(
            fujimod_emulator_parts_sensor::sensor::Options {
                width: 2,
                height: 1,
                image_area: [0, 0, 2, 1],
                cfa: cfa(),
                black: 0,
                full_scale: 4095,
                reference_white: [256; 3],
            },
            frames.clone(),
        )
        .unwrap(),
    );
    let edges = w.edges.clone();
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    for (o, v) in [(0x48, 1), (0x38c, 0x10201)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    advance(&mut d, &mut h, 5);
    write(&mut d, &mut h, 0xfff1038c, 0x10203);
    assert_eq!(d.next_deadline(5), Some(10));
    assert_eq!(frames.lock().unwrap().edge, None);
    advance(&mut d, &mut h, 10);
    let edge = frames.lock().unwrap().edge.unwrap();
    assert_eq!(*edges.lock().unwrap(), [Some(edge), Some(edge)]);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 20);
    assert_eq!(*edges.lock().unwrap(), [frames.lock().unwrap().edge; 2]);
    assert!(frames.lock().unwrap().edge.unwrap().index > edge.index);
}
/// A one-pixel X-Trans sensor that withholds two frames after a drive-mode
/// change, except on entering `synced_modes`.
fn drive_mode_sensor(
    synced_modes: Vec<u8>,
) -> (
    fujimod_emulator_parts_sensor::sensor::Sensor,
    std::sync::Arc<std::sync::Mutex<fujimod_emulator_imaging::scene::SensorFrames>>,
) {
    curtain_sensor(synced_modes, None)
}
fn curtain_sensor(
    synced_modes: Vec<u8>,
    curtains: Option<fujimod_emulator_parts_sensor::xtrans16::Curtains>,
) -> (
    fujimod_emulator_parts_sensor::sensor::Sensor,
    std::sync::Arc<std::sync::Mutex<fujimod_emulator_imaging::scene::SensorFrames>>,
) {
    clocked_sensor(synced_modes, curtains, Default::default())
}
/// A sensor that publishes its frame period, at 12 MHz, on `frame_clock`.
fn clocked_sensor(
    synced_modes: Vec<u8>,
    curtains: Option<fujimod_emulator_parts_sensor::xtrans16::Curtains>,
    frame_clock: fujimod_emulator_imaging::timing::FramePeriod,
) -> (
    fujimod_emulator_parts_sensor::sensor::Sensor,
    std::sync::Arc<std::sync::Mutex<fujimod_emulator_imaging::scene::SensorFrames>>,
) {
    use fujimod_emulator_imaging::exposure::{Calibration, Exposure};
    use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
    use std::sync::{Arc, Mutex};
    let frames = Arc::new(Mutex::new(SensorFrames::new(
        Frame::new(2, 1, FramePixels::Rgb24(vec![128; 6].into())).unwrap(),
    )));
    let wire = Arc::new(Mutex::new(Exposure::default()));
    let iris = Arc::new(Mutex::new(8.));
    let mut sensor = fujimod_emulator_parts_sensor::sensor::Sensor::new(
        fujimod_emulator_parts_sensor::sensor::Options {
            width: 2,
            height: 1,
            image_area: [0, 0, 2, 1],
            cfa: cfa(),
            black: 0,
            full_scale: 4095,
            reference_white: [256; 3],
        },
        frames.clone(),
    )
    .unwrap();
    sensor
        .attach_controls(
            Box::new({
                let mut controls = fujimod_emulator_parts_sensor::xtrans16::Sensor::new(
                    fujimod_emulator_parts_sensor::xtrans16::Options {
                        pixel_clock_hz: 33_000_000,
                        shutter: None,
                        rolling_references: vec![],
                        mode_change_frames: 2,
                        synced_modes,
                        preview_field: None,
                        curtains,
                    },
                    wire.clone(),
                    iris.clone(),
                )
                .unwrap();
                controls
                    .attach_frame_clock(frame_clock, 12_000_000)
                    .unwrap();
                controls
            }),
            Calibration {
                full_scale: 4095,
                reference_white: [256; 3],
                saturation_lux_seconds: 1.,
                color_sample_weights: [2, 5, 2],
            },
            wire,
            iris,
        )
        .unwrap();
    (sensor, frames)
}
#[test]
fn sensor_frames_after_a_drive_mode_change_raise_no_edge() {
    use std::sync::{Arc, Mutex};
    let (mut sensor, frames) = drive_mode_sensor(vec![]);
    sensor.command(&[0x81, 0, 0xec, 0, 0, 0, 0, 0]).unwrap();
    let mut w = input_wiring();
    w.frame_period = Some(Arc::new(Mutex::new(10)));
    w.sensor = Some(sensor);
    let edges = w.edges.clone();
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: false,
        companion_secondary: false,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    for (o, v) in [(0x48, 1), (0x38c, 0x10201)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    advance(&mut d, &mut h, 5);
    write(&mut d, &mut h, 0xfff1038c, 0x10203);
    // The two readouts after the mode change carry no valid frame.
    for tick in [10, 20] {
        advance(&mut d, &mut h, tick);
        assert_eq!(edges.lock().unwrap()[0], None);
        assert_eq!(frames.lock().unwrap().edge, None);
        assert!(h.irqs.is_empty());
    }
    advance(&mut d, &mut h, 30);
    let edge = frames.lock().unwrap().edge.unwrap();
    assert_eq!(edges.lock().unwrap()[0], Some(edge));
    assert_eq!(h.irqs, [(0, 39), (0, 40)]);
}
#[test]
fn the_frame_that_latches_a_raster_runs_at_its_length() {
    // X-E2S card 64 (camera, 1/250, CL): the frame that changed raster ended
    // at 91.33 ms, and the frame begun there with 3373 receiver lines ended
    // 82.8 ms later (174.15 ms), at the new raster's length. The receiver
    // latches the raster at the frame edge; no sensor command in between
    // republishes the period.
    let period: fujimod_emulator_imaging::timing::FramePeriod = Default::default();
    let (sensor, frames) = clocked_sensor(vec![], None, period.clone());
    let mut w = input_wiring();
    w.frame_period = Some(period.clone());
    w.sensor = Some(sensor);
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: false,
        companion_secondary: false,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    // 2750 pixel clocks per line at 33 MHz: 1000 ticks a line at 12 MHz.
    // Ten lines make 10000-tick frames.
    for (o, v) in [(0x54, 2749), (0x58, 9), (0x48, 1), (0x38c, 0x10201)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    let edge = |d: &mut ImageInput, h: &mut TestHost| {
        let last = frames.lock().unwrap().edge.map(|e| e.tick);
        for _ in 0..200 {
            let tick = d.next_deadline(h.now).expect("a sensor clock deadline");
            advance(d, h, tick);
            if let Some(e) = frames.lock().unwrap().edge
                && Some(e.tick) != last
            {
                return e.tick;
            }
        }
        panic!("no sensor frame edge");
    };
    let first = edge(&mut d, &mut h);
    let second = edge(&mut d, &mut h);
    assert_eq!(second - first, 10_000);
    // Thirty lines, written during a frame: that frame keeps its length.
    write(&mut d, &mut h, 0xfff10058, 29);
    let changed = edge(&mut d, &mut h);
    assert_eq!(changed - second, 10_000);
    // The frame begun with thirty lines runs 30000 ticks, as do later ones.
    let latched = edge(&mut d, &mut h);
    assert_eq!(latched - changed, 30_000);
    assert_eq!(edge(&mut d, &mut h) - latched, 30_000);
    assert_eq!(*period.lock().unwrap(), 30_000);
}
#[test]
fn a_global_reset_frame_ends_without_a_phase_0_edge() {
    // X-E2S card 64 (camera, 1/250, CL): each still's exposure frame, begun
    // with 3373 receiver lines, ended in irq 41 with phase status 0 and no
    // irq 39 (174.15 ms and four more, and 1775.08 ms without a release),
    // while its start (91.33 ms), whose frame changed raster, and every
    // live-view frame raised both. Card 63 (1/15 single): the 151.5 ms frame
    // likewise, after an irq 39 at its start (141.41 ms).
    use std::sync::{Arc, Mutex};
    let (mut sensor, _) = curtain_sensor(
        vec![0x2c],
        Some(fujimod_emulator_parts_sensor::xtrans16::Curtains {
            first_output: 0,
            second_output: 1,
            light_offset_seconds: 0.,
        }),
    );
    sensor.command(&[0x81, 0, 0x2c, 0, 0, 0, 0, 0]).unwrap();
    let mut w = input_wiring();
    w.frame_period = Some(Arc::new(Mutex::new(10)));
    w.sensor = Some(sensor);
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    for (o, v) in [(0x48, 1), (0x38c, 0x10003)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    advance(&mut d, &mut h, 10);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (0, 40)]);
    // Acknowledge both phases, then write sensor register 1 through the
    // packed command transport before the next frame edge.
    let frame = |d: &mut ImageInput, h: &mut TestHost, tick, register1: u8| {
        h.irqs.clear();
        write(d, h, 0xfff10388, 0);
        write(d, h, 0xfff10388, 1);
        h.ram[0x8a00..0x8a08].copy_from_slice(&[0x81, 1, register1, 0, 0, 0, 0, 0]);
        for (o, v) in [
            (0x170, 0x101000),
            (0x174, 0x8a00),
            (0x15c, 7),
            (0x9c, 2),
            (0x154, 0x10001),
            (0x94, 1),
        ] {
            write(d, h, 0xfff10000 + o, v);
        }
        advance(d, h, tick);
    };
    let both = [(0, 39), (1, 41), (0, 40)];
    let no_phase_0 = [(1, 41), (0, 40)];
    // Global reset set during a frame: that frame still ends with both.
    frame(&mut d, &mut h, 20, 4);
    assert_eq!(h.irqs, both);
    frame(&mut d, &mut h, 30, 4);
    assert_eq!(h.irqs, no_phase_0);
    // A raster change during the frame keeps phase 0 at its end.
    write(&mut d, &mut h, 0xfff10058, 7);
    frame(&mut d, &mut h, 40, 4);
    assert_eq!(h.irqs, both);
    frame(&mut d, &mut h, 50, 0);
    assert_eq!(h.irqs, no_phase_0);
    frame(&mut d, &mut h, 60, 0);
    assert_eq!(h.irqs, both);
    // The frame a source selection starts ends with both phases even under
    // global reset (card 64: irq 39 0.15 ms after the exposure frame's
    // starting irq 41); the free-running frame after it ends without phase 0.
    let (mut sensor, _) = curtain_sensor(
        vec![0x2c],
        Some(fujimod_emulator_parts_sensor::xtrans16::Curtains {
            first_output: 0,
            second_output: 1,
            light_offset_seconds: 0.,
        }),
    );
    for word in [[0x81, 0, 0x2c, 0, 0, 0, 0, 0], [0x81, 1, 4, 0, 0, 0, 0, 0]] {
        sensor.command(&word).unwrap();
    }
    let mut w = input_wiring();
    w.frame_period = Some(Arc::new(Mutex::new(10)));
    w.sensor = Some(sensor);
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: true,
        companion_secondary: true,
        gate_start_edges: true,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    write(&mut d, &mut h, 0xfff10048, 1);
    advance(&mut d, &mut h, 3);
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    assert_eq!(h.irqs, [(0, 39), (1, 41)]);
    let acknowledged = |d: &mut ImageInput, h: &mut TestHost, tick| {
        h.irqs.clear();
        write(d, h, 0xfff10388, 0);
        write(d, h, 0xfff10388, 1);
        advance(d, h, tick);
    };
    acknowledged(&mut d, &mut h, 13);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (0, 40)]);
    // A comparator started in the exposure frame fires at its point in the
    // next frame while phase 0's gate stays selected (card 64: 1.58 ms after
    // the frame's irq 41, at line 49).
    write(&mut d, &mut h, 0xfff100c8, 0);
    write(&mut d, &mut h, 0xfff100c4, 0x1_0003);
    acknowledged(&mut d, &mut h, 23);
    assert_eq!(h.irqs, [(1, 41), (0, 40)]);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x1_0003);
    advance(&mut d, &mut h, 24);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8000_0003);
}
#[test]
fn an_exposure_frame_carrying_a_raw_ends_after_its_readout() {
    // X-E2S kit 65 (camera, 1/15, CL): each burst RAW, latched at the end of
    // its exposure frame, completed 0.21-0.22 ms before that frame's irq 41
    // (raw-done 224.44 ms, irq 41 224.66 ms, and three more frames), and no
    // irq 39 followed. Stock then deselected source 1 before source 0.
    use std::sync::{Arc, Mutex};
    let (mut sensor, _) = curtain_sensor(
        vec![0x2c],
        Some(fujimod_emulator_parts_sensor::xtrans16::Curtains {
            first_output: 0,
            second_output: 1,
            light_offset_seconds: 0.,
        }),
    );
    for word in [[0x81, 0, 0x2c, 0, 0, 0, 0, 0], [0x81, 1, 4, 0, 0, 0, 0, 0]] {
        sensor.command(&word).unwrap();
    }
    let mut w = input_wiring();
    w.frame_period = Some(Arc::new(Mutex::new(10)));
    w.sensor = Some(sensor);
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: true,
        companion_secondary: true,
        gate_start_edges: true,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    write(&mut d, &mut h, 0xfff10048, 1);
    advance(&mut d, &mut h, 3);
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    let acknowledged = |d: &mut ImageInput, h: &mut TestHost, tick| {
        h.irqs.clear();
        write(d, h, 0xfff10388, 0);
        write(d, h, 0xfff10388, 1);
        advance(d, h, tick);
    };
    // Both curtains run inside the exposure frame.
    for (offset, value) in [
        (0xc8, 0),
        (0xdc, 1 << 16),
        (0xc4, 0x1_0003),
        (0xd8, 0x1_0003),
    ] {
        write(&mut d, &mut h, 0xfff10000 + offset, value);
    }
    acknowledged(&mut d, &mut h, 13);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (0, 40)]);
    for (offset, value) in [
        (0x14, 1),
        (0x18, 0),
        (0x24, 2),
        (0x28, 1),
        (0x2c, 0),
        (4, 1),
        (0x354, 0x10300000),
        (0x358, 0x8000),
        (0x35c, 1),
        (0x360, 16),
    ] {
        write(&mut d, &mut h, 0xfff10000 + offset, value);
    }
    acknowledged(&mut d, &mut h, 23);
    assert!(h.irqs.is_empty());
    advance(&mut d, &mut h, 28);
    assert_eq!(h.irqs, [(0, 36), (1, 41), (0, 40)]);
}
#[test]
fn a_gate_turning_on_starts_a_synced_sensor_frame() {
    // X-E2S card 62 (camera, 1/15): after the still-prep switch (sensor
    // register 0 = 0x2d, then 0x2c) irq 41 followed the source-1 selection
    // (0xfff1038c = 0x10002) by 0.02 ms, and again 0.02 ms after the next
    // selection at 38.96 ms, then every frame period from there. The
    // live-view restart 109 ms before (0xed, 0xec) withheld its frames.
    use std::sync::{Arc, Mutex};
    let input = |synced_modes: Vec<u8>| {
        let (mut sensor, _) = drive_mode_sensor(synced_modes);
        for mode in [0xec, 0xed, 0xec, 0x2d, 0x2c] {
            sensor.command(&[0x81, 0, mode, 0, 0, 0, 0, 0]).unwrap();
        }
        let mut w = input_wiring();
        let period = Arc::new(Mutex::new(10));
        w.frame_period = Some(period.clone());
        w.sensor = Some(sensor);
        let edges = w.edges.clone();
        let mut o = input_options();
        o.sensor_period_ticks = Some(100);
        o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
            mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
            source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
            secondary: true,
            companion_secondary: true,
            gate_start_edges: true,
        });
        let mut d = ImageInput::new(o, w).unwrap();
        let mut h = TestHost::new();
        write(&mut d, &mut h, 0xfff10048, 1);
        advance(&mut d, &mut h, 3);
        write(&mut d, &mut h, 0xfff1038c, 0x10002);
        (d, h, edges, period)
    };
    let (mut d, mut h, edges, _) = input(vec![0x2c]);
    assert_eq!(h.irqs, [(1, 41)]);
    assert_eq!(edges.lock().unwrap()[1].unwrap().tick, 3);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 12);
    assert_eq!(h.irqs, [(1, 41)]);
    advance(&mut d, &mut h, 13);
    assert_eq!(h.irqs, [(1, 41), (1, 41), (0, 40)]);
    // X-E2S card 49: opening source 0 beside the open source 1 joins its
    // frame; the next edge stays one period after the source-1 selection.
    let (mut d, mut h, _, _) = input(vec![0x2c]);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 5);
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    advance(&mut d, &mut h, 12);
    assert_eq!(h.irqs, [(1, 41)]);
    advance(&mut d, &mut h, 13);
    assert_eq!(h.irqs.iter().filter(|&&irq| irq == (1, 41)).count(), 2);
    // X-E2S cards 49 and 63-67: comparator 1, started before the joining
    // selection, fires at its point in the running frame, counted from that
    // frame's start. Card 64 had it fired, at line 400 (9.85 ms),
    // 10.12 ms after the frame's start, 8.80 ms after the selection.
    let (mut d, mut h, _, _) = input(vec![0x2c]);
    write(&mut d, &mut h, 0xfff10388, 0);
    // Clock 17 is 6 ticks: tick 9 in the frame begun at tick 3.
    write(&mut d, &mut h, 0xfff100c8, 17 << 16);
    write(&mut d, &mut h, 0xfff100c4, 0x1_0003);
    advance(&mut d, &mut h, 7);
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    advance(&mut d, &mut h, 8);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x1_0003);
    advance(&mut d, &mut h, 9);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8000_0003);
    // A point the joined frame has passed fires in the next one.
    let (mut d, mut h, _, _) = input(vec![0x2c]);
    write(&mut d, &mut h, 0xfff10388, 0);
    write(&mut d, &mut h, 0xfff100c8, 0);
    write(&mut d, &mut h, 0xfff100c4, 0x1_0003);
    advance(&mut d, &mut h, 7);
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    advance(&mut d, &mut h, 12);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x1_0003);
    advance(&mut d, &mut h, 13);
    advance(&mut d, &mut h, 14);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8000_0003);
    // X-E2S card 64: a selection without bit 16 (0x1) starts no frame.
    let (mut d, mut h, _, _) = input(vec![0x2c]);
    write(&mut d, &mut h, 0xfff10388, 0);
    write(&mut d, &mut h, 0xfff1038c, 0);
    h.irqs.clear();
    write(&mut d, &mut h, 0xfff1038c, 1);
    assert!(h.irqs.is_empty());
    // A mode that acquires sync starts no frame when the gate turns on.
    let (_, h, _, _) = input(vec![]);
    assert!(h.irqs.is_empty());
    // X-E2S card 49 (1/250, CL): comparator 0 started at line 0 under the
    // free-running frames read 0x10003 for 72 ms and fired only after the next
    // source-1 selection; cards 49, 62 and 63's stills fire it likewise after
    // the selection that follows the still-prep switch.
    // X-E2S card 49: the still's raster lengthened 0.3 ms after the
    // selection; the running frame still ended one old period after it.
    let (mut d, mut h, _, period) = input(vec![0x2c]);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 4);
    *period.lock().unwrap() = 40;
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 12);
    assert_eq!(h.irqs, [(1, 41)]);
    advance(&mut d, &mut h, 13);
    assert_eq!(h.irqs.iter().filter(|&&irq| irq == (1, 41)).count(), 2);
    // X-E2S kit 65 (1/15, CL): the raster changed 1.0 ms into a free-running
    // 25 ms frame (0x27 = 0x43 at 117.85 ms); its edge still came 25.0 ms
    // after the previous one, and the 82.8 ms frame began there.
    let (mut d, mut h, _, period) = input(vec![0x2c]);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 13);
    h.irqs.clear();
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 14);
    *period.lock().unwrap() = 40;
    write(&mut d, &mut h, 0xfff10388, 0);
    let edges = |h: &TestHost| h.irqs.iter().filter(|&&irq| irq == (1, 41)).count();
    advance(&mut d, &mut h, 22);
    assert_eq!(edges(&h), 0);
    advance(&mut d, &mut h, 23);
    assert_eq!(edges(&h), 1);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 62);
    assert_eq!(edges(&h), 1);
    advance(&mut d, &mut h, 63);
    assert_eq!(edges(&h), 2);
    let (mut d, mut h, _, _) = input(vec![0x2c]);
    write(&mut d, &mut h, 0xfff10388, 0);
    write(&mut d, &mut h, 0xfff100c8, 0);
    write(&mut d, &mut h, 0xfff100c4, 0x1_0003);
    for tick in [20, 40, 60, 80] {
        advance(&mut d, &mut h, tick);
    }
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x1_0003);
    write(&mut d, &mut h, 0xfff1038c, 0);
    write(&mut d, &mut h, 0xfff1038c, 0x10002);
    advance(&mut d, &mut h, 82);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8000_0003);
}
#[test]
fn a_selection_joining_the_first_sensor_frame_counts_from_its_start() {
    use std::sync::{Arc, Mutex};
    let (mut sensor, _) = drive_mode_sensor(vec![0x2c]);
    for mode in [0xec, 0xed, 0xec, 0x2d, 0x2c] {
        sensor.command(&[0x81, 0, mode, 0, 0, 0, 0, 0]).unwrap();
    }
    let mut w = input_wiring();
    w.frame_period = Some(Arc::new(Mutex::new(10)));
    w.sensor = Some(sensor);
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: true,
        companion_secondary: true,
        gate_start_edges: true,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    // The sensor clock starts at tick 2. The selection 0x1 starts no frame.
    advance(&mut d, &mut h, 2);
    write(&mut d, &mut h, 0xfff10048, 1);
    write(&mut d, &mut h, 0xfff1038c, 1);
    // Clock 17 is 6 ticks: tick 8 in the frame begun at tick 2.
    write(&mut d, &mut h, 0xfff100c8, 17 << 16);
    write(&mut d, &mut h, 0xfff100c4, 0x1_0003);
    advance(&mut d, &mut h, 5);
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    advance(&mut d, &mut h, 7);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x1_0003);
    advance(&mut d, &mut h, 8);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8000_0003);
}
#[test]
fn register_sources_can_explicitly_follow_a_synthetic_sensor_without_input_enable() {
    use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
    use std::sync::{Arc, Mutex};
    let frames = Arc::new(Mutex::new(SensorFrames::new(
        Frame::new(2, 1, FramePixels::Raw16(vec![100, 200])).unwrap(),
    )));
    let mut w = input_wiring();
    w.sensor = Some(
        fujimod_emulator_parts_sensor::sensor::Sensor::new(
            fujimod_emulator_parts_sensor::sensor::Options {
                width: 2,
                height: 1,
                image_area: [0, 0, 2, 1],
                cfa: cfa(),
                black: 0,
                full_scale: 4095,
                reference_white: [256; 3],
            },
            frames.clone(),
        )
        .unwrap(),
    );
    let edges = w.edges.clone();
    let mut o = input_options();
    o.sensor_period_ticks = Some(10);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::RegisterPeriods,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: true,
        companion_secondary: false,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    write(&mut d, &mut h, 0xfff10000, 0);
    advance(&mut d, &mut h, 2);
    write(&mut d, &mut h, 0xfff10024, 4);
    write(&mut d, &mut h, 0xfff1038c, 0x203);
    assert_eq!(read(&mut d, &mut h, 0xfff10048), 0);
    assert_eq!(d.save()[0]["phase_due"], serde_json::json!([null, null]));
    assert_eq!(d.next_deadline(2), Some(10));
    advance(&mut d, &mut h, 9);
    assert_eq!(*edges.lock().unwrap(), [None; 2]);
    advance(&mut d, &mut h, 10);
    let first = frames.lock().unwrap().edge.unwrap();
    assert_eq!(*edges.lock().unwrap(), [Some(first); 2]);
    assert_eq!(read(&mut d, &mut h, 0xfff10384), 0x203);
    write(&mut d, &mut h, 0xfff10388, 0);
    assert_eq!(read(&mut d, &mut h, 0xfff10384), 1);
    advance(&mut d, &mut h, 20);
    assert_eq!(edges.lock().unwrap()[0], frames.lock().unwrap().edge);
    assert_eq!(edges.lock().unwrap()[1], frames.lock().unwrap().edge);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (1, 41)]);
    // A scalar write and late enable do not restart the physical source.
    write(&mut d, &mut h, 0xfff10024, 4096);
    write(&mut d, &mut h, 0xfff1038c, 1);
    write(&mut d, &mut h, 0xfff10388, 0);
    advance(&mut d, &mut h, 30);
    advance(&mut d, &mut h, 35);
    write(&mut d, &mut h, 0xfff1038c, 0x203);
    assert_eq!(d.next_deadline(35), Some(40));
    advance(&mut d, &mut h, 40);
    assert_eq!(edges.lock().unwrap()[1].unwrap().index, 4);
    assert_eq!(read(&mut d, &mut h, 0xfff10384), 0x203);
    write(&mut d, &mut h, 0xfff10388, 0);
    let saved = d.save();
    assert_eq!(d.next_deadline(40), Some(50));
    assert_eq!(d.save(), saved);
    advance(&mut d, &mut h, 50);
    let continued = d.save();
    d.restore(&saved).unwrap();
    advance(&mut d, &mut h, 50);
    assert_eq!(d.save(), continued);
    assert!(h.effects.iter().all(|e| *e == "irq"));
}
#[test]
fn explicit_sensor_clock_refuses_missing_sources_and_unused_periodic_fields() {
    let mut options = input_options();
    options.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::RegisterPeriods,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: true,
        companion_secondary: false,
        gate_start_edges: false,
    });
    assert!(ImageInput::new(options, input_wiring()).is_err());
    assert!(
        serde_json::from_value::<fujimod_emulator_imaging::exr2_isp::options::input::Clock>(
            serde_json::json!({
                "mode":"register_periods", "source":{"kind":"sensor","period_ticks":4},
                "secondary":true, "companion_secondary":false,
            })
        )
        .is_err()
    );
}
#[test]
fn raw_sensor_freezes_frame_packs12_preserves_padding_and_waits_for_ack() {
    use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
    let frames = std::sync::Arc::new(std::sync::Mutex::new(SensorFrames::new(
        Frame::new(2, 1, FramePixels::Raw16(vec![0x123, 0xabc])).unwrap(),
    )));
    let sensor = fujimod_emulator_parts_sensor::sensor::Sensor::new(
        fujimod_emulator_parts_sensor::sensor::Options {
            width: 2,
            height: 1,
            image_area: [0, 0, 2, 1],
            cfa: cfa(),
            black: 0,
            full_scale: 4095,
            reference_white: [256; 3],
        },
        frames.clone(),
    )
    .unwrap();
    let mut o = input_options();
    o.sensor_period_ticks = Some(10);
    let mut w = input_wiring();
    w.sensor = Some(sensor);
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    h.ram[0x8000..0x8020].fill(0xa5);
    for (o, v) in [
        (0x14, 1),
        (0x18, 0),
        (0x24, 2),
        (4, 0x10001),
        (0x354, 0x10300000),
        (0x358, 0x8000),
        // X-M1's whole descriptor setter leaves upper stack bits intact.
        // They must not alter the selected bit-0 transport or its pixels.
        (0x35c, 0x00662f91),
        (0x360, 16),
    ] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    let saved = d.save();
    d.restore(&saved).unwrap();
    assert_eq!(read(&mut d, &mut h, 0xfff1035c), 1);
    advance(&mut d, &mut h, 10);
    frames
        .lock()
        .unwrap()
        .set_frame(Frame::new(2, 1, FramePixels::Raw16(vec![0, 0])).unwrap());
    advance(&mut d, &mut h, 14);
    assert_eq!(h.ram[0x8000], 0xa5);
    advance(&mut d, &mut h, 15);
    assert_eq!(&h.ram[0x8000..0x8004], &[0x23, 0xc1, 0xab, 0xa5]);
    assert_eq!(h.effects, ["dma", "irq"]);
    advance(&mut d, &mut h, 20);
    assert_eq!(d.next_deadline(20), Some(30));
    write(&mut d, &mut h, 0xfff10350, 1);
    advance(&mut d, &mut h, 30);
    assert_eq!(d.next_deadline(30), Some(35));
    advance(&mut d, &mut h, 35);
    assert_eq!(&h.ram[0x8000..0x8003], &[0, 0, 0]);
}

#[test]
fn a_still_raw_read_out_over_its_transfer_time_interrupts_inside_its_frame() {
    // X-E2S single still: the RAW latched at the phase-0 edge that starts the
    // 151.5 ms frame (card 63) completed 13 ms after that edge (kit 65).
    // Stock clears the RAW status and enables its interrupt about 10.8 ms
    // after the edge, so the interrupt needs a transfer that is still running
    // then. A transfer that has already landed is cleared without one, and
    // the interrupt waits for the RAW latched when the frame ends.
    const FRAME: u64 = 1_818_279;
    const ENABLE: u64 = 129_693;
    let first_raw_irq = |raw_dma_ticks: u64| {
        use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
        let frames = std::sync::Arc::new(std::sync::Mutex::new(SensorFrames::new(
            Frame::new(2, 1, FramePixels::Raw16(vec![0x123, 0xabc])).unwrap(),
        )));
        let sensor = fujimod_emulator_parts_sensor::sensor::Sensor::new(
            fujimod_emulator_parts_sensor::sensor::Options {
                width: 2,
                height: 1,
                image_area: [0, 0, 2, 1],
                cfa: cfa(),
                black: 0,
                full_scale: 4095,
                reference_white: [256; 3],
            },
            frames,
        )
        .unwrap();
        let mut o = input_options();
        o.sensor_period_ticks = Some(FRAME);
        o.raw_dma_ticks = raw_dma_ticks;
        let mut w = input_wiring();
        w.sensor = Some(sensor);
        let mut d = ImageInput::new(o, w).unwrap();
        let mut h = TestHost::new();
        // The RAW channel is armed with its completion interrupt disabled.
        for (o, v) in [
            (0x14, 1),
            (0x18, 0),
            (0x24, 2),
            (4, 0x10001),
            (0x354, 0x300000),
            (0x358, 0x8000),
            (0x35c, 1),
            (0x360, 16),
        ] {
            write(&mut d, &mut h, 0xfff10000 + o, v);
        }
        let mut now = 0;
        while now < FRAME + ENABLE {
            now = d.next_deadline(now).unwrap().min(FRAME + ENABLE);
            advance(&mut d, &mut h, now);
        }
        assert!(h.irqs.is_empty(), "{:?}", h.irqs);
        write(&mut d, &mut h, 0xfff10350, 1);
        write(&mut d, &mut h, 0xfff10354, 0x10300000);
        while now < 3 * FRAME {
            now = d.next_deadline(now).expect("a frame or transfer deadline");
            advance(&mut d, &mut h, now);
            if h.irqs.contains(&(0, 36)) {
                return now;
            }
        }
        panic!("no RAW completion interrupt");
    };
    // 153600 ticks at 12 MHz: 12.8 ms.
    assert_eq!(first_raw_irq(153_600), FRAME + 153_600);
    // A transfer that lands in 1000 ticks leaves the interrupt to the frame's
    // end.
    assert_eq!(first_raw_irq(1_000), 2 * FRAME + 1_000);
}
#[test]
fn raw_channel3_delivers_sensor_rows_on_irq37_and_waits_for_its_ack() {
    let (mut d, mut h, _) = raw_window_input(false);
    h.ram[0x7ff0..0x8400].fill(0xa5);
    for (offset, value) in [
        (0x35c, 0),
        (0x370, 0x10300000),
        (0x374, 0x8040),
        (0x378, 1),
        (0x37c, 16),
    ] {
        write(&mut d, &mut h, 0xfff10000 + offset, value);
    }
    advance(&mut d, &mut h, 10);
    assert_eq!(d.next_deadline(10), Some(15));
    advance(&mut d, &mut h, 14);
    assert_eq!(h.ram[0x8040], 0xa5);
    advance(&mut d, &mut h, 15);
    assert_eq!(
        &h.ram[0x8040..0x8048],
        &[0x10, 0x01, 0x20, 0x01, 0x30, 0x01, 0x40, 0x01]
    );
    assert_eq!(
        &h.ram[0x80d0..0x80d8],
        &[0x10, 0x02, 0x20, 0x02, 0x30, 0x02, 0x40, 0x02]
    );
    assert_eq!(h.irqs, [(0, 37)]);
    assert_eq!(d.next_deadline(15), Some(20));
    write(&mut d, &mut h, 0xfff1036c, 1);
    assert_eq!(d.next_deadline(15), Some(20));
    advance(&mut d, &mut h, 20);
    assert_eq!(d.next_deadline(20), Some(25));
    advance(&mut d, &mut h, 25);
    assert_eq!(h.irqs, [(0, 37), (0, 37)]);
    assert_eq!(
        &h.ram[0x8040..0x8048],
        &[0x10, 0x01, 0x20, 0x01, 0x30, 0x01, 0x40, 0x01]
    );
}
fn raw_window_input(
    packed: bool,
) -> (
    ImageInput,
    TestHost,
    fujimod_emulator_imaging::scene::SensorFramesHandle,
) {
    use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
    let frames = std::sync::Arc::new(std::sync::Mutex::new(SensorFrames::new(
        Frame::new(
            8,
            4,
            FramePixels::Raw16((0..32).map(|i| (i / 8 * 256 + i % 8 * 16) as u16).collect()),
        )
        .unwrap(),
    )));
    let mut w = input_wiring();
    w.sensor = Some(
        fujimod_emulator_parts_sensor::sensor::Sensor::new(
            fujimod_emulator_parts_sensor::sensor::Options {
                width: 8,
                height: 4,
                image_area: [0, 0, 8, 4],
                cfa: cfa(),
                black: 0,
                full_scale: 4095,
                reference_white: [256; 3],
            },
            frames.clone(),
        )
        .unwrap(),
    );
    let mut o = input_options();
    o.sensor_period_ticks = Some(10);
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    h.ram[0x7ff0..0x8400].fill(0xa5);
    for (offset, value) in [
        (0x14, 0x10003),
        (0x18, 0x10001),
        // Active columns are independent of the processing window below.
        (0x24, 4),
        (0x28, 1),
        (0x2c, 0),
        (4, 1 | u32::from(packed) << 16),
        (0x354, 0x10300000),
        (0x358, 0x8000),
        (0x35c, 1),
        (0x360, 16),
    ] {
        write(&mut d, &mut h, 0xfff10000 + offset, value);
    }
    (d, h, frames)
}
#[test]
fn raw_dma_uses_the_programmed_window_and_freezes_its_span_until_ack() {
    use fujimod_emulator_imaging::scene::{Frame, FramePixels};
    for packed in [false, true] {
        let (mut d, mut h, frames) = raw_window_input(packed);
        let rows = if packed {
            [
                vec![0x10, 0x01, 0x12, 0x30, 0x01, 0x14],
                vec![0x10, 0x02, 0x22, 0x30, 0x02, 0x24],
            ]
        } else {
            [
                vec![0x10, 1, 0x20, 1, 0x30, 1, 0x40, 1],
                vec![0x10, 2, 0x20, 2, 0x30, 2, 0x40, 2],
            ]
        };
        let pitch = if packed { 400 } else { 144 };
        advance(&mut d, &mut h, 10);
        // Neither a later image nor reprogramming can resize an armed DMA.
        frames
            .lock()
            .unwrap()
            .set_frame(Frame::new(1, 1, FramePixels::Raw16(vec![0])).unwrap());
        write(&mut d, &mut h, 0xfff10014, 1);
        write(&mut d, &mut h, 0xfff10018, 0);
        write(&mut d, &mut h, 0xfff10024, 2);
        let checkpoint = d.checkpoint().unwrap();
        assert!(h.effects.is_empty());
        assert!(h.ram[0x7ff0..0x8400].iter().all(|b| *b == 0xa5));
        let saved = d.save();
        assert_eq!(
            saved[0]["dma"]["raster"],
            serde_json::json!({
                "address":0x8000, "width":4, "height":2, "pitch":pitch,
            })
        );
        advance(&mut d, &mut h, 14);
        assert!(h.ram[0x7ff0..0x8400].iter().all(|b| *b == 0xa5));
        advance(&mut d, &mut h, 15);
        let first = h.ram[0x7ff0..0x8400].to_vec();
        for (y, row) in rows.iter().enumerate() {
            let begin = 0x8000 + y * pitch;
            assert_eq!(&h.ram[begin..begin + row.len()], row);
            assert!(
                h.ram[begin + row.len()..begin + pitch]
                    .iter()
                    .all(|b| *b == 0xa5)
            );
        }
        assert_eq!(h.effects, ["dma", "dma", "irq"]);
        assert_eq!(h.irqs, [(0, 36)]);
        let continued = d.save();
        d.restore(&saved).unwrap();
        h.ram[0x7ff0..0x8400].fill(0xa5);
        advance(&mut d, &mut h, 15);
        assert_eq!(d.save(), continued);
        assert_eq!(&h.ram[0x7ff0..0x8400], first);
        d.restore_checkpoint(&checkpoint).unwrap();
        h.ram[0x7ff0..0x8400].fill(0xa5);
        advance(&mut d, &mut h, 15);
        assert_eq!(d.save(), continued);
        assert_eq!(&h.ram[0x7ff0..0x8400], first);
        advance(&mut d, &mut h, 20);
        assert_eq!(d.next_deadline(20), Some(30));
        write(&mut d, &mut h, 0xfff10350, 1);
        advance(&mut d, &mut h, 30);
        assert_eq!(d.save()[0]["dma"]["raster"]["width"], 2);
        assert_eq!(d.save()[0]["dma"]["raster"]["height"], 1);
        advance(&mut d, &mut h, 35);
        assert_eq!(
            &h.ram[0x8000..0x8000 + if packed { 3 } else { 4 }],
            vec![0; if packed { 3 } else { 4 }]
        );
    }
}
#[test]
fn worker_raw_readout_retains_latched_frames_padding_deadline_ack_and_restore() {
    fujimod_emulator_devices::work::configure(2).unwrap();
    raw_sensor_freezes_frame_packs12_preserves_padding_and_waits_for_ack();
    raw_dma_uses_the_programmed_window_and_freezes_its_span_until_ack();
    raw_dma_refuses_out_of_raster_windows_and_unmodeled_transport_selections();
    fujimod_emulator_devices::work::configure(0).unwrap();
}
#[test]
fn raw_channel_can_be_enabled_before_its_input_window_is_programmed() {
    let (mut d, mut h, _) = raw_window_input(false);
    write(&mut d, &mut h, 0xfff10014, 0);
    write(&mut d, &mut h, 0xfff10018, 0);
    advance(&mut d, &mut h, 10);
    assert!(h.irqs.is_empty());
    assert!(h.ram[0x8000..0x8008].iter().all(|&byte| byte == 0xa5));
    assert!(d.save()[0]["dma"]["deadline"].is_null());

    write(&mut d, &mut h, 0xfff10014, 0x10003);
    write(&mut d, &mut h, 0xfff10018, 0x10001);
    advance(&mut d, &mut h, 20);
    advance(&mut d, &mut h, 25);
    assert_eq!(
        &h.ram[0x8000..0x8008],
        &[0x10, 1, 0x20, 1, 0x30, 1, 0x40, 1]
    );
}

#[test]
fn raw_dma_refuses_out_of_raster_windows_and_unmodeled_transport_selections() {
    for (offset, value, reason) in [
        (0x24, 3, "bounded input window"), // Odd active width cannot form packed pairs.
        (0x14, 0x80003, "bounded input window"),
        (0x14, 5 << 16 | 3, "bounded input window"), // Window [5, 9) exceeds the 8-column sensor.
        (0x18, 0x40000, "bounded input window"),
        (0x18, 4, "bounded input window"),
        (0x354, 0x10200000, "transport"),
        (4, 0x10003, "transport"),
    ] {
        let (mut d, mut h, _) = raw_window_input(true);
        write(&mut d, &mut h, 0xfff10000 + offset, value);
        h.now = 10;
        let mut cx = h.cx();
        d.advance(&mut cx);
        assert!(cx.refusal().unwrap().contains(reason));
        assert!(h.effects.is_empty());
        assert!(h.ram[0x7ff0..0x8400].iter().all(|b| *b == 0xa5));
        assert!(d.save()[0]["dma"]["deadline"].is_null());
    }
}
#[test]
fn raw_burst_low_byte_preserves_pixels_and_completion_waits_for_interrupt_enable() {
    for packed in [false, true] {
        for format in [3, 4] {
            for low in [0, 1, 0x37, 0xff] {
                let (mut d, mut h, _) = raw_window_input(packed);
                let control = format << 20 | low;
                write(&mut d, &mut h, 0xfff10354, control);
                advance(&mut d, &mut h, 10);
                let checkpoint = d.checkpoint().unwrap();
                assert!(h.effects.is_empty());
                advance(&mut d, &mut h, 15);
                let row: &[u8] = if packed {
                    &[0x10, 1, 0x12, 0x30, 1, 0x14]
                } else {
                    &[0x10, 1, 0x20, 1, 0x30, 1, 0x40, 1]
                };
                assert_eq!(&h.ram[0x8000..0x8000 + row.len()], row);
                assert_eq!(h.effects, ["dma", "dma"]);
                assert!(h.irqs.is_empty());
                // Pending completion survives a checkpoint, then unmasking
                // delivers exactly once without a second frame or DMA.
                let completed = d.save();
                d.restore_checkpoint(&checkpoint).unwrap();
                advance(&mut d, &mut h, 15);
                assert_eq!(d.save(), completed);
                write(&mut d, &mut h, 0xfff10354, control | 0x10000000);
                assert_eq!(d.next_deadline(15), Some(15));
                advance(&mut d, &mut h, 15);
                assert_eq!(h.irqs, [(0, 36)]);
                advance(&mut d, &mut h, 20);
                assert_eq!(h.irqs, [(0, 36)]);
                write(&mut d, &mut h, 0xfff10350, 1);
                advance(&mut d, &mut h, 30);
                advance(&mut d, &mut h, 35);
                assert_eq!(h.irqs, [(0, 36), (0, 36)]);
                assert_eq!(
                    read(&mut d, &mut h, 0xfff10354),
                    (control | 0x10000000) as u64
                );
            }
        }
    }
}

#[test]
fn disabled_raw_channel_does_not_dma_or_signal_completion() {
    let (mut d, mut h, _) = raw_window_input(true);
    write(&mut d, &mut h, 0xfff1035c, 0);
    advance(&mut d, &mut h, 10);
    advance(&mut d, &mut h, 20);
    assert!(h.effects.is_empty());
    assert!(d.save()[0]["dma"]["deadline"].is_null());
}
#[test]
fn packed_raw_readback_matches_u16_with_independent_row_padding() {
    use fujimod_emulator_image_processing::raw::Packing;
    fn render(packing: Packing, padding: usize, mutate_after_start: bool) -> Vec<Vec<u8>> {
        let mut h = TestHost::new();
        let outputs: fujimod_emulator_imaging::exr2_isp::memory_outputs::MemoryOutputHandle =
            Default::default();
        for i in 0..2 {
            outputs
                .lock()
                .unwrap()
                .configure(
                    i,
                    Some(dma::Raster {
                        address: 0x9000 + i as u64 * 0x1000,
                        width: 6,
                        height: 6,
                        pitch: 16,
                    }),
                )
                .unwrap();
        }
        let bank: parameters::ParameterHandle = Default::default();
        let words = fujimod_emulator_devices::test_host::film_words();
        bank.lock().unwrap().words[..words.len()].copy_from_slice(&words);
        let mut wiring = input_wiring();
        wiring.memory_outputs = Some(outputs.clone());
        wiring.parameters = Some(bank);
        let mut d = ImageInput::new(input_options(), wiring).unwrap();
        let pitch = packing.row_bytes(6 + padding);
        h.ram[0x8000..0x8000 + pitch * 6].fill(0xa5);
        for y in 0..6 {
            for x in (0..6).step_by(2) {
                let a = (200 + y * 440 + x * 70) as u16;
                let b = a + 70;
                let at = 0x8000 + y * pitch + packing.row_bytes(x);
                match packing {
                    // Packed12 stores U12 samples that still color restores
                    // to the U14 domain of U16 RAW.
                    Packing::U16 => {
                        h.ram[at..at + 2].copy_from_slice(&(a << 2).to_le_bytes());
                        h.ram[at + 2..at + 4].copy_from_slice(&(b << 2).to_le_bytes());
                    }
                    Packing::Packed12 => h.ram[at..at + 3].copy_from_slice(&[
                        a as u8,
                        ((a >> 8) | (b << 4)) as u8,
                        (b >> 4) as u8,
                    ]),
                }
            }
        }
        let packed = packing == Packing::Packed12;
        for (offset, value) in [
            (0x394, if packed { 0x1000100 } else { 0x1000000 }),
            (0x398, 6 << 16),
            (0x39c, if packed { 0 } else { 0x40000 }),
            (0x3a0, 6),
            (
                0x3a4,
                if packed {
                    6 + padding as u32
                } else {
                    pitch as u32
                },
            ),
            (0x3a8, 0x8000),
            (0x3ac, if packed { 0xc004 } else { 0xc003 }),
            (0x3b8, 0xfb000000),
            (0x390, 1),
        ] {
            write(&mut d, &mut h, 0xfff10000 + offset, value);
        }
        if mutate_after_start {
            h.ram[0x8000..0x8000 + pitch * 6].fill(0);
        }
        assert!(h.effects.is_empty());
        h.now = 7;
        let mut result: Vec<Vec<u8>> = Vec::new();
        for transfer in &mut outputs.lock().unwrap().transfers {
            assert!(transfer.write(&mut h.cx()).unwrap());
        }
        for address in [0x9000, 0xa000] {
            result.push(
                (0..6)
                    .flat_map(|row| h.ram[address + row * 16..address + row * 16 + 12].to_vec())
                    .collect(),
            );
        }
        assert!(result[0].windows(4).any(|w| w != &result[0][..4]));
        result
    }
    let expected = render(Packing::U16, 0, false);
    for padding in [0, 2, 10] {
        assert_eq!(render(Packing::Packed12, padding, false), expected);
        assert_eq!(render(Packing::Packed12, padding, true), expected);
    }
}

#[test]
fn packed_raw_readback_refuses_unknown_controls_and_short_pitch() {
    for (offset, value) in [
        (0x394, 0x1100100),
        (0x398, (6 << 16) | 1),
        (0x39c, 1),
        (0x3a4, 4),
        (0x3a4, 7),
        (0x3ac, 0xc002),
        (0x3b8, 0xfb000100),
    ] {
        let mut h = TestHost::new();
        let mut d = ImageInput::new(input_options(), input_wiring()).unwrap();
        for (o, v) in [
            (0x394, 0x1000100),
            (0x398, 6 << 16),
            (0x39c, 0),
            (0x3a0, 6),
            (0x3a4, 6),
            (0x3a8, 0x8000),
            (0x3ac, 0xc004),
            (0x3b8, 0xfb000000),
            (offset, value),
        ] {
            write(&mut d, &mut h, 0xfff10000 + o, v);
        }
        let mut cx = h.cx();
        d.write(&mut cx, 0xfff10390, 4, 1);
        let refusal = cx.refusal().unwrap();
        assert!(
            !refusal.contains("no connected output"),
            "{offset:#x}: {refusal}"
        );
        assert!(h.effects.is_empty());
        assert_eq!(d.next_deadline(0), None);
    }
}

#[test]
fn raw_readback_waits_for_both_outputs_then_eof() {
    let mut h = TestHost::new();
    let outputs: fujimod_emulator_imaging::exr2_isp::memory_outputs::MemoryOutputHandle =
        Default::default();
    for i in 0..2 {
        outputs
            .lock()
            .unwrap()
            .configure(
                i,
                Some(dma::Raster {
                    address: 0x9000 + (i * 0x1000) as u64,
                    width: 6,
                    height: 6,
                    pitch: 16,
                }),
            )
            .unwrap();
    }
    let bank: parameters::ParameterHandle = Default::default();
    {
        let mut p = bank.lock().unwrap();
        p.words[0x200 / 4] = 0x1000100;
        p.words[0x204 / 4] = 0x100;
    }
    let mut w = input_wiring();
    w.parameters = Some(bank);
    w.memory_outputs = Some(outputs.clone());
    let mut d = ImageInput::new(input_options(), w).unwrap();
    for (o, v) in [
        (0x394, 0x1000000),
        (0x398, 6 << 16),
        (0x39c, 0x40000),
        (0x3a0, 6),
        (0x3a4, 12),
        (0x3a8, 0x8000),
        (0x3ac, 0xc003),
        (0x3b8, 0xfb000000),
        (0x390, 1),
    ] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(0), Some(8));
    h.now = 7;
    {
        let mut out = outputs.lock().unwrap();
        for (i, transfer) in out.transfers.iter_mut().enumerate().take(2) {
            assert!(transfer.write(&mut h.cx()).unwrap());
            Irq {
                core: 0,
                line: 44 + i as u32,
            }
            .raise(&mut h.cx())
            .unwrap();
        }
    }
    advance(&mut d, &mut h, 8);
    assert_eq!(h.irqs, [(0, 44), (0, 45), (0, 38)]);
    assert_eq!(read(&mut d, &mut h, 0xfff10000) & 2, 2);
    assert!(!outputs.lock().unwrap().active);
}

fn raw_readback_fixture() -> (
    TestHost,
    ImageInput,
    [OutputChannel; 2],
    fujimod_emulator_imaging::scene::ImageFrames,
    fujimod_emulator_devices::exr2::irq_routes::IrqRoutes,
) {
    use fujimod_emulator_imaging::analysis::ImageLayout;
    use fujimod_emulator_imaging::scene::ImageFrames;
    let mut h = TestHost::new();
    h.ram[0x9000..0x9100].fill(0xa5);
    h.ram[0xa000..0xa100].fill(0xa5);
    let memory: fujimod_emulator_imaging::exr2_isp::memory_outputs::MemoryOutputHandle =
        Default::default();
    let frames = ImageFrames::new(ImageLayout {
        width: 8,
        height: 2,
        stride: 16,
    })
    .unwrap();
    let channels = fujimod_emulator_imaging::exr2_isp::output_channels::OutputChannels::default();
    let routes = fujimod_emulator_devices::exr2::irq_routes::IrqRoutes::default();
    routes.set(44, Some(0)).unwrap();
    routes.set(45, Some(0)).unwrap();
    let make = |channel, base, irq| {
        OutputChannel::new(
            fujimod_emulator_imaging::exr2_isp::options::output::Options {
                stop_ticks: 2,
                clock: fujimod_emulator_imaging::exr2_isp::dma::Clock::Fixed { ticks: 5 },
                still_clock: None,
                geometry: fujimod_emulator_imaging::exr2_isp::options::output::GeometryPolicy::RefuseIncomplete,
                diagnostic_reads: false,
            },
            output::Wiring {
                channel,
                base,
                irq,
                channels: channels.clone(),
                routes: routes.clone(),
                frames: frames.clone(),
                memory_outputs: Some(memory.clone()),
            },
        )
        .unwrap()
    };
    let mut a = make(0, 0xfff12000, 44);
    let mut b = make(1, 0xfff13000, 45);
    for (d, base, address) in [(&mut a, 0xfff12000, 0x9000), (&mut b, 0xfff13000, 0xa000)] {
        for (offset, value) in [
            (0xb0, (5 << 16) | 7),
            (0xb4, 7),
            (0xc0, address),
            (0xc4, 16),
            (0, 0x10001),
        ] {
            write(d, &mut h, base + offset, value);
        }
    }
    let bank: parameters::ParameterHandle = Default::default();
    bank.lock().unwrap().words[0x200 / 4] = 0x1000100;
    bank.lock().unwrap().words[0x204 / 4] = 0x100;
    let mut wiring = input_wiring();
    wiring.parameters = Some(bank);
    wiring.memory_outputs = Some(memory.clone());
    let input = ImageInput::new(input_options(), wiring).unwrap();
    (h, input, [a, b], frames, routes)
}

#[test]
fn raw_transport_enable_keeps_both_preview_banks_running() {
    let (mut h, mut input, mut outputs, frames, _) = raw_readback_fixture();
    // RAW capture can run beside the preview outputs. Enabling FFF10004 bit0
    // must not starve their first completion after an input reconfiguration.
    write(&mut input, &mut h, 0xfff10004, 0x10001);
    for index in 1..=2 {
        let tick = (index - 1) * 6;
        frames
            .publish(
                fujimod_emulator_imaging::scene::FrameEdge { index, tick },
                &[7; 32],
            )
            .unwrap();
        for output in &mut outputs {
            advance(output, &mut h, tick);
        }
        assert_eq!(h.irqs.len(), (index as usize - 1) * 2);
        for output in &mut outputs {
            advance(output, &mut h, tick + 5);
        }
        assert_eq!(h.irqs.len(), index as usize * 2);
        assert_eq!(&h.ram[0x9000..0x9010], &[7; 16]);
        assert_eq!(&h.ram[0xa000..0xa010], &[7; 16]);
        for (channel, output) in outputs.iter_mut().enumerate() {
            write(output, &mut h, 0xfff120d4 + channel as u64 * 0x1000, 1);
        }
    }
    assert_eq!(h.irqs, [(0, 44), (0, 45), (0, 44), (0, 45)]);
}

#[test]
fn raw_readback_flows_through_both_output_channels_before_eof() {
    let (mut h, mut input, [mut a, mut b], frames, routes) = raw_readback_fixture();
    write(&mut input, &mut h, 0xfff10004, 0x10001);
    for (offset, value) in [
        (0x394, 0x1000000),
        (0x398, 6 << 16),
        (0x39c, 0x40000),
        (0x3a0, 6),
        (0x3a4, 12),
        (0x3a8, 0x8000),
        (0x3ac, 0xc003),
        (0x3b8, 0xfb000000),
        (0x390, 1),
    ] {
        write(&mut input, &mut h, 0xfff10000 + offset, value);
    }
    // An active memory readback owns the banks even if a sensor frame arrives.
    frames
        .publish(
            fujimod_emulator_imaging::scene::FrameEdge { index: 1, tick: 0 },
            &[7; 32],
        )
        .unwrap();
    assert_eq!(a.next_deadline(0), Some(0));
    // Repeating the current geometry is an idempotent register write even
    // while the memory input is filling the latched output raster.
    write(&mut a, &mut h, 0xfff120b0, (5 << 16) | 7);
    write(&mut b, &mut h, 0xfff130c4, 16);
    // Destination registers stage the next frame. The current transfer and
    // its output reservation keep the addresses sampled at START.
    h.ram[0xb000..0xb100].fill(0xa5);
    h.ram[0xc000..0xc100].fill(0xa5);
    write(&mut a, &mut h, 0xfff120c0, 0xb000);
    write(&mut b, &mut h, 0xfff130c0, 0xc000);
    advance(&mut a, &mut h, 0);
    advance(&mut b, &mut h, 0);
    assert_eq!(a.next_deadline(0), Some(7));
    advance(&mut a, &mut h, 6);
    assert!(h.effects.is_empty());
    advance(&mut a, &mut h, 7);
    assert_eq!(h.effects.len(), 14);
    assert!(h.effects[..12].iter().all(|e| *e == "dma"));
    assert_eq!(h.effects[12..], ["irq", "irq"]);
    assert_eq!(&h.ram[0xb000..0xb100], &[0xa5; 256]);
    assert_eq!(&h.ram[0xc000..0xc100], &[0xa5; 256]);
    for address in [0x9000, 0xa000] {
        for row in 0..6 {
            assert_ne!(
                &h.ram[address + row * 32..address + row * 32 + 16],
                &[0xa5; 16]
            );
            assert_eq!(
                &h.ram[address + row * 32 + 16..address + (row + 1) * 32],
                &[0xa5; 16]
            );
        }
    }
    write(&mut a, &mut h, 0xfff120d4, 1);
    write(&mut b, &mut h, 0xfff130d4, 1);
    advance(&mut input, &mut h, 8);
    assert_eq!(h.irqs, [(0, 44), (0, 45), (0, 38)]);
    // A second START can arrive before the output model observes the idle
    // input. Its new deadline must latch the newly programmed IRQ owners.
    routes.set(44, Some(1)).unwrap();
    routes.set(45, Some(1)).unwrap();
    write(&mut input, &mut h, 0xfff10390, 1);
    assert_eq!(a.next_deadline(8), Some(8));
    advance(&mut a, &mut h, 8);
    advance(&mut a, &mut h, 15);
    advance(&mut input, &mut h, 16);
    assert_ne!(&h.ram[0xb000..0xb010], &[0xa5; 16]);
    assert_ne!(&h.ram[0xc000..0xc010], &[0xa5; 16]);
    assert_eq!(
        h.irqs,
        [(0, 44), (0, 45), (0, 38), (1, 44), (1, 45), (0, 38)]
    );
}

#[test]
fn raw_readback_only_uses_armed_output_banks_and_their_irq_routes() {
    use fujimod_emulator_imaging::analysis::ImageLayout;
    use fujimod_emulator_imaging::scene::ImageFrames;
    for mask in 0..4 {
        let mut h = TestHost::new();
        h.ram[0x9000..0xb000].fill(0xa5);
        let memory: fujimod_emulator_imaging::exr2_isp::memory_outputs::MemoryOutputHandle =
            Default::default();
        let channels =
            fujimod_emulator_imaging::exr2_isp::output_channels::OutputChannels::default();
        let routes = fujimod_emulator_devices::exr2::irq_routes::IrqRoutes::default();
        let frames = ImageFrames::new(ImageLayout {
            width: 6,
            height: 6,
            stride: 12,
        })
        .unwrap();
        let mut banks = Vec::new();
        for i in 0..2 {
            if mask & (1 << i) != 0 {
                routes.set(44 + i, Some(0)).unwrap();
            }
            let base = 0xfff12000 + i as u64 * 0x1000;
            let mut bank = OutputChannel::new(
                fujimod_emulator_imaging::exr2_isp::options::output::Options {
                    stop_ticks: 2,
                    clock: dma::Clock::Fixed { ticks: 5 },
                    still_clock: None,
                    geometry: fujimod_emulator_imaging::exr2_isp::options::output::GeometryPolicy::RefuseIncomplete,
                    diagnostic_reads: false,
                },
                output::Wiring {
                    base,
                    irq: 44 + i,
                    channel: i as usize,
                    channels: channels.clone(),
                    routes: routes.clone(),
                    frames: frames.clone(),
                    memory_outputs: Some(memory.clone()),
                },
            )
            .unwrap();
            for (offset, value) in [
                (0xb0, (5 << 16) | 7),
                (0xb4, 7),
                (0xc0, 0x9000 + i * 0x1000),
                (0xc4, 8),
            ] {
                write(&mut bank, &mut h, base + offset, value);
            }
            if mask & (1 << i) != 0 {
                write(&mut bank, &mut h, base, 0x10001);
            }
            banks.push(bank);
        }
        let mut wiring = input_wiring();
        let parameters: parameters::ParameterHandle = Default::default();
        parameters.lock().unwrap().words[0x200 / 4] = 0x1000100;
        parameters.lock().unwrap().words[0x204 / 4] = 0x100;
        wiring.parameters = Some(parameters);
        wiring.memory_outputs = Some(memory);
        let mut input = ImageInput::new(input_options(), wiring).unwrap();
        for (offset, value) in [
            (0x394, 0x1000000),
            (0x398, 6 << 16),
            (0x39c, 0x40000),
            (0x3a0, 6),
            (0x3a4, 12),
            (0x3a8, 0x8000),
            (0x3ac, 0xc003),
            (0x3b8, 0xfb000000),
            (0x390, 1),
        ] {
            write(&mut input, &mut h, 0xfff10000 + offset, value);
        }
        for bank in &mut banks {
            advance(bank, &mut h, 0);
        }
        assert!(h.effects.is_empty());
        for bank in &mut banks {
            advance(bank, &mut h, 7);
        }
        advance(&mut input, &mut h, 8);
        let mut expected: Vec<_> = (0..2)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| (0, 44 + i))
            .collect();
        expected.push((0, 38));
        assert_eq!(h.irqs, expected, "armed mask {mask}");
        for i in 0..2 {
            let address = 0x9000 + i * 0x1000;
            assert_eq!(
                h.ram[address..address + 12] == [0xa5; 12],
                mask & (1 << i) == 0
            );
        }
    }
}

#[test]
fn register_input_needs_no_color_layout_until_readback_is_connected() {
    let mut options = input_options();
    options.cfa = None;
    assert!(ImageInput::new(options.clone(), input_wiring()).is_ok());
    let mut wiring = input_wiring();
    wiring.memory_outputs = Some(Default::default());
    assert!(ImageInput::new(options, wiring).is_err());
}

#[test]
fn source_mask_clock_keeps_line_geometry_out_of_the_frame_period() {
    let mut o = input_options();
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::SourceMask,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Periodic {
            period_ticks: 200000,
            first_delay_ticks: None,
        },
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, input_wiring()).unwrap();
    let mut h = TestHost::new();
    write(&mut d, &mut h, 0xfff10000, 0);
    advance(&mut d, &mut h, 2);
    write(&mut d, &mut h, 0xfff10024, 1040);
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    assert_eq!(d.next_deadline(0), Some(200002));
    advance(&mut d, &mut h, 1040);
    assert!(h.irqs.is_empty());
    advance(&mut d, &mut h, 200002);
    assert_eq!(h.irqs, [(0, 39), (1, 41)]);
    assert_eq!(read(&mut d, &mut h, 0xfff10384), 0x201);
    write(&mut d, &mut h, 0xfff10388, 0);
    write(&mut d, &mut h, 0xfff10024, 1100);
    assert_eq!(d.next_deadline(200000), Some(400002));
    advance(&mut d, &mut h, 400002);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (1, 41)]);
}

#[test]
fn programmed_input_extent_is_a_shared_peer_value_and_restores_with_registers() {
    let grid = std::sync::Arc::new(std::sync::Mutex::new([1, 1]));
    let mut wiring = input_wiring();
    wiring.statistics_grid = Some(grid.clone());
    let mut d = ImageInput::new(input_options(), wiring).unwrap();
    let mut m = TestHost::new();
    write(&mut d, &mut m, 0xfff10028, 2495);
    write(&mut d, &mut m, 0xfff1002c, 437);
    let saved = d.checkpoint().unwrap();
    let fingerprint = d.fingerprint().unwrap();
    assert_eq!(*grid.lock().unwrap(), [2496, 438]);
    write(&mut d, &mut m, 0xfff1002c, 231);
    assert_eq!(*grid.lock().unwrap(), [2496, 232]);
    d.restore_checkpoint(&saved).unwrap();
    assert_eq!(*grid.lock().unwrap(), [2496, 438]);
    assert_eq!(fingerprint, d.fingerprint().unwrap());
}

#[test]
fn physical_scan_period_changes_phase_edges_without_host_observation_effects() {
    let mut o = input_options();
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Periodic {
            period_ticks: 100,
            first_delay_ticks: Some(90),
        },
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let period = std::sync::Arc::new(std::sync::Mutex::new(10));
    let mut w = input_wiring();
    w.frame_period = Some(period.clone());
    let edges = w.edges.clone();
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    for (o, v) in [(0x48, 1), (0x38c, 0x10003)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    assert_eq!(d.next_deadline(0), Some(10));
    advance(&mut d, &mut h, 10);
    assert_eq!(edges.lock().unwrap()[0].unwrap().tick, 10);
    write(&mut d, &mut h, 0xfff10388, 1);
    *period.lock().unwrap() = 4;
    let before = d.save();
    assert_eq!(d.next_deadline(10), Some(10));
    assert_eq!(d.next_deadline(10), Some(10));
    assert_eq!(d.save(), before);
    advance(&mut d, &mut h, 10);
    assert_eq!(d.next_deadline(10), Some(14));
    advance(&mut d, &mut h, 13);
    assert_eq!(edges.lock().unwrap()[0].unwrap().tick, 10);
    advance(&mut d, &mut h, 14);
    assert_eq!(edges.lock().unwrap()[0].unwrap().tick, 14);
}

#[test]
fn raw_window_crops_sensor_coordinates_and_preserves_aligned_row_padding() {
    use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
    for packed in [false, true] {
        let frames = std::sync::Arc::new(std::sync::Mutex::new(SensorFrames::new(
            Frame::new(6, 4, FramePixels::Raw16((0..24).collect())).unwrap(),
        )));
        let sensor = fujimod_emulator_parts_sensor::sensor::Sensor::new(
            fujimod_emulator_parts_sensor::sensor::Options {
                width: 6,
                height: 4,
                image_area: [0, 0, 6, 4],
                cfa: cfa(),
                black: 0,
                full_scale: 4095,
                reference_white: [256; 3],
            },
            frames,
        )
        .unwrap();
        let mut o = input_options();
        o.sensor_period_ticks = Some(10);
        let mut w = input_wiring();
        w.sensor = Some(sensor);
        let mut d = ImageInput::new(o, w).unwrap();
        let mut h = TestHost::new();
        h.ram[0x8000..0x8400].fill(0xa5);
        for (offset, value) in [
            (4, 1 | if packed { 0x10000 } else { 0 }),
            (0x14, 2 << 16 | 1),
            (0x18, 1 << 16 | 1),
            (0x24, 2),
            (0x354, 0x10300000),
            (0x358, 0x8000),
            (0x35c, 1),
            (0x360, 16),
        ] {
            write(&mut d, &mut h, 0xfff10000 + offset, value);
        }
        advance(&mut d, &mut h, 10);
        assert!(h.effects.is_empty());
        advance(&mut d, &mut h, 15);
        let (pitch, first, second): (usize, Vec<u8>, Vec<u8>) = if packed {
            (400, vec![8, 0x90, 0], vec![14, 0xf0, 0])
        } else {
            (144, vec![8, 0, 9, 0], vec![14, 0, 15, 0])
        };
        assert_eq!(&h.ram[0x8000..0x8000 + first.len()], &first);
        assert_eq!(
            &h.ram[0x8000 + pitch..0x8000 + pitch + second.len()],
            &second
        );
        assert!(
            h.ram[0x8000 + first.len()..0x8000 + pitch]
                .iter()
                .all(|v| *v == 0xa5)
        );
        assert_eq!(h.ram[0x8000 + pitch * 2], 0xa5);
        assert_eq!(h.irqs, [(0, 36)]);
        write(&mut d, &mut h, 0xfff10350, 1);
        write(&mut d, &mut h, 0xfff10014, 5 << 16 | 1);
        h.effects.clear();
        h.now = 20;
        let mut cx = h.cx();
        d.advance(&mut cx);
        assert!(cx.refusal().unwrap().contains("bounded input window"));
        assert!(h.effects.is_empty());
    }
}

#[test]
fn raw_readback_retains_captured_color_phase_after_sensor_capture_is_disabled() {
    use fujimod_emulator_image_processing::raw::Cfa;
    let layout: Vec<u8> = (0..36).map(|i| ((i / 6 + i % 6) % 3) as u8).collect();
    let sensor = Cfa::new(layout.clone()).unwrap();
    for (left, top) in [(0, 62), (4, 3)] {
        let mut h = TestHost::new();
        let outputs: memory_outputs::MemoryOutputHandle = Default::default();
        outputs
            .lock()
            .unwrap()
            .configure(
                0,
                Some(dma::Raster {
                    address: 0x9000,
                    width: 6,
                    height: 6,
                    pitch: 12,
                }),
            )
            .unwrap();
        for y in 0..6 {
            for x in 0..6 {
                let value = [400u16, 800, 1600][sensor.color(left + x, top + y)];
                let at = 0x8000 + (y * 6 + x) * 2;
                h.ram[at..at + 2].copy_from_slice(&value.to_le_bytes());
            }
        }
        let bank: parameters::ParameterHandle = Default::default();
        let mut words = film_words();
        words[0x200 / 4] = 1024 | (512 << 16);
        words[0x204 / 4] = 256;
        bank.lock().unwrap().words[..words.len()].copy_from_slice(&words);
        let mut wiring = input_wiring();
        wiring.parameters = Some(bank);
        wiring.memory_outputs = Some(outputs.clone());
        let mut options = input_options();
        options.cfa = Some(layout.clone());
        let mut device = ImageInput::new(options, wiring).unwrap();
        // Restore the DMA-owned origin with its captured bytes. Turning off
        // sensor capture does not change the color layout of that allocation.
        let mut checkpoint = device.save();
        checkpoint[0]["raw_origins"] = serde_json::json!({"32768": [left, top]});
        device.restore(&checkpoint).unwrap();
        for (offset, value) in [
            (4, 0),
            (0x394, 0x1000000),
            (0x398, 6 << 16),
            (0x39c, 0x40000),
            (0x3a0, 6),
            (0x3a4, 12),
            (0x3a8, 0x40008000),
            (0x3ac, 0xc003),
            (0x3b8, 0xfb000000),
            (0x390, 1),
        ] {
            write(&mut device, &mut h, 0xfff10000 + offset, value);
        }
        h.now = 7;
        assert!(
            outputs.lock().unwrap().transfers[0]
                .write(&mut h.cx())
                .unwrap()
        );
        assert!(
            h.ram[0x9000..0x9048]
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[2..] == [128, 128])
        );
    }
}

#[test]
fn record_phase_has_an_independent_register_gated_frame_edge() {
    let mut h = TestHost::new();
    let mut o = input_options();
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Periodic {
            period_ticks: 10,
            first_delay_ticks: None,
        },
        secondary: true,
        companion_secondary: true,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, input_wiring()).unwrap();
    write(&mut d, &mut h, 0xfff10048, 1);
    write(&mut d, &mut h, 0xfff1038c, 0x10203);
    advance(&mut d, &mut h, 10);
    assert_eq!(h.irqs, [(0, 39), (1, 41), (0, 40)]);
    h.irqs.clear();
    // The two ACK-controlled phases remain pending. They do not suppress
    // the independent record frame edge used by the processing pipeline.
    advance(&mut d, &mut h, 20);
    advance(&mut d, &mut h, 30);
    assert_eq!(h.irqs, [(0, 40), (0, 40)]);
    h.irqs.clear();
    write(&mut d, &mut h, 0xfff1038c, 0x10003);
    advance(&mut d, &mut h, 40);
    assert_eq!(h.irqs, [(0, 40)]);
    h.irqs.clear();
    write(&mut d, &mut h, 0xfff1038c, 0x10203);
    advance(&mut d, &mut h, 50);
    assert_eq!(h.irqs, [(0, 40)]);
    h.irqs.clear();
    write(&mut d, &mut h, 0xfff10048, 0);
    advance(&mut d, &mut h, 60);
    assert!(h.irqs.is_empty());
}
#[test]
fn started_comparators_fire_once_at_their_frame_point_and_release_the_curtains() {
    // X-E2S camera: comparators 0 and 1 read 0x80010003 while a still
    // waits for its curtains and 0x3 afterwards; stock refuses to reprogram a
    // started comparator, so a comparator that never fired kept every later
    // still's curtain points out. Light runs from comparator 0's edge to
    // comparator 1's plus the declared offset.
    use fujimod_emulator_imaging::exposure::{Calibration, Exposure};
    use fujimod_emulator_imaging::scene::{Frame, FramePixels, SensorFrames};
    use std::sync::{Arc, Mutex};
    let frames = Arc::new(Mutex::new(SensorFrames::new(
        Frame::new(2, 1, FramePixels::Rgb24(vec![128; 6].into())).unwrap(),
    )));
    let wire = Arc::new(Mutex::new(Exposure::default()));
    let iris = Arc::new(Mutex::new(8.));
    let mut sensor = fujimod_emulator_parts_sensor::sensor::Sensor::new(
        fujimod_emulator_parts_sensor::sensor::Options {
            width: 2,
            height: 1,
            image_area: [0, 0, 2, 1],
            cfa: cfa(),
            black: 0,
            full_scale: 4095,
            reference_white: [256; 3],
        },
        frames,
    )
    .unwrap();
    let mut controls = fujimod_emulator_parts_sensor::xtrans16::Sensor::new(
        fujimod_emulator_parts_sensor::xtrans16::Options {
            pixel_clock_hz: 33_000_000,
            shutter: None,
            rolling_references: vec![],
            mode_change_frames: 0,
            synced_modes: vec![],
            preview_field: None,
            curtains: Some(fujimod_emulator_parts_sensor::xtrans16::Curtains {
                first_output: 0,
                second_output: 1,
                light_offset_seconds: 0.00042,
            }),
        },
        wire.clone(),
        iris.clone(),
    )
    .unwrap();
    controls
        .attach_frame_clock(Arc::new(Mutex::new(0)), 12_000_000)
        .unwrap();
    sensor
        .attach_controls(
            Box::new(controls),
            Calibration {
                full_scale: 4095,
                reference_white: [256; 3],
                saturation_lux_seconds: 1.,
                color_sample_weights: [2, 5, 2],
            },
            wire.clone(),
            iris,
        )
        .unwrap();
    sensor.command(&[0x81, 1, 4, 0, 0, 0, 0, 0]).unwrap();
    let mut w = input_wiring();
    w.frame_period = Some(Arc::new(Mutex::new(10)));
    w.sensor = Some(sensor);
    let first = fujimod_emulator_devices::signals::Level::new(false);
    w.comparator_outputs[0] = Some(first.clone());
    let mut o = input_options();
    o.sensor_period_ticks = Some(100);
    o.clock = Some(fujimod_emulator_imaging::exr2_isp::options::input::Clock {
        mode: fujimod_emulator_imaging::exr2_isp::options::input::ClockMode::InputEnable,
        source: fujimod_emulator_imaging::exr2_isp::options::input::ClockSource::Sensor {},
        secondary: false,
        companion_secondary: false,
        gate_start_edges: false,
    });
    let mut d = ImageInput::new(o, w).unwrap();
    let mut h = TestHost::new();
    for (o, v) in [(0x48, 1), (0x38c, 0x10201)] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    advance(&mut d, &mut h, 5);
    write(&mut d, &mut h, 0xfff1038c, 0x10203);
    // Points: clock 33 (12 ticks) and clock 66 (24 ticks) into the next frame.
    for (o, v) in [
        (0xc8, 0x0021_0000),
        (0xdc, 0x0042_0000),
        (0xc4, 0x8001_0003),
        (0xd8, 0x8001_0003),
    ] {
        write(&mut d, &mut h, 0xfff10000 + o, v);
    }
    // The output bit is the hardware's: a start leaves it, a fire toggles it.
    assert!(!first.high());
    advance(&mut d, &mut h, 10);
    advance(&mut d, &mut h, 15);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x1_0003);
    assert!(!first.high());
    // Before the first curtain only closed-shutter frame periods integrate.
    assert!(wire.lock().unwrap().seconds < 1e-6);
    advance(&mut d, &mut h, 23);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8000_0003);
    assert!(first.high());
    assert_eq!(read(&mut d, &mut h, 0xfff100d8), 0x1_0003);
    advance(&mut d, &mut h, 35);
    assert_eq!(read(&mut d, &mut h, 0xfff100d8), 0x8000_0003);
    let light = wire.lock().unwrap().seconds;
    assert!(
        (light - (12. / 12_000_000. + 0.00042)).abs() < 1e-9,
        "{light}"
    );
    // A comparator fires once: later frames leave it and the exposure alone.
    advance(&mut d, &mut h, 60);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8000_0003);
    assert_eq!(wire.lock().unwrap().seconds, light);
    // X70 1.10 acknowledges a phase by writing 2 over 3 in this word, also
    // while the fired comparator's output is high.
    write(&mut d, &mut h, 0xfff1013c, 1);
    write(&mut d, &mut h, 0xfff100d8, 2);
    assert_eq!(read(&mut d, &mut h, 0xfff100d8), 0x8000_0002);
    advance(&mut d, &mut h, 62);
    assert_eq!(read(&mut d, &mut h, 0xfff100d8), 0x8000_0003);
    // X-E2S card 49: restarted, the comparator keeps its output high until
    // its next fire drops it (0x80010003, then 0x3); the first curtain is
    // released on that fall.
    write(&mut d, &mut h, 0xfff100c4, 0x8001_0003);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x8001_0003);
    assert!(first.high());
    advance(&mut d, &mut h, 110);
    advance(&mut d, &mut h, 125);
    assert_eq!(read(&mut d, &mut h, 0xfff100c4), 0x3);
    assert!(!first.high());
}
