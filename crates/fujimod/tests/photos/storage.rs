use fujimod::camera::photos::Library;
use fujimod_fuji_wireless as wireless;
use fujimod_ptp::*;
use futures_lite::{future::block_on, io::AsyncRead};
use std::{collections::VecDeque, time::Duration};
fn object() -> ObjectInfo {
    ObjectInfo {
        storage: 1,
        format: 0x3801,
        size: 6,
        filename: "TEST.JPG".into(),
        capture_date: "20260101T120000".into(),
        ..Default::default()
    }
}
#[derive(Default)]
struct Peer {
    replies: VecDeque<Container<Vec<u8>>>,
    infos: usize,
    changed: bool,
    bad_count: bool,
    pending: bool,
    offsets: Vec<u32>,
    two_handles: bool,
    thumb_size: u32,
}
impl Transport for Peer {
    async fn send(&mut self, c: Container<&[u8]>) -> Result<()> {
        assert_eq!(c.kind, ContainerKind::Command);
        let mut params = vec![];
        let payload = match c.code {
            GET_OBJECT_HANDLES => {
                if self.two_handles {
                    [2u32.to_le_bytes(), 7u32.to_le_bytes(), 8u32.to_le_bytes()].concat()
                } else {
                    [1u32.to_le_bytes(), 7u32.to_le_bytes()].concat()
                }
            }
            GET_OBJECT_INFO => {
                self.infos += 1;
                let mut i = object();
                i.thumb_size = self.thumb_size;
                if self.changed && self.infos >= 3 {
                    i.keywords = "changed".into();
                }
                i.encode()?
            }
            GET_PARTIAL_OBJECT => {
                let at = u32::from_le_bytes(c.payload[4..8].try_into().unwrap());
                let requested = u32::from_le_bytes(c.payload[8..12].try_into().unwrap());
                assert!(requested <= 1024 * 1024);
                self.offsets.push(at);
                let end = (at + 2).min(6);
                let b = b"abcdef"[at as usize..end as usize].to_vec();
                params = (b.len() as u32 + u32::from(self.bad_count))
                    .to_le_bytes()
                    .to_vec();
                b
            }
            _ => panic!("unexpected command {:x}", c.code),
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
            payload: params,
        });
        Ok(())
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        Ok(self.replies.pop_front().unwrap())
    }
}
impl StreamingTransport for Peer {
    async fn receive_into<S: ChunkSink>(&mut self, s: &mut S) -> Result<()> {
        if self.pending
            && self
                .replies
                .front()
                .is_some_and(|c| c.kind == ContainerKind::Data && c.code == GET_PARTIAL_OBJECT)
        {
            std::future::pending::<()>().await;
        }
        let c = self.replies.pop_front().unwrap();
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
        panic!("no writes")
    }
}
#[derive(Default)]
struct Disk {
    bytes: Vec<u8>,
    receipt: bool,
    published: bool,
    fail_write: bool,
}
impl wireless::import::Destination for Disk {
    fn saved(&self, _: &str, _: &wireless::Photo) -> bool {
        self.receipt
    }
    async fn resume(&mut self, _: &str, _: &wireless::Photo) -> wireless::Result<u32> {
        Ok(self.bytes.len() as u32)
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> wireless::Result<()> {
        if self.fail_write {
            return Err(wireless::Error::Protocol("checkpoint failure".into()));
        }
        assert_eq!(offset as usize, self.bytes.len());
        self.bytes.extend(bytes);
        Ok(())
    }
    async fn complete(&mut self, _: &str, _: &wireless::Photo) -> wireless::Result<()> {
        self.published = true;
        Ok(())
    }
}
fn catalog() -> wireless::gallery::CatalogLimits {
    wireless::gallery::CatalogLimits {
        max_objects: 10,
        max_page: 10,
        max_thumbnail_bytes: 100,
    }
}
fn limits() -> wireless::gallery::BatchLimits {
    wireless::gallery::BatchLimits {
        max_items: 10,
        max_object_bytes: 10,
        max_total_bytes: 100,
        item_timeout: Duration::from_millis(100),
        cleanup_timeout: Duration::from_millis(10),
    }
}
#[test]
fn resumed_short_reads_publish_once_and_receipts_skip() {
    block_on(async {
        let mut s = Session::attached(Peer::default(), 1);
        let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = l.page(0, 1, || false).await.unwrap();
        let mut d = Disk {
            bytes: b"ab".to_vec(),
            ..Default::default()
        };
        let p = l
            .download(&entries, &mut d, limits(), |_| true)
            .await
            .unwrap();
        assert_eq!(d.bytes, b"abcdef");
        assert!(d.published);
        assert_eq!((p.saved, p.bytes), (1, 6));
        drop(l);
        assert_eq!(s.into_inner().offsets, [2, 4]);
        let mut s = Session::attached(Peer::default(), 1);
        let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = l.page(0, 1, || false).await.unwrap();
        let mut d = Disk {
            receipt: true,
            ..Default::default()
        };
        let p = l
            .download(&entries, &mut d, limits(), |_| true)
            .await
            .unwrap();
        assert_eq!((p.skipped, p.bytes), (1, 6));
        assert!(!d.published);
        drop(l);
        assert!(s.into_inner().offsets.is_empty());
    });
}
#[test]
fn changed_identity_malformed_reply_and_failed_checkpoint_never_publish() {
    block_on(async {
        for case in 0..3 {
            let mut s = Session::attached(
                Peer {
                    changed: case == 0,
                    bad_count: case == 1,
                    ..Default::default()
                },
                1,
            );
            let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
                .await
                .unwrap();
            let entries = l.page(0, 1, || false).await.unwrap();
            let mut d = Disk {
                fail_write: case == 2,
                ..Default::default()
            };
            assert!(
                l.download(&entries, &mut d, limits(), |_| true)
                    .await
                    .is_err()
            );
            assert!(!d.published);
        }
    });
}
#[test]
fn cancellation_before_commit_and_timeout_never_publish() {
    block_on(async {
        let mut s = Session::attached(Peer::default(), 1);
        let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = l.page(0, 1, || false).await.unwrap();
        let mut d = Disk::default();
        assert!(matches!(
            l.download(&entries, &mut d, limits(), |p| p.current.bytes < 6)
                .await,
            Err(wireless::Error::Canceled)
        ));
        assert!(!d.published);
        let mut s = Session::attached(
            Peer {
                pending: true,
                ..Default::default()
            },
            1,
        );
        let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = l.page(0, 1, || false).await.unwrap();
        let mut d = Disk::default();
        assert!(matches!(
            l.download(&entries, &mut d, limits(), |_| true).await,
            Err(wireless::Error::Timeout(_))
        ));
        assert!(!d.published);
    });
}

#[test]
fn receipts_recheck_identity_and_invalid_resume_is_rejected() {
    block_on(async {
        let mut s = Session::attached(
            Peer {
                changed: true,
                ..Default::default()
            },
            1,
        );
        let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = l.page(0, 1, || false).await.unwrap();
        let mut d = Disk {
            receipt: true,
            ..Default::default()
        };
        assert!(
            l.download(&entries, &mut d, limits(), |_| true)
                .await
                .is_err()
        );
        assert!(!d.published);
        let mut s = Session::attached(Peer::default(), 1);
        let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = l.page(0, 1, || false).await.unwrap();
        let mut d = Disk {
            bytes: vec![0; 7],
            ..Default::default()
        };
        assert!(
            l.download(&entries, &mut d, limits(), |_| true)
                .await
                .is_err()
        );
        assert!(!d.published);
        drop(l);
        assert!(s.into_inner().offsets.is_empty());
    });
}

#[test]
fn stale_library_entries_reject_before_camera_or_destination_access() {
    block_on(async {
        let mut s = Session::attached(Peer::default(), 1);
        let mut first = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = first.page(0, 1, || false).await.unwrap();
        drop(first);
        let mut second = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let mut d = Disk::default();
        assert!(
            second
                .download(&entries, &mut d, limits(), |_| true)
                .await
                .is_err()
        );
        assert!(second.thumbnail(&entries[0], || false).await.is_err());
        assert!(!d.published);
        drop(second);
        let peer = s.into_inner();
        assert_eq!(peer.infos, 1);
        assert!(peer.offsets.is_empty());
    });
}
#[test]
fn metadata_cache_page_limits_and_thumbnail_refusals() {
    block_on(async {
        for thumb_size in [0, 101] {
            let mut s = Session::attached(
                Peer {
                    thumb_size,
                    ..Default::default()
                },
                1,
            );
            let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
                .await
                .unwrap();
            let entries = l.page(0, 1, || false).await.unwrap();
            assert_eq!(entries[0].filename(), "TEST.JPG");
            assert_eq!(entries[0].size_hint(), Some(6));
            assert_eq!(entries[0].capture_date(), Some("20260101T120000"));
            assert_eq!(l.page(0, 1, || false).await.unwrap()[0].handle(), 7);
            assert!(l.page(0, 11, || false).await.is_err());
            assert!(l.thumbnail(&entries[0], || false).await.is_err());
            drop(l);
            assert_eq!(s.into_inner().infos, 1);
        }
    });
}
#[test]
fn handle_count_cap_and_receipt_collisions_reject_without_transfer() {
    block_on(async {
        let mut s = Session::attached(
            Peer {
                two_handles: true,
                ..Default::default()
            },
            1,
        );
        let mut cap = catalog();
        cap.max_objects = 1;
        assert!(Library::storage(&mut s, "camera", 1, 0, cap).await.is_err());
        assert_eq!(s.into_inner().infos, 0);
        let mut s = Session::attached(
            Peer {
                two_handles: true,
                ..Default::default()
            },
            1,
        );
        let mut l = Library::storage(&mut s, "camera", 1, 0, catalog())
            .await
            .unwrap();
        let entries = l.page(0, 2, || false).await.unwrap();
        // Distinct handles with the same durable Photo identity cannot share receipts.
        let mut d = Disk::default();
        assert!(
            l.download(&entries, &mut d, limits(), |_| true)
                .await
                .is_err()
        );
        let mut max = limits();
        max.max_items = 1;
        assert!(l.download(&entries, &mut d, max, |_| true).await.is_err());
        assert!(
            l.download(
                &[entries[0].clone(), entries[0].clone()],
                &mut d,
                limits(),
                |_| true
            )
            .await
            .is_err()
        );
        assert!(!d.published);
        drop(l);
        let peer = s.into_inner();
        assert_eq!(peer.infos, 2);
        assert!(peer.offsets.is_empty());
    });
}
