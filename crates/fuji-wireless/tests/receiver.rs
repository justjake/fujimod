#![cfg(any(unix, windows))]
use fujimod_fuji_wireless::{
    self as wireless, Client, Photo,
    discovery::Purpose,
    import::Destination,
    receiver::{Error, Limits, Outcome, Receiver},
    selection::{self, Action, Page, Picker},
};
use fujimod_photo_metadata::{GeotagOptions, Location, Track, TrackPoint};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
struct Store;
impl Destination for Store {
    fn saved(&self, _: &str, _: &Photo) -> bool {
        false
    }
    async fn resume(&mut self, _: &str, _: &Photo) -> wireless::Result<u32> {
        panic!("no photos expected")
    }
    async fn write(&mut self, _: u32, _: &[u8]) -> wireless::Result<()> {
        panic!("no photos expected")
    }
    async fn complete(&mut self, _: &str, _: &Photo) -> wireless::Result<()> {
        panic!("no photos expected")
    }
}
fn setup(purpose: Purpose, overall: Duration) -> (Receiver, TcpListener, TcpListener) {
    let notify = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let ptp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let receiver = Receiver::bind_at(
        purpose,
        Client {
            name: "TEST".into(),
            guid: [7; 16],
        },
        Limits {
            overall,
            handshake: Duration::from_secs(2),
            cleanup: Duration::from_millis(50),
        },
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        notify.local_addr().unwrap().port(),
        ptp.local_addr().unwrap().port(),
    )
    .unwrap();
    (receiver, notify, ptp)
}
fn discovery(dest: SocketAddr, notify: TcpListener, purpose: Purpose) {
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.send_to(
        b"DISCOVER TEST HTTP/1.1\r\nDSCADDR:127.0.0.1\r\nSERVICE:PCAUTOSAVE/1.0\r\n",
        dest,
    )
    .unwrap();
    let (mut socket, _) = notify.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut bytes = [0; 1024];
    let n = socket.read(&mut bytes).unwrap();
    assert!(bytes[..n].starts_with(b"NOTIFY"));
    socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
    drop(socket);
    let mut socket = TcpStream::connect(dest).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let request = if purpose == Purpose::Register {
        b"REGISTER * HTTP/1.1\r\nDSCNAME:TEST-CAMERA\r\nDSCMODEL:X70\r\n".as_slice()
    } else {
        b"IMPORT /guest HTTP/1.1\r\nDSCNAME:TEST-CAMERA\r\nDSCPORT:1\r\n"
    };
    socket.write_all(request).unwrap();
    let mut answer = vec![];
    socket.read_to_end(&mut answer).unwrap();
    assert!(answer.starts_with(b"HTTP/1.1 200"));
}
#[test]
fn approved_registration_uses_both_approval_stages() {
    let (mut receiver, notify, _ptp) = setup(Purpose::Register, Duration::from_secs(3));
    let address = receiver.local_addr().unwrap();
    let peer = std::thread::spawn(move || discovery(address, notify, Purpose::Register));
    let mut stages = vec![];
    let result = receiver
        .receive(
            &mut Store,
            |offer, peer, request| {
                assert_eq!(offer.camera, Ipv4Addr::LOCALHOST);
                assert!(peer.ip().is_loopback());
                stages.push(request.is_some());
                true
            },
            &AtomicBool::new(false),
            |_| true,
        )
        .unwrap();
    assert!(matches!(result, Outcome::Registered(_)));
    assert_eq!(stages, [false, true]);
    peer.join().unwrap();
}
#[test]
fn idle_and_inflight_cancellation_close_owned_sockets() {
    let (mut receiver, _notify, _ptp) = setup(Purpose::Import, Duration::from_secs(3));
    assert!(matches!(
        receiver.receive(&mut Store, |_, _, _| true, &AtomicBool::new(true), |_| true),
        Err(Error::Canceled)
    ));
    let (mut receiver, notify, ptp) = setup(Purpose::Import, Duration::from_secs(3));
    let address = receiver.local_addr().unwrap();
    let canceled = Arc::new(AtomicBool::new(false));
    let cancel = canceled.clone();
    let peer = std::thread::spawn(move || {
        discovery(address, notify, Purpose::Import);
        let (mut socket, _) = ptp.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut intro = [0; 82];
        socket.read_exact(&mut intro).unwrap();
        assert!(!socket.nodelay().unwrap());
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
    });
    let started = Instant::now();
    assert!(matches!(
        receiver.receive(&mut Store, |_, _, _| true, &canceled, |_| true),
        Err(Error::Canceled)
    ));
    assert!(started.elapsed() < Duration::from_secs(2));
    peer.join().unwrap();
}
#[test]
fn idle_deadline_is_bounded() {
    let (mut receiver, _notify, _ptp) = setup(Purpose::Import, Duration::from_millis(30));
    assert!(matches!(
        receiver.receive(
            &mut Store,
            |_, _, _| true,
            &AtomicBool::new(false),
            |_| true
        ),
        Err(Error::TimedOut)
    ));
}

fn packet(kind: u16, code: u16, transaction: u32, body: &[u8]) -> Vec<u8> {
    let mut b = ((12 + body.len()) as u32).to_le_bytes().to_vec();
    b.extend(kind.to_le_bytes());
    b.extend(code.to_le_bytes());
    b.extend(transaction.to_le_bytes());
    b.extend(body);
    b
}
fn ok(t: u32) -> Vec<u8> {
    packet(3, 0x2001, t, &[])
}
fn data(t: u32, b: &[u8]) -> Vec<u8> {
    [packet(2, 0, t, b), ok(t)].concat()
}
fn info() -> Vec<u8> {
    let mut b = vec![];
    b.extend(0x10001u32.to_le_bytes());
    b.extend(0x3801u16.to_le_bytes());
    b.extend(0u16.to_le_bytes());
    b.extend(4u32.to_le_bytes());
    b.extend([0; 40]);
    for s in ["DSCF0001.JPG", "19700101T000000", "", ""] {
        fujimod_ptp::write_string(&mut b, s);
    }
    b
}
fn replies(saved: bool) -> Vec<u8> {
    let mut ackbody = 7u32.to_le_bytes().to_vec();
    ackbody.extend([0xab; 16]);
    for u in "RECEIPT-CAMERA".encode_utf16().chain([0]) {
        ackbody.extend(u.to_le_bytes());
    }
    let mut ack = ((8 + ackbody.len()) as u32).to_le_bytes().to_vec();
    ack.extend(2u32.to_le_bytes());
    ack.extend(ackbody);
    let mut events = 2u16.to_le_bytes().to_vec();
    for (code, value) in [(wireless::CAMERA_STATE, 3u32), (wireless::OBJECT_COUNT, 1)] {
        events.extend(code.to_le_bytes());
        events.extend(value.to_le_bytes());
    }
    let mut bytes = [
        ack,
        ok(1),
        data(2, &events),
        ok(3),
        data(4, &[0, 0]),
        data(5, &2u32.to_le_bytes()),
        ok(6),
        ok(7),
        data(8, &info()),
        ok(9),
    ]
    .concat();
    if !saved {
        bytes.extend(data(10, &info()));
        bytes.extend(data(11, b"\xff\xd8\xff\xd9"));
        bytes.extend(ok(12));
    }
    bytes.extend(fujimod_ptp::END);
    bytes
}

struct SelectUnsaved(bool);
impl Picker for SelectUnsaved {
    async fn choose(&mut self, page: &Page) -> wireless::Result<Action> {
        assert_eq!(page.camera, "RECEIPT-CAMERA");
        assert_eq!(page.items.len(), 1);
        let item = &page.items[0];
        assert_eq!(item.saved, self.0);
        Ok(if item.saved {
            Action::Done
        } else if item.selected {
            Action::Download
        } else {
            Action::Toggle(item.handle)
        })
    }
}

fn run_import(disk: &mut wireless::storage::Disk, saved: bool, interactive: bool) -> Outcome {
    let (mut receiver, notify, ptp) = setup(Purpose::Import, Duration::from_secs(3));
    let address = receiver.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        discovery(address, notify, Purpose::Import);
        let (mut socket, _) = ptp.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut intro = [0; 82];
        socket.read_exact(&mut intro).unwrap();
        socket.write_all(&replies(saved)).unwrap();
        let mut sent = vec![];
        socket.read_to_end(&mut sent).unwrap();
        assert!(!sent.is_empty());
    });
    let mut updates = vec![];
    let mut progress = |p: wireless::import::Progress| {
        updates.push(p);
        p.saved == 0 // publication of the last item has already completed
    };
    let cancel = AtomicBool::new(false);
    let result = if interactive {
        receiver.receive_with_picker(
            disk,
            |_, _, _| true,
            &cancel,
            selection::Limits::default(),
            &mut SelectUnsaved(saved),
            &mut progress,
        )
    } else {
        receiver.receive(disk, |_, _, _| true, &cancel, &mut progress)
    }
    .unwrap();
    peer.join().unwrap();
    assert!(!updates.is_empty());
    result
}

#[test]
fn geotagged_import_uses_original_receipt_on_reconnect() {
    geotag_and_reconnect(false);
}

#[test]
fn selected_geotagged_import_recognizes_receipt_on_reconnect() {
    geotag_and_reconnect(true);
}

fn geotag_and_reconnect(interactive: bool) {
    let root = tempfile::tempdir().unwrap();
    let location = Location {
        latitude: 10.0,
        longitude: 20.0,
        altitude_meters: None,
    };
    let track = Track::new(vec![TrackPoint {
        unix_seconds: 0,
        nanosecond: 0,
        location,
    }])
    .unwrap();
    let options = GeotagOptions {
        fallback_utc_offset_seconds: Some(0),
        ..Default::default()
    };
    let mut disk = wireless::storage::Disk::open(root.path())
        .unwrap()
        .with_geotagging(track, options, 4)
        .with_camera_date_fallback();
    let result = run_import(&mut disk, false, interactive);
    let Outcome::Imported {
        camera_name,
        progress,
        ..
    } = result
    else {
        panic!("not an import")
    };
    assert_eq!(camera_name, "RECEIPT-CAMERA");
    assert_eq!(progress.saved, 1);
    assert_eq!(progress.bytes, 4);
    let photo = Photo {
        filename: "DSCF0001.JPG".into(),
        capture_date: "19700101T000000".into(),
        size: 4,
    };
    let publication = disk.lookup(&camera_name, &photo).unwrap().unwrap();
    let bytes = std::fs::read(&publication.path).unwrap();
    assert!(bytes.len() > photo.size as usize);
    assert_eq!(
        fujimod_photo_metadata::read(&bytes)
            .unwrap()
            .location()
            .unwrap(),
        Some(location)
    );
    assert!(disk.saved(&camera_name, &photo));
    assert!(!disk.saved("TEST-CAMERA", &photo));
    drop(disk);

    let mut reopened = wireless::storage::Disk::open(root.path()).unwrap();
    let Outcome::Imported { progress, .. } = run_import(&mut reopened, true, interactive) else {
        panic!("not an import")
    };
    assert_eq!(
        (
            progress.offered,
            progress.total,
            progress.saved,
            progress.bytes
        ),
        (1, 0, 0, 0)
    );
    assert_eq!(
        reopened.lookup(&camera_name, &photo).unwrap().unwrap().path,
        publication.path
    );
}

fn introduction_replies() -> Vec<u8> {
    let bytes = replies(false);
    let mut offset = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    loop {
        let length = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let kind = u16::from_le_bytes(bytes[offset + 4..offset + 6].try_into().unwrap());
        let tx = u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap());
        offset += length;
        if kind == 3 && tx == 7 {
            return bytes[..offset].to_vec();
        }
    }
}
#[test]
fn progress_cancellation_and_timeout_are_normalized_and_cleanup_errors_survive() {
    for mode in 0..3 {
        let (mut receiver, notify, ptp) = setup(Purpose::Import, Duration::from_millis(200));
        let address = receiver.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            discovery(address, notify, Purpose::Import);
            let (mut socket, _) = ptp.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            socket.read_exact(&mut [0; 82]).unwrap();
            let mut bytes = introduction_replies();
            if mode == 1 {
                bytes.extend(packet(3, 0x2002, 8, &[]));
            } else {
                bytes.extend(ok(8));
                bytes.extend(ok(9));
                bytes.extend(ok(10));
            }
            socket.write_all(&bytes).unwrap();
            let mut sent = vec![];
            socket.read_to_end(&mut sent).unwrap();
            if mode != 1 {
                assert!(sent.ends_with(&fujimod_ptp::END));
            }
        });
        let result = receiver.receive(
            &mut Store,
            |_, _, _| true,
            &AtomicBool::new(false),
            |_| {
                if mode == 2 {
                    std::thread::sleep(Duration::from_millis(220));
                }
                false
            },
        );
        match mode {
            0 => assert!(matches!(result, Err(Error::Canceled))),
            1 => assert!(
                matches!(result,Err(Error::Cleanup{cause,..}) if matches!(*cause,Error::Canceled))
            ),
            _ => assert!(matches!(result, Err(Error::TimedOut))),
        }
        peer.join().unwrap();
    }
}
#[test]
fn oversized_deadlines_are_rejected_before_binding() {
    let result = Receiver::bind_at(
        Purpose::Import,
        Client {
            name: "TEST".into(),
            guid: [0; 16],
        },
        Limits {
            overall: Duration::MAX,
            ..Limits::default()
        },
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        1,
        2,
    );
    assert!(matches!(result, Err(Error::InvalidLimits)));
}

struct Wait<'a>(Option<&'a AtomicBool>);
impl Picker for Wait<'_> {
    async fn choose(&mut self, _: &Page) -> wireless::Result<Action> {
        if let Some(cancel) = self.0 {
            cancel.store(true, Ordering::Relaxed);
        }
        std::future::pending().await
    }
}

#[test]
fn idle_picker_aborts_on_cancellation_or_reply_timeout() {
    for cancel in [true, false] {
        let (mut receiver, notify, ptp) = setup(Purpose::Import, Duration::from_secs(3));
        let address = receiver.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            discovery(address, notify, Purpose::Import);
            let (mut socket, _) = ptp.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            socket.read_exact(&mut [0; 82]).unwrap();
            let mut bytes = introduction_replies();
            bytes.extend(data(8, &info()));
            for tx in 9..=11 {
                bytes.extend(ok(tx));
            }
            socket.write_all(&bytes).unwrap();
            let mut sent = vec![];
            socket.read_to_end(&mut sent).unwrap();
            assert!(sent.ends_with(&fujimod_ptp::END));
        });
        let flag = AtomicBool::new(false);
        let result = receiver.receive_with_picker(
            &mut Store,
            |_, _, _| true,
            &flag,
            selection::Limits {
                idle_timeout: Duration::from_millis(30),
                ..Default::default()
            },
            &mut Wait(cancel.then_some(&flag)),
            |_| true,
        );
        peer.join().unwrap();
        if cancel {
            assert!(matches!(result, Err(Error::Canceled)), "{result:?}");
        } else {
            assert!(matches!(result, Err(Error::TimedOut)), "{result:?}");
        }
    }
}
