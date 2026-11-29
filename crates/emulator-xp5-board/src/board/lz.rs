//! Connect the selected XP5 LZ window to the register engine.
use fujimod_emulator_devices::graph::DeviceGraph;
use fujimod_emulator_devices::lz_osd::Decompressor;
use fujimod_emulator_devices::lz_osd::OsdCodec;
use fujimod_emulator_xp5_display::lz::{AddressHigh, PlaneCodec, RunLengthCodec};
use std::sync::{Arc, Mutex};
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
    if let Some(key) = options.keys().find(|key| *key != "osd_transport") {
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
