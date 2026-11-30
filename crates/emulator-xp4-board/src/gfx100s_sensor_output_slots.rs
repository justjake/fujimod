//! GFX100S original sensor-output slot configuration and readback.
//! The two control words retain Boolean values. The other five words carry
//! configuration. The last word can contain untouched caller stack data.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const BASE: u64 = 0xfff6_c280;
pub const STRIDE: u64 = 0x40;
const SLOTS: usize = 6;
const WORDS: usize = 7;

pub fn windows() -> [(u64, u64); SLOTS] {
    std::array::from_fn(|slot| {
        let start = BASE + slot as u64 * STRIDE;
        (start, start + 4 * WORDS as u64)
    })
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensorOutputSlots {
    output_words: [[u32; WORDS]; SLOTS],
}

impl SensorOutputSlots {
    fn location(address: u64, size: u8) -> Option<(usize, usize)> {
        let offset = address.checked_sub(BASE)?;
        let slot = offset / STRIDE;
        let lane = offset % STRIDE;
        (size == 4 && slot < SLOTS as u64 && lane % 4 == 0 && lane < 4 * WORDS as u64)
            .then_some((slot as usize, (lane / 4) as usize))
    }

    fn checked(self) -> Result<Self, String> {
        if self
            .output_words
            .iter()
            .any(|words| words[0] > 1 || words[1] > 1)
        {
            return Err("Invalid GFX sensor output slot Boolean control".into());
        }
        Ok(self)
    }
}

impl Device for SensorOutputSlots {
    fn name(&self) -> &'static str {
        "gfx100s-sensor-output-slots"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        let Some((slot, word)) = Self::location(address, size) else {
            cx.unsupported("Unsupported GFX sensor output slot read");
            return 0;
        };
        self.output_words[slot][word].into()
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        let Some((slot, word)) = Self::location(address, size) else {
            cx.unsupported("Unsupported GFX sensor output slot write");
            return;
        };
        if value > u32::MAX.into() || (word < 2 && value > 1) {
            cx.unsupported("Unsupported GFX sensor output slot value");
            return;
        }
        self.output_words[slot][word] = value as u32;
    }

    fn save(&self) -> Value {
        serde_json::json!(self)
    }
    fn restore(&mut self, value: &Value) -> Result<(), String> {
        *self = serde_json::from_value::<Self>(value.clone())
            .map_err(|e| e.to_string())?
            .checked()?;
        Ok(())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        saved.decode::<Self>(self.name())?.checked().map(|_| ())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        *self = saved.decode::<Self>(self.name())?.checked()?;
        Ok(())
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.save())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::recording::RecordingHost;
    #[test]
    fn all_slots_retain_controls_and_fields_past_the_other_sensor_models_latency() {
        let mut host = RecordingHost::default();
        let mut dev = SensorOutputSlots::default();
        for (slot, (lo, hi)) in windows().into_iter().enumerate() {
            assert_eq!(hi - lo, 28);
            for (i, v) in [1, 1, 0x40100, slot as u64, 1, 1, 0xffff_ffff - slot as u64]
                .into_iter()
                .enumerate()
            {
                let addr = lo + i as u64 * 4;
                let mut cx = Cx::new(&mut host, 1, 0x5af98, 0);
                assert_eq!(dev.read(&mut cx, addr, 4), 0);
                dev.write(&mut cx, addr, 4, v);
                assert_eq!(dev.read(&mut cx, addr, 4), v);
                assert!(cx.refusal().is_none());
            }
        }
        host.now = 20_000;
        let mut cx = Cx::new(&mut host, 1, 0x5afe0, 0);
        dev.advance(&mut cx);
        for (slot, (lo, _)) in windows().into_iter().enumerate() {
            assert_eq!(dev.read(&mut cx, lo + 4, 4), 1);
            assert_eq!(dev.read(&mut cx, lo + 24, 4), 0xffff_ffff - slot as u64);
        }
        assert!(dev.next_deadline(20_000).is_none());
        assert!(
            host.events.is_empty()
                && host.irqs.is_empty()
                && host.core_irqs.is_empty()
                && host.ram.is_empty()
        );
    }
    #[test]
    fn gaps_widths_and_invalid_values_refuse_without_mutation() {
        let mut host = RecordingHost::default();
        let mut dev = SensorOutputSlots::default();
        let before = dev.checkpoint().unwrap();
        for (lo, hi) in windows() {
            for address in (lo..hi)
                .filter(|a| a % 4 != 0)
                .chain(hi..lo + STRIDE)
                .chain([BASE - 4, BASE + 6 * STRIDE])
            {
                let mut cx = Cx::new(&mut host, 0, 0, 0);
                dev.read(&mut cx, address, 4);
                assert!(cx.refusal().is_some());
                let mut cx = Cx::new(&mut host, 0, 0, 0);
                dev.write(&mut cx, address, 4, 1);
                assert!(cx.refusal().is_some());
            }
            for address in (lo..hi).step_by(4) {
                for size in [0, 1, 2, 3, 5, 8] {
                    let mut cx = Cx::new(&mut host, 0, 0, 0);
                    dev.read(&mut cx, address, size);
                    assert!(cx.refusal().is_some());
                    let mut cx = Cx::new(&mut host, 0, 0, 0);
                    dev.write(&mut cx, address, size, 1);
                    assert!(cx.refusal().is_some());
                }
                let mut cx = Cx::new(&mut host, 0, 0, 0);
                dev.write(&mut cx, address, 4, 0x1_0000_0000);
                assert!(cx.refusal().is_some());
            }
            for address in [lo, lo + 4] {
                let mut cx = Cx::new(&mut host, 0, 0, 0);
                dev.write(&mut cx, address, 4, 2);
                assert!(cx.refusal().is_some());
            }
        }
        assert_eq!(dev.checkpoint().unwrap().diff(&before), None);
    }
    #[test]
    fn checkpoints_preserve_rows_and_reject_non_boolean_controls() {
        let mut h = RecordingHost::default();
        let mut dev = SensorOutputSlots::default();
        dev.write(&mut Cx::new(&mut h, 0, 0, 0), BASE + 8, 4, 0x40100);
        let saved = dev.checkpoint().unwrap();
        let mut restored = SensorOutputSlots::default();
        restored.restore_checkpoint(&saved).unwrap();
        assert_eq!(restored.save(), dev.save());
        let mut bad = restored.save();
        bad["output_words"][5][1] = serde_json::json!(2);
        assert!(restored.restore(&bad).is_err());
        let mut invalid = SensorOutputSlots::default();
        invalid.output_words[1][0] = 2;
        assert!(
            restored
                .restore_checkpoint(&invalid.checkpoint().unwrap())
                .is_err()
        );
        assert_eq!(restored.checkpoint().unwrap().diff(&saved), None);
    }
}
