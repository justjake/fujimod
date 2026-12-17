//! The camera owns the cadence. Only authenticated requests get a response.
use super::{
    Body, Connection, DEADLINE, Detail, Request, Result, Session, authenticate, frame_kind,
    live_protocol,
};
use prost::Message;
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, TcpStream},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

// One minute for the final exchange after the longest camera trial.
const LIMIT: Duration = Duration::from_secs(3600 + 60);
const SAMPLE_SECONDS: &[u64] = &[60, 120, 300, 600, 1200, 1800];
const QUEUE: usize = 32;
type Fields = BTreeMap<String, i64>;

#[derive(Clone, Copy)]
pub(super) struct Receipt {
    instant: Instant,
    time_ms: i64,
}
impl Receipt {
    pub fn now() -> Self {
        Self {
            instant: Instant::now(),
            time_ms: crate::delivery::timestamp() as i64,
        }
    }
}

struct Endpoint {
    socket: TcpStream,
    stopped: AtomicBool,
}

// The listener owns one worker. A weak socket lets EOF release the descriptor
// immediately. Shutdown interrupts a blocked read or write before we join.
pub(super) struct Worker {
    endpoint: Weak<Endpoint>,
    thread: Option<thread::JoinHandle<()>>,
    samples: mpsc::Receiver<(&'static str, Fields)>,
}

impl Worker {
    pub fn start(
        stream: TcpStream,
        session: Session,
        start: Receipt,
        connection: u32,
    ) -> io::Result<Self> {
        let owner = Arc::new(Endpoint {
            socket: stream,
            stopped: AtomicBool::new(false),
        });
        let endpoint = Arc::downgrade(&owner);
        let (tx, samples) = mpsc::sync_channel(QUEUE);
        let thread = thread::Builder::new()
            .name("idle-probe".into())
            .spawn(move || {
                let _ = run(&owner, session, start, LIMIT, |event, mut fields| {
                    fields.insert("connection".into(), connection.into());
                    let _ = tx.try_send((event, fields));
                });
            })?;
        Ok(Self {
            endpoint,
            thread: Some(thread),
            samples,
        })
    }

    // Keep native callbacks on the listener thread. Limit work per accept
    // even if a peer pipelines requests faster than the shell can render.
    pub fn report(&self, shell: &crate::Shell) {
        let mut changed = false;
        for (event, fields) in self.samples.try_iter().take(QUEUE) {
            shell.core.monitor().record(event, fields);
            changed = true;
        }
        if changed {
            shell.refresh();
        }
    }

    pub fn stop(&mut self) {
        if let Some(owner) = self.endpoint.upgrade() {
            owner.stopped.store(true, Ordering::Release);
            let _ = owner.socket.shutdown(Shutdown::Both);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

// Recompute the remaining budget for every syscall, including partial
// delimiters, payloads and tags. Wake only for passive samples or the limit.
struct Trial<'a> {
    socket: &'a TcpStream,
    start: Instant,
    deadline: Instant,
    samples: &'static [u64],
    local: Option<Ipv4Addr>,
    report: &'a mut dyn FnMut(&'static str, Fields),
}

impl Trial<'_> {
    fn sample_due(&mut self) {
        let elapsed = self.start.elapsed();
        let due = self.samples.partition_point(|&s| s <= elapsed.as_secs());
        if due == 0 {
            return;
        }
        // A suspended phone may miss several targets. Report one actual
        // observation, never backfill network state for times we missed.
        let mut fields = Fields::from([
            ("scheduledSec".into(), self.samples[due - 1] as i64),
            ("missed".into(), (due - 1) as i64),
            ("elapsedUs".into(), elapsed.as_micros() as i64),
            ("observedMs".into(), crate::delivery::timestamp() as i64),
        ]);
        self.samples = &self.samples[due..];
        network(self.local, &mut fields);
        (self.report)("idle.Sample", fields);
    }

    fn remaining(&self) -> io::Result<Duration> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(remaining)
    }
}
impl Read for Trial<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            self.sample_due();
            let mut timeout = self.remaining()?;
            if let Some(&seconds) = self.samples.first() {
                let until = Duration::from_secs(seconds).saturating_sub(self.start.elapsed());
                if until.is_zero() {
                    continue;
                }
                timeout = timeout.min(until);
            }
            self.socket.set_read_timeout(Some(timeout))?;
            let result = self.socket.read(buf);
            self.sample_due();
            match result {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                other => return other,
            }
        }
    }
}
impl Write for Trial<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.socket
            .set_write_timeout(Some(self.remaining()?.min(DEADLINE)))?;
        self.socket.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

fn run(
    endpoint: &Endpoint,
    session: Session,
    start: Receipt,
    limit: Duration,
    mut report: impl FnMut(&'static str, Fields),
) -> Result<()> {
    let mut stream = Trial {
        socket: &endpoint.socket,
        start: start.instant,
        deadline: start.instant + limit,
        samples: SAMPLE_SECONDS,
        local: match endpoint.socket.local_addr().map(|a| a.ip().to_canonical()) {
            Ok(IpAddr::V4(ip)) => Some(ip),
            _ => None,
        },
        report: &mut report,
    };
    let mut record = 1u32;
    let mut received = start;
    let mut detail = Detail::Success;
    let result = (|| -> Result<()> {
        loop {
            // Record 1 was verified by authenticate. The transfer reader
            // would treat records 3 and up as unsigned JPEG data.
            let Some(reply) = record.checked_add(1) else {
                detail = Detail::RecordLimit;
                return Err("Idle record limit".into());
            };
            let sent = session.send_control(&mut stream, reply, Some(Body::IdleProbe(true)));
            let mut fields = Fields::from([
                ("record".into(), record.into()),
                ("receivedMs".into(), received.time_ms),
                (
                    "elapsedUs".into(),
                    received.instant.duration_since(start.instant).as_micros() as i64,
                ),
                (
                    "replyUs".into(),
                    received.instant.elapsed().as_micros() as i64,
                ),
                ("sent".into(), sent.is_ok().into()),
            ]);
            network(stream.local, &mut fields);
            (stream.report)("idle.Probe", fields);
            sent?;
            record = reply + 1;
            // EOF between records is normal. EOF within one is truncation.
            let mut first = [0];
            if stream.read(&mut first)? == 0 {
                return Ok(());
            }
            let wire = live_protocol::read_frame(&mut first.as_slice().chain(&mut stream))?;
            session.verify(&mut stream, record, &wire)?;
            if frame_kind(&wire)?.0 != 8
                || live_protocol::Frame::decode(wire)?.body != Some(Body::IdleProbe(true))
            {
                detail = Detail::WrongFrame;
                return Err("Expected an idle probe".into());
            }
            received = Receipt::now();
        }
    })();
    if endpoint.stopped.load(Ordering::Acquire) {
        detail = Detail::Stopped;
    } else if let Err(error) = &result
        && detail == Detail::Success
    {
        detail = Detail::classify(error.as_ref());
    }
    let mut fields = Fields::from([
        ("expectedRecord".into(), record.into()),
        (
            "elapsedUs".into(),
            start.instant.elapsed().as_micros() as i64,
        ),
        ("observedMs".into(), crate::delivery::timestamp() as i64),
        ("detail".into(), detail as i64),
    ]);
    network(stream.local, &mut fields);
    (stream.report)("idle.End", fields);
    result
}

// Only address classes and flags leave the process. Absence means unknown.
// Compare the endpoint saved at accept with the current interface list,
// even after shutdown. Never open a socket or trigger network discovery.
fn network(local: Option<Ipv4Addr>, fields: &mut Fields) {
    let Some(ip) = local else { return };
    fields.insert("loopback".into(), ip.is_loopback().into());
    fields.insert("private".into(), ip.is_private().into());
    fields.insert(
        "hotspotGateway".into(),
        (ip == Ipv4Addr::new(172, 20, 10, 1)).into(),
    );
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    {
        let mut head = std::ptr::null_mut();
        // SAFETY: getifaddrs owns this list until freeifaddrs. Only non-null
        // AF_INET addresses are read as sockaddr_in. No references escape.
        unsafe {
            if libc::getifaddrs(&mut head) != 0 {
                return;
            }
            let mut cursor = head;
            fields.insert("addressPresent".into(), 0);
            while let Some(item) = cursor.as_ref() {
                cursor = item.ifa_next;
                let addr = item.ifa_addr;
                if !addr.is_null()
                    && i32::from((*addr).sa_family) == libc::AF_INET
                    && (*addr.cast::<libc::sockaddr_in>())
                        .sin_addr
                        .s_addr
                        .to_ne_bytes()
                        == ip.octets()
                {
                    fields.insert("addressPresent".into(), 1);
                    for (name, flag) in [
                        ("interfaceUp", libc::IFF_UP),
                        ("running", libc::IFF_RUNNING),
                    ] {
                        fields.insert(name.into(), (item.ifa_flags & flag as u32 != 0).into());
                    }
                    break;
                }
            }
            libc::freeifaddrs(head);
        }
    }
}

/// Run one authenticated idle trial on an accepted loopback connection.
pub fn idle_probe_once(
    mut stream: TcpStream,
    key: &[u8; 32],
    report: impl FnMut(&'static str, BTreeMap<String, i64>),
) -> Result<()> {
    if *key == [0; 32] {
        return Err("Invalid transfer pairing".into());
    }
    stream.set_read_timeout(Some(DEADLINE))?;
    stream.set_write_timeout(Some(DEADLINE))?;
    let (session, request) = authenticate(&mut stream, key, Connection::new(None))?;
    if request != Request::IdleProbe {
        return Err("Expected an idle probe".into());
    }
    let endpoint = Endpoint {
        socket: stream,
        stopped: AtomicBool::new(false),
    };
    run(&endpoint, session, Receipt::now(), LIMIT, report)
}

#[cfg(test)]
mod tests {
    use super::super::{Listener, read_offer};
    use super::*;
    use std::net::TcpListener;

    const PROBE: Option<Body> = Some(Body::IdleProbe(true));
    const KEY: [u8; 32] = [7; 32];

    #[test]
    fn first_probe_requires_true_signed_without_advisories() {
        let session = Session::new(&KEY, &[1; 64]);
        for (hello, value, tamper) in [
            (false, true, false),
            (true, true, false),
            (false, false, false),
            (false, true, true),
        ] {
            let mut data = Vec::new();
            if hello {
                live_protocol::send_unknown_advisory(&mut data).unwrap();
            }
            session
                .send_control(&mut data, 1, Some(Body::IdleProbe(value)))
                .unwrap();
            if tamper {
                *data.last_mut().unwrap() ^= 1;
            }
            let result = read_offer(&mut data.as_slice(), &session, Connection::accepted());
            assert_eq!(
                result.ok(),
                (!hello && value && !tamper).then_some(Request::IdleProbe)
            );
        }
    }

    fn reply(camera: &mut TcpStream, session: &Session, record: u32) {
        let wire = live_protocol::read_frame(camera).unwrap();
        assert_eq!(&wire[..], &[0x40, 1]);
        session.verify(camera, record, &wire).unwrap();
    }

    #[test]
    fn schedule_has_no_drift_or_backfilled_observations() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let _camera = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let socket = listener.accept().unwrap().0;
        let mut log = Vec::new();
        let mut capture = |_, fields: Fields| log.push((fields["scheduledSec"], fields["missed"]));
        let mut trial = Trial {
            socket: &socket,
            start: Instant::now(),
            deadline: Instant::now() + LIMIT,
            samples: SAMPLE_SECONDS,
            local: None,
            report: &mut capture,
        };
        for offset in [0, 61, 62, 121, 301, 602, 1201, 1801, 2100] {
            trial.start = Instant::now() - Duration::from_secs(offset);
            trial.sample_due();
        }
        trial.samples = SAMPLE_SECONDS;
        trial.sample_due();
        assert_eq!(
            log,
            [
                (60, 0),
                (120, 0),
                (300, 0),
                (600, 0),
                (1200, 0),
                (1800, 0),
                (1800, 5)
            ]
        );
    }

    #[test]
    fn passive_samples_use_real_elapsed_time_and_mapped_local_address() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST.to_ipv6_mapped(), 0)).unwrap();
        let mut camera =
            TcpStream::connect((Ipv4Addr::LOCALHOST, listener.local_addr().unwrap().port()))
                .unwrap();
        let endpoint = Endpoint {
            socket: listener.accept().unwrap().0,
            stopped: AtomicBool::new(false),
        };
        assert!(endpoint.socket.local_addr().unwrap().is_ipv6());
        let mut log = vec![];
        let session = Session::new(&KEY, &[1; 64]);
        let mut start = Receipt::now();
        start.instant -= Duration::from_millis(59_950);
        // Leave the next tag incomplete across the first scheduled observation.
        let mut data = vec![];
        session.send_control(&mut data, 3, PROBE).unwrap();
        camera.write_all(&data[..data.len() - 1]).unwrap();
        run(
            &endpoint,
            Session::new(&KEY, &[1; 64]),
            start,
            Duration::from_secs(62),
            |event, fields| {
                if event == "idle.Sample" {
                    camera.write_all(&data[data.len() - 1..]).unwrap();
                    camera.shutdown(Shutdown::Write).unwrap();
                }
                log.push((event, fields));
            },
        )
        .unwrap();
        drop(endpoint);
        reply(&mut camera, &session, 2);
        reply(&mut camera, &session, 4);
        assert_eq!(camera.read(&mut [0]).unwrap(), 0);
        assert_eq!(
            log.iter().map(|x| x.0).collect::<Vec<_>>(),
            ["idle.Probe", "idle.Sample", "idle.Probe", "idle.End"]
        );
        assert_eq!(log[1].1["scheduledSec"], 60);
        assert!(log[1].1["elapsedUs"] >= 60_000_000);
        for (_, fields) in log {
            assert_eq!(fields["loopback"], 1);
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            assert_eq!(fields["addressPresent"], 1);
        }
    }

    #[test]
    fn signed_probe_sequence_and_terminal_failures() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let session = || Session::new(&KEY, &[1; 64]);
        for (record, body, expected) in [
            (5, PROBE, Detail::Success),
            (3, PROBE, Detail::BadTag), // replay
            (5, Some(Body::Ready(true)), Detail::WrongFrame),
            (5, Some(Body::IdleProbe(false)), Detail::WrongFrame),
            (5, PROBE, Detail::Eof), // truncated tag
            (5, PROBE, Detail::Timeout),
        ] {
            let mut camera = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            camera
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let endpoint = Endpoint {
                socket: listener.accept().unwrap().0,
                stopped: AtomicBool::new(false),
            };
            session().send_control(&mut camera, 3, PROBE).unwrap();
            let mut data = Vec::new();
            session().send_control(&mut data, record, body).unwrap();
            if matches!(expected, Detail::Eof | Detail::Timeout) {
                data.pop();
            }
            camera.write_all(&data).unwrap();
            if expected != Detail::Timeout {
                camera.shutdown(Shutdown::Write).unwrap();
            }
            let mut log = vec![];
            let result = run(
                &endpoint,
                session(),
                Receipt::now(),
                Duration::from_millis(250),
                |name, fields| log.push((name, fields)),
            );
            drop(endpoint);
            assert_eq!(result.is_ok(), expected == Detail::Success);
            let (name, end) = log.pop().unwrap();
            assert_eq!(name, "idle.End");
            assert_eq!(end["detail"], expected as i64);
            let replies = if expected == Detail::Success { 3 } else { 2 };
            assert_eq!(log.len(), replies);
            for (i, (event, fields)) in log.iter().enumerate() {
                assert_eq!(*event, "idle.Probe");
                assert_eq!(fields["record"], (i * 2 + 1) as i64);
                assert_eq!(fields["loopback"], 1);
                #[cfg(any(target_vendor = "apple", target_os = "linux"))]
                assert_eq!(fields["interfaceUp"], 1);
                assert!(fields["receivedMs"] > 0 && fields["elapsedUs"] <= end["elapsedUs"]);
                reply(&mut camera, &session(), (i * 2 + 2) as u32);
            }
            assert_eq!(camera.read(&mut [0]).unwrap(), 0);
        }
    }

    extern "C" fn refresh(
        _: *mut std::ffi::c_void,
        _: *const u8,
        _: usize,
        _: *mut crate::Publication,
    ) -> bool {
        true
    }

    #[test]
    fn silent_listener_replaces_only_after_authentication_and_stops_on_drop() {
        let folder = std::env::temp_dir().join(format!("idle-probe-{}", std::process::id()));
        let listener = Listener {
            socket: TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap(),
            camera: "test".into(),
            key: &KEY,
            folder: &folder,
            trace: None,
            probe: Default::default(),
            push: Default::default(),
        };
        let shell = crate::Shell {
            context: std::ptr::null_mut(),
            callback: refresh,
            core: &crate::Transfers::default(),
            canceled: &AtomicBool::new(false),
        };
        let connect = |valid| {
            let mut camera = TcpStream::connect(listener.socket.local_addr().unwrap()).unwrap();
            camera
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            thread::scope(|scope| {
                let peer = scope.spawn(move || {
                    let mut salt = [1; 64];
                    camera.write_all(&salt[..32]).unwrap();
                    camera.read_exact(&mut salt[32..]).unwrap();
                    let session = Session::new(&KEY, &salt);
                    assert_eq!(session.read(&mut camera, 0, |_| {}).unwrap(), None);
                    session
                        .send_control(&mut camera, if valid { 1 } else { 3 }, PROBE)
                        .unwrap();
                    if valid {
                        reply(&mut camera, &session, 2);
                    } else {
                        assert_eq!(camera.read(&mut [0]).unwrap(), 0);
                    }
                    (camera, session)
                });
                listener.accept(&shell).unwrap();
                peer.join().unwrap()
            })
        };
        let (mut first, session) = connect(true);
        assert!(listener.push.borrow().is_none());
        first
            .set_read_timeout(Some(Duration::from_millis(60)))
            .unwrap();
        assert!(matches!(
            first.read(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ));
        first
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        connect(false);
        session.send_control(&mut first, 3, PROBE).unwrap();
        reply(&mut first, &session, 4);
        let (mut second, _) = connect(true);
        assert_eq!(first.read(&mut [0]).unwrap(), 0);
        drop(listener);
        assert_eq!(second.read(&mut [0]).unwrap(), 0);
        let monitor = shell.core.monitor();
        assert!(
            monitor
                .signals
                .iter()
                .any(|d| d.event == "idle.Probe" && d.fields["record"] == 3)
        );
        assert!(
            monitor
                .signals
                .iter()
                .any(|d| d.event == "idle.End" && d.fields["detail"] == Detail::Stopped as i64)
        );
        assert!(monitor.view.current.is_none() && monitor.view.peer.is_none());
        assert!(!folder.exists());
    }
}
