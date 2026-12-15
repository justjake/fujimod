use fujimod_fuji_ptp::tether::{PreviewLimits, Tether, Timing};
use fujimod_ptp::*;
use futures_lite::{future::block_on, io::AsyncRead};
use std::collections::VecDeque;
#[derive(Default)]
struct Peer {
    queue: VecDeque<Container<Vec<u8>>>,
    wrong: bool,
    duplicate: bool,
    deleted: Vec<u32>,
    reads: usize,
}
impl Transport for Peer {
    async fn send(&mut self, c: Container<&[u8]>) -> Result<()> {
        let arg = c
            .payload
            .get(..4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .unwrap_or(0);
        let data = match c.code {
            GET_DEVICE_PROP_VALUE => Some(
                (if arg == 0xd16e { 5u16 } else { 2 })
                    .to_le_bytes()
                    .to_vec(),
            ),
            INITIATE_OPEN_CAPTURE | TERMINATE_OPEN_CAPTURE => None,
            GET_OBJECT_HANDLES => Some(if self.duplicate {
                [2u32.to_le_bytes(), 7u32.to_le_bytes(), 7u32.to_le_bytes()].concat()
            } else {
                [1u32.to_le_bytes(), 7u32.to_le_bytes()].concat()
            }),
            GET_OBJECT_INFO => Some(
                ObjectInfo {
                    storage: if self.wrong { 0x10000001 } else { 0x10000002 },
                    size: 4,
                    ..Default::default()
                }
                .encode()?,
            ),
            GET_OBJECT => {
                self.reads += 1;
                Some(vec![255, 216, 255, 217])
            }
            DELETE_OBJECT => {
                self.deleted.push(arg);
                None
            }
            _ => panic!("unexpected operation {:x}", c.code),
        };
        if let Some(payload) = data {
            self.queue.push_back(Container {
                kind: ContainerKind::Data,
                code: c.code,
                transaction: c.transaction,
                payload,
            });
        }
        self.queue.push_back(Container {
            kind: ContainerKind::Response,
            code: RESPONSE_OK,
            transaction: c.transaction,
            payload: vec![],
        });
        Ok(())
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        Ok(self.queue.pop_front().unwrap())
    }
}
impl StreamingTransport for Peer {
    async fn receive_into<S: ChunkSink>(&mut self, s: &mut S) -> Result<()> {
        let c = self.queue.pop_front().unwrap();
        s.begin(Container {
            kind: c.kind,
            code: c.code,
            transaction: c.transaction,
            payload: c.payload.len(),
        })?;
        s.write(&c.payload)
    }
    async fn send_from<R: AsyncRead + Unpin>(
        &mut self,
        _: ContainerKind,
        _: u16,
        _: u32,
        _: u32,
        _: &mut R,
    ) -> Result<()> {
        panic!("no streaming uploads")
    }
}
fn limits() -> PreviewLimits {
    PreviewLimits {
        max_handles: 4,
        max_frame_bytes: 1024,
    }
}
#[test]
fn explicit_release_and_repeated_release_are_safe() {
    block_on(async {
        let mut s = Session::attached(Peer::default(), 1);
        let mut t = Tether::usb(&mut s, Timing::default()).await.unwrap();
        t.start_live_view().await.unwrap();
        let mut frame = t.preview_frame(limits(), || false).await.unwrap().unwrap();
        assert_eq!(frame.jpeg(), [255, 216, 255, 217]);
        assert_eq!(frame.pending_releases(), 1);
        assert!(t.release_preview(&mut frame, || true).await.is_err());
        assert_eq!(frame.pending_releases(), 1);
        t.release_preview(&mut frame, || false).await.unwrap();
        t.release_preview(&mut frame, || false).await.unwrap();
        assert_eq!(frame.pending_releases(), 0);
        drop(t);
        assert_eq!(s.into_inner().deleted, [7]);
    });
}
#[test]
fn wrong_store_duplicates_and_small_caps_never_delete() {
    block_on(async {
        for case in 0..3 {
            let mut s = Session::attached(
                Peer {
                    wrong: case == 0,
                    duplicate: case == 1,
                    ..Default::default()
                },
                1,
            );
            let mut t = Tether::usb(&mut s, Timing::default()).await.unwrap();
            t.start_live_view().await.unwrap();
            let mut cap = limits();
            if case == 2 {
                cap.max_handles = 0;
            }
            assert!(t.preview_frame(cap, || false).await.is_err());
            drop(t);
            let p = s.into_inner();
            assert!(p.deleted.is_empty());
            assert_eq!(p.reads, 0);
        }
    });
}
#[test]
fn token_cannot_release_on_another_tether() {
    block_on(async {
        let mut a = Session::attached(Peer::default(), 1);
        let mut t = Tether::usb(&mut a, Timing::default()).await.unwrap();
        t.start_live_view().await.unwrap();
        let mut frame = t.preview_frame(limits(), || false).await.unwrap().unwrap();
        drop(t);
        let mut b = Session::attached(Peer::default(), 1);
        let mut t = Tether::usb(&mut b, Timing::default()).await.unwrap();
        assert!(t.release_preview(&mut frame, || false).await.is_err());
        drop(t);
        assert!(b.into_inner().deleted.is_empty());
    });
}

#[test]
fn new_reads_and_stop_invalidate_previous_tokens() {
    block_on(async {
        let mut s = Session::attached(Peer::default(), 1);
        let mut t = Tether::usb(&mut s, Timing::default()).await.unwrap();
        t.start_live_view().await.unwrap();
        let mut first = t.preview_frame(limits(), || false).await.unwrap().unwrap();
        let mut second = t.preview_frame(limits(), || false).await.unwrap().unwrap();
        assert!(t.release_preview(&mut first, || false).await.is_err());
        t.stop_live_view().await.unwrap();
        t.start_live_view().await.unwrap();
        assert!(t.release_preview(&mut second, || false).await.is_err());
        drop(t);
        assert!(s.into_inner().deleted.is_empty());
    });
}
