//! The library against a scripted camera: its replies are fixed bytes, and
//! what the library sent is checked afterwards.
use fujimod_fuji_wireless::{
    AUTOSAVE_VERSION, CAMERA_STATE, CLIENT_STATE, CORRECT_FILE_SIZE, Client, EVENTS, Error,
    OBJECT_COUNT, PART, PROGRESS, Photo, abort, begin_import, connect, download, download_part,
    finish, progress, unsaved,
};
use fujimod_ptp::END;
use futures_lite::{
    future::block_on,
    io::{AsyncRead, AsyncWrite, Cursor},
};
use std::{
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};

/// Replies from a cursor; writes into a shared buffer the test reads after.
struct Camera {
    replies: Cursor<Vec<u8>>,
    sent: Arc<Mutex<Vec<u8>>>,
}
impl AsyncRead for Camera {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.replies).poll_read(cx, bytes)
    }
}
impl AsyncWrite for Camera {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.sent.lock().unwrap().extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn container(kind: u16, code: u16, transaction: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = ((12 + payload.len()) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&transaction.to_le_bytes());
    out.extend_from_slice(payload);
    out
}
fn ok(transaction: u32) -> Vec<u8> {
    container(3, 0x2001, transaction, &[])
}
fn data(transaction: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = container(2, 0, transaction, payload);
    out.extend(ok(transaction));
    out
}
fn acknowledgement(name: &str) -> Vec<u8> {
    let mut body = 7u32.to_le_bytes().to_vec();
    body.extend_from_slice(&[0xab; 16]);
    for unit in name.encode_utf16().chain([0]) {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    let mut out = ((8 + body.len()) as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend(body);
    out
}
fn events(pairs: &[(u16, u32)]) -> Vec<u8> {
    let mut out = (pairs.len() as u16).to_le_bytes().to_vec();
    for (code, value) in pairs {
        out.extend_from_slice(&code.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}
fn string(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.push((units.len() + 1) as u8);
    for unit in units.iter().chain([&0]) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}
fn client() -> Client {
    Client {
        name: "FUJIMOD".into(),
        guid: [0x11; 16],
    }
}

fn object_info(filename: &str, capture_date: &str, size: u32) -> Vec<u8> {
    let mut info = Vec::new();
    info.extend_from_slice(&0x0001_0001u32.to_le_bytes());
    info.extend_from_slice(&0x3801u16.to_le_bytes());
    info.extend_from_slice(&0u16.to_le_bytes());
    info.extend_from_slice(&size.to_le_bytes());
    info.extend_from_slice(&0u16.to_le_bytes());
    for value in [0u32; 7] {
        info.extend_from_slice(&value.to_le_bytes());
    }
    info.extend_from_slice(&0u16.to_le_bytes());
    info.extend_from_slice(&[0; 8]);
    for text in [filename, capture_date, "", ""] {
        string(&mut info, text);
    }
    info
}
fn progress_text(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    string(&mut out, text);
    out
}

/// The containers the library sent after its opening request.
fn sent_containers(sent: &[u8]) -> Vec<(u16, u16, u32, Vec<u8>)> {
    let mut rest = &sent[82..];
    let mut containers = Vec::new();
    while rest.len() >= 12 {
        let length = u32::from_le_bytes(rest[0..4].try_into().unwrap()) as usize;
        let kind = u16::from_le_bytes([rest[4], rest[5]]);
        let code = u16::from_le_bytes([rest[6], rest[7]]);
        let transaction = u32::from_le_bytes(rest[8..12].try_into().unwrap());
        containers.push((kind, code, transaction, rest[12..length].to_vec()));
        rest = &rest[length..];
    }
    assert!(rest.is_empty() || rest == END, "{rest:x?}");
    containers
}
fn p(value: u16) -> Vec<u8> {
    u32::from(value).to_le_bytes().to_vec()
}
fn params(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[test]
fn an_import_saves_the_new_photo_in_parts_and_the_camera_ends_it() {
    let new = (0..PART as usize + 3).map(|i| i as u8).collect::<Vec<_>>();
    let mut replies = acknowledgement("X100T");
    for part in [
        ok(1),
        data(2, &events(&[(CAMERA_STATE, 3), (OBJECT_COUNT, 2)])),
        ok(3),
        data(4, &events(&[])),
        data(5, &2u32.to_le_bytes()),
        ok(6),
        ok(7),
        data(
            8,
            &object_info("DSCF0002.JPG", "20261212T101500", new.len() as u32),
        ),
        data(9, &object_info("DSCF0001.JPG", "20261211T090000", 9)),
        ok(10),
        data(11, &new[..PART as usize]),
        data(12, &new[PART as usize..]),
        ok(13),
        END.to_vec(),
    ] {
        replies.extend(part);
    }
    let sent = Arc::new(Mutex::new(Vec::new()));
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: sent.clone(),
    };
    let saved = Photo {
        filename: "DSCF0001.JPG".into(),
        capture_date: "20261211T090000".into(),
        size: 9,
    };

    let (count, offered, bytes, name) = block_on(async {
        let (mut session, camera) = connect(camera, &client()).await.unwrap();
        let count = begin_import(&mut session).await.unwrap();
        let offered = unsaved(&mut session, count, |photo| *photo == saved)
            .await
            .unwrap();
        progress(&mut session, 0, offered.len() as u32)
            .await
            .unwrap();
        let (handle, info) = &offered[0];
        let bytes = download(&mut session, *handle, info).await.unwrap();
        progress(&mut session, 1, offered.len() as u32)
            .await
            .unwrap();
        finish(session).await.unwrap();
        (count, offered, bytes, camera.name)
    });
    assert_eq!(name, "X100T");
    assert_eq!(count, 2);
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].0, 2);
    assert_eq!(offered[0].1.filename, "DSCF0002.JPG");
    assert!(bytes == new);

    let sent = sent.lock().unwrap();
    assert_eq!(
        &sent[0..12],
        [82, 0, 0, 0, 1, 0, 0, 0, 0xf2, 0xe4, 0x53, 0x8f]
    );
    assert_eq!(
        &sent[28..42],
        "FUJIMOD"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        sent_containers(&sent),
        [
            (1, 0x1002, 1, 1u32.to_le_bytes().to_vec()),
            (1, 0x1015, 2, p(EVENTS)),
            (1, 0x1016, 3, p(CLIENT_STATE)),
            (2, 0x1016, 3, 3u16.to_le_bytes().to_vec()),
            (1, 0x1015, 4, p(EVENTS)),
            (1, 0x1015, 5, p(AUTOSAVE_VERSION)),
            (1, 0x1016, 6, p(AUTOSAVE_VERSION)),
            (2, 0x1016, 6, 2u32.to_le_bytes().to_vec()),
            (1, 0x1016, 7, p(CORRECT_FILE_SIZE)),
            (2, 0x1016, 7, 1u16.to_le_bytes().to_vec()),
            (1, 0x1008, 8, params(&[2])),
            (1, 0x1008, 9, params(&[1])),
            (1, 0x1016, 10, p(PROGRESS)),
            (2, 0x1016, 10, progress_text("0/1")),
            (1, 0x101b, 11, params(&[2, 0, PART])),
            (1, 0x101b, 12, params(&[2, PART, PART])),
            (1, 0x1016, 13, p(PROGRESS)),
            (2, 0x1016, 13, progress_text("1/1")),
            (1, 0x1016, 14, p(CORRECT_FILE_SIZE)),
            (2, 0x1016, 14, 0u16.to_le_bytes().to_vec()),
        ]
    );
    assert!(!sent.ends_with(&END));
}

#[test]
fn an_aborted_import_closes_the_session_and_ends_it() {
    let mut replies = acknowledgement("X70");
    for part in [ok(1), ok(2), ok(3), ok(4)] {
        replies.extend(part);
    }
    let sent = Arc::new(Mutex::new(Vec::new()));
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: sent.clone(),
    };
    block_on(async {
        let (session, _) = connect(camera, &client()).await.unwrap();
        abort(session, 3, 4).await.unwrap();
    });
    let sent = sent.lock().unwrap();
    assert_eq!(
        sent_containers(&sent),
        [
            (1, 0x1002, 1, 1u32.to_le_bytes().to_vec()),
            (1, 0x1016, 2, p(PROGRESS)),
            (2, 0x1016, 2, progress_text("3/4:ERR(-1)")),
            (1, 0x1016, 3, p(CORRECT_FILE_SIZE)),
            (2, 0x1016, 3, 0u16.to_le_bytes().to_vec()),
            (1, 0x1003, 4, vec![]),
        ]
    );
    assert!(sent.ends_with(&END));
}

#[test]
fn a_cancel_on_the_camera_ends_the_pending_call() {
    let mut replies = acknowledgement("X70");
    replies.extend(ok(1));
    replies.extend(END);
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: Default::default(),
    };
    let error = block_on(async {
        let (mut session, _) = connect(camera, &client()).await.unwrap();
        download_part(&mut session, 1, 0).await.err().unwrap()
    });
    assert!(
        matches!(error, Error::Ptp(fujimod_ptp::Error::Ended)),
        "{error}"
    );
}

#[test]
fn a_refused_connection_reports_the_cameras_reason() {
    let mut replies = 12u32.to_le_bytes().to_vec();
    replies.extend_from_slice(&5u32.to_le_bytes());
    replies.extend_from_slice(&0x2019u32.to_le_bytes());
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: Default::default(),
    };
    let error = block_on(connect(camera, &client())).err().unwrap();
    assert!(matches!(error, Error::Refused(0x2019)), "{error}");
}

#[test]
fn a_camera_in_another_state_is_not_imported_from() {
    let mut replies = acknowledgement("X100T");
    replies.extend(ok(1));
    replies.extend(data(2, &events(&[(CAMERA_STATE, 1)])));
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: Default::default(),
    };
    let error = block_on(async {
        let (mut session, _) = connect(camera, &client()).await.unwrap();
        begin_import(&mut session).await.err().unwrap()
    });
    assert!(matches!(error, Error::Protocol(_)), "{error}");
}

#[test]
fn an_import_without_a_photo_count_is_refused() {
    let mut replies = acknowledgement("X100T");
    for part in [
        ok(1),
        data(2, &events(&[(CAMERA_STATE, 3)])),
        ok(3),
        data(4, &events(&[])),
        data(5, &2u32.to_le_bytes()),
        ok(6),
        ok(7),
    ] {
        replies.extend(part);
    }
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: Default::default(),
    };
    let error = block_on(async {
        let (mut session, _) = connect(camera, &client()).await.unwrap();
        begin_import(&mut session).await.err().unwrap()
    });
    assert!(matches!(error, Error::Protocol(_)), "{error}");
}

use fujimod_fuji_wireless::{
    Result as ImportResult,
    import::{Destination, SavedList, receive},
};

struct Store {
    samples: Vec<u32>,
    saved: SavedList,
    bytes: Vec<u8>,
    fail: bool,
}

impl Destination for Store {
    fn receiving(&mut self, p: fujimod_fuji_wireless::import::Progress) {
        assert_eq!(p.saved, 0);
        assert!(p.bytes < p.size);
        self.samples.push(p.bytes);
    }
    fn saved(&self, camera: &str, photo: &Photo) -> bool {
        self.saved.contains(camera, photo)
    }
    async fn resume(&mut self, _: &str, _: &Photo) -> ImportResult<u32> {
        Ok(self.bytes.len() as u32)
    }
    async fn write(&mut self, offset: u32, bytes: &[u8]) -> ImportResult<()> {
        assert_eq!(self.bytes.len(), offset as usize);
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
    async fn complete(&mut self, camera: &str, photo: &Photo) -> ImportResult<()> {
        if self.fail {
            return Err(Error::Destination("disk full".into()));
        }
        self.saved.record(camera, photo.clone());
        Ok(())
    }
}

fn offer(count: u32) -> Vec<u8> {
    [
        acknowledgement("X100T"),
        ok(1),
        data(2, &events(&[(CAMERA_STATE, 3), (OBJECT_COUNT, count)])),
        ok(3),
        data(4, &events(&[])),
        data(5, &2u32.to_le_bytes()),
        ok(6),
        ok(7),
    ]
    .concat()
}

#[test]
fn resume_behind_a_saved_photo_and_record_only_after_publication() {
    for fail in [false, true] {
        let newer = Photo {
            filename: "DSCF0001.JPG".into(),
            capture_date: "20261212T101500".into(),
            size: 4,
        };
        let older = Photo {
            capture_date: "20261211T101500".into(),
            ..newer.clone()
        };
        let mut saved = SavedList::default();
        saved.record("X100T", newer.clone());
        saved.record("X70", older.clone());
        let mut store = Store {
            samples: Vec::new(),
            saved: serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap(),
            bytes: vec![1, 2],
            fail,
        };
        let old_info = object_info(&older.filename, &older.capture_date, 4);
        let replies = [
            offer(2),
            data(8, &object_info(&newer.filename, &newer.capture_date, 4)),
            data(9, &old_info),
            ok(10),
            data(11, &old_info),
            data(12, &[3, 4]),
            ok(13),
            if fail {
                [ok(14), ok(15)].concat()
            } else {
                END.to_vec()
            },
        ]
        .concat();
        let sent = Arc::default();
        let stream = Camera {
            replies: Cursor::new(replies),
            sent: Arc::clone(&sent),
        };
        let result = block_on(async {
            let (session, camera) = connect(stream, &client()).await.unwrap();
            receive(session, &camera.name, &mut store, |_| true).await
        });
        assert_eq!(store.bytes, [1, 2, 3, 4]);
        assert_eq!(store.saved.contains("X100T", &older), !fail);
        let sent = sent.lock().unwrap();
        let packets = sent_containers(&sent);
        assert!(packets.contains(&(1, 0x101b, 12, params(&[1, 2, PART]))));
        if fail {
            assert!(matches!(result, Err(Error::Destination(_))));
            assert!(sent.ends_with(&END));
            assert!(packets.iter().any(|p| p.3 == progress_text("0/1:ERR(-1)")));
        } else {
            let done = result.unwrap();
            assert_eq!(
                (done.offered, done.total, done.saved, done.bytes),
                (2, 1, 1, 4)
            );
        }
    }
}
#[test]
fn partial_reads_advance_only_the_display_until_the_response_is_validated() {
    let photo = Photo {
        filename: "DSCF0001.JPG".into(),
        capture_date: "20261212T101500".into(),
        size: 256 * 1024,
    };
    let remainder = vec![5; photo.size as usize - 2];
    for response in [0x2001, 0x2002] {
        let replies = [
            acknowledgement("X70"),
            ok(1),
            container(2, 0x101b, 2, &remainder),
            container(3, response, 2, &[]),
        ]
        .concat();
        let sent = Arc::default();
        let camera = Camera {
            replies: Cursor::new(replies),
            sent: Arc::clone(&sent),
        };
        let mut store = Store {
            saved: Default::default(),
            samples: vec![],
            bytes: vec![1, 2],
            fail: false,
        };
        let mut progress = fujimod_fuji_wireless::import::Progress {
            total: 1,
            ..Default::default()
        };
        let result = block_on(async {
            let (mut session, _) = connect(camera, &client()).await.unwrap();
            fujimod_fuji_wireless::import::receive_original(
                &mut session,
                1,
                "X70",
                &photo,
                &mut store,
                &mut progress,
                &mut |_| true,
            )
            .await
        });
        assert!(store.samples.len() > 1);
        assert!(store.samples[0] > 2);
        assert!(store.samples.windows(2).all(|w| w[0] < w[1]));
        let success = response == 0x2001;
        assert_eq!(result.is_ok(), success);
        assert_eq!(store.saved.contains("X70", &photo), success);
        assert_eq!(progress.saved, u32::from(success));
        assert_eq!(
            store.bytes.len(),
            if success { photo.size as usize } else { 2 }
        );
    }
}

#[test]
fn cancellation_between_transactions_reports_interruption() {
    let sent = Arc::default();
    let stream = Camera {
        replies: Cursor::new([offer(2), ok(8), ok(9), ok(10)].concat()),
        sent: Arc::clone(&sent),
    };
    let mut store = Store {
        samples: Vec::new(),
        saved: Default::default(),
        bytes: vec![],
        fail: false,
    };
    let result = block_on(async {
        let (session, camera) = connect(stream, &client()).await.unwrap();
        receive(session, &camera.name, &mut store, |_| false).await
    });
    assert!(matches!(result, Err(Error::Canceled)));
    assert!(sent.lock().unwrap().ends_with(&END));
    assert!(store.bytes.is_empty());
}

#[test]
fn camera_remote_waits_before_open_session() {
    let mut replies = acknowledgement("camera");
    replies.extend(ok(1));
    let sent = Arc::new(Mutex::new(Vec::new()));
    let camera = Camera {
        replies: Cursor::new(replies),
        sent: sent.clone(),
    };
    let started = std::time::Instant::now();
    let (_session, _) = block_on(fujimod_fuji_wireless::connect_camera_remote(
        camera,
        &client(),
    ))
    .unwrap();
    assert!(started.elapsed() >= std::time::Duration::from_millis(50));
    let bytes = sent.lock().unwrap();
    assert_eq!(
        &bytes[82 + 6..82 + 8],
        &fujimod_ptp::OPEN_SESSION.to_le_bytes()
    );
}

mod tether {
    use super::*;
    use fujimod_fuji_wireless::tether::{connect_advertised, inspect, poll, receive, refresh};
    use fujimod_ptp::{ObjectInfo, Session, StreamTransport};
    use std::{future::pending, net::Ipv4Addr, time::Duration};

    const PEER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 30);
    const INVITE: &[u8] =
        b"NOTIFY * HTTP/1.1\r\nDSC: 192.0.2.30\r\nDSCPORT: 55601\r\nCAMERANAME: Camera Name\r\n";
    const TIMEOUT: Duration = Duration::from_secs(5);

    fn stream(bytes: impl Into<Vec<u8>>) -> Camera {
        Camera {
            replies: Cursor::new(bytes.into()),
            sent: Arc::default(),
        }
    }

    #[test]
    fn advertised_session_opens_without_mode_changes_and_receives_only_selected_object() {
        block_on(async {
            let incoming = stream(INVITE);
            let ack = incoming.sent.clone();
            let changes = [(0xd20e, 0), (0xd001, 2), (0xd20e, 9)];
            let info = object_info("DSCF0001.JPG", "20261212T101500", PART + 3);
            let camera = stream(
                [
                    acknowledgement("Body"),
                    ok(1),
                    data(2, &events(&[(0xd001, 1)])),
                    data(3, &events(&changes)),
                    data(4, &params(&[2, 40, 9])),
                    data(5, &info),
                    data(6, &info),
                    data(7, &vec![2; PART as usize]),
                    data(8, b"end"),
                    data(9, &info),
                    data(10, &events(&[(0xd20e, 4)])),
                    data(11, &params(&[0])),
                ]
                .concat(),
            );
            let sent = camera.sent.clone();
            let mut opened = connect_advertised(
                incoming,
                PEER,
                "PC",
                |i| i.name == "Camera Name" && i.camera.port() == 55601,
                |addr| async move {
                    assert_eq!(addr.to_string(), "192.0.2.30:55601");
                    assert_eq!(&*ack.lock().unwrap(), b"HTTP/1.1 200 OK\r\n\0");
                    assert_eq!(Arc::strong_count(&ack), 1);
                    Ok(camera)
                },
                TIMEOUT,
                pending(),
            )
            .await
            .unwrap();
            assert_eq!(opened.camera.name, "Body");
            assert_eq!(opened.invitation.name, "Camera Name");
            let s = &mut opened.session;
            assert_eq!(poll(s, 2).await.unwrap().handles, None);
            let update = poll(s, 2).await.unwrap();
            assert_eq!(update.changes, changes);
            assert_eq!(update.handles, Some(vec![40, 9]));
            let frame = inspect(s, 9).await.unwrap();
            let mut dest = Vec::new();
            receive(s, 9, &frame, &mut dest).await.unwrap();
            assert_eq!(&dest[PART as usize..], b"end");
            assert!(dest[..PART as usize].iter().all(|&b| b == 2));
            assert_eq!(poll(s, 2).await.unwrap().handles, Some(vec![]));
            let bytes = sent.lock().unwrap();
            let mut intro = params(&[82, 1, 0x8f53e4f2, 0x5d48a5ad, 0x0b7fb287, 0xd0ded5d3, 0]);
            intro.extend(b"P\0C\0");
            intro.resize(82, 0);
            assert_eq!(&bytes[..82], intro);
            assert_eq!(
                sent_containers(&bytes),
                vec![
                    (1, 0x1002, 1, p(1)),
                    (1, 0x1015, 2, p(EVENTS)),
                    (1, 0x1015, 3, p(EVENTS)),
                    (1, 0x1007, 4, params(&[u32::MAX, 0, 0])),
                    (1, 0x1008, 5, p(9)),
                    (1, 0x1008, 6, p(9)),
                    (1, 0x101b, 7, params(&[9, 0, PART])),
                    (1, 0x101b, 8, params(&[9, PART, PART])),
                    (1, 0x1008, 9, p(9)),
                    (1, 0x1015, 10, p(EVENTS)),
                    (1, 0x1007, 11, params(&[u32::MAX, 0, 0])),
                ]
            );
        });
    }

    #[test]
    fn no_acknowledgement_or_connection_on_rejection_cancellation_or_timeout() {
        block_on(async {
            for (peer, name, allowed, timeout, cancel) in [
                (Ipv4Addr::LOCALHOST, "PC", true, TIMEOUT, false),
                (PEER, "PC", false, TIMEOUT, false),
                (PEER, "", true, TIMEOUT, false),
                (PEER, "PC", true, Duration::ZERO, false),
                (PEER, "PC", true, TIMEOUT, true),
            ] {
                let incoming = stream(INVITE);
                let ack = incoming.sent.clone();
                let r = connect_advertised(
                    incoming,
                    peer,
                    name,
                    |_| allowed,
                    |_| std::future::ready(Ok(stream([]))),
                    timeout,
                    async {
                        if !cancel {
                            pending::<()>().await
                        }
                    },
                )
                .await;
                assert!(r.is_err());
                if cancel {
                    assert!(matches!(r, Err(Error::Canceled)));
                }
                if timeout.is_zero() {
                    assert!(matches!(r, Err(Error::Timeout(_))));
                }
                assert!(ack.lock().unwrap().is_empty());
            }
        });
    }

    #[test]
    fn connector_failure_after_ack_is_propagated_once() {
        block_on(async {
            let incoming = stream(INVITE);
            let ack = incoming.sent.clone();
            let r = connect_advertised(
                incoming,
                PEER,
                "PC",
                |_| true,
                |_| async { Err::<Camera, _>(Error::Protocol("offline".into())) },
                TIMEOUT,
                pending(),
            )
            .await;
            assert!(matches!(r,Err(Error::Protocol(e)) if e=="offline"));
            assert_eq!(&*ack.lock().unwrap(), b"HTTP/1.1 200 OK\r\n\0");
        });
    }

    fn attached(replies: Vec<u8>) -> Session<StreamTransport<Camera>> {
        Session::attached(StreamTransport::new(stream(replies)), 1)
    }

    #[test]
    fn refresh_checks_count_handles_and_change_records() {
        block_on(async {
            for list in [&[2, 1, 2][..], &[1, 0], &[1, u32::MAX], &[1], &[0, 1]] {
                assert!(
                    refresh(&mut attached(data(1, &params(list))), 1)
                        .await
                        .is_err()
                );
            }
            assert!(
                refresh(&mut attached(data(1, &params(&[2, 8, 8]))), 2)
                    .await
                    .is_err()
            );
            assert!(poll(&mut attached(data(1, &[0, 0, 1])), 1).await.is_err());
            assert!(poll(&mut attached(data(1, &[1, 0])), 1).await.is_err());
        });
    }

    #[test]
    fn changed_or_incomplete_capture_is_never_reported_as_saved() {
        block_on(async {
            let info = object_info("DSCF0001.JPG", "A", 3);
            let other = object_info("DSCF0001.JPG", "B", 3);
            let expected = ObjectInfo::parse(&info).unwrap();
            for (replies, written) in [
                (data(1, &other), 0),
                ([data(1, &info), data(2, b"")].concat(), 0),
                ([data(1, &info), data(2, b"over")].concat(), 0),
                (
                    [data(1, &info), data(2, b"abc"), data(3, &other)].concat(),
                    3,
                ),
            ] {
                let mut out = Vec::new();
                assert!(
                    receive(&mut attached(replies), 4, &expected, &mut out)
                        .await
                        .is_err()
                );
                assert_eq!(out.len(), written);
            }
        });
    }
}
