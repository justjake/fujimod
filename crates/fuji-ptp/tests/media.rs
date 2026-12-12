use fujimod_fuji_ptp::media::*;
use fujimod_ptp::*;
use std::collections::VecDeque;
fn info(name: &str, size: u32) -> ObjectInfo {
    ObjectInfo {
        storage: 1,
        format: 0x3801,
        protection: 0,
        size,
        thumb_format: 0x3801,
        thumb_size: 0,
        thumb_width: 0,
        thumb_height: 0,
        width: 0,
        height: 0,
        bit_depth: 0,
        parent: 7,
        association_type: 0,
        association_description: 0,
        sequence: 0,
        filename: name.into(),
        capture_date: "20260101T000000".into(),
        modification_date: String::new(),
        keywords: String::new(),
    }
}
fn object(name: &str, size: u32) -> MediaObject {
    MediaObject {
        handle: 4,
        info: info(name, size),
    }
}
struct Fake {
    info: ObjectInfo,
    bytes: Vec<u8>,
    replies: VecDeque<Container<Vec<u8>>>,
    short: usize,
    reads: Vec<(u32, u32)>,
    zero: bool,
}
impl Transport for Fake {
    async fn send(&mut self, c: Container<&[u8]>) -> Result<()> {
        assert_eq!(c.kind, ContainerKind::Command);
        let params: Vec<_> = c
            .payload
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        let data = match c.code {
            GET_OBJECT_INFO => self.info.encode()?,
            GET_PARTIAL_OBJECT => {
                let start = params[1] as usize;
                self.reads.push((params[1], params[2]));
                let len = if self.zero {
                    0
                } else {
                    (params[2] as usize)
                        .min(self.short)
                        .min(self.bytes.len() - start)
                };
                self.bytes[start..start + len].to_vec()
            }
            _ => panic!("unexpected operation"),
        };
        let count = data.len() as u32;
        self.replies.push_back(Container {
            kind: ContainerKind::Data,
            code: c.code,
            transaction: c.transaction,
            payload: data,
        });
        self.replies.push_back(Container {
            kind: ContainerKind::Response,
            code: RESPONSE_OK,
            transaction: c.transaction,
            payload: if c.code == GET_PARTIAL_OBJECT {
                count.to_le_bytes().to_vec()
            } else {
                vec![]
            },
        });
        Ok(())
    }
    async fn receive(&mut self) -> Result<Container<Vec<u8>>> {
        Ok(self.replies.pop_front().unwrap())
    }
}
#[derive(Default)]
struct Sink {
    bytes: Vec<u8>,
    checkpoint: Option<Checkpoint>,
}
impl DownloadSink for Sink {
    fn verify_prefix(&mut self, c: &Checkpoint) -> Result<()> {
        if self.bytes.len() < c.offset as usize
            || crc32(0, &self.bytes[..c.offset as usize]) != c.crc32
        {
            return Err(Error::Protocol("bad local prefix".into()));
        }
        Ok(())
    }
    fn commit(&mut self, offset: u32, bytes: &[u8], c: &Checkpoint) -> Result<()> {
        self.bytes.truncate(offset as usize);
        self.bytes.extend(bytes);
        self.checkpoint = Some(c.clone());
        Ok(())
    }
}
fn session(bytes: &[u8], short: usize) -> Session<Fake> {
    Session::attached(
        Fake {
            info: info("DSCF0001.JPG", bytes.len() as u32),
            bytes: bytes.to_vec(),
            replies: VecDeque::new(),
            short,
            reads: vec![],
            zero: false,
        },
        1,
    )
}
fn checkpoint(size: u32) -> Checkpoint {
    Checkpoint::new(ObjectIdentity::new(
        "camera-serial",
        &object("DSCF0001.JPG", size),
    ))
}
#[test]
fn pairs_only_matching_storage_and_folder_and_keeps_duplicates() {
    let a = object("DSCF0001.JPG", 1);
    let mut b = object("dscf0001.RAF", 1);
    b.handle = 5;
    let mut c = object("DSCF0001.HIF", 1);
    c.info.parent = 8;
    let mut d = object("DSCF0001.MOV", 1);
    d.info.storage = 2;
    let groups = pair([a, b, c, d]);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups.values().map(Vec::len).max(), Some(2));
}
#[test]
fn cancel_resume_short_reads_alignment_and_integrity() {
    futures_lite::future::block_on(async {
        let bytes = b"123456789abcde";
        let options = DownloadOptions {
            chunk_size: 8,
            alignment: 4,
            expected_crc32: Some(crc32(0, bytes)),
        };
        let mut session = session(bytes, 6);
        let mut sink = Sink::default();
        let mut checks = 0;
        let outcome = download(
            &mut session,
            checkpoint(bytes.len() as u32),
            options,
            &mut sink,
            || {
                checks += 1;
                checks > 1
            },
        )
        .await
        .unwrap();
        let DownloadOutcome::Canceled(cp) = outcome else {
            panic!("expected cancellation")
        };
        assert_eq!(cp.offset, 6);
        let serialized = serde_json::to_vec(&cp).unwrap();
        let cp = serde_json::from_slice(&serialized).unwrap();
        let result = download(&mut session, cp, options, &mut sink, || false)
            .await
            .unwrap();
        assert!(matches!(result, DownloadOutcome::Complete(_)));
        assert_eq!(sink.bytes, bytes);
        assert!(
            session
                .into_inner()
                .reads
                .iter()
                .all(|(offset, len)| offset % 4 == 0 && *len <= 8)
        );
    });
}
#[test]
fn rejects_stale_identity_corrupt_prefix_and_no_progress() {
    futures_lite::future::block_on(async {
        let mut s = session(b"abc", 3);
        let mut cp = checkpoint(3);
        cp.identity.filename = "changed.jpg".into();
        assert!(
            download(
                &mut s,
                cp,
                DownloadOptions::default(),
                &mut Sink::default(),
                || false
            )
            .await
            .is_err()
        );
        let mut s = session(b"abc", 3);
        let mut cp = checkpoint(3);
        cp.offset = 1;
        cp.crc32 = crc32(0, b"a");
        let mut sink = Sink {
            bytes: b"x".to_vec(),
            checkpoint: None,
        };
        assert!(
            download(&mut s, cp, DownloadOptions::default(), &mut sink, || false)
                .await
                .is_err()
        );
        let mut fake = session(b"abc", 3).into_inner();
        fake.zero = true;
        let mut s = Session::attached(fake, 1);
        assert!(
            download(
                &mut s,
                checkpoint(3),
                DownloadOptions::default(),
                &mut Sink::default(),
                || false
            )
            .await
            .is_err()
        );
    });
}
#[test]
fn crc_is_standard_and_incremental() {
    assert_eq!(crc32(0, b"123456789"), 0xcbf43926);
    assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xcbf43926);
}
#[test]
fn resized_copy_has_its_own_size() {
    let identity = checkpoint(100000).identity;
    let copy = ResizedCopy::checked(identity.clone(), vec![255, 216, 255, 217], 4, 100).unwrap();
    assert_eq!(copy.bytes.len(), 4);
    assert!(ResizedCopy::checked(identity, vec![255, 216, 255, 217], 100000, 100000).is_err());
}
#[test]
fn filters_metadata() {
    let mut i = info("DSCF0001.RAF", 100);
    i.protection = 1;
    let f = Filter {
        kinds: vec![Kind::Raf],
        protected: Some(true),
        min_size: Some(99),
        max_size: Some(101),
        filename_contains: Some("0001".into()),
    };
    assert!(f.matches(&i));
    i.size = 102;
    assert!(!f.matches(&i));
}

#[test]
fn embedded_preview_reads_only_header_and_jpeg_ranges() {
    futures_lite::future::block_on(async {
        let mut bytes = vec![0; 100];
        bytes[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        bytes[84..88].copy_from_slice(&100u32.to_be_bytes());
        bytes[88..92].copy_from_slice(&4u32.to_be_bytes());
        bytes.extend([255, 216, 255, 217]);
        bytes.extend([42; 1000]);
        let mut s = session(&bytes, 64);
        let mut object = object("DSCF0001.RAF", bytes.len() as u32);
        object.info.format = 0xb103;
        assert_eq!(
            raf_preview(&mut s, &object, 100).await.unwrap(),
            [255, 216, 255, 217]
        );
        assert!(
            s.into_inner()
                .reads
                .iter()
                .all(|(offset, size)| offset + size <= 104)
        );
        let mut s = session(&bytes, 64);
        assert!(raf_preview(&mut s, &object, 3).await.is_err());
    });
}
#[test]
fn expected_integrity_mismatch_is_not_completion() {
    futures_lite::future::block_on(async {
        let mut s = session(b"abc", 3);
        let mut sink = Sink::default();
        let options = DownloadOptions {
            expected_crc32: Some(0),
            ..Default::default()
        };
        assert!(
            download(&mut s, checkpoint(3), options, &mut sink, || false)
                .await
                .is_err()
        );
        assert_eq!(sink.bytes, b"abc");
    });
}
