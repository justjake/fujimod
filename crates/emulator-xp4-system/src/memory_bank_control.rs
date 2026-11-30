//! Original GFX100S bank-control stores. The strict comparator admits the three
//! disable writes. Optional resume models admit one zero after a disable on
//! the same word. Physical readback and bank effects are unknown.
use fujimod_emulator_devices::{Cx, Device, Record, Value, checkpoint::Checkpoint};

/// The board can map each address as a separate four-byte window.
pub const WORDS: [u64; 3] = [0xfff4_9c10, 0xfff4_9c20, 0xfff4_9c30];

#[derive(Default)]
pub struct MemoryBankControl;

fn record_write(cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
    cx.record(Record::new(
        "XP4 memory-bank control write",
        [
            ("address", Value::int(address)),
            ("width", Value::int(size)),
            ("value", Value::int(value)),
            ("core", Value::int(cx.cpu as u64)),
            ("pc", Value::int(cx.pc)),
            ("tick", Value::int(cx.now())),
        ],
    ));
}

impl Device for MemoryBankControl {
    fn name(&self) -> &'static str {
        "xp4-memory-bank-control"
    }

    fn read(&mut self, cx: &mut Cx<'_>, _address: u64, _size: u8) -> u64 {
        cx.unsupported("XP4 memory-bank control readback is unknown");
        0
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if size != 4 || !WORDS.contains(&address) || value != 1 {
            cx.unsupported("XP4 memory-bank control only models the observed word writes of 1");
            return;
        }
        record_write(cx, address, size, value);
    }

    fn checkpoint(&self) -> Result<Checkpoint, String> {
        Checkpoint::encode(self.name(), &())
    }

    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        saved.decode(self.name())
    }

    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)
    }
}

/// Tracks only the observed sequence. This bit represents write history, not a
/// physical reset value or a readable bank status.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bank1ResumeControl {
    bank1_disable_seen: bool,
}

impl Device for Bank1ResumeControl {
    fn name(&self) -> &'static str {
        "xp4-memory-bank-control-bank1-resume"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        MemoryBankControl.read(cx, address, size)
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if size == 4
            && address == WORDS[0]
            && record_bank_transition(cx, address, value, &mut self.bank1_disable_seen)
        {
            return;
        }
        MemoryBankControl.write(cx, address, size, value);
    }

    fujimod_emulator_devices::checkpoint_fields!(bank1_disable_seen: bool);

    fn save(&self) -> serde_json::Value {
        serde_json::json!(self)
    }

    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        *self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(self.save())
    }
}

/// A word was selected by this model and the transfer width is four bytes.
fn record_bank_transition(
    cx: &mut Cx<'_>,
    address: u64,
    value: u64,
    disable_seen: &mut bool,
) -> bool {
    match value {
        1 => *disable_seen = true,
        0 if *disable_seen => *disable_seen = false,
        _ => return false,
    }
    record_write(cx, address, 4, value);
    true
}

/// Independent write history on the three original bank words. The source
/// selects bank three only when its bit changes to enabled in the aggregate mask.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexedResumeControl {
    disable_seen: [bool; WORDS.len()],
}

impl Device for IndexedResumeControl {
    fn name(&self) -> &'static str {
        "xp4-memory-bank-control-indexed-resume"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        MemoryBankControl.read(cx, address, size)
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if size == 4
            && let Some(index) = WORDS.iter().position(|word| *word == address)
        {
            if !record_bank_transition(cx, address, value, &mut self.disable_seen[index]) {
                cx.unsupported("XP4 memory-bank control expects a word of one or a zero after the same bank's disable");
            }
        } else {
            MemoryBankControl.write(cx, address, size, value);
        }
    }

    fujimod_emulator_devices::checkpoint_fields!(disable_seen: [bool; WORDS.len()]);

    fn save(&self) -> serde_json::Value {
        serde_json::json!(self)
    }

    fn restore(&mut self, value: &serde_json::Value) -> Result<(), String> {
        *self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn fingerprint(&self) -> Result<serde_json::Value, String> {
        Ok(self.save())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::Host;

    #[derive(Default)]
    struct Capture {
        tick: u64,
        records: Vec<Record>,
    }

    impl Host for Capture {
        fn now(&self) -> u64 {
            self.tick
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            panic!("unexpected deadline")
        }
        fn set_irq(&mut self, _: u32, _: bool) {
            panic!("unexpected IRQ")
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            panic!("unexpected IRQ")
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            panic!("unexpected DMA read")
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!("unexpected DMA write")
        }
        fn record(&mut self, row: Record) {
            self.records.push(row);
        }
    }

    // The two working GFX100S captures have these identical guest accesses.
    #[test]
    fn paired_capture_writes_leave_only_three_observations() {
        let mut device = MemoryBankControl;
        let mut host = Capture::default();
        let before = device.checkpoint().unwrap();
        let expected = [
            (0xfff4_9c10, 27_423_576),
            (0xfff4_9c20, 27_423_826),
            (0xfff4_9c30, 27_424_076),
        ];
        for (address, tick) in expected {
            host.tick = tick;
            let mut cx = Cx::new(&mut host, 3, 0x5af98, 0);
            device.write(&mut cx, address, 4, 1);
            assert_eq!(cx.refusal(), None);
        }
        let records: Vec<_> = expected
            .into_iter()
            .map(|(address, tick)| {
                Record::new(
                    "XP4 memory-bank control write",
                    [
                        ("address", Value::int(address)),
                        ("width", Value::int(4)),
                        ("value", Value::int(1)),
                        ("core", Value::int(3)),
                        ("pc", Value::int(0x5af98)),
                        ("tick", Value::int(tick)),
                    ],
                )
            })
            .collect();
        assert_eq!(host.records, records);
        assert_eq!(device.checkpoint().unwrap().diff(&before), None);
        device.restore_checkpoint(&before).unwrap();
    }

    /// Each guest access gets a fresh context and its own refusal.
    fn expect_unsupported(host: &mut Capture, attempt: impl FnOnce(&mut Cx<'_>)) {
        let mut cx = Cx::new(host, 3, 0x5af98, 0);
        attempt(&mut cx);
        assert!(cx.is_unmodeled());
        assert!(cx.refusal().is_some());
    }

    #[test]
    fn other_addresses_widths_values_and_all_reads_remain_unsupported() {
        let mut device = MemoryBankControl;
        let mut host = Capture::default();
        // Includes bank zero, every byte lane and hole, and the neighboring bank.
        for address in 0xfff4_9bff..=0xfff4_9c40 {
            if ![0xfff4_9c10, 0xfff4_9c20, 0xfff4_9c30].contains(&address) {
                expect_unsupported(&mut host, |cx| device.write(cx, address, 4, 1));
            }
        }
        for address in WORDS {
            for width in 0..=8 {
                expect_unsupported(&mut host, |cx| {
                    device.read(cx, address, width);
                });
                if width != 4 {
                    expect_unsupported(&mut host, |cx| device.write(cx, address, width, 1));
                }
            }
            for value in [0, 2, 3, u32::MAX as u64, 0x1_0000_0001] {
                expect_unsupported(&mut host, |cx| device.write(cx, address, 4, value));
            }
        }
        assert!(host.records.is_empty());
    }

    #[test]
    fn repeat_store_preserves_unsupported_readback_and_has_no_context_gate() {
        let mut device = MemoryBankControl;
        let mut host = Capture::default();
        for (cpu, pc) in [(3, 0x5af98), (0, 0x1000)] {
            let mut cx = Cx::new(&mut host, cpu, pc, 0);
            device.write(&mut cx, WORDS[1], 4, 1);
            assert_eq!(cx.refusal(), None);
            expect_unsupported(&mut host, |cx| {
                device.read(cx, WORDS[1], 4);
            });
        }
        assert_eq!(host.records.len(), 2);
    }

    #[test]
    fn bank_one_resume_requires_its_own_disable_and_accepts_only_one_zero() {
        let mut host = Capture::default();
        let mut device = Bank1ResumeControl::default();
        for address in [WORDS[1], WORDS[2]] {
            let mut cx = Cx::new(&mut host, 3, 0x5af98, 0);
            device.write(&mut cx, address, 4, 1);
            assert_eq!(cx.refusal(), None);
        }
        expect_unsupported(&mut host, |cx| device.write(cx, WORDS[0], 4, 0));
        let mut cx = Cx::new(&mut host, 3, 0x5af98, 0);
        device.write(&mut cx, WORDS[0], 4, 1);
        assert_eq!(cx.refusal(), None);
        let before = device.checkpoint().unwrap();
        for address in 0xfff4_9bff..=0xfff4_9c40 {
            for width in 0..=8 {
                expect_unsupported(&mut host, |cx| {
                    device.read(cx, address, width);
                });
                if address != WORDS[0] || width != 4 {
                    expect_unsupported(&mut host, |cx| device.write(cx, address, width, 0));
                }
            }
        }
        for value in [2, u32::MAX as u64, 0x1_0000_0000] {
            expect_unsupported(&mut host, |cx| device.write(cx, WORDS[0], 4, value));
        }
        assert_eq!(device.checkpoint().unwrap(), before);
        host.tick = 37_436_893;
        let mut cx = Cx::new(&mut host, 0, 0x5af98, 0);
        device.write(&mut cx, WORDS[0], 4, 0);
        assert_eq!(cx.refusal(), None);
        assert_eq!(host.records.len(), 4);
        assert_eq!(
            host.records[3],
            Record::new(
                "XP4 memory-bank control write",
                [
                    ("address", Value::int(WORDS[0])),
                    ("width", Value::int(4)),
                    ("value", Value::int(0)),
                    ("core", Value::int(0)),
                    ("pc", Value::int(0x5af98)),
                    ("tick", Value::int(37_436_893)),
                ]
            )
        );
        expect_unsupported(&mut host, |cx| device.write(cx, WORDS[0], 4, 0));
        expect_unsupported(&mut host, |cx| {
            device.read(cx, WORDS[0], 4);
        });
        assert_eq!(host.records.len(), 4);
    }

    #[test]
    fn fixed_low_startup_prefix_preserves_bank_one_history_across_other_banks() {
        let mut host = Capture::default();
        let mut device = Bank1ResumeControl::default();
        let writes = [
            (WORDS[0], 1, 3, 27_421_319),
            (WORDS[1], 1, 3, 27_421_348),
            (WORDS[2], 1, 3, 27_421_440),
            (WORDS[0], 0, 0, 37_436_893),
        ];
        for (address, value, cpu, tick) in writes {
            host.tick = tick;
            let mut cx = Cx::new(&mut host, cpu, 0x5af98, 0);
            device.write(&mut cx, address, 4, value);
            assert_eq!(cx.refusal(), None);
        }
        assert_eq!(host.records.len(), writes.len());
        assert_eq!(
            device.checkpoint().unwrap(),
            Bank1ResumeControl::default().checkpoint().unwrap()
        );
    }

    #[test]
    fn resume_history_restores_without_replaying_io_or_upgrading_strict_snapshots() {
        let mut host = Capture::default();
        let mut device = Bank1ResumeControl::default();
        let initial = device.checkpoint().unwrap();
        let mut cx = Cx::new(&mut host, 3, 0x5af98, 0);
        device.write(&mut cx, WORDS[0], 4, 1);
        let saved = device.checkpoint().unwrap();
        let strict = MemoryBankControl.checkpoint().unwrap();
        assert!(device.restore_checkpoint(&strict).is_err());
        assert!(MemoryBankControl.restore_checkpoint(&saved).is_err());
        assert_eq!(device.checkpoint().unwrap(), saved);
        let mut restored = Bank1ResumeControl::default();
        restored.restore_checkpoint(&saved).unwrap();
        assert_eq!(
            device.fingerprint().unwrap(),
            restored.fingerprint().unwrap()
        );
        let mut cx = Cx::new(&mut host, 1, 0x1000, 0);
        restored.write(&mut cx, WORDS[0], 4, 0);
        assert_eq!(cx.refusal(), None);
        assert_eq!(restored.checkpoint().unwrap(), initial);
        restored.restore(&device.save()).unwrap();
        assert!(restored.restore(&serde_json::Value::Null).is_err());
        assert_eq!(restored.checkpoint().unwrap(), saved);
        assert_eq!(host.records.len(), 2);
    }

    #[test]
    fn indexed_words_consume_only_their_own_disable_and_record_only_accepted_stores() {
        for mask in 0..8 {
            let mut device = IndexedResumeControl::default();
            let mut host = Capture::default();
            let mut accepted = Vec::new();
            for (i, word) in WORDS.iter().copied().enumerate() {
                if mask & (1 << i) != 0 {
                    let mut cx = Cx::new(&mut host, 3, 0x5af98, 0);
                    device.write(&mut cx, word, 4, 1);
                    assert_eq!(cx.refusal(), None);
                    accepted.push((word, 1, 3));
                }
            }
            for i in [1, 0, 2] {
                let word = WORDS[i];
                if mask & (1 << i) != 0 {
                    let mut cx = Cx::new(&mut host, 0, 0x5af98, 0);
                    device.write(&mut cx, word, 4, 0);
                    assert_eq!(cx.refusal(), None);
                    accepted.push((word, 0, 0));
                }
                expect_unsupported(&mut host, |cx| device.write(cx, word, 4, 0));
                expect_unsupported(&mut host, |cx| {
                    device.read(cx, word, 4);
                });
            }
            let expected: Vec<_> = accepted
                .into_iter()
                .map(|(word, value, core)| {
                    Record::new(
                        "XP4 memory-bank control write",
                        [
                            ("address", Value::int(word)),
                            ("width", Value::int(4)),
                            ("value", Value::int(value)),
                            ("core", Value::int(core)),
                            ("pc", Value::int(0x5af98)),
                            ("tick", Value::int(0)),
                        ],
                    )
                })
                .collect();
            assert_eq!(host.records, expected);
            assert_eq!(
                device.checkpoint().unwrap(),
                IndexedResumeControl::default().checkpoint().unwrap()
            );
        }
    }

    #[test]
    fn indexed_invalid_accesses_do_not_arm_consume_or_record() {
        let mut device = IndexedResumeControl::default();
        let mut host = Capture::default();
        for armed in [false, true] {
            if armed {
                for word in WORDS {
                    let mut cx = Cx::new(&mut host, 3, 0x5af98, 0);
                    device.write(&mut cx, word, 4, 1);
                }
            }
            let before = device.checkpoint().unwrap();
            for address in 0xfff4_9bff..=0xfff4_9c40 {
                for width in 0..=8 {
                    expect_unsupported(&mut host, |cx| {
                        device.read(cx, address, width);
                    });
                    for value in [0, 1, 2, u32::MAX as u64, 0x1_0000_0000] {
                        if width == 4
                            && WORDS.contains(&address)
                            && (value == 1 || (armed && value == 0))
                        {
                            continue;
                        }
                        expect_unsupported(&mut host, |cx| device.write(cx, address, width, value));
                    }
                }
            }
            assert_eq!(device.checkpoint().unwrap(), before);
        }
        assert_eq!(host.records.len(), 3);
    }

    #[test]
    fn indexed_partial_history_survives_restore_and_refuses_other_models() {
        let mut host = Capture::default();
        let mut device = IndexedResumeControl::default();
        let mut cx = Cx::new(&mut host, 3, 0x5af98, 0);
        for word in WORDS {
            device.write(&mut cx, word, 4, 1);
        }
        device.write(&mut cx, WORDS[0], 4, 0);
        let saved = device.checkpoint().unwrap();
        let mut restored = IndexedResumeControl::default();
        restored.restore_checkpoint(&saved).unwrap();
        assert_eq!(
            restored.fingerprint().unwrap(),
            device.fingerprint().unwrap()
        );
        for incompatible in [
            MemoryBankControl.checkpoint().unwrap(),
            Bank1ResumeControl::default().checkpoint().unwrap(),
        ] {
            assert!(restored.restore_checkpoint(&incompatible).is_err());
        }
        assert!(
            Bank1ResumeControl::default()
                .restore_checkpoint(&saved)
                .is_err()
        );
        assert!(MemoryBankControl.restore_checkpoint(&saved).is_err());
        assert!(
            restored
                .restore(&serde_json::json!({"disable_seen":[true,true,true,true]}))
                .is_err()
        );
        assert_eq!(restored.checkpoint().unwrap(), saved);
        expect_unsupported(&mut host, |cx| restored.write(cx, WORDS[0], 4, 0));
        for i in [2, 1] {
            let mut cx = Cx::new(&mut host, 0, 0x5af98, 0);
            restored.write(&mut cx, WORDS[i], 4, 0);
            assert_eq!(cx.refusal(), None);
        }
        assert_eq!(host.records.len(), 6);
        assert_eq!(
            restored.checkpoint().unwrap(),
            IndexedResumeControl::default().checkpoint().unwrap()
        );
    }
}
