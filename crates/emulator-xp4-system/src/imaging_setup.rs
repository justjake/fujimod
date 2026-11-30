//! Original GFX100S imgdc setup and source-format word accesses.
//! The first source read of zero is a paired-emulator comparison input.
use fujimod_emulator_devices::{Cx, Device, Record, Value};

const CONTROL: u64 = 0xfff4_9530;
const LATCH: u64 = 0xfff4_9534;
const ENABLE: u64 = 0xfff4_9500;
const SOURCE: u64 = 0xfff6_b004;
const FORMAT: u64 = 0xfff6_b00c;
pub const WORDS: [u64; 5] = [CONTROL, LATCH, ENABLE, SOURCE, FORMAT];

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImagingSetup {
    source_written: bool,
}

impl ImagingSetup {
    pub fn new(source_initial: u32) -> Result<Self, String> {
        if source_initial != 0 {
            return Err(
                "Only the observed initial GFX source-format reply of zero is supported".into(),
            );
        }
        Ok(Self {
            source_written: false,
        })
    }
}

fn record(cx: &mut Cx<'_>, address: u64, write: bool, value: u64) {
    let name = match address {
        SOURCE | FORMAT => "XP4 source-format access",
        _ => "XP4 imaging setup access",
    };
    cx.record(Record::new(
        name,
        [
            ("address", Value::int(address)),
            ("width", Value::int(4)),
            ("write", Value::Bool(write)),
            ("value", Value::int(value)),
            ("core", Value::int(cx.cpu as u64)),
            ("pc", Value::int(cx.pc)),
            ("tick", Value::int(cx.now())),
        ],
    ));
}

impl Device for ImagingSetup {
    fn name(&self) -> &'static str {
        "xp4-gfx-imaging-setup"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        if address != SOURCE || size != 4 {
            cx.unsupported("GFX imaging setup models only the observed source-word read");
            return 0;
        }
        let value = if self.source_written { 0x10003 } else { 0 };
        record(cx, address, false, value);
        value
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        if size != 4
            || !matches!(
                (address, value),
                (CONTROL, 0x10000704)
                    | (LATCH, 0x70 | 0x71)
                    | (ENABLE, 3)
                    | (SOURCE, 0x10003)
                    | (FORMAT, 0x12)
            )
        {
            cx.unsupported("GFX imaging setup models only the observed aligned word writes");
            return;
        }
        if address == SOURCE {
            self.source_written = true;
        }
        record(cx, address, true, value);
    }

    fujimod_emulator_devices::checkpoint_fields!(source_written: bool);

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
    struct Accesses(Vec<Record>);
    impl Host for Accesses {
        fn now(&self) -> u64 {
            73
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
            panic!("unexpected RAM read")
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!("unexpected RAM write")
        }
        fn record(&mut self, event: Record) {
            self.0.push(event);
        }
    }
    #[test]
    fn matched_startup_and_later_source_reconfiguration() {
        let mut model = ImagingSetup::new(0).unwrap();
        let mut host = Accesses::default();
        let mut expected = Vec::new();
        for (addr, write, val) in [
            (CONTROL, true, 0x10000704),
            (LATCH, true, 0x70),
            (SOURCE, false, 0),
            (SOURCE, true, 0x10003),
            (FORMAT, true, 0x12),
            (LATCH, true, 0x71),
            (ENABLE, true, 3),
            (SOURCE, false, 0x10003),
            (SOURCE, true, 0x10003),
            (FORMAT, true, 0x12),
        ] {
            let pc = if write { 0x5af98 } else { 0x5afe0 };
            let mut cx = Cx::new(&mut host, 1, pc, 0);
            if write {
                model.write(&mut cx, addr, 4, val);
            } else {
                assert_eq!(model.read(&mut cx, addr, 4), val);
            }
            assert!(cx.refusal().is_none());
            expected.push(Record::new(
                if addr == SOURCE || addr == FORMAT {
                    "XP4 source-format access"
                } else {
                    "XP4 imaging setup access"
                },
                [
                    ("address", Value::int(addr)),
                    ("width", Value::int(4)),
                    ("write", Value::Bool(write)),
                    ("value", Value::int(val)),
                    ("core", Value::int(1)),
                    ("pc", Value::int(pc)),
                    ("tick", Value::int(73)),
                ],
            ));
        }
        assert_eq!(host.0, expected);
    }

    #[test]
    fn other_widths_directions_values_and_addresses_refuse_without_effect() {
        let mut model = ImagingSetup::new(0).unwrap();
        let mut host = Accesses::default();
        let initial = model.checkpoint().unwrap();
        for (addr, value) in [
            (CONTROL, 0x10000704),
            (LATCH, 0x70),
            (LATCH, 0x71),
            (ENABLE, 3),
            (SOURCE, 0x10003),
            (FORMAT, 0x12),
        ] {
            for width in [0, 1, 2, 3, 5, 6, 7, 8] {
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                model.write(&mut cx, addr, width, value);
                assert!(cx.refusal().is_some());
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                model.read(&mut cx, addr, width);
                assert!(cx.refusal().is_some());
            }
            if addr != SOURCE {
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                model.read(&mut cx, addr, 4);
                assert!(cx.refusal().is_some());
            }
            for wrong in [0, value ^ 0x8000, value | 0x1_0000_0000] {
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                model.write(&mut cx, addr, 4, wrong);
                assert!(cx.refusal().is_some());
            }
            for other in [
                addr - 1,
                addr + 1,
                addr + 2,
                addr + 3,
                0xfff4_952c,
                0xfff6_b008,
                0xfff6_9000,
            ] {
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                model.write(&mut cx, other, 4, value);
                assert!(cx.refusal().is_some());
                let mut cx = Cx::new(&mut host, 1, 0, 0);
                model.read(&mut cx, other, 4);
                assert!(cx.refusal().is_some());
            }
        }
        assert!(host.0.is_empty());
        assert_eq!(model.checkpoint().unwrap().diff(&initial), None);
    }

    #[test]
    fn initial_reply_and_checkpoint_preserve_only_observed_readback() {
        assert!(ImagingSetup::new(1).is_err());
        assert!(ImagingSetup::new(0x10003).is_err());
        let mut model = ImagingSetup::new(0).unwrap();
        let mut host = Accesses::default();
        let mut cx = Cx::new(&mut host, 0, 0, 0);
        let initial = model.checkpoint().unwrap();
        model.write(&mut cx, SOURCE, 4, 0x10003);
        let after = model.checkpoint().unwrap();
        model.restore_checkpoint(&initial).unwrap();
        assert_eq!(model.read(&mut cx, SOURCE, 4), 0);
        model.restore_checkpoint(&after).unwrap();
        assert_eq!(model.read(&mut cx, SOURCE, 4), 0x10003);
        assert!(
            model
                .restore(&serde_json::json!({"source_written":2}))
                .is_err()
        );
        assert_eq!(model.checkpoint().unwrap().diff(&after), None);
    }
}
