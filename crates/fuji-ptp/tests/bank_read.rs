use fujimod_fuji_ptp::{recipe::Setting, settings::*};
use fujimod_ptp::{self as ptp, Container, ContainerKind, DeviceInfo, Session, Transport};
use futures_lite::future::block_on;
use std::collections::VecDeque;
struct Step(u16, Vec<u32>, Vec<u8>);
struct Script {
    steps: VecDeque<Step>,
    replies: VecDeque<Container<Vec<u8>>>,
    writing: bool,
}
impl Transport for Script {
    async fn send(&mut self, c: Container<&[u8]>) -> ptp::Result<()> {
        if c.kind == ContainerKind::Data {
            assert!(self.writing);
            assert_eq!(c.payload, &[2, 0]);
            self.writing = false;
            return Ok(());
        }
        let Step(op, params, data) = self.steps.pop_front().expect("unexpected command");
        assert_eq!(c.code, op);
        assert_eq!(
            c.payload,
            params
                .iter()
                .flat_map(|p| p.to_le_bytes())
                .collect::<Vec<_>>()
        );
        self.writing = op == ptp::SET_DEVICE_PROP_VALUE;
        if !self.writing {
            self.replies.push_back(Container {
                kind: ContainerKind::Data,
                code: op,
                transaction: c.transaction,
                payload: data,
            });
        }
        self.replies.push_back(Container {
            kind: ContainerKind::Response,
            code: 0x2001,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> ptp::Result<Container<Vec<u8>>> {
        Ok(self.replies.pop_front().unwrap())
    }
}
fn device(name: bool, setting: bool) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(100u16.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend(0u16.to_le_bytes());
    ptp::write_string(&mut b, "");
    b.extend(0u16.to_le_bytes());
    let mut props = vec![0xd16e, 0xd18c];
    if name {
        props.push(0xd18d);
    }
    if setting {
        props.push(0xd199);
    }
    for array in [
        vec![ptp::GET_DEVICE_PROP_VALUE, ptp::SET_DEVICE_PROP_VALUE],
        vec![],
        props,
        vec![],
        vec![],
    ] {
        b.extend((array.len() as u32).to_le_bytes());
        for value in array {
            b.extend(value.to_le_bytes());
        }
    }
    for value in ["FUJIFILM", "X-S20", "synthetic-fw", "synthetic"] {
        ptp::write_string(&mut b, value);
    }
    b
}
fn get(code: u32, data: &[u8]) -> Step {
    Step(ptp::GET_DEVICE_PROP_VALUE, vec![code], data.to_vec())
}
fn session(steps: Vec<Step>) -> Session<Script> {
    Session::attached(
        Script {
            steps: steps.into(),
            replies: VecDeque::new(),
            writing: false,
        },
        1,
    )
}
fn steps(name: bool, first: u8, last: u8) -> Vec<Step> {
    let mut out = vec![
        Step(ptp::GET_DEVICE_INFO, vec![], device(name, true)),
        get(0xd16e, &[6, 0]),
        get(0xd18c, &[1, 0]),
        Step(ptp::SET_DEVICE_PROP_VALUE, vec![0xd18c], vec![]),
        get(0xd18c, &[first, 0]),
    ];
    if first != 2 {
        return out;
    }
    out.push(get(0xd199, &[0x34, 0x12]));
    if name {
        let mut bytes = vec![];
        ptp::write_string(&mut bytes, "A & B");
        out.push(get(0xd18d, &bytes));
    }
    out.push(get(0xd18c, &[last, 0]));
    out
}
#[test]
fn reads_optional_names_and_keeps_opaque_values() {
    for name in [false, true] {
        let info = DeviceInfo::parse(&device(name, true)).unwrap();
        let caps = Capabilities::xs20_bank_snapshot(&info).unwrap();
        let mut s = session(steps(name, 2, 2));
        let read = block_on(read_advertised_slot(&mut s, &caps, 2)).unwrap();
        assert_eq!(read.name.as_deref(), name.then_some("A & B"));
        assert_eq!(read.snapshot.values[&Setting::WhiteBalance], [0x34, 0x12]);
        assert!(read.semantic.settings.is_empty());
        assert!(read.unmapped.contains(&Setting::WhiteBalance));
        assert!(s.into_inner().steps.is_empty());
    }
}
#[test]
fn refuses_ignored_or_changed_selector_and_missing_advertisements() {
    let caps = Capabilities::xs20_bank_snapshot(&DeviceInfo::parse(&device(false, true)).unwrap())
        .unwrap();
    for (first, last) in [(1, 2), (2, 3)] {
        let mut s = session(steps(false, first, last));
        assert!(block_on(read_advertised_slot(&mut s, &caps, 2)).is_err());
        assert!(s.into_inner().steps.is_empty());
    }
    let mut s = session(vec![Step(
        ptp::GET_DEVICE_INFO,
        vec![],
        device(false, false),
    )]);
    assert!(block_on(read_advertised_slot(&mut s, &caps, 2)).is_err());
    assert!(s.into_inner().steps.is_empty());
    let mut s = session(vec![]);
    assert!(block_on(read_advertised_slot(&mut s, &caps, 5)).is_err());
}
#[test]
fn empty_xs20_value_map_never_decodes_grain_by_generic_fallback() {
    let mut info = DeviceInfo::parse(&device(false, true)).unwrap();
    info.properties.push(0xd195);
    let caps = Capabilities::xs20_bank_snapshot(&info).unwrap();
    let snapshot = Snapshot {
        identity: caps.identity.clone(),
        target: Target::Slot(1),
        values: [(Setting::Grain, vec![7, 0])].into(),
    };
    assert!(snapshot.recipe(&caps).settings.is_empty());
}
