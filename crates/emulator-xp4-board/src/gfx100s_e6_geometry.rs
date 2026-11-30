//! Write-only observations from the GFX100S 2.13 geometry setters at
//! 0x011E3AD4 and 0x011E3BE0. The optional values describe guest writes.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const WORDS: [u64; 4] = [0xfff6_e014, 0xfff6_e018, 0xfff6_e020, 0xfff6_e024];
const MAX_EXTENT: [u32; 4] = [4096, 16384, 4096, 16384];

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct E6Geometry {
    last_writes: [Option<u32>; 4],
}

impl E6Geometry {
    fn valid(index: usize, word: u32) -> bool {
        word >> 16 < 16384 && (1..=MAX_EXTENT[index]).contains(&(word & 0xffff))
    }

    fn checked(self) -> Result<Self, String> {
        if self
            .last_writes
            .iter()
            .enumerate()
            .any(|(index, word)| word.is_some_and(|value| !Self::valid(index, value)))
        {
            return Err("Invalid GFX E6 geometry checkpoint".into());
        }
        Ok(self)
    }
}

impl Device for E6Geometry {
    fn name(&self) -> &'static str {
        "gfx100s-e6-geometry"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        cx.unsupported(format!(
            "Unsupported GFX E6 geometry read {address:#x}/{size}"
        ));
        0
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if let (Some(index), Ok(word)) = (
            WORDS.iter().position(|&a| a == address),
            u32::try_from(value),
        ) {
            if size == 4 && Self::valid(index, word) {
                self.last_writes[index] = Some(word);
                return;
            }
        }
        cx.unsupported(format!(
            "Unsupported GFX E6 geometry write {address:#x}/{size}={value:#x}"
        ));
    }

    fn save(&self) -> Value {
        serde_json::json!(self)
    }
    fn restore(&mut self, saved: &Value) -> Result<(), String> {
        *self = serde_json::from_value::<Self>(saved.clone())
            .map_err(|e| e.to_string())?
            .checked()?;
        Ok(())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }
    fn validate_checkpoint(&self, c: &Checkpoint) -> Result<(), String> {
        c.decode::<Self>(self.name())?.checked().map(|_| ())
    }
    fn restore_checkpoint(&mut self, c: &Checkpoint) -> Result<(), String> {
        *self = c.decode::<Self>(self.name())?.checked()?;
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
    fn originals_and_inclusive_bounds_are_observed_without_hardware_events() {
        let mut d = E6Geometry::default();
        let mut host = RecordingHost::default();
        assert_eq!(d.last_writes, [None; 4]);
        for values in [
            [0x2c0f30, 0x1003ee, 0xf50, 0x1003da],
            [0x100f30, 0x9a0468, 0xf50, 0x9a0454],
            [1; 4],
            MAX_EXTENT.map(|v| 0x3fff0000 | v),
        ] {
            for (addr, v) in WORDS.into_iter().zip(values) {
                let mut cx = Cx::new(&mut host, 1, 0x5af98, 0);
                d.write(&mut cx, addr, 4, v.into());
                assert!(cx.refusal().is_none());
            }
            assert_eq!(d.last_writes, values.map(Some));
        }
        assert!(host.events.is_empty() && host.irqs.is_empty() && host.core_irqs.is_empty());
        assert!(d.next_deadline(0).is_none());
    }

    #[test]
    fn all_reads_gaps_wrong_widths_and_invalid_coordinate_bits_refuse() {
        let mut d = E6Geometry::default();
        let mut host = RecordingHost::default();
        for (index, addr) in WORDS.into_iter().enumerate() {
            for width in [1, 2, 4, 8] {
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                d.read(&mut cx, addr, width);
                assert!(cx.refusal().is_some());
                if width != 4 {
                    let mut cx = Cx::new(&mut host, 1, 0, 0);
                    d.write(&mut cx, addr, width, 1);
                    assert!(cx.refusal().is_some());
                }
            }
            for bad in [
                0,
                0x3fff0000,
                (MAX_EXTENT[index] + 1).into(),
                0x40000001,
                0xffffffff,
                1 << 32,
            ] {
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                d.write(&mut cx, addr, 4, bad);
                assert!(cx.refusal().is_some());
            }
        }
        for a in [
            0xfff6e008, 0xfff6e010, 0xfff6e015, 0xfff6e01c, 0xfff6e028, 0xfff6c01c,
        ] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            d.write(&mut cx, a, 4, 1);
            assert!(cx.refusal().is_some());
        }
        assert_eq!(d.last_writes, [None; 4]);
        assert!(host.events.is_empty());
    }

    #[test]
    fn partial_last_writes_survive_a_checkpoint_and_corruption_is_atomic() {
        let mut host = RecordingHost::default();
        let mut d = E6Geometry::default();
        d.write(&mut Cx::new(&mut host, 1, 0, 0), WORDS[2], 4, 0xf50);
        let cp = d.checkpoint().unwrap();
        let mut other = E6Geometry::default();
        other.restore_checkpoint(&cp).unwrap();
        assert_eq!(d.save(), other.save());
        let mut bad = other.save();
        bad["last_writes"][1] = serde_json::json!(0);
        assert!(other.restore(&bad).is_err());
        assert_eq!(d.save(), other.save());
    }
}
