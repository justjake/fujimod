use fujimod::camera::{
    photos::{BatchLimits, CatalogLimits, Library},
    ptp::*,
    wireless::{self, gallery::*, storage::Disk},
};
use futures_lite::{
    future::block_on,
    io::{AsyncRead, AsyncWrite, Cursor},
};
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

// A real StreamTransport on an in-memory peer. Each flush is one container.
#[derive(Default)]
struct Wire {
    write: Vec<u8>,
    read: Cursor<Vec<u8>>,
    settings: Vec<(u32, u16)>,
    property: Option<u32>,
    originals: usize,
    thumbs: Vec<u16>,
    info_reads: usize,
    replace: bool,
}
fn info() -> ObjectInfo {
    ObjectInfo {
        storage: 1,
        format: 0x3801,
        filename: "DSCF0012.JPG".into(),
        size: 6,
        thumb_size: 3,
        capture_date: "20260101T120001".into(),
        ..Default::default()
    }
}
impl AsyncRead for Wire {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.read).poll_read(cx, out)
    }
}
impl AsyncWrite for Wire {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.write.extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_flush(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let request = std::mem::take(&mut self.write);
        assert_eq!(self.read.position() as usize, self.read.get_ref().len());
        let op = u16::from_le_bytes(request[6..8].try_into().unwrap());
        let param =
            |n: usize| u32::from_le_bytes(request[12 + n * 4..16 + n * 4].try_into().unwrap());
        let data = match op {
            GET_OBJECT_PROP_VALUE => match param(1) {
                0xdc04 => 640u64.to_le_bytes().to_vec(), // unrelated browse size
                0xdc07 | 0xdc08 => {
                    let mut out = vec![];
                    write_string(
                        &mut out,
                        if param(1) == 0xdc07 {
                            "DSCF0012.JPG"
                        } else {
                            "20260101T120001"
                        },
                    );
                    out
                }
                other => panic!("unexpected property {other:x}"),
            },
            GET_DEVICE_PROP_VALUE => match param(0) {
                0xd212 => vec![0, 0],
                0xd242 => vec![9, 0],
                0x5001 => vec![1],
                other => panic!("unexpected read {other:x}"),
            },
            SET_DEVICE_PROP_VALUE if request[4] == 1 => {
                self.property = Some(param(0));
                return Poll::Ready(Ok(()));
            }
            SET_DEVICE_PROP_VALUE => {
                let property = self.property.take().unwrap();
                self.settings.push((
                    property,
                    u16::from_le_bytes(request[12..].try_into().unwrap()),
                ));
                vec![]
            }
            GET_OBJECT_INFO => {
                self.info_reads += 1;
                let mut info = info();
                if self.replace && self.info_reads > 1 {
                    info.filename = "CHANGED.JPG".into();
                }
                info.encode().unwrap()
            }
            GET_THUMB | GET_PREVIEW_THUMB => {
                self.thumbs.push(op);
                b"abc".to_vec()
            }
            GET_PARTIAL_OBJECT => {
                assert_eq!(param(1), 0);
                self.originals += 1;
                b"abcdef".to_vec()
            }
            other => panic!("unexpected op {other:x}"),
        };
        let mut response = vec![];
        let mut append = |kind: u16, code: u16, payload: &[u8]| {
            response.extend((12u32 + payload.len() as u32).to_le_bytes());
            response.extend(kind.to_le_bytes());
            response.extend(code.to_le_bytes());
            response.extend(&request[8..12]);
            response.extend(payload);
        };
        if !data.is_empty() {
            append(2, op, &data);
        }
        append(3, RESPONSE_OK, &[]);
        self.read = Cursor::new(response);
        Poll::Ready(Ok(()))
    }
}

fn gallery(profile: Profile) -> NegotiatedGallery {
    NegotiatedGallery {
        gallery: Gallery {
            profile,
            handles: vec![1],
            sd_card_slot: SdCardSlot::Single,
            import: None,
        },
        negotiation: Negotiation {
            camera_state: 2,
            object_version: None,
            remote_object_version: None,
            remote_version: (profile == Profile::LegacyRemote).then_some(1),
            xapp_view_version: (profile == Profile::XApp).then_some(1),
            xapp_battery: None,
        },
    }
}
fn limits() -> CatalogLimits {
    CatalogLimits {
        max_objects: 4,
        max_page: 1,
        max_thumbnail_bytes: 10,
    }
}
fn batch() -> BatchLimits {
    BatchLimits {
        max_items: 2,
        max_object_bytes: 6,
        max_total_bytes: 6,
        item_timeout: Duration::from_secs(2),
        cleanup_timeout: Duration::from_secs(1),
    }
}

#[test]
fn one_library_downloads_from_both_phone_generations_and_reuses_receipts() {
    block_on(async {
        for profile in [Profile::Legacy, Profile::LegacyRemote, Profile::XApp] {
            let dir = tempfile::tempdir().unwrap();
            let mut destination = Disk::open(dir.path()).unwrap();
            let mut s = Session::attached(StreamTransport::new(Wire::default()), 1);
            let mut negotiated = gallery(profile);
            let mut library = Library::wifi(&mut s, "camera", &mut negotiated, limits()).unwrap();
            assert_eq!(library.len(), 1);
            let newer = profile == Profile::XApp;
            assert_eq!(library.battery_level().await.unwrap(), newer.then_some(0.6));
            let entries = library.page(0, 1, || false).await.unwrap();
            let entry = &entries[0];
            assert_eq!(entry.filename(), "DSCF0012.JPG");
            assert_eq!(entry.size_hint(), Some(if newer { 640 } else { 6 }));
            assert_eq!(entry.capture_date(), Some("20260101T120001"));
            assert_eq!(library.thumbnail(entry, || false).await.unwrap(), b"abc");
            let saved = library
                .download(&entries, &mut destination, batch(), |_| true)
                .await
                .unwrap();
            assert_eq!((saved.saved, saved.bytes), (1, 6));
            let photo = wireless::Photo::from(&info());
            let publication = destination.lookup("camera", &photo).unwrap().unwrap();
            assert_eq!(std::fs::read(publication.path).unwrap(), b"abcdef");
            drop(destination); // release the single-writer lock before reopening
            let mut reopened = Disk::open(dir.path()).unwrap();
            let skipped = library
                .download(&entries, &mut reopened, batch(), |_| true)
                .await
                .unwrap();
            assert_eq!((skipped.skipped, skipped.saved), (1, 0));
            drop(library);
            let wire = s.into_inner().into_inner();
            assert_eq!(wire.originals, 1);
            assert_eq!(
                wire.thumbs,
                [if newer { GET_PREVIEW_THUMB } else { GET_THUMB }]
            );
            assert_eq!(wire.settings.last(), Some(&(0xd227, 0)));
        }
    });
}

#[test]
fn refuse_duplicates_cancellation_changed_handles_and_over_budget_originals_before_download() {
    block_on(async {
        for replacement in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut destination = Disk::open(dir.path()).unwrap();
            let mut s = Session::attached(
                StreamTransport::new(Wire {
                    replace: replacement,
                    ..Default::default()
                }),
                1,
            );
            let mut negotiated = gallery(Profile::Legacy);
            let mut library = Library::wifi(&mut s, "camera", &mut negotiated, limits()).unwrap();
            let entries = library.page(0, 1, || false).await.unwrap();
            assert!(
                library
                    .download(
                        &[entries[0].clone(), entries[0].clone()],
                        &mut destination,
                        batch(),
                        |_| true
                    )
                    .await
                    .is_err()
            );
            assert!(matches!(
                library
                    .download(&entries, &mut destination, batch(), |_| false)
                    .await,
                Err(wireless::Error::Canceled)
            ));
            assert!(
                library
                    .download(
                        &entries,
                        &mut destination,
                        BatchLimits {
                            max_object_bytes: if replacement { 6 } else { 5 },
                            ..batch()
                        },
                        |_| true
                    )
                    .await
                    .is_err()
            );
            drop(library);
            let wire = s.into_inner().into_inner();
            assert_eq!(wire.info_reads, 2);
            assert_eq!(wire.originals, 0);
            assert_eq!(wire.settings, [(0xd227, 1), (0xd227, 0)]);
        }
    });
}
