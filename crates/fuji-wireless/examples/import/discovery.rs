//! Single-camera synchronous adapter for desktop registration and import.
//! Bind the callback listener before notifying the camera to avoid a race.
use fujimod_fuji_wireless::discovery::{
    Discover, NOTIFY_PORT, Purpose, Request, accepted, complete,
};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(30);
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) fn wait(purpose: Purpose, name: &str) -> Result<Ipv4Addr> {
    let local = (Ipv4Addr::UNSPECIFIED, purpose.port());
    let listener = TcpListener::bind(local)?;
    let udp = UdpSocket::bind(local)?;
    exchange(
        purpose,
        name,
        listener,
        udp,
        NOTIFY_PORT,
        Duration::from_secs(600),
    )
}

fn exchange(
    purpose: Purpose,
    name: &str,
    listener: TcpListener,
    udp: UdpSocket,
    notify_port: u16,
    offer_timeout: Duration,
) -> Result<Ipv4Addr> {
    let started = Instant::now();
    let mut bytes = [0; 4096];
    let offer = loop {
        let remaining = offer_timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err("timed out waiting for camera".into());
        }
        udp.set_read_timeout(Some(remaining))?;
        let (length, peer) = udp.recv_from(&mut bytes)?;
        if length < bytes.len()
            && let Ok(offer) = Discover::parse(purpose.port(), &bytes[..length])
            && offer.is_for(name)
            && peer.ip() == offer.camera
        {
            break offer;
        }
    };
    let peer = SocketAddr::from((offer.camera, notify_port));
    let mut notify = TcpStream::connect_timeout(&peer, TIMEOUT)?;
    notify.set_read_timeout(Some(TIMEOUT))?;
    notify.set_write_timeout(Some(TIMEOUT))?;
    notify.write_all(&offer.notify(name))?;
    if !accepted(&message(&mut notify, None)?) {
        return Err("camera refused destination".into());
    }
    drop(notify);
    listener.set_nonblocking(true)?;
    let started = Instant::now();
    while started.elapsed() < TIMEOUT {
        match listener.accept() {
            Ok((mut stream, peer)) if peer.ip() == offer.camera => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(TIMEOUT))?;
                stream.set_write_timeout(Some(TIMEOUT))?;
                let request = Request::parse(&message(&mut stream, Some(purpose))?)?;
                if request.purpose != purpose {
                    return Err("unexpected camera request".into());
                }
                stream.write_all(request.answer())?;
                return Ok(offer.camera);
            }
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err("timed out waiting for camera callback".into())
}

/// The observed requests have no blank line delimiter. Wait for the final
/// field, even when a read ends exactly at an earlier header boundary.
fn message(input: &mut impl Read, purpose: Option<Purpose>) -> Result<Vec<u8>> {
    let last: &[u8] = match purpose {
        None => b"",
        Some(Purpose::Register) => b"DSCMODEL:",
        Some(Purpose::Import) => b"DSCPORT:",
    };
    let mut result = vec![];
    let mut part = [0; 512];
    while result.len() < 4096 {
        let n = input.read(&mut part)?;
        if n == 0 {
            return Err("incomplete camera request".into());
        }
        result.extend_from_slice(&part[..n]);
        if complete(&result)
            && result.split(|b| *b == b'\n').any(|l| {
                l.get(..last.len())
                    .is_some_and(|k| k.eq_ignore_ascii_case(last))
            })
        {
            if result.len() > 4096 {
                break;
            }
            return Ok(result);
        }
    }
    Err("discovery response too large".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wait_for_complete_request_across_fragmented_headers() {
        let first = b"IMPORT /guest HTTP/1.1\r\nDSCNAME:X70\r\n";
        let last = b"DSCPORT:55740\r\n";
        let mut input = first.as_slice().chain(last.as_slice());
        assert_eq!(
            message(&mut input, Some(Purpose::Import)).unwrap(),
            [first.as_slice(), last.as_slice()].concat()
        );
        assert!(message(&mut first.as_slice(), Some(Purpose::Import)).is_err());
        assert!(message(&mut io::repeat(b'a'), None).is_err());
        let mut registration = b"REGISTER * HTTP/1.1\r\nDSCMODEL:X100T\r\n".as_slice();
        assert!(message(&mut registration, Some(Purpose::Register)).is_ok());
    }

    #[test]
    fn loopback_registration_and_import() {
        for purpose in [Purpose::Register, Purpose::Import] {
            let local = (Ipv4Addr::LOCALHOST, 0);
            let listener = TcpListener::bind(local).unwrap();
            let callback = listener.local_addr().unwrap();
            let udp = UdpSocket::bind(local).unwrap();
            let dest = udp.local_addr().unwrap();
            let responder = TcpListener::bind(local).unwrap();
            let port = responder.local_addr().unwrap().port();
            let peer = std::thread::spawn(move || {
                let sender = UdpSocket::bind(local).unwrap();
                let offer = |name: &str, addr: &str| {
                    format!(
                        "DISCOVER {name} HTTP/1.1\r\nDSCADDR:{addr}\r\nSERVICE:PCAUTOSAVE/1.0\r\n"
                    )
                };
                sender
                    .send_to(offer("FUJIMOD", "192.0.2.1").as_bytes(), dest)
                    .unwrap();
                sender
                    .send_to(offer("OTHER", "127.0.0.1").as_bytes(), dest)
                    .unwrap();
                let name = if purpose == Purpose::Register {
                    "*"
                } else {
                    "FUJIMOD"
                };
                sender
                    .send_to(offer(name, "127.0.0.1").as_bytes(), dest)
                    .unwrap();
                let (mut stream, _) = responder.accept().unwrap();
                stream.set_read_timeout(Some(TIMEOUT)).unwrap();
                let expected =
                    b"NOTIFY * HTTP/1.1\r\nHOST: 127.0.0.1:51540\r\nIMPORTER: FUJIMOD\r\n";
                let mut notification = vec![0; expected.len()];
                stream.read_exact(&mut notification).unwrap();
                assert_eq!(notification, expected);
                stream.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
                let mut stream = TcpStream::connect(callback).unwrap();
                stream.set_read_timeout(Some(TIMEOUT)).unwrap();
                let request = match purpose {
                    Purpose::Register => {
                        "REGISTER * HTTP/1.1\r\nDSCNAME:FUJIFILM-X100T\r\nDSCMODEL:X100T\r\n"
                    }
                    Purpose::Import => {
                        "IMPORT /guest HTTP/1.1\r\nDSCNAME:FUJIFILM-X70\r\nDSCPORT:55740\r\n"
                    }
                };
                stream.write_all(request.as_bytes()).unwrap();
                let mut reply = vec![];
                stream.read_to_end(&mut reply).unwrap();
                assert_eq!(reply, Request::parse(request.as_bytes()).unwrap().answer());
            });
            assert_eq!(
                exchange(
                    purpose,
                    "FUJIMOD",
                    listener,
                    udp,
                    port,
                    Duration::from_secs(5)
                )
                .unwrap(),
                Ipv4Addr::LOCALHOST
            );
            peer.join().unwrap();
        }
    }
}
