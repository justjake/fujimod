use fujimod_fuji_wireless::discovery::{Purpose, Request, listener::Listener};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
const LIMIT: Duration = Duration::from_secs(3);
fn bind(purpose: Purpose, port: u16) -> Listener {
    Listener::bind_at(
        purpose,
        "FUJIMOD",
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
        port,
    )
    .unwrap()
}
fn offer(name: &str, addr: &str) -> String {
    format!("DISCOVER {name} HTTP/1.1\r\nDSCADDR:{addr}\r\nSERVICE:PCAUTOSAVE/1.0\r\n")
}
fn request(p: Purpose) -> &'static str {
    match p {
        Purpose::Register => "REGISTER * HTTP/1.1\r\nDSCNAME:FUJIFILM-X100T\r\nDSCMODEL:X100T\r\n",
        Purpose::Import => "IMPORT /guest HTTP/1.1\r\nDSCNAME:FUJIFILM-X70\r\nDSCPORT:12345\r\n",
    }
}
fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < LIMIT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("notify did not connect: {e}"),
        }
    }
}
fn notify(responder: TcpListener) {
    let mut s = accept(&responder);
    s.set_read_timeout(Some(LIMIT)).unwrap();
    let expected = b"NOTIFY * HTTP/1.1\r\nHOST: 127.0.0.1:51540\r\nIMPORTER: FUJIMOD\r\n";
    let mut bytes = vec![0; expected.len()];
    s.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, expected);
    s.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
}
#[test]
fn registration_import_fragmentation_and_wrong_peers() {
    for purpose in [Purpose::Register, Purpose::Import] {
        let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut listener = bind(purpose, responder.local_addr().unwrap().port());
        let dest = listener.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            for text in [
                offer("FUJIMOD", "192.0.2.1"),
                offer("OTHER", "127.0.0.1"),
                offer(
                    if purpose == Purpose::Register {
                        "*"
                    } else {
                        "FUJIMOD"
                    },
                    "127.0.0.1",
                ),
            ] {
                sender.send_to(text.as_bytes(), dest).unwrap();
            }
            notify(responder);
            // Wrong-purpose callback must not answer or finish the wait.
            let mut wrong = TcpStream::connect(dest).unwrap();
            wrong.set_read_timeout(Some(LIMIT)).unwrap();
            wrong
                .write_all(
                    request(if purpose == Purpose::Import {
                        Purpose::Register
                    } else {
                        Purpose::Import
                    })
                    .as_bytes(),
                )
                .unwrap();
            let mut rejected = vec![];
            wrong.read_to_end(&mut rejected).unwrap();
            assert!(rejected.is_empty());
            // Incomplete earlier-header boundary and oversize data cannot
            // complete a callback. A later valid connection must still work.
            for bad in [
                b"IMPORT /guest HTTP/1.1\r\nDSCNAME:X70\r\n".to_vec(),
                vec![b'a'; 4097],
            ] {
                let mut malformed = TcpStream::connect(dest).unwrap();
                malformed.set_read_timeout(Some(LIMIT)).unwrap();
                malformed.write_all(&bad).unwrap();
                malformed.shutdown(std::net::Shutdown::Write).unwrap();
                let mut answer = Vec::new();
                let result = malformed.read_to_end(&mut answer);
                assert!(
                    result.is_ok() || result.unwrap_err().kind() == io::ErrorKind::ConnectionReset
                );
                assert!(answer.is_empty());
            }
            let mut s = TcpStream::connect(dest).unwrap();
            s.set_read_timeout(Some(LIMIT)).unwrap();
            let text = request(purpose);
            let split = text.rfind('\n').unwrap();
            s.write_all(&text.as_bytes()[..split]).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            s.write_all(&text.as_bytes()[split..]).unwrap();
            let mut response = vec![];
            s.read_to_end(&mut response).unwrap();
            assert_eq!(response, Request::parse(text.as_bytes()).unwrap().answer());
        });
        let camera = listener.wait(LIMIT, || false).unwrap();
        assert_eq!(camera.offer.camera, Ipv4Addr::LOCALHOST);
        assert_eq!(camera.request.purpose, purpose);
        assert!(camera.request.camera_name.unwrap().starts_with("FUJIFILM-"));
        assert_eq!(camera.callback_peer.ip(), Ipv4Addr::LOCALHOST);
        assert_eq!(camera.discovery_peer.ip(), Ipv4Addr::LOCALHOST);
        peer.join().unwrap();
    }
}
#[test]
fn idle_cancellation_and_timeout() {
    let mut listener = bind(Purpose::Import, 51540);
    assert_eq!(
        listener.wait(LIMIT, || true).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    let canceled = Arc::new(AtomicBool::new(false));
    let flag = canceled.clone();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        flag.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    assert_eq!(
        listener
            .wait(LIMIT, || canceled.load(Ordering::Relaxed))
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    worker.join().unwrap();
    assert_eq!(
        listener.wait(Duration::ZERO, || false).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}
#[test]
fn slow_notify_obeys_overall_and_handshake_deadlines() {
    for (overall, handshake) in [
        (Duration::from_millis(80), LIMIT),
        (LIMIT, Duration::from_millis(80)),
    ] {
        let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut listener = bind(Purpose::Import, responder.local_addr().unwrap().port());
        let dest = listener.local_addr().unwrap();
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender
            .send_to(offer("FUJIMOD", "127.0.0.1").as_bytes(), dest)
            .unwrap();
        let peer = std::thread::spawn(move || {
            let mut s = accept(&responder);
            for _ in 0..30 {
                if s.write_all(b"H").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let started = Instant::now();
        assert_eq!(
            listener
                .wait_with_handshake_timeout(overall, handshake, || false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        peer.join().unwrap();
    }
}
#[test]
fn invalid_names_are_rejected_before_binding() {
    for name in [
        "",
        "*",
        "has space",
        "x\r\nINJECT:y",
        "a\0b",
        "é",
        "012345678901234567890123456",
    ] {
        assert!(
            Listener::bind_at(
                Purpose::Import,
                name,
                SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
                51540
            )
            .is_err()
        );
    }
}

#[test]
fn notify_refusal_is_not_a_callback_success() {
    let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut listener = bind(Purpose::Import, responder.local_addr().unwrap().port());
    let dest = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender
            .send_to(offer("FUJIMOD", "127.0.0.1").as_bytes(), dest)
            .unwrap();
        let mut s = accept(&responder);
        s.set_read_timeout(Some(LIMIT)).unwrap();
        let mut request =
            vec![0; b"NOTIFY * HTTP/1.1\r\nHOST: 127.0.0.1:51540\r\nIMPORTER: FUJIMOD\r\n".len()];
        s.read_exact(&mut request).unwrap();
        s.write_all(b"HTTP/1.1 403 Forbidden\r\n").unwrap();
    });
    assert_eq!(
        listener.wait(LIMIT, || false).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    peer.join().unwrap();
}

#[test]
fn approval_denies_offer_before_notify_and_callback_before_answer() {
    let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    responder.set_nonblocking(true).unwrap();
    let mut listener = bind(Purpose::Register, responder.local_addr().unwrap().port());
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.send_to(
        offer("*", "127.0.0.1").as_bytes(),
        listener.local_addr().unwrap(),
    )
    .unwrap();
    let error = listener
        .wait_approved(Duration::from_millis(50), LIMIT, |_, _, _| false, || false)
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        responder.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );

    let dest = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        udp.send_to(offer("*", "127.0.0.1").as_bytes(), dest)
            .unwrap();
        notify(responder);
        let mut socket = TcpStream::connect(dest).unwrap();
        socket.set_read_timeout(Some(LIMIT)).unwrap();
        socket
            .write_all(request(Purpose::Register).as_bytes())
            .unwrap();
        let mut answer = Vec::new();
        socket.read_to_end(&mut answer).unwrap();
        assert!(answer.is_empty());
    });
    let error = listener
        .wait_approved(LIMIT, LIMIT, |_, _, request| request.is_none(), || false)
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    peer.join().unwrap();
}

#[test]
fn notify_half_closes_then_drains_second_acceptance_before_callback() {
    let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut listener = bind(Purpose::Register, responder.local_addr().unwrap().port());
    let dest = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender
            .send_to(offer("*", "127.0.0.1").as_bytes(), dest)
            .unwrap();
        let mut stream = accept(&responder);
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream.set_write_timeout(Some(LIMIT)).unwrap();
        let expected = b"NOTIFY * HTTP/1.1\r\nHOST: 127.0.0.1:51540\r\nIMPORTER: FUJIMOD\r\n";
        let mut bytes = vec![0; expected.len()];
        stream.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, expected);
        stream.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
        // No timing assumption: the second response follows the client's FIN.
        assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0);
        stream.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut callback = TcpStream::connect(dest).unwrap();
        callback.set_read_timeout(Some(LIMIT)).unwrap();
        callback
            .write_all(request(Purpose::Register).as_bytes())
            .unwrap();
        let mut response = Vec::new();
        callback.read_to_end(&mut response).unwrap();
        assert_eq!(
            response,
            Request::parse(request(Purpose::Register).as_bytes())
                .unwrap()
                .answer()
        );
    });
    assert_eq!(
        listener.wait(LIMIT, || false).unwrap().request.purpose,
        Purpose::Register
    );
    peer.join().unwrap();
}

#[test]
fn notify_drain_obeys_timeout_cancellation_and_byte_limit() {
    for mode in 0..3 {
        let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut listener = bind(Purpose::Register, responder.local_addr().unwrap().port());
        let dest = listener.local_addr().unwrap();
        let canceled = Arc::new(AtomicBool::new(false));
        let flag = canceled.clone();
        let (release, released) = std::sync::mpsc::channel();
        let peer = std::thread::spawn(move || {
            let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            sender
                .send_to(offer("*", "127.0.0.1").as_bytes(), dest)
                .unwrap();
            let mut stream = accept(&responder);
            stream.set_read_timeout(Some(LIMIT)).unwrap();
            stream.set_write_timeout(Some(LIMIT)).unwrap();
            let expected = b"NOTIFY * HTTP/1.1\r\nHOST: 127.0.0.1:51540\r\nIMPORTER: FUJIMOD\r\n";
            let mut bytes = vec![0; expected.len()];
            stream.read_exact(&mut bytes).unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
            assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0);
            match mode {
                1 => flag.store(true, Ordering::Relaxed),
                2 => {
                    let _ = stream.write_all(&[b'x'; 4096]);
                }
                _ => (),
            }
            // Hold the read side open until the bounded listener returns.
            released.recv_timeout(LIMIT).unwrap();
        });
        let result =
            listener.wait_with_handshake_timeout(LIMIT, Duration::from_millis(500), || {
                canceled.load(Ordering::Relaxed)
            });
        release.send(()).unwrap();
        peer.join().unwrap();
        assert_eq!(
            result.unwrap_err().kind(),
            match mode {
                0 => io::ErrorKind::TimedOut,
                1 => io::ErrorKind::Interrupted,
                _ => io::ErrorKind::InvalidData,
            }
        );
    }
}

#[test]
fn callback_completes_while_camera_keeps_notify_open() {
    let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut listener = bind(Purpose::Register, responder.local_addr().unwrap().port());
    let dest = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender
            .send_to(offer("*", "127.0.0.1").as_bytes(), dest)
            .unwrap();
        let mut stream = accept(&responder);
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream.set_write_timeout(Some(LIMIT)).unwrap();
        let expected = b"NOTIFY * HTTP/1.1\r\nHOST: 127.0.0.1:51540\r\nIMPORTER: FUJIMOD\r\n";
        let mut bytes = vec![0; expected.len()];
        stream.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, expected);
        stream.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
        // No timing assumption: the second response follows the client's FIN.
        assert_eq!(stream.read(&mut [0; 1]).unwrap(), 0);
        stream.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
        // Keep NOTIFY open until the callback has been answered.
        let mut callback = TcpStream::connect(dest).unwrap();
        callback.set_read_timeout(Some(LIMIT)).unwrap();
        callback
            .write_all(request(Purpose::Register).as_bytes())
            .unwrap();
        let mut response = Vec::new();
        callback.read_to_end(&mut response).unwrap();
        assert_eq!(
            response,
            Request::parse(request(Purpose::Register).as_bytes())
                .unwrap()
                .answer()
        );
        stream.shutdown(std::net::Shutdown::Write).unwrap();
    });
    assert_eq!(
        listener.wait(LIMIT, || false).unwrap().request.purpose,
        Purpose::Register
    );
    peer.join().unwrap();
}

#[test]
fn explicit_udp_conflict_does_not_choose_a_different_port() {
    let occupied = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, occupied.local_addr().unwrap().port());
    let result = Listener::bind_at(Purpose::Register, "FUJIMOD", address, 51540);
    assert_eq!(result.err().unwrap().kind(), io::ErrorKind::AddrInUse);
}

#[test]
fn known_address_registers_and_imports_without_udp() {
    for purpose in [Purpose::Register, Purpose::Import] {
        let responder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut listener = bind(purpose, responder.local_addr().unwrap().port());
        let dest = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            notify(responder);
            let mut callback = TcpStream::connect(dest).unwrap();
            callback.set_read_timeout(Some(LIMIT)).unwrap();
            callback.write_all(request(purpose).as_bytes()).unwrap();
            let mut reply = String::new();
            callback.read_to_string(&mut reply).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"));
        });
        let result = listener
            .contact(
                Ipv4Addr::LOCALHOST,
                LIMIT,
                |peer, req| peer.ip().is_loopback() && req.camera_name.is_some(),
                || false,
            )
            .unwrap();
        assert_eq!(result.purpose, purpose);
        worker.join().unwrap();
    }
}

#[test]
fn known_address_obeys_cancellation_and_rejects_broadcast() {
    let mut listener = bind(Purpose::Import, 51540);
    for (ip, kind) in [
        (Ipv4Addr::LOCALHOST, io::ErrorKind::Interrupted),
        (Ipv4Addr::BROADCAST, io::ErrorKind::InvalidInput),
    ] {
        assert_eq!(
            listener
                .contact(ip, LIMIT, |_, _| true, || true)
                .unwrap_err()
                .kind(),
            kind
        );
    }
}
