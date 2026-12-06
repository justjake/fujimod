//! Connect the selected XP5 LZ window to the register engine.
use fujimod_emulator_devices::graph::{ClockGate, DeviceGraph, DeviceWindow, Mapping};
use fujimod_emulator_devices::lz_osd::Decompressor;
use fujimod_emulator_devices::lz_osd::OsdCodec;
use fujimod_emulator_xp5_display::lz::{AddressHigh, PlaneCodec, RunLengthCodec};
use fujimod_emulator_xp5_io::gates::Gates;
use std::any::Any;
use std::sync::{Arc, Mutex};

/// The window options `wire_clock` reads.
const CLOCK_OPTIONS: [&str; 4] = ["clock_block", "clock_stall", "clock_register", "clock_bit"];

/// `osd_transport` selects what the OSD converter writes: `"emulator"` (default, linear pixels
/// and a private header) or `"run-length"` (the camera's lines and lengths).
pub fn register(
    bus: &mut DeviceGraph,
    base: u64,
    size: u64,
    options: &toml::Table,
) -> Result<(), String> {
    let codec: Box<dyn OsdCodec> = match options.get("osd_transport").map(|v| v.as_str()) {
        None | Some(Some("emulator")) => Box::new(PlaneCodec),
        Some(Some("run-length")) => Box::new(RunLengthCodec),
        Some(other) => return Err(format!("lz: unknown osd_transport {other:?}")),
    };
    if let Some(key) = options
        .keys()
        .find(|key| *key != "osd_transport" && !CLOCK_OPTIONS.contains(&key.as_str()))
    {
        return Err(format!("lz: unknown option {key}"));
    }
    let high = Arc::new(Mutex::new([0; 2]));
    bus.register(0xff90e708, 8, Box::new(AddressHigh(high.clone())))?;
    bus.register(
        base,
        size,
        Box::new(Decompressor::new(base, 201, high, Some(codec))),
    )?;
    Ok(())
}

pub(super) fn wire_clock(bus: &mut DeviceGraph, window: &DeviceWindow) -> Result<(), String> {
    let (block, stall) = match (
        window.options.get("clock_block"),
        window.options.get("clock_stall"),
    ) {
        (None, None) => return Ok(()),
        (Some(toml::Value::String(block)), Some(toml::Value::Boolean(stall))) => (block, *stall),
        _ => return Err("invalid LZ clock gate".into()),
    };
    let register_address = window
        .options
        .get("clock_register")
        .and_then(toml::Value::as_integer)
        .and_then(|v| u64::try_from(v).ok())
        .ok_or("invalid clock register")?;
    let bit = window
        .options
        .get("clock_bit")
        .and_then(toml::Value::as_integer)
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v < 32)
        .ok_or("invalid clock bit")?;
    let source = bus.at(register_address)?;
    let source: &dyn Any = &*bus.nodes[source].device;
    let register = source
        .downcast_ref::<Gates>()
        .and_then(|gates| gates.register_mirror(register_address))
        .ok_or("LZ requires its clock-controller latch")?;
    let target = bus.at(window.base)?;
    let engine: &mut dyn Any = &mut *bus.nodes[target].device;
    engine
        .downcast_mut::<Decompressor>()
        .ok_or("LZ clock gate requires an LZ engine")?
        .wire_clock(register, 1 << bit);
    bus.gate_mmio(
        target,
        ClockGate {
            block: block.clone(),
            mapping: Mapping {
                base: window.base,
                size: window.size,
            },
            stall,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_catalog_resolution::ResolvedConfiguration;
    use fujimod_emulator::board::bus::{Bus, Mode};
    use fujimod_emulator_devices::Device;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;

    const CLOCK_REGISTER: u64 = 0xff90c310;

    #[test]
    fn ungated_lz_still_answers_with_clock_clear() {
        let mut graph = DeviceGraph::new();
        register(&mut graph, 0xff980000, 0x1000, &toml::Table::new()).unwrap();
        graph
            .register(0xff90c000, 0x1000, Box::new(Gates::new(false)))
            .unwrap();
        let mut bus = Bus::from_graph_one_bus(Mode::Strict, graph).unwrap();
        let mut host = RecordingHost::default();
        assert_eq!(
            bus.access(&mut host, 0, 0x1000, 0xff980064, 4, None)
                .unwrap(),
            0x1010001
        );
    }

    #[test]
    fn lz_uses_configured_clock_register_and_bit() {
        let resolved = ResolvedConfiguration::bundled("xh2s-730").unwrap();
        let windows =
            crate::boot::device_windows(&resolved, &crate::boot::catalog_dram(&resolved)).unwrap();
        let mut window = windows.iter().find(|w| w.kind == "lz").unwrap().clone();
        window
            .options
            .insert("clock_register".into(), toml::Value::Integer(0xff90c314));
        window
            .options
            .insert("clock_bit".into(), toml::Value::Integer(5));
        let mut graph = DeviceGraph::new();
        register(&mut graph, window.base, window.size, &window.options).unwrap();
        graph
            .register(0xff90c000, 0x1000, Box::new(Gates::new(false)))
            .unwrap();
        wire_clock(&mut graph, &window).unwrap();
        let mut bus = Bus::from_graph_one_bus(Mode::Strict, graph).unwrap();
        let mut host = RecordingHost::default();
        let status = window.base + 0x64;
        assert!(bus.access(&mut host, 0, 0x1000, status, 4, None).is_err());
        bus.access(&mut host, 0, 0x1004, 0xff90c314, 4, Some(1 << 5))
            .unwrap();
        assert_eq!(
            bus.access(&mut host, 0, 0x1008, status, 4, None).unwrap(),
            0x1010001
        );
    }

    #[test]
    fn xh2s_lz_stalls_when_the_clock_controller_disables_it() {
        let resolved = ResolvedConfiguration::bundled("xh2s-730").unwrap();
        let windows =
            crate::boot::device_windows(&resolved, &crate::boot::catalog_dram(&resolved)).unwrap();
        let window = windows.iter().find(|w| w.kind == "lz").unwrap();

        let mut graph = DeviceGraph::new();
        register(&mut graph, window.base, window.size, &window.options).unwrap();
        let source = graph
            .register(0xff90c000, 0x1000, Box::new(Gates::new(false)))
            .unwrap();
        wire_clock(&mut graph, window).unwrap();

        let mut bus = Bus::from_graph_one_bus(Mode::Strict, graph).unwrap();
        let mut host = RecordingHost::default();
        let status = window.base + 0x64;
        let read =
            |bus: &mut Bus, host: &mut RecordingHost| bus.access(host, 0, 0x1000, status, 4, None);
        assert!(
            read(&mut bus, &mut host)
                .unwrap_err()
                .contains("lz is unclocked")
        );

        bus.access(&mut host, 0, 0x1004, CLOCK_REGISTER, 4, Some(0x4000))
            .unwrap();
        assert_eq!(read(&mut bus, &mut host).unwrap(), 0x1010001);
        bus.access(&mut host, 0, 0x1008, window.base + 0x40, 4, Some(1))
            .unwrap();
        let enabled = bus.device::<Gates>(source).unwrap().checkpoint().unwrap();

        bus.access(&mut host, 0, 0x100c, CLOCK_REGISTER, 4, Some(0x2000))
            .unwrap();
        assert!(
            read(&mut bus, &mut host)
                .unwrap_err()
                .contains("lz is unclocked")
        );
        bus.device_mut::<Gates>(source)
            .unwrap()
            .restore_checkpoint(&enabled)
            .unwrap();
        assert_eq!(read(&mut bus, &mut host).unwrap(), 0x1010001);
    }

    #[cfg(not(target_os = "emscripten"))]
    #[test]
    fn xh2s_lz_clock_fault_matches_in_parallel_windows() {
        use fujimod_catalog_configuration::RunEngine;
        use fujimod_emulator::board::factory::{
            Graph, MemoryMap, Options, Peripheral, Processor, Ram,
        };
        use fujimod_emulator::board::memory::BusMapping;
        use fujimod_emulator_cpu::{ExecutionPolicy, Model, Register, timeline::Ratio};

        let resolved = ResolvedConfiguration::bundled("xh2s-730").unwrap();
        let windows =
            crate::boot::device_windows(&resolved, &crate::boot::catalog_dram(&resolved)).unwrap();
        let window = windows.iter().find(|w| w.kind == "lz").unwrap();
        let status = window.base + 0x64;
        let pc = 0x4000;
        let run = |parallel| {
            let mut devices = DeviceGraph::new();
            register(&mut devices, window.base, window.size, &window.options).unwrap();
            devices
                .register(0xff90c000, 0x1000, Box::new(Gates::new(false)))
                .unwrap();
            wire_clock(&mut devices, window).unwrap();
            let bus = Bus::from_graph_one_bus(Mode::Strict, devices).unwrap();
            let options =
                Options::new(RunEngine::Unicorn).with_translation_cache_size_bytes(1 << 20);
            let options = if parallel {
                options.with_parallel_windows(100).unwrap()
            } else {
                options
            };
            let mut board = Graph {
                processors: vec![Processor {
                    model: Model::ArmV8A,
                    cpu_backend: Default::default(),
                    registers: vec![(Register::Pc, pc), (Register::X(1), status)],
                    released: true,
                    parked_until_sgi: false,
                    mprofile: None,
                    rprofile: None,
                }],
                ram: vec![Ram {
                    base: pc,
                    size: 0x4000,
                }],
                dma_mappings: vec![BusMapping::ram(pc, 0x4000)],
                mappings: vec![MemoryMap {
                    core: 0,
                    address: pc,
                    physical: pc,
                    size: 0x4000,
                    permissions: 7,
                }],
                peripherals: vec![Peripheral {
                    core: 0,
                    address: window.base,
                    physical: window.base,
                    size: window.size as usize,
                }],
                decoders: vec![],
                instructions_per_tick: Ratio::new(1, 1).unwrap(),
            }
            .build(options, bus, None)
            .unwrap();
            if parallel {
                board
                    .set_execution_policy(ExecutionPolicy::Interactive)
                    .unwrap();
            }
            let code = [0xb940_0020u32, 0xd503_207f]; // ldr w0,[x1]; wfi
            let bytes: Vec<_> = code.into_iter().flat_map(u32::to_le_bytes).collect();
            board.write_physical(pc, &bytes).unwrap();
            let result = board.run_until(100, 8);
            let faults = board.clock_faults().unwrap();
            let Err(error) = result else {
                let word = board.read_register(0, Register::X(0)).unwrap();
                panic!("unclocked LZ read returned {word:#x} with clock faults {faults:?}");
            };
            assert!(
                error.contains(&format!(
                    "lz is unclocked: CPU0 stalled at PC={pc:#x} accessing {status:#x}"
                )),
                "{error}"
            );
            faults
        };

        let serial = run(false);
        assert_eq!(serial.len(), 1);
        assert_eq!(serial[0]["kind"], "unclocked-mmio");
        assert_eq!(serial[0]["pc"], pc);
        assert_eq!(serial[0]["address"], status);
        assert_eq!(serial[0]["size"], 4);
        assert_eq!(serial[0]["write"], false);
        assert_eq!(run(true), serial);
    }
}
