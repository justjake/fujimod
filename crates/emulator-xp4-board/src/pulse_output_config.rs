//! Declared pulse-output configuration storage, not a waveform generator.
//! Original 5A1F8 admits channels0..15 and 59974 admits compare indices0..3.
//! Master upper-half mask semantics reconstruct original59A1C/59A54's
//! per-channel enable/disable writes. No status/counter/IRQ is synthesized.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub const BASE: u64 = 0xfff3c000;
pub const END: u64 = BASE + 0x200;
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PulseOutputConfig {
    enabled: u16,
    controls: [u32; 16],
    compare: [[u32; 4]; 16],
}
impl PulseOutputConfig {
    fn location(cx: &mut Cx<'_>, address: u64, size: u8) -> Option<(u8, usize, usize)> {
        if size != 4 || address & 3 != 0 || !(BASE..END).contains(&address) {
            cx.unsupported(format!(
                "Unsupported pulse-output configuration access {address:#x}/{size}"
            ));
            return None;
        }
        let o = address - BASE;
        if o == 0 {
            Some((0, 0, 0))
        } else if (0x10..0x50).contains(&o) {
            Some((1, ((o - 0x10) / 4) as usize, 0))
        } else if (0x100..0x200).contains(&o) {
            Some((2, ((o - 0x100) / 16) as usize, ((o % 16) / 4) as usize))
        } else {
            cx.unsupported(format!(
                "Pulse-output status/counter or unknown register {address:#x} is not modeled"
            ));
            None
        }
    }
}
impl Device for PulseOutputConfig {
    fn name(&self) -> &'static str {
        "xp4-pulse-output-config"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some((kind, ch, index)) = Self::location(cx, address, size) else {
            return 0;
        };
        match kind {
            0 => self.enabled.into(),
            1 => self.controls[ch].into(),
            _ => self.compare[ch][index].into(),
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some((kind, ch, index)) = Self::location(cx, address, size) else {
            return;
        };
        let value = value as u32;
        match kind {
            0 => {
                let mask = (value >> 16) as u16;
                self.enabled = (self.enabled & !mask) | ((value as u16) & mask);
            }
            1 => self.controls[ch] = value,
            _ => self.compare[ch][index] = value,
        }
    }
    fn save(&self) -> Value {
        json!(self)
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        *self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        Ok(())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, state: &Checkpoint) -> Result<(), String> {
        let _: Self = state.decode(self.name())?;
        Ok(())
    }
    fn restore_checkpoint(&mut self, state: &Checkpoint) -> Result<(), String> {
        *self = state.decode(self.name())?;
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(json!(self))
    }
}
