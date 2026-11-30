//! Fixed XP4 frontend bank. The reset delay and first status read are diagnostic inputs.
use fujimod_emulator_devices::{Cx, Device, Record, Value as Field};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const BASE: u64 = 0xfff74000;
pub const STATUS: u64 = BASE + 0x28;

#[derive(Clone, Copy, Serialize, Deserialize)]
enum State {
    Idle,
    Resetting(u64),
    Ready,
    StatusRead,
    Acknowledged,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImagingFrontend74 {
    delay: u64,
    state: State,
}

impl ImagingFrontend74 {
    pub fn new(delay: u64) -> Result<Self, String> {
        if delay == 0 {
            return Err("Invalid XP4 bank-74 reset delay".into());
        }
        Ok(Self {
            delay,
            state: State::Idle,
        })
    }
}

impl Device for ImagingFrontend74 {
    fn name(&self) -> &'static str {
        "xp4-imaging-frontend-74-diagnostic"
    }

    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        self.advance(cx);
        match (address, size, self.state) {
            (BASE, 4, State::Resetting(_)) => 0,
            (BASE, 4, State::Ready | State::StatusRead | State::Acknowledged) => 1,
            (STATUS, 4, State::Ready | State::StatusRead) => {
                self.state = State::StatusRead;
                cx.record(Record::new(
                    "XP4 bank-74 diagnostic status read",
                    [("value", Field::hex(0)), ("tick", Field::int(cx.now()))],
                ));
                0
            }
            _ => {
                cx.unmodeled();
                0
            }
        }
    }

    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        self.advance(cx);
        match (address, size, value, self.state) {
            (BASE, 4, 0, _) => {
                let Some(deadline) = cx.now().checked_add(self.delay) else {
                    cx.fail("XP4 bank-74 diagnostic reset deadline overflow");
                    return;
                };
                self.state = State::Resetting(deadline);
                cx.record(Record::new(
                    "XP4 bank-74 diagnostic reset requested",
                    [
                        ("tick", Field::int(cx.now())),
                        ("deadline", Field::int(deadline)),
                    ],
                ));
            }
            (STATUS, 4, 1, State::StatusRead) => {
                self.state = State::Acknowledged;
                cx.record(Record::new(
                    "XP4 bank-74 diagnostic status acknowledged",
                    [("value", Field::hex(1)), ("tick", Field::int(cx.now()))],
                ));
            }
            _ => cx.unmodeled(),
        }
    }

    fn advance(&mut self, cx: &mut Cx<'_>) {
        if let State::Resetting(deadline) = self.state
            && deadline <= cx.now()
        {
            self.state = State::Ready;
            cx.record(Record::new(
                "XP4 bank-74 diagnostic reset ready",
                [
                    ("tick", Field::int(cx.now())),
                    ("deadline", Field::int(deadline)),
                ],
            ));
        }
    }

    fn next_deadline(&self, _: u64) -> Option<u64> {
        match self.state {
            State::Resetting(at) => Some(at),
            _ => None,
        }
    }

    fn save(&self) -> Value {
        serde_json::to_value(self).expect("serialize XP4 bank-74 diagnostic state")
    }

    fn checkpoint(&self)->Result<fujimod_emulator_devices::checkpoint::Checkpoint,String> { fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(),self) }
    fn validate_checkpoint(&self,c:&fujimod_emulator_devices::checkpoint::Checkpoint)->Result<(),String> {
        let s:Self=c.decode(self.name())?; if s.delay!=self.delay || s.delay==0 || matches!(s.state,State::Resetting(t) if t<s.delay) {return Err("Invalid bank-74 checkpoint".into())} Ok(())
    }
    fn restore_checkpoint(&mut self,c:&fujimod_emulator_devices::checkpoint::Checkpoint)->Result<(),String> {self.validate_checkpoint(c)?;*self=c.decode(self.name())?;Ok(())}
    fn restore(&mut self,value:&Value)->Result<(),String> {let s:Self=serde_json::from_value(value.clone()).map_err(|e|e.to_string())?;if s.delay!=self.delay||s.delay==0||matches!(s.state,State::Resetting(t) if t<s.delay){return Err("Invalid bank-74 state".into())} *self=s;Ok(())}

}

#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::Host;

    #[derive(Default)]
    struct Clock {
        now: u64,
        records: Vec<Record>,
    }
    impl Host for Clock {
        fn now(&self) -> u64 {
            self.now
        }
        fn schedule(&mut self, _: usize, _: u64, _: u64) {
            panic!("bank-74 event")
        }
        fn set_irq(&mut self, _: u32, _: bool) {
            panic!("bank-74 IRQ")
        }
        fn raise_irq(&mut self, _: usize, _: u32) -> Result<(), String> {
            panic!("bank-74 IRQ")
        }
        fn ram_read(&self, _: u64, _: &mut [u8]) -> Result<(), String> {
            panic!("bank-74 DMA")
        }
        fn ram_write(&mut self, _: u64, _: &[u8]) -> Result<(), String> {
            panic!("bank-74 DMA")
        }
        fn record(&mut self, record: Record) {
            self.records.push(record);
        }
    }

    #[test]
    fn exact_handshake_for_two_delays_without_irq_dma_or_scheduling() {
        for delay in [8, 24] {
            let mut h = Clock {
                now: 10,
                ..Default::default()
            };
            let mut unit = ImagingFrontend74::new(delay).unwrap();
            let mut cx = Cx::new(&mut h, 1, 0x5AFE0, 0);
            unit.read(&mut cx, BASE, 4);
            assert!(cx.is_unmodeled());
            let mut cx = Cx::new(&mut h, 1, 0x5AF98, 0);
            unit.write(&mut cx, BASE, 4, 0);
            assert_eq!(cx.refusal(), None);
            assert_eq!(unit.next_deadline(10), Some(10 + delay));
            h.now = 9 + delay;
            assert_eq!(unit.read(&mut Cx::new(&mut h, 1, 0x5AFE0, 0), BASE, 4), 0);
            h.now = 10 + delay;
            assert_eq!(unit.read(&mut Cx::new(&mut h, 1, 0x5AFE0, 0), BASE, 4), 1);
            let mut cx = Cx::new(&mut h, 1, 0x5AF98, 0);
            unit.write(&mut cx, STATUS, 4, 1);
            assert!(cx.is_unmodeled());
            assert_eq!(unit.read(&mut Cx::new(&mut h, 1, 0x5AFE0, 0), STATUS, 4), 0);
            let mut cx = Cx::new(&mut h, 1, 0x5AF98, 0);
            unit.write(&mut cx, STATUS, 4, 1);
            assert_eq!(cx.refusal(), None);
            assert_eq!(unit.next_deadline(10 + delay), None);
            assert_eq!(h.records.len(), 4);
            for (address, width, value) in [
                (BASE, 2, 0),
                (BASE, 4, 1),
                (STATUS, 4, 1),
                (BASE + 0x24, 4, 1),
            ] {
                let mut cx = Cx::new(&mut h, 1, 0x5AF98, 0);
                unit.write(&mut cx, address, width, value);
                assert!(cx.is_unmodeled());
            }
            let mut cx = Cx::new(&mut h, 1, 0x5AFE0, 0);
            unit.read(&mut cx, STATUS, 4);
            assert!(cx.is_unmodeled());
        }
    }
    #[test]
    fn checkpoint_pending_identity_and_malformed_deadline() {
        let mut host=Clock {now:10,..Default::default()};
        let mut unit=ImagingFrontend74::new(8).unwrap();
        unit.write(&mut Cx::new(&mut host,0,0,0),BASE,4,0);
        let checkpoint=unit.checkpoint().unwrap();
        let mut restored=ImagingFrontend74::new(8).unwrap();
        restored.restore_checkpoint(&checkpoint).unwrap();
        assert_eq!(restored.next_deadline(10),Some(18));
        assert!(ImagingFrontend74::new(24).unwrap().restore_checkpoint(&checkpoint).is_err());
        let bad=serde_json::json!({"delay":8,"state":{"Resetting":7}});
        let forged=fujimod_emulator_devices::checkpoint::Checkpoint::encode(unit.name(),&bad).unwrap();
        let before=restored.save();assert!(restored.restore_checkpoint(&forged).is_err());assert_eq!(restored.save(),before);
        host.now=18;assert_eq!(restored.read(&mut Cx::new(&mut host,0,0,0),BASE,4),1);
    }

}
