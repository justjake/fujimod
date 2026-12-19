//! Synchronous PC AUTO SAVE listener. No sockets are opened until `bind`.
use super::{Discover, Purpose, Request, accepted, complete};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(10);
const MAX_MESSAGE: usize = 4096;
// Allow a duplicate acceptance without waiting for a camera that keeps NOTIFY
// open until its callback is answered. This is a local grace period, not a
// protocol timing requirement. The overall handshake deadline still applies.
fn notify_grace(remaining: Duration) -> Duration {
    Duration::from_secs(1).min(remaining / 4)
}

/// Validated discovery and callback identities. DSCPORT is not interpreted
/// as a PTP connection address.
#[derive(Debug)]
pub struct Camera {
    pub offer: Discover,
    pub request: Request,
    pub discovery_peer: SocketAddr,
    pub callback_peer: SocketAddr,
}

/// TCP callback and UDP discovery sockets bound to the same local IPv4 port.
pub struct Listener {
    purpose: Purpose,
    name: String,
    listener: TcpListener,
    udp: UdpSocket,
    notify_port: u16,
}
impl Listener {
    /// Discovery uses ASCII and the same name must fit the PTP introduction.
    pub const MAX_NAME_LEN: usize = crate::connection::NAME_UNITS;

    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= Self::MAX_NAME_LEN
            && name != "*"
            && name.bytes().all(|b| b.is_ascii_graphic())
    }

    /// Bind both sockets on all IPv4 interfaces using the standard purpose port.
    pub fn bind(purpose: Purpose, name: &str) -> io::Result<Self> {
        Self::bind_at(
            purpose,
            name,
            SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, purpose.port()),
            super::NOTIFY_PORT,
        )
    }

    /// Use `purpose.port()` and `super::NOTIFY_PORT` for camera operation.
    /// Port zero selects one local port for both sockets, useful for tests.
    /// `notify_port` changes the connection destination only: the codec's
    /// observed NOTIFY HOST header remains unchanged.
    pub fn bind_at(
        purpose: Purpose,
        name: &str,
        bind: SocketAddrV4,
        notify_port: u16,
    ) -> io::Result<Self> {
        if !Self::valid_name(name) || notify_port == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid importer name or notify port",
            ));
        }
        let (listener, udp) = bind_sockets(bind, UdpSocket::bind)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            purpose,
            name: name.into(),
            listener,
            udp,
            notify_port,
        })
    }
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Consume at most one UDP datagram without sending NOTIFY. An empty
    /// socket or an invalid or misdirected offer returns None.
    pub fn try_discover(&self) -> io::Result<Option<Discover>> {
        self.udp.set_nonblocking(true)?;
        match self.receive_offer() {
            Ok(offer) => Ok(offer.map(|(offer, _)| offer)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn receive_offer(&self) -> io::Result<Option<(Discover, SocketAddr)>> {
        let mut bytes = [0; MAX_MESSAGE + 1];
        let (length, peer) = self.udp.recv_from(&mut bytes)?;
        if length <= MAX_MESSAGE
            && let Ok(offer) = Discover::parse(self.purpose.port(), &bytes[..length])
            && offer.is_for(&self.name)
            && peer.ip() == offer.camera
        {
            return Ok(Some((offer, peer)));
        }
        Ok(None)
    }

    /// Wait with one overall deadline, including fragmented/slow messages.
    /// Cancellation returns `Interrupted`; deadline expiry returns `TimedOut`.
    /// Callbacks from other IPs, malformed callbacks and wrong purposes are
    /// ignored. Notify refusal is `InvalidData`. No socket option changes Nagle.
    /// The TCP connect uses the remaining deadline. Idle UDP waits check for
    /// cancellation every 250 ms, and stream I/O checks every 10 ms.
    pub fn wait(
        &mut self,
        timeout: Duration,
        canceled: impl FnMut() -> bool,
    ) -> io::Result<Camera> {
        self.wait_with_handshake_timeout(timeout, Duration::from_secs(30), canceled)
    }
    /// Like `wait`, with an explicit bound on the combined notification and
    /// callback handshake after accepting an offer. The overall bound still applies.
    pub fn wait_with_handshake_timeout(
        &mut self,
        timeout: Duration,
        handshake_timeout: Duration,
        canceled: impl FnMut() -> bool,
    ) -> io::Result<Camera> {
        self.wait_approved(timeout, handshake_timeout, |_, _, _| true, canceled)
    }

    /// Approval runs for the offer before NOTIFY (request=None), and again for
    /// the parsed callback before answering it. Denied offers are ignored;
    /// denied callbacks return PermissionDenied without an answer. Approval must
    /// return promptly. Existing wait methods retain unconditional acceptance.
    /// Notification uses one cancellable connection attempt on native platforms;
    /// it is never retried after a possibly accepted connection.
    pub fn wait_approved(
        &mut self,
        timeout: Duration,
        handshake_timeout: Duration,
        mut approve: impl FnMut(&Discover, SocketAddr, Option<&Request>) -> bool,
        mut canceled: impl FnMut() -> bool,
    ) -> io::Result<Camera> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "timeout overflow"))?;
        // try_discover uses nonblocking reads. Exclusive access here lets
        // us switch back to timed reads for the idle wait.
        self.udp.set_nonblocking(false)?;
        let (offer, discovery_peer) = loop {
            let remaining = check(deadline, &mut canceled)?;
            self.udp
                .set_read_timeout(Some(remaining.min(Duration::from_millis(250))))?;
            match self.receive_offer() {
                Ok(Some((offer, peer))) => {
                    if approve(&offer, peer, None) {
                        check(deadline, &mut canceled)?;
                        break (offer, peer);
                    }
                }
                Ok(None) => continue,
                Err(e) if transient(&e) || e.kind() == io::ErrorKind::TimedOut => continue,
                Err(e) => return Err(e),
            }
        };
        let deadline = deadline.min(Instant::now().checked_add(handshake_timeout).ok_or_else(
            || io::Error::new(io::ErrorKind::InvalidInput, "handshake timeout overflow"),
        )?);
        notify_camera(
            &offer,
            &self.name,
            self.notify_port,
            deadline,
            #[cfg(any(unix, windows))]
            false,
            &mut canceled,
        )?;
        let (request, callback_peer) = self.callback(
            None,
            offer.camera,
            deadline,
            |peer, request| approve(&offer, peer, Some(request)),
            canceled,
        )?;
        Ok(Camera {
            offer,
            request,
            discovery_peer,
            callback_peer,
        })
    }

    /// Contact one known camera while it is looking for a PC. This does not
    /// require receiving its UDP broadcast. Only failed TCP connects are
    /// retried, never a NOTIFY or an accepted request. The caller selects the
    /// address and must approve the camera identity before the reply is sent.
    #[cfg(any(unix, windows))]
    pub fn contact(
        &mut self,
        camera: Ipv4Addr,
        timeout: Duration,
        approve: impl FnMut(SocketAddr, &Request) -> bool,
        canceled: impl FnMut() -> bool,
    ) -> io::Result<Request> {
        self.contact_on(None, camera, timeout, approve, canceled)
    }

    /// Send one purpose-independent NOTIFY and accept the camera's callback
    /// on either purpose's port. Both listeners must name the same importer
    /// and use the same camera notification port.
    #[cfg(any(unix, windows))]
    pub fn contact_either(
        &self,
        other: &Listener,
        camera: Ipv4Addr,
        timeout: Duration,
        approve: impl FnMut(SocketAddr, &Request) -> bool,
        canceled: impl FnMut() -> bool,
    ) -> io::Result<Request> {
        if self.name != other.name
            || self.notify_port != other.notify_port
            || self.purpose == other.purpose
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected registration and import listeners for the same destination and notify port",
            ));
        }
        self.contact_on(Some(other), camera, timeout, approve, canceled)
    }

    #[cfg(any(unix, windows))]
    fn contact_on(
        &self,
        other: Option<&Listener>,
        camera: Ipv4Addr,
        timeout: Duration,
        approve: impl FnMut(SocketAddr, &Request) -> bool,
        mut canceled: impl FnMut() -> bool,
    ) -> io::Result<Request> {
        if camera.is_unspecified() || camera.is_multicast() || camera.is_broadcast() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a camera unicast address",
            ));
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "timeout overflow"))?;
        check(deadline, &mut canceled)?;
        let target = Discover {
            camera,
            purpose: self.purpose,
            importer: None,
        };
        notify_camera(
            &target,
            &self.name,
            self.notify_port,
            deadline,
            true,
            &mut canceled,
        )?;
        self.callback(other, camera, deadline, approve, canceled)
            .map(|(request, _)| request)
    }

    fn callback(
        &self,
        other: Option<&Listener>,
        camera: Ipv4Addr,
        deadline: Instant,
        mut approve: impl FnMut(SocketAddr, &Request) -> bool,
        mut canceled: impl FnMut() -> bool,
    ) -> io::Result<(Request, SocketAddr)> {
        loop {
            check(deadline, &mut canceled)?;
            for socket in std::iter::once(self).chain(other) {
                let (mut stream, peer) = match socket.listener.accept() {
                    Ok(pair) if pair.1.ip() == camera => pair,
                    Ok(_) => continue,
                    Err(e) if transient(&e) => continue,
                    Err(e) => return Err(e),
                };
                stream.set_nonblocking(true)?;
                let request_bytes =
                    match message(&mut stream, Some(socket.purpose), deadline, &mut canceled) {
                        Ok(bytes) => bytes,
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::InvalidData
                                    | io::ErrorKind::UnexpectedEof
                                    | io::ErrorKind::ConnectionReset
                            ) =>
                        {
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                let Ok(request) = Request::parse(&request_bytes) else {
                    continue;
                };
                if request.purpose != socket.purpose {
                    continue;
                }
                if !approve(peer, &request) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "camera callback not approved",
                    ));
                }
                check(deadline, &mut canceled)?;
                send(&mut stream, request.answer(), deadline, &mut canceled)?;
                return Ok((request, peer));
            }
            pause(deadline, &mut canceled)?;
        }
    }
}
fn transient(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}
fn check(deadline: Instant, canceled: &mut impl FnMut() -> bool) -> io::Result<Duration> {
    if canceled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "discovery canceled",
        ));
    }
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "discovery timed out",
        ));
    }
    Ok(left)
}
fn pause(deadline: Instant, canceled: &mut impl FnMut() -> bool) -> io::Result<()> {
    std::thread::sleep(check(deadline, canceled)?.min(POLL));
    Ok(())
}
fn send(
    stream: &mut TcpStream,
    mut bytes: &[u8],
    deadline: Instant,
    canceled: &mut impl FnMut() -> bool,
) -> io::Result<()> {
    while !bytes.is_empty() {
        check(deadline, canceled)?;
        match stream.write(bytes) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "closed discovery stream",
                ));
            }
            Ok(n) => bytes = &bytes[n..],
            Err(e) if transient(&e) => pause(deadline, canceled)?,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
/// Camera requests end at their last field, not a blank line. Once a request
/// line is available, use its purpose so wrong-purpose peers can be discarded
/// promptly rather than waiting for a header they will never send.
fn message(
    stream: &mut TcpStream,
    purpose: Option<Purpose>,
    deadline: Instant,
    canceled: &mut impl FnMut() -> bool,
) -> io::Result<Vec<u8>> {
    let mut result = Vec::new();
    let mut part = [0; 512];
    loop {
        check(deadline, canceled)?;
        match stream.read(&mut part) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete discovery message",
                ));
            }
            Ok(n) => result.extend_from_slice(&part[..n]),
            Err(e) if transient(&e) => {
                pause(deadline, canceled)?;
                continue;
            }
            Err(e) => return Err(e),
        }
        if result.len() > MAX_MESSAGE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "discovery message too large",
            ));
        }
        let purpose = if purpose.is_some() {
            Request::parse(&result)
                .map(|r| Some(r.purpose))
                .unwrap_or(purpose)
        } else {
            None
        };
        let last: &[u8] = match purpose {
            None => b"",
            Some(Purpose::Register) => b"DSCMODEL:",
            Some(Purpose::Import) => b"DSCPORT:",
        };
        if complete(&result)
            && result.split(|b| *b == b'\n').any(|line| {
                line.get(..last.len())
                    .is_some_and(|key| key.eq_ignore_ascii_case(last))
            })
        {
            return Ok(result);
        }
    }
}

#[cfg(any(unix, windows))]
fn retry_notification(error: &io::Error) -> bool {
    // Darwin can report EHOSTDOWN while the camera is joining Personal Hotspot.
    // Retry only the TCP connect, never a NOTIFY already sent to the camera.
    #[cfg(target_vendor = "apple")]
    if error.raw_os_error() == Some(rustix::io::Errno::HOSTDOWN.raw_os_error()) {
        return true;
    }
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut
            | io::ErrorKind::ConnectionRefused
            | io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::AddrNotAvailable
    )
}

#[cfg(any(unix, windows))]
fn notify_camera(
    offer: &Discover,
    name: &str,
    port: u16,
    deadline: Instant,
    retry_connect: bool,
    canceled: &mut impl FnMut() -> bool,
) -> io::Result<()> {
    use futures_lite::{
        future,
        io::{AsyncReadExt, AsyncWriteExt},
    };
    future::block_on(future::or(
        async {
            loop {
                check(deadline, canceled)?;
                futures_timer::Delay::new(POLL).await;
            }
        },
        async {
            let mut stream = loop {
                let connect = async_net::TcpStream::connect((offer.camera, port));
                if !retry_connect {
                    break connect.await?;
                }
                let attempt = future::or(connect, async {
                    futures_timer::Delay::new(Duration::from_secs(2)).await;
                    Err(io::ErrorKind::TimedOut.into())
                })
                .await;
                match attempt {
                    Ok(stream) => break stream,
                    Err(e) if retry_notification(&e) => {
                        futures_timer::Delay::new(Duration::from_secs(1)).await;
                    }
                    Err(e) => return Err(e),
                }
            };
            stream.write_all(&offer.notify(name)).await?;
            let mut bytes = Vec::new();
            let mut part = [0; 512];
            loop {
                let n = stream.read(&mut part).await?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "incomplete notify response",
                    ));
                }
                bytes.extend_from_slice(&part[..n]);
                if bytes.len() > MAX_MESSAGE {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "notify response too large",
                    ));
                }
                if complete(&bytes) {
                    if !accepted(&bytes) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "camera refused destination",
                        ));
                    }
                    // X100T can send a second acceptance after our FIN. Keep
                    // reading to avoid resetting that response. Public reference:
                    // https://github.com/itsties/fujifilm-autosave/blob/d51759cafac27aeefee14fad2fc8538042a4476b/fuji_autosave/discovery.py#L172-L192
                    // The surrounding deadline/cancellation race remains active.
                    // Independently cap drain so callback acceptance can proceed.
                    stream.shutdown(Shutdown::Write)?;
                    return future::or(
                        async {
                            futures_timer::Delay::new(notify_grace(
                                deadline.saturating_duration_since(Instant::now()),
                            ))
                            .await;
                            Ok(())
                        },
                        async {
                            let mut received = bytes.len();
                            loop {
                                let n = stream.read(&mut part).await?;
                                if n == 0 {
                                    return Ok(());
                                }
                                received += n;
                                if received > MAX_MESSAGE {
                                    return Err(io::Error::new(
                                        io::ErrorKind::InvalidData,
                                        "notify response too large",
                                    ));
                                }
                            }
                        },
                    )
                    .await;
                }
            }
        },
    ))
}
#[cfg(not(any(unix, windows)))]
fn notify_camera(
    offer: &Discover,
    name: &str,
    port: u16,
    deadline: Instant,
    canceled: &mut impl FnMut() -> bool,
) -> io::Result<()> {
    let mut stream = TcpStream::connect_timeout(
        &SocketAddr::from((offer.camera, port)),
        check(deadline, canceled)?,
    )?;
    stream.set_nonblocking(true)?;
    send(&mut stream, &offer.notify(name), deadline, canceled)?;
    let bytes = message(&mut stream, None, deadline, canceled)?;
    if !accepted(&bytes) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "camera refused destination",
        ));
    }
    stream.shutdown(Shutdown::Write)?;
    let drain_until = Instant::now() + notify_grace(check(deadline, canceled)?);
    let mut received = bytes.len();
    let mut part = [0; 512];
    loop {
        check(deadline, canceled)?;
        if Instant::now() >= drain_until {
            return Ok(());
        }
        match stream.read(&mut part) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                received += n;
                if received > MAX_MESSAGE {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "notify response too large",
                    ));
                }
            }
            Err(e) if transient(&e) => pause(deadline, canceled)?,
            Err(e) => return Err(e),
        }
    }
}

// TCP and UDP have separate ephemeral allocators. Hold the selected TCP socket
// while binding UDP; release it before trying another ephemeral candidate.
fn bind_sockets(
    address: SocketAddrV4,
    mut udp_bind: impl FnMut(SocketAddr) -> io::Result<UdpSocket>,
) -> io::Result<(TcpListener, UdpSocket)> {
    const ATTEMPTS: usize = 16;
    for attempt in 0..ATTEMPTS {
        let tcp = TcpListener::bind(address)?;
        match udp_bind(tcp.local_addr()?) {
            Ok(udp) => return Ok((tcp, udp)),
            Err(error)
                if address.port() == 0
                    && error.kind() == io::ErrorKind::AddrInUse
                    && attempt + 1 < ATTEMPTS =>
            {
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("final attempt returns its result")
}

#[cfg(test)]
mod bind_tests {
    use super::*;
    const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

    fn bound(purpose: Purpose, name: &str, port: u16) -> Listener {
        Listener::bind_at(purpose, name, SocketAddrV4::new(LOCAL, 0), port).unwrap()
    }

    #[test]
    fn discover_consumes_one_datagram_and_checks_source_and_destination() {
        let listener = bound(Purpose::Import, "TEST", 51540);
        let sender = UdpSocket::bind((LOCAL, 0)).unwrap();
        assert_eq!(listener.try_discover().unwrap(), None);
        for (name, address) in [
            ("OTHER", LOCAL),
            ("TEST", Ipv4Addr::UNSPECIFIED),
            ("TEST", LOCAL),
        ] {
            let packet = format!(
                "DISCOVER {name} HTTP/1.1\r\nDSCADDR:{address}\r\nSERVICE:PCAUTOSAVE/1.0\r\n"
            );
            sender
                .send_to(packet.as_bytes(), listener.local_addr().unwrap())
                .unwrap();
        }
        assert_eq!(listener.try_discover().unwrap(), None);
        assert_eq!(listener.try_discover().unwrap(), None);
        let offer = listener.try_discover().unwrap().unwrap();
        assert_eq!(offer.purpose, Purpose::Import);
        assert_eq!(offer.camera, LOCAL);
        assert_eq!(listener.try_discover().unwrap(), None);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn direct_contact_requires_complementary_listeners() {
        let register = bound(Purpose::Register, "TEST", 51540);
        for other in [
            bound(Purpose::Register, "TEST", 51540),
            bound(Purpose::Import, "OTHER", 51540),
            bound(Purpose::Import, "TEST", 51541),
        ] {
            let error = register
                .contact_either(&other, LOCAL, Duration::ZERO, |_, _| true, || false)
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn one_notification_accepts_either_callback_only_on_its_own_port() {
        const LIMIT: Duration = Duration::from_secs(5);
        for purpose in [Purpose::Register, Purpose::Import] {
            let notify = TcpListener::bind((LOCAL, 0)).unwrap();
            let port = notify.local_addr().unwrap().port();
            let register = bound(Purpose::Register, "TEST", port);
            let import = bound(Purpose::Import, "TEST", port);
            let reg = register.local_addr().unwrap();
            let imp = import.local_addr().unwrap();
            let camera = std::thread::spawn(move || {
                let (mut stream, _) = notify.accept().unwrap();
                stream.set_read_timeout(Some(LIMIT)).unwrap();
                const EXPECTED: &[u8] =
                    b"NOTIFY * HTTP/1.1\r\nHOST: 127.0.0.1:51540\r\nIMPORTER: TEST\r\n";
                let mut bytes = [0; EXPECTED.len()];
                stream.read_exact(&mut bytes).unwrap();
                assert_eq!(bytes.as_slice(), EXPECTED);
                stream.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
                drop(stream);

                let (right, wrong, request) = match purpose {
                    Purpose::Register => (
                        reg,
                        imp,
                        "REGISTER * HTTP/1.1\r\nDSCNAME:TEST\r\nDSCMODEL:X70\r\n",
                    ),
                    Purpose::Import => (
                        imp,
                        reg,
                        "IMPORT /guest HTTP/1.1\r\nDSCNAME:TEST\r\nDSCPORT:12345\r\n",
                    ),
                };
                for addr in [wrong, right] {
                    let mut callback = TcpStream::connect_timeout(&addr, LIMIT).unwrap();
                    callback.set_read_timeout(Some(LIMIT)).unwrap();
                    callback.write_all(request.as_bytes()).unwrap();
                    let mut reply = Vec::new();
                    callback.read_to_end(&mut reply).unwrap();
                    if addr == wrong {
                        assert!(reply.is_empty());
                    } else {
                        assert_eq!(reply, Request::parse(request.as_bytes()).unwrap().answer());
                    }
                }
                notify.set_nonblocking(true).unwrap();
                assert_eq!(
                    notify.accept().unwrap_err().kind(),
                    io::ErrorKind::WouldBlock
                );
            });
            let mut approvals = 0;
            let request = register
                .contact_either(
                    &import,
                    LOCAL,
                    LIMIT,
                    |peer, request| {
                        approvals += 1;
                        peer.ip() == LOCAL && request.purpose == purpose
                    },
                    || {
                        register.try_discover().unwrap().is_some()
                            || import.try_discover().unwrap().is_some()
                    },
                )
                .unwrap();
            camera.join().unwrap();
            assert_eq!(approvals, 1);
            assert_eq!(request.purpose, purpose);
        }
    }

    #[test]
    fn ephemeral_udp_collision_retries_on_another_port() {
        let mut occupied = None;
        let mut first = None;
        let (tcp, udp) = bind_sockets(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), |address| {
            if occupied.is_none() {
                occupied = Some(UdpSocket::bind(address)?);
                first = Some(address);
            }
            UdpSocket::bind(address)
        })
        .unwrap();
        assert_eq!(tcp.local_addr().unwrap(), udp.local_addr().unwrap());
        assert_ne!(tcp.local_addr().unwrap(), first.unwrap());
    }
    #[cfg(target_vendor = "apple")]
    #[test]
    fn hotspot_host_down_allows_another_connect() {
        let error = io::Error::from_raw_os_error(64);
        assert_eq!(
            error.raw_os_error(),
            Some(rustix::io::Errno::HOSTDOWN.raw_os_error())
        );
        assert!(retry_notification(&error));
        assert!(!retry_notification(&io::ErrorKind::PermissionDenied.into()));
    }

    #[test]
    fn retry_budget_and_other_errors() {
        for (kind, expected) in [
            (io::ErrorKind::AddrInUse, 16),
            (io::ErrorKind::PermissionDenied, 1),
        ] {
            let mut attempts = 0;
            let result = bind_sockets(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), |_| {
                attempts += 1;
                Err(io::Error::from(kind))
            });
            assert_eq!(result.err().unwrap().kind(), kind);
            assert_eq!(attempts, expected);
        }
    }
}
