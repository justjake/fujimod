use fujimod_fuji_wireless::{
    Error, Result,
    remote::{EventStream, Notification},
    remote_session::*,
};
use fujimod_ptp::{Container, ContainerKind, Session, Transport};
use futures_lite::{
    future::{block_on, pending},
    io::Cursor,
};
use std::{collections::VecDeque, time::Duration};
const LIMIT: Duration = Duration::from_secs(1);
#[derive(Default)]
struct Script {
    changes: VecDeque<Vec<u8>>,
    refuse_movie_stop: bool,
    preview: Vec<u8>,
    replies: VecDeque<Container<Vec<u8>>>,
    commands: Vec<(u16, u32, Vec<u8>)>,
}
impl Transport for Script {
    async fn send(&mut self, c: Container<&[u8]>) -> fujimod_ptp::Result<()> {
        if c.kind == ContainerKind::Command {
            self.commands
                .push((c.code, c.transaction, c.payload.to_vec()));
            if c.code == 0x1015 || c.code == 0x902b || c.code == 0x1014 || c.code == 0x9022 {
                let payload = if c.code == 0x9022 {
                    self.preview.clone()
                } else if c.code == 0x1014 {
                    vec![0x01, 0x50, 4, 0, 1, 0, 0, 0, 0, 0]
                } else if c.payload == 0x5001u32.to_le_bytes() {
                    vec![7, 0]
                } else if c.payload == 0xd212u32.to_le_bytes() {
                    self.changes.pop_front().unwrap_or_else(|| vec![0, 0])
                } else {
                    vec![0; 4]
                };
                self.replies.push_back(Container {
                    kind: ContainerKind::Data,
                    code: c.code,
                    transaction: c.transaction,
                    payload,
                });
            }
            self.replies.push_back(Container {
                kind: ContainerKind::Response,
                code: if c.code == 0x9021 && self.refuse_movie_stop {
                    0x2019
                } else {
                    0x2001
                },
                transaction: c.transaction,
                payload: vec![],
            });
        }
        Ok(())
    }
    async fn receive(&mut self) -> fujimod_ptp::Result<Container<Vec<u8>>> {
        Ok(self.replies.pop_front().unwrap())
    }
}
#[derive(Default)]
struct Sockets {
    ports: Vec<u16>,
    fail: bool,
}
impl Connector for Sockets {
    type Stream = Cursor<Vec<u8>>;
    async fn connect(&mut self, port: u16) -> Result<Self::Stream> {
        self.ports.push(port);
        if self.fail && port == 55742 {
            return Err(Error::Protocol("scripted refusal".into()));
        }
        Ok(Cursor::new(vec![]))
    }
}
fn notification(code: u16, transaction: u32, size: u32) -> Vec<u8> {
    let mut bytes = vec![];
    bytes.extend(28u32.to_le_bytes());
    bytes.extend(4u16.to_le_bytes());
    bytes.extend(code.to_le_bytes());
    for value in [1, transaction, transaction, size, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}
async fn ready() -> Shooting<Script> {
    let mut owner = Shooting::new(
        Session::attached(
            Script {
                preview: vec![1, 2, 3],
                ..Default::default()
            },
            1,
        ),
        Entry::LegacyDirect,
    );
    owner
        .start(&mut Sockets::default(), 1024, LIMIT, pending())
        .await
        .unwrap();
    owner
}
#[test]
fn legacy_framing_preserves_opaque_and_actual_transaction() {
    let mut bytes = notification(0xc001, 6, 61737);
    bytes[8..12].copy_from_slice(&99u32.to_le_bytes());
    let n = Notification::parse(&bytes).unwrap();
    assert_eq!(n.opaque, 99);
    assert_eq!(n.event.transaction, 6);
    assert_eq!(n.event.params, [6, 61737, 0]);
    for len in 0..28 {
        assert!(Notification::parse(&bytes[..len]).is_err());
    }
    bytes[4] = 3;
    assert!(Notification::parse(&bytes).is_err());
}
#[test]
fn capture_orders_preview_before_complete_and_preserves_other_events() {
    block_on(async {
        let mut owner = ready().await;
        // Direct entry uses six command transactions starting at one.
        let capture_id = owner.capture().unwrap().transaction() + 2;
        let mut wire = notification(0x4006, 77, 9);
        wire.extend(notification(0xc004, capture_id, 0));
        wire.extend(notification(0xc001, capture_id, 3));
        wire.extend(notification(0x400d, capture_id + 1, 0));
        let mut events = EventStream::new(Cursor::new(wire));
        assert_eq!(
            owner
                .capture_photo(&mut events, 10, LIMIT, pending())
                .await
                .unwrap(),
            [1, 2, 3]
        );
        assert!(!owner.capture_pending());
        let notes = owner.take_capture_notifications();
        assert_eq!(
            notes.iter().map(|n| n.event.code).collect::<Vec<_>>(),
            [0x4006, 0xc004, 0xc001, 0x400d]
        );
        let commands = owner.into_session().into_inner().commands;
        let codes: Vec<_> = commands
            .iter()
            .map(|c| c.0)
            .filter(|c| [0x100e, 0x9022].contains(c))
            .collect();
        assert_eq!(codes, [0x100e, 0x9022]);
    });
}
#[test]
fn finish_acknowledged_shutter_once_without_retriggering() {
    block_on(async {
        let mut owner = ready().await;
        let id = owner.capture().unwrap().transaction() + 2;
        let mut wire = notification(0xc004, id, 0);
        wire.extend(notification(0xc001, id, 3));
        wire.extend(notification(0x400d, id + 1, 0));
        let mut events = EventStream::new(Cursor::new(wire));
        assert!(
            owner
                .finish_photo(&mut events, 10, LIMIT, pending())
                .await
                .is_err()
        );
        owner.shutter(LIMIT, pending()).await.unwrap();
        assert!(owner.last_preview(LIMIT, pending()).await.is_err());
        assert!(
            owner
                .finish_photo(&mut events, 0, LIMIT, pending())
                .await
                .is_err()
        );
        assert!(matches!(
            owner.finish_photo(&mut events, 10, LIMIT, async {}).await,
            Err(Error::Canceled)
        ));
        assert_eq!(
            owner
                .finish_photo(&mut events, 10, LIMIT, pending())
                .await
                .unwrap(),
            [1, 2, 3]
        );
        assert!(!owner.capture_pending());
        assert!(
            owner
                .finish_photo(&mut events, 10, LIMIT, pending())
                .await
                .is_err()
        );
        assert!(owner.shutter(LIMIT, pending()).await.is_err());
        assert_eq!(owner.take_capture_notifications().len(), 3);
        let commands = owner.into_session().into_inner().commands;
        let codes: Vec<_> = commands
            .iter()
            .map(|c| c.0)
            .filter(|c| [0x100e, 0x9022].contains(c))
            .collect();
        assert_eq!(codes, [0x100e, 0x9022]);
    });
}

#[test]
fn ambiguous_capture_never_retries_shutter_and_keeps_notifications() {
    block_on(async {
        for (size, out_of_order) in [(4, false), (11, false), (3, true)] {
            let mut owner = ready().await;
            let id = owner.capture().unwrap().transaction() + 2;
            let mut wire = vec![];
            if !out_of_order {
                wire.extend(notification(0xc004, id, 0));
            }
            wire.extend(notification(0xc001, id, size));
            let mut events = EventStream::new(Cursor::new(wire));
            assert!(
                owner
                    .capture_photo(&mut events, 10, LIMIT, pending())
                    .await
                    .is_err()
            );
            assert!(owner.capture_pending());
            assert!(
                owner
                    .finish_photo(&mut events, 10, LIMIT, pending())
                    .await
                    .is_err()
            );
            assert!(!owner.take_capture_notifications().is_empty());
            assert!(
                owner
                    .capture_photo(&mut events, 10, LIMIT, pending())
                    .await
                    .is_err()
            );
            assert!(owner.shutter(LIMIT, pending()).await.is_err());
            assert!(owner.start_movie(LIMIT, pending()).await.is_err());
            let commands = owner.into_session().into_inner().commands;
            assert_eq!(commands.iter().filter(|c| c.0 == 0x100e).count(), 1);
            if size > 10 || out_of_order {
                assert!(!commands.iter().any(|c| c.0 == 0x9022));
            }
        }
    });
}
#[test]
fn cancellation_before_capture_sends_nothing_and_truncation_poisoned() {
    block_on(async {
        let mut owner = ready().await;
        let mut events = EventStream::new(Cursor::new(vec![]));
        assert!(matches!(
            owner.capture_photo(&mut events, 10, LIMIT, async {}).await,
            Err(Error::Canceled)
        ));
        assert!(!owner.capture_pending());
        assert!(matches!(
            owner
                .capture_photo(&mut events, 10, Duration::ZERO, pending())
                .await,
            Err(Error::Timeout(_))
        ));
        assert!(!owner.capture_pending());
        assert!(
            owner
                .capture_photo(&mut events, 10, LIMIT, pending())
                .await
                .is_err()
        );
        assert!(owner.capture_pending());
        assert!(
            events
                .next_notification()
                .await
                .unwrap_err()
                .to_string()
                .contains("reconnect")
        );
        assert_eq!(
            owner
                .into_session()
                .into_inner()
                .commands
                .iter()
                .filter(|c| c.0 == 0x100e)
                .count(),
            1
        );
    });
}

impl fujimod_ptp::StreamingTransport for Script {
    async fn receive_into<S: fujimod_ptp::ChunkSink>(
        &mut self,
        sink: &mut S,
    ) -> fujimod_ptp::Result<()> {
        let c = self.receive().await?;
        sink.begin(Container {
            kind: c.kind,
            code: c.code,
            transaction: c.transaction,
            payload: c.payload.len(),
        })?;
        sink.write(&c.payload)
    }
    async fn send_from<R: futures_lite::io::AsyncRead + Unpin>(
        &mut self,
        _: ContainerKind,
        _: u16,
        _: u32,
        _: u32,
        _: &mut R,
    ) -> fujimod_ptp::Result<()> {
        unreachable!("capture only downloads")
    }
}

struct Silent;
impl futures_lite::io::AsyncRead for Silent {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        _: &mut [u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::task::Poll::Pending
    }
}
#[test]
fn in_flight_timeout_and_cancel_latch_exposure() {
    block_on(async {
        for cancel in [false, true] {
            let mut owner = ready().await;
            let mut events = EventStream::new(Silent);
            let canceled = async {
                if cancel {
                    futures_timer::Delay::new(Duration::from_millis(2)).await;
                } else {
                    pending::<()>().await;
                }
            };
            let result = owner
                .capture_photo(&mut events, 10, Duration::from_millis(10), canceled)
                .await;
            assert!(if cancel {
                matches!(result, Err(Error::Canceled))
            } else {
                matches!(result, Err(Error::Timeout(_)))
            });
            assert!(owner.capture_pending());
            assert!(owner.shutter(LIMIT, pending()).await.is_err());
            assert!(owner.start_movie(LIMIT, pending()).await.is_err());
            assert!(
                events
                    .next_notification()
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("reconnect")
            );
            assert_eq!(
                owner
                    .into_session()
                    .into_inner()
                    .commands
                    .iter()
                    .filter(|c| c.0 == 0x100e)
                    .count(),
                1
            );
        }
    });
}
#[test]
fn unrelated_notifications_are_bounded_preserved_and_never_complete_capture() {
    block_on(async {
        let mut owner = ready().await;
        let wire = notification(0xc001, 999, 3).repeat(65);
        let mut events = EventStream::new(Cursor::new(wire));
        assert!(
            owner
                .capture_photo(&mut events, 10, LIMIT, pending())
                .await
                .unwrap_err()
                .to_string()
                .contains("notification limit")
        );
        assert_eq!(owner.take_capture_notifications().len(), 64);
        assert_eq!(
            events.next_notification().await.unwrap().event.transaction,
            999
        );
        assert!(owner.capture_pending());
        assert!(
            !owner
                .into_session()
                .into_inner()
                .commands
                .iter()
                .any(|c| c.0 == 0x9022)
        );
    });
}
#[test]
fn xapp_capture_is_rejected_without_exposure() {
    block_on(async {
        let mut owner = Shooting::new(Session::attached(Script::default(), 1), Entry::XApp);
        owner
            .start(&mut Sockets::default(), 1024, LIMIT, pending())
            .await
            .unwrap();
        let mut events = EventStream::new(Cursor::new(vec![]));
        assert!(
            owner
                .capture_photo(&mut events, 10, LIMIT, pending())
                .await
                .is_err()
        );
        assert!(!owner.capture_pending());
        assert!(
            !owner
                .into_session()
                .into_inner()
                .commands
                .iter()
                .any(|c| c.0 == 0x100e)
        );
    });
}
