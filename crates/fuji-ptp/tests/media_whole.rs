use fujimod_fuji_ptp::media::*;
use fujimod_ptp::*;
use futures_lite::{future::block_on, io::AsyncRead};
use std::{cell::Cell, collections::VecDeque, rc::Rc};
fn object(size: u32) -> ObjectInfo {
    ObjectInfo {
        size,
        storage: 1,
        parent: 2,
        format: 0x300d,
        filename: "clip.MOV".into(),
        ..Default::default()
    }
}
fn identity(size: u32) -> ObjectIdentity {
    ObjectIdentity::new(
        "camera",
        &MediaObject {
            handle: 7,
            info: object(size),
        },
    )
}
struct Peer {
    size: u32,
    resolved: u64,
    payload: Vec<u8>,
    unknown: bool,
    declared: usize,
    changed: bool,
    changed_size: bool,
    size_u32: bool,
    reads: usize,
    fail: bool,
    operations: Vec<u16>,
    replies: VecDeque<Container<Vec<u8>>>,
    unknown_expected: Rc<Cell<u64>>,
}
impl Peer {
    fn new(size: u32) -> Self {
        Self {
            size,
            resolved: 6,
            payload: b"abcdef".to_vec(),
            unknown: false,
            declared: 6,
            changed: false,
            changed_size: false,
            size_u32: false,
            reads: 0,
            fail: false,
            operations: vec![],
            replies: VecDeque::new(),
            unknown_expected: Rc::new(Cell::new(0)),
        }
    }
}
impl Transport for Peer {
    async fn send(&mut self, c: Container<&[u8]>) -> Result<()> {
        self.operations.push(c.code);
        let payload = match c.code {
            GET_OBJECT_INFO => {
                self.reads += 1;
                let mut i = object(self.size);
                if self.changed && self.reads > 1 {
                    i.filename = "other.MOV".into();
                }
                i.encode()?
            }
            GET_OBJECT_PROP_VALUE => {
                assert_eq!(
                    c.payload,
                    [7u32.to_le_bytes(), 0xdc04u32.to_le_bytes()].concat()
                );
                let size = self.resolved + u64::from(self.changed_size && self.reads > 1);
                if self.size_u32 {
                    (size as u32).to_le_bytes().to_vec()
                } else {
                    size.to_le_bytes().to_vec()
                }
            }
            object_list::GET_OBJECT_PROP_LIST => {
                let mut b = 1u32.to_le_bytes().to_vec();
                b.extend(7u32.to_le_bytes());
                b.extend(0xdc04u16.to_le_bytes());
                b.extend(8u16.to_le_bytes());
                b.extend(self.resolved.to_le_bytes());
                b
            }
            GET_OBJECT => self.payload.clone(),
            _ => panic!("unexpected operation"),
        };
        self.replies.push_back(Container {
            kind: ContainerKind::Data,
            code: c.code,
            transaction: c.transaction,
            payload,
        });
        self.replies.push_back(Container {
            kind: ContainerKind::Response,
            code: RESPONSE_OK,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        panic!("whole downloads must stream")
    }
}
impl StreamingTransport for Peer {
    async fn receive_into<S: ChunkSink>(&mut self, s: &mut S) -> Result<()> {
        let c = self.replies.pop_front().unwrap();
        if c.kind == ContainerKind::Data && c.code == GET_OBJECT {
            if self.unknown {
                let n = s.begin_unknown(Container {
                    kind: c.kind,
                    code: c.code,
                    transaction: c.transaction,
                    payload: (),
                })?;
                self.unknown_expected.set(n);
            } else {
                s.begin(Container {
                    kind: c.kind,
                    code: c.code,
                    transaction: c.transaction,
                    payload: self.declared,
                })?;
            }
            if self.fail {
                return Err(Error::Transport("interrupted".into()));
            }
        } else {
            s.begin(Container {
                kind: c.kind,
                code: c.code,
                transaction: c.transaction,
                payload: c.payload.len(),
            })?;
        }
        if !c.payload.is_empty() {
            s.write(&c.payload)?;
        }
        Ok(())
    }
    async fn send_from<R: AsyncRead + Unpin>(
        &mut self,
        _: ContainerKind,
        _: u16,
        _: u32,
        _: u32,
        _: &mut R,
    ) -> Result<()> {
        panic!("no uploads")
    }
}
fn options() -> WholeDownloadOptions {
    WholeDownloadOptions {
        max_bytes: 10,
        write_bytes: 2,
        expected_crc32: Some(crc32(0, b"abcdef")),
    }
}
fn advertised(op: u16) -> DeviceInfo {
    DeviceInfo {
        operations: vec![op],
        ..Default::default()
    }
}
#[test]
fn known_length_and_independently_resolved_unknown() {
    block_on(async {
        for op in [0, GET_OBJECT_PROP_VALUE, object_list::GET_OBJECT_PROP_LIST] {
            let size = if op == 0 { 6 } else { u32::MAX };
            let mut p = Peer::new(size);
            p.unknown = op != 0;
            let expected = p.unknown_expected.clone();
            let mut s = Session::attached(p, 1);
            let mut writes = vec![];
            let result = download_whole(
                &mut s,
                identity(size),
                &advertised(op),
                options(),
                |offset, b| {
                    writes.push((offset, b.to_vec()));
                    Ok(())
                },
                || false,
            )
            .await
            .unwrap();
            assert!(matches!(
                result,
                WholeDownloadOutcome::Complete(WholeDownload { size: 6, .. })
            ));
            assert_eq!(
                writes,
                [
                    (0, b"ab".to_vec()),
                    (2, b"cd".to_vec()),
                    (4, b"ef".to_vec())
                ]
            );
            let p = s.into_inner();
            assert_eq!(p.operations.iter().filter(|&&v| v == GET_OBJECT).count(), 1);
            assert_eq!(p.reads, 2);
            if op != 0 {
                assert_eq!(expected.get(), 6);
                assert_eq!(p.operations.iter().filter(|&&v| v == op).count(), 2);
            }
        }
    });
}
#[test]
fn size_caps_and_advertisements_stop_before_getobject() {
    block_on(async {
        for (size, op, cap) in [
            (6, 0, 5),
            (u32::MAX, 0, 100),
            (u32::MAX, GET_OBJECT_PROP_VALUE, 5),
        ] {
            let mut s = Session::attached(Peer::new(size), 1);
            let mut o = options();
            o.max_bytes = cap;
            assert!(
                download_whole(
                    &mut s,
                    identity(size),
                    &advertised(op),
                    o,
                    |_, _| panic!("no writes"),
                    || false
                )
                .await
                .is_err()
            );
            assert!(!s.into_inner().operations.contains(&GET_OBJECT));
        }
    });
}
#[test]
fn wrong_length_changed_identity_crc_and_sink_failure() {
    block_on(async {
        for mode in 0..5 {
            let mut p = Peer::new(6);
            let mut o = options();
            match mode {
                0 => p.declared = 7,
                1 => p.payload.truncate(5),
                2 => p.changed = true,
                3 => o.expected_crc32 = Some(123),
                _ => (),
            }
            let mut s = Session::attached(p, 1);
            assert!(
                download_whole(
                    &mut s,
                    identity(6),
                    &DeviceInfo::default(),
                    o,
                    |_, _| if mode == 4 {
                        Err(Error::Transport("disk full".into()))
                    } else {
                        Ok(())
                    },
                    || false
                )
                .await
                .is_err()
            );
        }
    });
}
#[test]
fn cancellation_and_large_resolved_length_do_not_buffer_object() {
    block_on(async {
        let mut s = Session::attached(Peer::new(6), 1);
        assert_eq!(
            download_whole(
                &mut s,
                identity(6),
                &DeviceInfo::default(),
                options(),
                |_, _| panic!(),
                || true
            )
            .await
            .unwrap(),
            WholeDownloadOutcome::Canceled {
                bytes: 0,
                reconnect: false
            }
        );
        assert!(s.into_inner().operations.is_empty());
        let count = Cell::new(0);
        let mut s = Session::attached(Peer::new(6), 1);
        assert_eq!(
            download_whole(
                &mut s,
                identity(6),
                &DeviceInfo::default(),
                options(),
                |_, _| {
                    count.set(count.get() + 1);
                    Ok(())
                },
                || count.get() > 0
            )
            .await
            .unwrap(),
            WholeDownloadOutcome::Canceled {
                bytes: 2,
                reconnect: true
            }
        );
        let mut p = Peer::new(u32::MAX);
        p.resolved = 0x1_0000_1234;
        p.unknown = true;
        p.fail = true;
        let expected = p.unknown_expected.clone();
        let mut s = Session::attached(p, 1);
        let mut o = options();
        o.max_bytes = 0x2_0000_0000;
        assert!(
            download_whole(
                &mut s,
                identity(u32::MAX),
                &advertised(GET_OBJECT_PROP_VALUE),
                o,
                |_, _| panic!(),
                || false
            )
            .await
            .is_err()
        );
        assert_eq!(expected.get(), 0x1_0000_1234);
    });
}

#[test]
fn independent_size_must_be_u64_and_stable() {
    block_on(async {
        for change in [false, true] {
            let mut p = Peer::new(u32::MAX);
            p.unknown = true;
            p.changed_size = change;
            p.size_u32 = !change;
            let mut s = Session::attached(p, 1);
            assert!(
                download_whole(
                    &mut s,
                    identity(u32::MAX),
                    &advertised(GET_OBJECT_PROP_VALUE),
                    options(),
                    |_, _| Ok(()),
                    || false
                )
                .await
                .is_err()
            );
            if !change {
                assert!(!s.into_inner().operations.contains(&GET_OBJECT));
            }
        }
    });
}
#[test]
fn partial_download_rejects_unresolved_size_without_io() {
    block_on(async {
        struct Never;
        impl DownloadSink for Never {
            fn verify_prefix(&mut self, _: &Checkpoint) -> Result<()> {
                panic!("must reject first")
            }
            fn commit(&mut self, _: u32, _: &[u8], _: &Checkpoint) -> Result<()> {
                panic!("must reject first")
            }
        }
        let mut s = Session::attached(Peer::new(u32::MAX), 1);
        assert!(
            download(
                &mut s,
                Checkpoint::new(identity(u32::MAX)),
                DownloadOptions::default(),
                &mut Never,
                || false
            )
            .await
            .is_err()
        );
        assert!(s.into_inner().operations.is_empty());
    });
}
