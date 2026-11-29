//! XP5 DMA high-address registers and an explicitly selected OSD transport.
//! The register-level engine is shared in `crate::lz_osd`.
use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_devices::{Cx, Device};
use fujimod_framebuffer_xp5::emulator_codec as codec;
use serde_json::Value;
use std::sync::{Arc, Mutex};

pub struct PlaneCodec;
impl fujimod_emulator_devices::lz_osd::OsdCodec for PlaneCodec {
    fn pixel_bytes(&self, width: u32, height: u32) -> Result<usize, String> {
        Ok(codec::Header::new(width, height)?.bytes)
    }
    fn secondary_bytes(&self) -> usize {
        codec::HEADER_BYTES
    }
    fn encode(
        &self,
        primary: u64,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Vec<u8>, String> {
        Ok(codec::encode(primary, width, height, pixels)?.to_vec())
    }
}

/// The camera's own transport (`fujimod_framebuffer_xp5::run_length`): run-length lines in the
/// primary, line lengths in the second plane. Mods that edit the shown OSD plane write this
/// format on the camera.
pub struct RunLengthCodec;
impl fujimod_emulator_devices::lz_osd::OsdCodec for RunLengthCodec {
    fn pixel_bytes(&self, width: u32, height: u32) -> Result<usize, String> {
        Ok(codec::Header::new(width, height)?.bytes)
    }
    fn secondary_bytes(&self) -> usize {
        0
    }
    fn secondary_bytes_for(&self, _width: u32, height: u32) -> usize {
        fujimod_framebuffer_xp5::run_length::secondary_bytes(height)
    }
    fn encode(&self, _: u64, _: u32, _: u32, _: &[u8]) -> Result<Vec<u8>, String> {
        Err("the run-length transport writes both planes".into())
    }
    fn planes(
        &self,
        _primary: u64,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>), String> {
        let (primary, secondary, shortened) =
            fujimod_framebuffer_xp5::run_length::encode(width, height, pixels)?;
        if shortened != 0 {
            eprintln!(
                "FUJIMOD XP5 OSD converter: {shortened} of {height} lines needed more records than their slot"
            );
        }
        Ok((primary, secondary))
    }
}

pub struct AddressHigh(pub Arc<Mutex<[u32; 2]>>);
impl Device for AddressHigh {
    fn name(&self) -> &'static str {
        "lz-osd-dma-high"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, n: u8) -> u64 {
        let o = address.wrapping_sub(0xff90e708);
        if n != 4 || !matches!(o, 0 | 4) {
            cx.unmodeled();
            return 0;
        }
        self.0.lock().unwrap()[o as usize / 4] as u64
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, n: u8, v: u64) {
        let o = address.wrapping_sub(0xff90e708);
        if n != 4 || !matches!(o, 0 | 4) {
            cx.unmodeled();
            return;
        }
        if v > 7 {
            cx.fail("DMA high address exceeds 35 bits");
            return;
        }
        self.0.lock().unwrap()[o as usize / 4] = v as u32;
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &*self.0.lock().unwrap())
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        saved.decode::<[u32; 2]>(self.name()).map(|_| ())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        *self.0.lock().unwrap() = saved.decode(self.name())?;
        Ok(())
    }
    fn save(&self) -> Value {
        serde_json::json!(*self.0.lock().unwrap())
    }
    fn restore(&mut self, s: &Value) -> Result<(), String> {
        let value = serde_json::from_value(s.clone())
            .map_err(|e| format!("invalid OSD DMA address checkpoint: {e}"))?;
        *self.0.lock().unwrap() = value;
        Ok(())
    }
}
