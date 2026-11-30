//! The observed GFX100S 2.13 E6 control setter changes bit 7 of one word.
//! Other bits are preserved from the configured initial word.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde_json::Value;

pub const WORD: u64 = 0xfff6e008;
const BIT7: u32 = 1 << 7;

pub struct E6Control {
    word: u32,
}

impl E6Control {
    pub fn new(initial: u32) -> Self {
        Self { word: initial }
    }

    fn checked(&self, word: u32) -> Result<u32, String> {
        if (word ^ self.word) & !BIT7 == 0 {
            Ok(word)
        } else {
            Err("GFX E6 control changed a bit outside the observed field".into())
        }
    }
}

impl Device for E6Control {
    fn name(&self) -> &'static str {
        "gfx100s-e6-control"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, width: u8) -> u64 {
        if address == WORD && width == 4 {
            return self.word.into();
        }
        cx.unsupported("Unsupported GFX E6 control read");
        0
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, width: u8, value: u64) {
        if address == WORD
            && width == 4
            && let Ok(word) = u32::try_from(value)
            && self.checked(word).is_ok()
        {
            self.word = word;
            return;
        }
        cx.unsupported("Unsupported GFX E6 control write");
    }

    fn save(&self) -> Value {
        self.word.into()
    }
    fn restore(&mut self, saved: &Value) -> Result<(), String> {
        let word =
            serde_json::from_value::<u32>(saved.clone()).map_err(|error| error.to_string())?;
        self.word = self.checked(word)?;
        Ok(())
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &self.word)
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.checked(saved.decode(self.name())?).map(|_| ())
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.word = self.checked(saved.decode(self.name())?)?;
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
    fn clear_set_repeat_and_checkpoint_preserve_every_other_bit() {
        let mut host = RecordingHost::default();
        for initial in [0, 0x80, 0xa5a5_6543, u32::MAX] {
            let mut d = E6Control::new(initial);
            let mut cx = Cx::new(&mut host, 1, 0x5af98, 0);
            for word in [
                initial & !BIT7,
                initial | BIT7,
                initial | BIT7,
                initial & !BIT7,
            ] {
                d.write(&mut cx, WORD, 4, word.into());
                assert_eq!(d.read(&mut cx, WORD, 4), u64::from(word));
                assert!(cx.refusal().is_none());
            }
            let saved = d.checkpoint().unwrap();
            let mut next = E6Control::new(initial);
            next.restore_checkpoint(&saved).unwrap();
            assert_eq!(next.save(), d.save());
            assert!(
                E6Control::new(initial ^ 1)
                    .validate_checkpoint(&saved)
                    .is_err()
            );
            assert!(d.next_deadline(0).is_none());
        }
        assert!(host.events.is_empty() && host.irqs.is_empty() && host.core_irqs.is_empty());
    }

    #[test]
    fn unrelated_bit_width_address_and_bad_restore_refuse() {
        let mut host = RecordingHost::default();
        let mut d = E6Control::new(0);
        for (a, w, v) in [
            (WORD, 4, 1),
            (WORD, 4, 1 << 32),
            (WORD, 1, 0),
            (WORD, 2, 0),
            (WORD, 8, 0),
            (WORD + 1, 4, 0),
            (WORD - 4, 4, 0),
            (WORD + 4, 4, 0),
            (0xfff6e014, 4, 0),
        ] {
            let mut cx = Cx::new(&mut host, 1, 0, 0);
            d.write(&mut cx, a, w, v);
            assert!(cx.refusal().is_some());
            if a != WORD || w != 4 {
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                d.read(&mut cx, a, w);
                assert!(cx.refusal().is_some());
            }
        }
        assert!(d.restore(&Value::from(1)).is_err());
        assert_eq!(d.word, 0);
    }
}
