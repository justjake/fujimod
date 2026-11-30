//! GFX100S display-output selection. The startup word is a board input.
//! The original client clears bits 9:8, replaces the entire word with 0x200,
//! or selects 0x100 in bits 9:8. The modeled effect is word retention only.
use fujimod_emulator_devices::{Cx, Device, Record, Value, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};

pub const ADDRESS: u64 = 0xfff4_9700;
const SELECT: u32 = 0x300;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSelector {
    initial_word: u32,
    word: u32,
}

impl OutputSelector {
    pub fn new(initial_word: u32) -> Self {
        Self {
            initial_word,
            word: initial_word,
        }
    }

    fn checked_state(&self, saved: Self) -> Result<Self, String> {
        // Non-selector bits are preserved until a literal 0x200 write clears them.
        let outside = self.initial_word & !SELECT;
        let reachable = [self.initial_word, outside, outside | 0x100, 0x200, 0, 0x100];
        if saved.initial_word == self.initial_word && reachable.contains(&saved.word) {
            Ok(saved)
        } else {
            Err(
                "XP4 output selector checkpoint differs from its initial word or supported writes"
                    .into(),
            )
        }
    }

    fn record(&self, cx: &mut Cx<'_>, write: bool) {
        cx.record(Record::new(
            "XP4 display output selector access",
            [
                ("address", Value::int(ADDRESS)),
                ("width", Value::int(4)),
                ("write", Value::Bool(write)),
                ("value", Value::int(self.word)),
                ("core", Value::int(cx.cpu as u64)),
                ("pc", Value::int(cx.pc)),
                ("tick", Value::int(cx.now())),
            ],
        ));
    }
}

impl Device for OutputSelector {
    fn name(&self) -> &'static str {
        "xp4-display-output-selector"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if address != ADDRESS || size != 4 {
            cx.unmodeled();
            return 0;
        }
        self.record(cx, false);
        u64::from(self.word)
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if address != ADDRESS || size != 4 {
            cx.unmodeled();
            return;
        }
        let outside = u64::from(self.word & !SELECT);
        if value != outside && value != 0x200 && value != (outside | 0x100) {
            cx.unsupported("unmodeled XP4 display output selector write");
            return;
        }
        self.word = value as u32;
        self.record(cx, true);
    }

    fn save(&self) -> serde_json::Value {
        serde_json::json!(self)
    }

    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        *self =
            self.checked_state(serde_json::from_value(value.clone()).map_err(|e| e.to_string())?)?;
        Ok(())
    }

    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), self)
    }

    fn validate_checkpoint(&self, state: &Checkpoint) -> Result<(), String> {
        self.checked_state(state.decode(self.name())?).map(|_| ())
    }

    fn restore_checkpoint(&mut self, state: &Checkpoint) -> Result<(), String> {
        *self = self.checked_state(state.decode(self.name())?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::test_host::TestHost;
    use serde_json::json;

    #[test]
    fn original_client_words_and_literal_replacement() {
        let mut host = TestHost::new();
        for seed in [0, 0x100, 0x200, 0x300, 0xa5a5_03ff, u32::MAX] {
            for (selector, expected) in [
                (0, seed & !0x300),
                (1, 0x200),
                (2, 0x200),
                (3, 0x200),
                (4, seed & !0x300),
                (5, (seed & !0x300) | 0x100),
            ] {
                let mut dev = OutputSelector::new(seed);
                let mut cx = host.cx();
                assert_eq!(dev.read(&mut cx, ADDRESS, 4), u64::from(seed));
                dev.write(&mut cx, ADDRESS, 4, u64::from(expected));
                assert_eq!(cx.refusal(), None, "selector {selector}, seed {seed:#x}");
                assert_eq!(dev.read(&mut cx, ADDRESS, 4), u64::from(expected));
            }
        }
        let mut dev = OutputSelector::new(u32::MAX);
        let mut cx = host.cx();
        for word in [0x200, 0x100, 0] {
            dev.write(&mut cx, ADDRESS, 4, word);
            assert_eq!(cx.refusal(), None);
            assert_eq!(dev.read(&mut cx, ADDRESS, 4), word);
        }
        assert!(host.effects.is_empty() && host.irqs.is_empty());
    }

    #[test]
    fn unsupported_address_width_and_word_refuse_without_changing_state() {
        let mut host = TestHost::new();
        let mut dev = OutputSelector::new(0xa5a5_0307);
        let before = dev.checkpoint().unwrap();
        for (address, width) in [
            (ADDRESS - 4, 4),
            (ADDRESS + 4, 4),
            (ADDRESS + 1, 4),
            (ADDRESS + 2, 2),
            (ADDRESS, 1),
            (ADDRESS, 2),
            (ADDRESS, 3),
            (ADDRESS, 8),
        ] {
            let mut cx = host.cx();
            dev.read(&mut cx, address, width);
            assert!(cx.is_unmodeled());
            let mut cx = host.cx();
            dev.write(&mut cx, address, width, 0x200);
            assert!(cx.is_unmodeled());
        }
        for word in [0, 0x300, 0xa5a5_0207, 0xa5a5_0307, 0x1_0000_0200] {
            let mut cx = host.cx();
            dev.write(&mut cx, ADDRESS, 4, word);
            assert!(cx.is_unmodeled());
        }
        assert_eq!(dev.checkpoint().unwrap().diff(&before), None);
        assert!(host.effects.is_empty() && host.irqs.is_empty());
    }

    #[test]
    fn restore_preserves_the_board_seed_and_only_reachable_words() {
        let mut host = TestHost::new();
        let mut dev = OutputSelector::new(0x1234_03ff);
        dev.write(&mut host.cx(), ADDRESS, 4, 0x1234_00ff);
        let before = dev.checkpoint().unwrap();
        dev.write(&mut host.cx(), ADDRESS, 4, 0x200);
        dev.restore_checkpoint(&before).unwrap();
        assert_eq!(dev.read(&mut host.cx(), ADDRESS, 4), 0x1234_00ff);
        let mut other = OutputSelector::new(0);
        assert!(other.restore_checkpoint(&before).is_err());
        assert!(
            dev.restore(&json!({"initial_word":0x1234_03ffu32,"word":0xdead}))
                .is_err()
        );
        assert_eq!(dev.checkpoint().unwrap().diff(&before), None);
    }
}
