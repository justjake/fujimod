//! XP5 renderer windows from the selected processor configuration.
use fujimod_emulator_devices::graph::{DeviceGraph, DeviceWindow};
use fujimod_emulator_ip_dmp::smaph::{PixmapReadback, Renderer};
use fujimod_emulator_xp5_display::renderer::AddressHigh;
pub fn register(bus: &mut DeviceGraph, window: &DeviceWindow) -> Result<(), String> {
    let (base, size) = (window.base, window.size);
    if base != 0xff93c000 || size != 0x3000 {
        return Err("DMP renderer requires ff93c000+3000".into());
    }
    if window
        .options
        .keys()
        .any(|key| key != "preserve_rgba8_pixmap_words")
    {
        return Err("unknown DMP renderer option".into());
    }
    let preserve = window
        .options
        .get("preserve_rgba8_pixmap_words")
        .map(|value| {
            value
                .as_bool()
                .ok_or("preserve_rgba8_pixmap_words must be a boolean")
        })
        .transpose()?
        .unwrap_or(false);
    let readback = if preserve {
        PixmapReadback::PreservesRgba8Words
    } else {
        PixmapReadback::RotatesChannels
    };
    bus.register(base, size, Box::new(Renderer::new(base, 153, readback)?))?;
    bus.register(0xff90e73c, 4, Box::new(AddressHigh))?;
    Ok(())
}
