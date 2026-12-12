use fujimod_ptp::{Event, EventKind, EventSource, UsbEventReader, UsbInterruptPipe};
use futures_lite::future::{block_on, poll_once};
use std::collections::VecDeque;
fn packet(code: u16, params: &[u32]) -> Vec<u8> {
    let mut b = ((12 + params.len() * 4) as u32).to_le_bytes().to_vec();
    b.extend(4u16.to_le_bytes());
    b.extend(code.to_le_bytes());
    b.extend(0x12345678u32.to_le_bytes());
    b.extend(params.iter().flat_map(|n| n.to_le_bytes()));
    b
}
#[test]
fn standard_signals_are_typed_without_consuming_raw_events() {
    let cases = [
        (0x4001, vec![], EventKind::CancelTransaction),
        (0x4002, vec![9], EventKind::ObjectAdded { handle: 9 }),
        (0x4003, vec![9], EventKind::ObjectRemoved { handle: 9 }),
        (0x4004, vec![9], EventKind::StoreAdded { storage: 9 }),
        (0x4005, vec![9], EventKind::StoreRemoved { storage: 9 }),
        (
            0x4006,
            vec![0x5001],
            EventKind::DevicePropChanged { property: 0x5001 },
        ),
        (0x4007, vec![9], EventKind::ObjectInfoChanged { handle: 9 }),
        (0x4008, vec![], EventKind::DeviceInfoChanged),
        (
            0x4009,
            vec![9],
            EventKind::RequestObjectTransfer { handle: 9 },
        ),
        (0x400a, vec![9], EventKind::StoreFull { storage: 9 }),
        (0x400b, vec![], EventKind::DeviceReset),
        (
            0x400c,
            vec![9],
            EventKind::StorageInfoChanged { storage: 9 },
        ),
        (0x400d, vec![], EventKind::CaptureComplete),
        (0x400e, vec![], EventKind::UnreportedStatus),
    ];
    for (code, params, expected) in cases {
        let e = Event::parse(&packet(code, &params)).unwrap();
        assert_eq!(e.kind().unwrap(), expected);
        assert_eq!(e.transaction, 0x12345678);
        assert_eq!(e.params, params);
        let mut malformed = e.clone();
        malformed.params.push(1);
        assert!(malformed.kind().is_err());
    }
}
#[test]
fn unknowns_and_malformed_known_values_remain_raw() {
    let e = Event::parse(&packet(0xc123, &[1, 2, 3])).unwrap();
    assert_eq!(e.kind().unwrap(), EventKind::Unknown(e.clone()));
    let e = Event::parse(&packet(0x4006, &[0x1ffff])).unwrap();
    assert!(e.kind().is_err());
    assert_eq!(e.params, [0x1ffff]);
    assert!(
        Event {
            code: 0xc123,
            transaction: 0,
            params: vec![0; 4]
        }
        .kind()
        .is_err()
    );
}
#[test]
fn complete_interrupt_parser_rejects_lengths_type_tail_and_excess_parameters() {
    let b = packet(0xc123, &[1, 2, 3]);
    for n in 0..b.len() {
        assert!(Event::parse(&b[..n]).is_err());
    }
    let mut bad = b.clone();
    bad.push(0);
    assert!(Event::parse(&bad).is_err());
    bad = b.clone();
    bad[4] = 3;
    assert!(Event::parse(&bad).is_err());
    bad = packet(0xc123, &[]);
    bad.push(1);
    bad[..4].copy_from_slice(&13u32.to_le_bytes());
    assert!(Event::parse(&bad).is_err());
    assert!(Event::parse(&packet(0xc123, &[1, 2, 3, 4])).is_err());
}
enum Read {
    Packet(Vec<u8>),
    Fail,
    Pending,
    Oversize,
}
struct Pipe(VecDeque<Read>);
impl UsbInterruptPipe for Pipe {
    async fn read_interrupt(&mut self, b: &mut [u8]) -> Result<usize, String> {
        assert_eq!(b.len(), 24);
        match self.0.pop_front().expect("unexpected interrupt read") {
            Read::Packet(p) => {
                b[..p.len()].copy_from_slice(&p);
                Ok(p.len())
            }
            Read::Fail => Err("read failed".into()),
            Read::Pending => std::future::pending().await,
            Read::Oversize => Ok(25),
        }
    }
}
#[test]
fn interrupt_reader_is_independent_and_preserves_unknowns() {
    block_on(async {
        let mut reader = UsbEventReader::new(Pipe(
            vec![
                Read::Packet(packet(0x4002, &[99])),
                Read::Packet(packet(0xc001, &[1, 2, 3])),
            ]
            .into(),
        ));
        assert_eq!(
            reader.next_event().await.unwrap().kind().unwrap(),
            EventKind::ObjectAdded { handle: 99 }
        );
        assert!(matches!(
            reader.next_event().await.unwrap().kind().unwrap(),
            EventKind::Unknown(_)
        ));
        assert!(reader.is_usable());
        assert!(reader.into_inner().0.is_empty());
    });
}
#[test]
fn errors_and_cancellation_poison_without_another_read() {
    block_on(async {
        for input in [
            Read::Fail,
            Read::Oversize,
            Read::Packet(vec![]),
            Read::Packet(vec![0; 12]),
        ] {
            let mut reader = UsbEventReader::new(Pipe(vec![input].into()));
            assert!(reader.next_event().await.is_err());
            assert!(!reader.is_usable());
            assert!(reader.next_event().await.is_err());
            assert!(reader.into_inner().0.is_empty());
        }
        let mut reader = UsbEventReader::new(Pipe(vec![Read::Pending].into()));
        let mut read = Box::pin(reader.next_event());
        assert!(poll_once(&mut read).await.is_none());
        drop(read);
        assert!(!reader.is_usable());
        assert!(reader.next_event().await.is_err());
        assert!(reader.into_inner().0.is_empty());
    });
}
