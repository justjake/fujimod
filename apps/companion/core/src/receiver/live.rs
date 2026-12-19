//! One JPEG, idle Sync session or RAM benchmark per connection. Only control records carry HMAC tags.
//! One HMAC key covers both directions, with disjoint record numbers.
//! Record 0 proves the phone knows the pairing secret before the camera sends metadata.
//! 1 is metadata, 2 is the decision, 3.. are chunks, and MAX is the receipt.
//! See companion.proto for framing and authentication.
#[path = "benchmark.rs"]
mod benchmark;
#[path = "cleanup.rs"]
mod cleanup;
#[path = "diagnostics.rs"]
mod diagnostics;
#[path = "idle_probe.rs"]
mod idle_probe;
pub use idle_probe::idle_probe_once;
#[path = "live_protocol.rs"]
mod live_protocol;
use super::{DEADLINE, Options, Result};
use crate::{Event, Shell, stage::Inbox};
use diagnostics::{Connection, Detail, Stage};
use fujimod_fuji_wireless::{
    Photo,
    import::{Destination, Progress},
};
use fujimod_photo_metadata::CaptureTime;
use futures_lite::future::block_on;
use live_protocol::{Body, CHUNK, Decision, Session};
use prost::Message;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc,
        mpsc::{SyncSender, sync_channel},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Accepted,
    Authenticated,
    FirstChunk,
    LastChunk,
    Published,
    Recorded,
    Duplicate,
    Replied,
}

// Only fixed event names, connection numbers and elapsed times cross this boundary.
// A missing or full diagnostic file must never fail a transfer.
struct Trace {
    file: std::fs::File,
    start: Instant,
    sequence: std::cell::Cell<u64>,
}

impl Trace {
    const LIMIT: u64 = 256 * 1024;

    fn open(folder: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join("delivery.trace"))?;
        let header = b"connection elapsed_us event\n";
        if file.metadata()?.len() + header.len() as u64 > Self::LIMIT {
            return Err(io::Error::other("Delivery trace full"));
        }
        file.write_all(header)?;
        Ok(Self {
            file,
            start: Instant::now(),
            sequence: std::cell::Cell::new(0),
        })
    }

    fn record(&self, step: Step) {
        if step == Step::Accepted {
            self.sequence.set(self.sequence.get() + 1);
        }
        let line = format!(
            "{} {} {step:?}\n",
            self.sequence.get(),
            self.start.elapsed().as_micros()
        );
        if let Ok(metadata) = self.file.metadata()
            && metadata.len() + line.len() as u64 <= Self::LIMIT
        {
            let _ = (&self.file).write_all(line.as_bytes());
        }
    }
}

const PORT: u16 = 55743;
pub(super) struct Listener<'a> {
    socket: TcpListener,
    camera: String,
    key: &'a [u8; 32],
    folder: &'a Path,
    trace: Option<Trace>,
    probe: std::cell::RefCell<Option<idle_probe::Worker>>,
    push: std::cell::RefCell<Option<Arc<SyncSender<()>>>>,
}

impl<'a> Listener<'a> {
    pub(super) fn bind(opts: &'a Options, core: Option<&crate::Transfers>) -> Result<Option<Self>> {
        let Some(key) = &opts.live_key else {
            return Ok(None);
        };
        if key == &[0; 32] {
            Connection::listener(core).emit(Stage::Bind, Detail::InvalidPairing, 0);
            return Err("Invalid transfer pairing".into());
        }
        let endpoint = match opts.loopback_port {
            Some(port) => (Ipv4Addr::LOCALHOST, port),
            None => (Ipv4Addr::UNSPECIFIED, PORT),
        };
        let socket = TcpListener::bind(endpoint)
            .inspect_err(|e| Connection::listener(core).error(Stage::Bind, e, 0))?;
        socket
            .set_nonblocking(true)
            .inspect_err(|e| Connection::listener(core).error(Stage::Bind, e, 0))?;
        Ok(Some(Self {
            socket,
            camera: crate::pairing::identity(key),
            key,
            folder: &opts.folder,
            probe: Default::default(),
            push: Default::default(),
            trace: opts.trace.then(|| Trace::open(&opts.folder).ok()).flatten(),
        }))
    }

    pub(super) fn stop_probe(&self, shell: &Shell) {
        if let Some(mut worker) = self.probe.take() {
            worker.stop();
            worker.report(shell);
        }
    }

    pub(super) fn wait_and_accept(
        &self,
        shell: &Shell,
        #[cfg(unix)] wake: Option<&std::os::unix::net::UnixStream>,
    ) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let input = |fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let mut descriptors = [
                input(self.socket.as_raw_fd()),
                input(wake.map_or(-1, AsRawFd::as_raw_fd)),
            ];
            // A stop wakes the second descriptor without a timer or TCP traffic.
            // Recheck phone-initiated Review even when PC discovery is unavailable.
            let timeout = 1000;
            // SAFETY: both descriptors are borrowed for the duration of this call.
            if unsafe { libc::poll(descriptors.as_mut_ptr(), 2, timeout) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    return Ok(());
                }
                Connection::listener(Some(shell.core)).error(Stage::Poll, &error, 0);
                return Err(error.into());
            }
        }
        #[cfg(not(unix))]
        std::thread::sleep(Duration::from_millis(250));
        if shell.stopped() {
            return Ok(());
        }
        self.accept(shell)
    }

    // Serial with stock imports. Neither path can replace the other's incoming.part.
    pub(super) fn accept(&self, shell: &Shell) -> Result<()> {
        self.accept_traced(shell, |step| {
            if let Some(trace) = &self.trace {
                trace.record(step);
            }
        })
    }

    fn accept_traced(&self, shell: &Shell, mut trace: impl FnMut(Step)) -> Result<()> {
        if let Some(worker) = self.probe.borrow().as_ref() {
            worker.report(shell);
        }
        let (mut stream, remote) = match self.socket.accept() {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) => {
                Connection::listener(Some(shell.core)).error(Stage::Accept, &e, 0);
                return Err(e.into());
            }
        };
        shell.core.monitor().activate(&self.camera);
        let notify = || shell.refresh();
        let conn = Connection::new(Some(shell.core)).notify(&notify);
        shell.refresh();
        trace(Step::Accepted);
        conn.run(Stage::ConfigureSocket, || {
            stream.set_nonblocking(false)?;
            stream.set_read_timeout(Some(Duration::from_secs(3)))?;
            Ok(stream.set_write_timeout(Some(DEADLINE))?)
        })?;
        // A failed handshake can update diagnostics only.
        let Ok((session, request)) = authenticate(&mut stream, self.key, conn) else {
            shell.refresh();
            return Ok(());
        };
        // Only a valid request can replace a silent session.
        let received = idle_probe::Receipt::now();
        self.push.take();
        self.stop_probe(shell);
        if !matches!(request, Request::IdleProbe(_))
            && let std::net::IpAddr::V4(ip) = remote.ip().to_canonical()
        {
            shell.core.monitor().authenticated(ip);
            shell.refresh();
        }
        let offer = match request {
            Request::IdleProbe(contact) => {
                shell
                    .core
                    .monitor()
                    .begin_probe(conn.id(), received.time_ms, contact.seconds);
                shell.refresh();
                if !shell.stopped() {
                    self.probe.replace(Some(idle_probe::Worker::start(
                        stream,
                        session,
                        received,
                        conn.id(),
                        self.camera.clone(),
                        contact,
                    )?));
                }
                return Ok(());
            }
            Request::Ready => {
                if !shell.stopped() {
                    self.push
                        .replace(start_push(stream, session, shell.core, &self.camera)?);
                }
                return Ok(());
            }
            Request::Benchmark(size) => {
                // Keep this connection completely outside the photo state machine,
                // including on failure. The benchmark reports its own outcome.
                let _ = benchmark::run(&mut stream, &session, size, conn, || shell.stopped());
                shell.refresh();
                return Ok(());
            }
            Request::Photo(offer) => offer,
        };
        let token = <[u8; 16]>::try_from(&offer.erase_token[..]).ok();
        let Ok((photo, depth)) = validate_photo(offer, conn) else {
            shell.refresh();
            return Ok(());
        };
        trace(Step::Authenticated);
        shell.core.monitor().live_offer(
            crate::stage::id(&self.camera, &photo),
            &photo.filename,
            photo.size,
            depth.into(),
            Instant::now(),
        );
        conn.run(Stage::ConfigureTransfer, || {
            Ok(stream.set_read_timeout(Some(DEADLINE))?)
        })
        .inspect_err(|_| shell.core.monitor().interrupted())?;
        shell.event(Event::Connecting(self.camera.clone()));
        let mut inbox = conn
            .run(Stage::OpenInbox, || Ok(Inbox::new(self.folder, shell)?))
            .inspect_err(|_| shell.core.monitor().interrupted())?;
        let status = block_on(receive(
            &mut stream,
            &session,
            token,
            depth,
            &self.camera,
            photo,
            &mut inbox,
            shell,
            conn,
            &mut trace,
        ))
        .inspect_err(|_| shell.core.monitor().interrupted())?;
        shell.event(Event::Finished(status));
        Ok(())
    }
}

impl Connection<'_> {
    fn run<T>(self, stage: Stage, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        self.start(stage);
        let result = operation().inspect_err(|e| self.error(stage, e.as_ref(), 0))?;
        self.ok(stage);
        Ok(result)
    }
}

#[derive(Debug, PartialEq)]
enum Request {
    Ready,
    IdleProbe(idle_probe::Contact),
    Photo(live_protocol::Offer),
    Benchmark(u32),
}

const FIRST_PUSH: u32 = 0x8000_0000;

// Only the listener owns a strong sender. Stopping it releases a silent
// connection. The one-slot channel carries wakeups, never coordinates.
// Neither the sample callback nor the photo listener waits on socket writes.
fn start_push(
    mut stream: TcpStream,
    session: Session,
    core: &crate::Transfers,
    camera: &str,
) -> Result<Option<Arc<SyncSender<()>>>> {
    let active = core.sync_location.clone();
    let (tx, rx) = sync_channel(1);
    let tx = Arc::new(tx);
    let owner = Arc::downgrade(&tx);
    {
        let mut state = active.lock().unwrap();
        let Some(sync) = state.as_mut().filter(|sync| sync.camera == camera) else {
            drop(state);
            session.send_control(&mut stream, FIRST_PUSH, None)?;
            return Ok(None);
        };
        sync.wake = owner.clone();
    }
    // Deliver a still-fresh fix immediately when the camera comes online.
    let _ = tx.try_send(());
    std::thread::Builder::new()
        .name("sync-location".into())
        .spawn(move || {
            let mut last = None;
            let mut record = FIRST_PUSH;
            while rx.recv().is_ok() && owner.strong_count() != 0 && record != u32::MAX {
                let current = {
                    let state = active.lock().unwrap();
                    state
                        .as_ref()
                        .filter(|sync| sync.wake.ptr_eq(&owner))
                        .map(|sync| sync.current())
                };
                let Some(fix) = current else {
                    let _ = session.send_control(&mut stream, record, None);
                    break;
                };
                let Some((time, fix)) = fix else { continue };
                if last == Some(time) {
                    continue;
                }
                let body = Body::Location(fix.as_str().to_owned().into());
                if session
                    .send_control(&mut stream, record, Some(body))
                    .is_err()
                {
                    break;
                }
                last = Some(time);
                record += 1;
            }
        })?;
    Ok(Some(tx))
}

fn authenticate(
    stream: &mut (impl Read + Write),
    key: &[u8; 32],
    conn: Connection<'_>,
) -> Result<(Session, Request)> {
    let mut challenges = [0; 64];
    conn.run(Stage::ReadNonce, || {
        Ok(stream.read_exact(&mut challenges[..32])?)
    })?;
    conn.start(Stage::GenerateNonce);
    getrandom::fill(&mut challenges[32..]).map_err(|_| {
        conn.emit(Stage::GenerateNonce, Detail::Entropy, 0);
        "No transfer entropy"
    })?;
    conn.ok(Stage::GenerateNonce);
    let session = Session::new(key, &challenges);
    conn.run(Stage::SendProof, || {
        let mut response = challenges[32..].to_vec();
        session.send(&mut response, 0, None)?;
        Ok(stream.write_all(&response)?)
    })?;
    let request = read_offer(stream, &session, conn)?;
    Ok((session, request))
}

fn validate_photo(offer: live_protocol::Offer, conn: Connection<'_>) -> Result<(Photo, u8)> {
    conn.start(Stage::ValidateMetadata);
    let (photo, depth) = validate(offer)
        .inspect_err(|_| conn.emit(Stage::ValidateMetadata, Detail::InvalidMetadata, 0))?;
    conn.ok(Stage::ValidateMetadata);
    conn.emit(Stage::Authenticated, Detail::Success, photo.size);
    Ok((photo, depth))
}

// Inspect only outer protobuf keys to distinguish untagged reports. Never
// decode offer metadata or re-encode the authenticated payload before MAC.
fn frame_kind(mut bytes: &[u8]) -> Result<(u32, &[u8])> {
    use prost::encoding::{decode_key, skip_field};
    let mut kind = 0;
    let mut value = &[][..];
    while !bytes.is_empty() {
        let (field, wire) = decode_key(&mut bytes)?;
        if (1..=8).contains(&field) {
            if kind != 0 && (kind != field || field >= 5) {
                return Ok((0, &[]));
            }
            kind = field;
            value = bytes;
        }
        skip_field(wire, field, &mut bytes, Default::default())?;
    }
    Ok((kind, value))
}

fn read_offer(stream: &mut impl Read, session: &Session, conn: Connection<'_>) -> Result<Request> {
    const LIMIT: u32 = 4;
    let mut count = 0;
    let mut hello_depth = None;
    loop {
        conn.start(Stage::ReadOffer);
        let wire = live_protocol::read_frame(stream)
            .inspect_err(|e| conn.error(Stage::ReadOffer, e.as_ref(), 0))?;
        let (kind, mut value) =
            frame_kind(&wire).inspect_err(|e| conn.error(Stage::ReadOffer, e.as_ref(), 0))?;
        match kind {
            2 => {
                if count == LIMIT {
                    conn.emit(Stage::ReadOffer, Detail::TooManyAdvisories, 0);
                    return Err("Too many REC advisories".into());
                }
                let frame = live_protocol::Frame::decode(wire)
                    .inspect_err(|e| conn.error(Stage::ReadOffer, e, 0))?;
                if let Some(Body::Advisory(a)) = frame.body {
                    count += 1;
                    hello_depth = a.depth;
                    conn.emit(Stage::Advisory, Detail::Success, count);
                    conn.report(&a);
                    continue;
                }
            }
            3 | 5 | 7 | 8 => {
                conn.ok(Stage::ReadOffer);
                conn.run(Stage::VerifyOffer, || session.verify(stream, 1, &wire))?;
                // Prost narrows a uint32 varint modulo 2^32. Reject a wider
                // signed count before it can wrap into an allowed size.
                if kind == 5 {
                    let size = prost::encoding::decode_varint(&mut value)
                        .inspect_err(|e| conn.error(Stage::ReadOffer, e, 0))?;
                    if size > u32::MAX as u64 {
                        conn.emit(Stage::ReadOffer, Detail::Oversized, 0);
                        return Err(live_protocol::WireError::Oversized.into());
                    }
                }
                let frame = live_protocol::Frame::decode(wire)
                    .inspect_err(|e| conn.error(Stage::ReadOffer, e, 0))?;
                match frame.body {
                    Some(Body::IdleProbe(true)) if count == 0 => {
                        return Ok(Request::IdleProbe(idle_probe::Contact::decode(&frame)?));
                    }
                    Some(Body::Ready(true)) if count == 0 => return Ok(Request::Ready),
                    Some(Body::Offer(offer)) => return Ok(Request::Photo(offer)),
                    Some(Body::BenchmarkBytes(size)) => {
                        benchmark::validate(conn, count, hello_depth, size)?;
                        conn.emit(Stage::Authenticated, Detail::Success, size);
                        return Ok(Request::Benchmark(size));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        conn.emit(Stage::ReadOffer, Detail::WrongFrame, 0);
        return Err("Expected REC offer".into());
    }
}

#[cfg(target_os = "macos")]
pub fn benchmark_once(mut stream: std::net::TcpStream, key: &[u8; 32]) -> Result<(u32, Duration)> {
    if *key == [0; 32] {
        return Err("Invalid transfer pairing".into());
    }
    stream.set_read_timeout(Some(DEADLINE))?;
    stream.set_write_timeout(Some(DEADLINE))?;
    let conn = Connection::new(None);
    let (session, request) = authenticate(&mut stream, key, conn)?;
    let Request::Benchmark(size) = request else {
        return Err("Expected a benchmark request".into());
    };
    let elapsed = benchmark::run(&mut stream, &session, size, conn, || false)?;
    Ok((size, elapsed))
}

fn validate(offer: live_protocol::Offer) -> Result<(Photo, u8)> {
    let live_protocol::Offer {
        filename,
        capture_date,
        size,
        depth,
        ..
    } = offer;
    if !(1..=64).contains(&depth)
        || !(4..=64 * 1024 * 1024).contains(&size)
        || filename.len() != 12
        || !filename.ends_with(".JPG")
        || !filename.as_bytes()[..8]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        || capture_date.len() != 15
        || !capture_date.is_ascii()
    {
        return Err("Invalid REC file".into());
    }
    CaptureTime::parse_ptp(&capture_date)?;
    Ok((
        Photo {
            filename,
            capture_date,
            size,
        },
        depth as u8,
    ))
}

async fn receive(
    stream: &mut (impl Read + Write),
    session: &Session,
    token: Option<[u8; 16]>,
    mut depth: u8,
    camera: &str,
    photo: Photo,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    conn: Connection<'_>,
    trace: &mut impl FnMut(Step),
) -> Result<Progress> {
    let mut status = Progress {
        offered: 1,
        ..Progress::default()
    };
    if shell.stopped() {
        conn.emit(Stage::ReadTransfer, Detail::Stopped, status.bytes);
        return Err("Stopped".into());
    }
    inbox.begin_sync();
    if inbox.saved(camera, &photo) {
        conn.ok(Stage::Duplicate);
        trace(Step::Duplicate);
        conn.run(Stage::SendStored, || {
            session.send(stream, 2, Some(Body::Decision(Decision::Stored as i32)))
        })?;
        conn.ok(Stage::Replied);
        trace(Step::Replied);
        shell.core.monitor().acknowledged(true);
        return Ok(status);
    }
    // Restart incomplete files from zero on each connection.
    conn.start(Stage::Resume);
    inbox
        .resume(camera, &photo)
        .await
        .inspect_err(|e| conn.error(Stage::Resume, e, 0))?;
    conn.ok(Stage::Resume);
    status.total = 1;
    status.size = photo.size;
    conn.run(Stage::SendWant, || {
        session.send(stream, 2, Some(Body::Decision(Decision::Want as i32)))
    })?;
    use sha2::{Digest, Sha256};
    let mut hash = token.map(|_| Sha256::new());
    let mut record = 3u32;
    let mut paused = false;
    let mut progress_at = std::time::Instant::now();
    conn.start(Stage::ReadTransfer);
    while status.bytes < photo.size {
        if shell.stopped() {
            conn.emit(Stage::ReadTransfer, Detail::Stopped, status.bytes);
            return Err("Stopped".into());
        }
        if record == u32::MAX {
            conn.emit(Stage::ReadTransfer, Detail::RecordLimit, status.bytes);
            return Err("Too many REC messages".into());
        }
        let message = session
            .read(stream, record, |count| {
                let received = status.bytes + count as u32;
                if received < photo.size
                    && progress_at.elapsed() >= crate::transfer::PROGRESS_INTERVAL
                {
                    progress_at = Instant::now();
                    shell
                        .core
                        .monitor()
                        .progress(received, depth.into(), progress_at);
                    shell.event(Event::Transfer(Progress {
                        bytes: received,
                        ..status
                    }));
                }
            })
            .inspect_err(|e| conn.error(Stage::ReadTransfer, e.as_ref(), status.bytes))?;
        record += 1;
        let bytes = match message {
            Some(Body::Jpeg(bytes))
                if (1..=CHUNK).contains(&bytes.len())
                    && bytes.len() <= (photo.size - status.bytes) as usize =>
            {
                bytes
            }
            Some(Body::Advisory(update)) => {
                if let Some(count) = update.depth {
                    if !(1..=64).contains(&count) {
                        conn.emit(Stage::ReadTransfer, Detail::InvalidDepth, status.bytes);
                        return Err("Invalid REC queue depth".into());
                    }
                    depth = count as u8;
                }
                if let Some(value) = update.paused {
                    paused = value;
                }
                if update.depth.is_some() || update.paused.is_some() {
                    shell.core.monitor().advisory(
                        depth.into(),
                        paused,
                        status.bytes,
                        Instant::now(),
                    );
                    shell.refresh();
                }
                continue;
            }
            other => {
                conn.emit(
                    Stage::ReadTransfer,
                    if matches!(other, Some(Body::Jpeg(_))) {
                        Detail::InvalidChunk
                    } else {
                        Detail::WrongFrame
                    },
                    status.bytes,
                );
                return Err("Invalid REC frame".into());
            }
        };
        let size = bytes.len();
        // The JPEG signature can span multiple one-byte records.
        let signature = [0xff, 0xd8, 0xff];
        if let Some(prefix) = signature.get(status.bytes as usize..) {
            let n = prefix.len().min(size);
            if bytes[..n] != prefix[..n] {
                conn.emit(Stage::ReadTransfer, Detail::InvalidJPEG, status.bytes);
                return Err("Invalid REC JPEG".into());
            }
        }
        if status.bytes == 0 {
            conn.emit(
                Stage::FirstChunk,
                Detail::Success,
                status.bytes + size as u32,
            );
            trace(Step::FirstChunk);
        }
        if status.bytes + size as u32 == photo.size {
            conn.emit(
                Stage::LastChunk,
                Detail::Success,
                status.bytes + size as u32,
            );
            trace(Step::LastChunk);
        }
        if let Some(hash) = &mut hash {
            hash.update(&bytes);
        }
        inbox
            .write(status.bytes, &bytes)
            .await
            .inspect_err(|e| conn.error(Stage::WriteChunk, e, status.bytes))?;
        status.bytes += size as u32;
        if status.bytes == size as u32
            || progress_at.elapsed() >= crate::transfer::PROGRESS_INTERVAL
            || status.bytes == photo.size
        {
            progress_at = std::time::Instant::now();
            shell
                .core
                .monitor()
                .progress(status.bytes, depth.into(), progress_at);
            shell.event(Event::Transfer(status));
        }
    }
    conn.ok(Stage::ReadTransfer);
    use crate::stage::Finish;
    let mut stage = Stage::FinalizeFile;
    conn.start(stage);
    let mut failure = Detail::Storage;
    inbox
        .finish(camera, &photo, |event| match event {
            Finish::Photos => {
                conn.ok(stage);
                stage = Stage::Photos;
                conn.start(stage);
                failure = Detail::PhotosFailed;
            }
            Finish::MissingPreparation => failure = Detail::MissingPreparation,
            Finish::Published => {
                conn.ok(Stage::Published);
                trace(Step::Published);
                stage = Stage::RecordReceipt;
                conn.start(stage);
                failure = Detail::Storage;
            }
        })
        .inspect_err(|_| {
            conn.emit(
                stage,
                if shell.stopped() {
                    Detail::Stopped
                } else {
                    failure
                },
                status.bytes,
            )
        })?;
    conn.ok(Stage::Recorded);
    trace(Step::Recorded);
    status.saved = 1;
    // STORED alone never authorizes deletion. Only a new PhotoKit commit
    // with a fresh token can request a short, interactive confirmation.
    let review = match (token, hash, inbox.last_asset_id()) {
        (Some(token), Some(hash), Some(asset)) => {
            shell
                .core
                .cleanup
                .record(inbox.run_id(), asset, token, hash.finalize().into())
                && depth == 1
                && !shell.stopped()
        }
        _ => false,
    };
    let receipt = if review {
        Decision::StoredReview
    } else {
        Decision::Stored
    };
    // A lost reply is harmless. The next offer gets STORED without a file body.
    if conn
        .run(Stage::SendReceipt, || {
            session.send(stream, u32::MAX, Some(Body::Decision(receipt as i32)))
        })
        .is_ok()
    {
        conn.ok(Stage::Replied);
        trace(Step::Replied);
        shell.core.monitor().acknowledged(false);
        if review {
            shell.refresh();
            cleanup::review(stream, session, inbox.run_id(), camera.to_owned(), shell);
        }
    } else {
        shell.core.monitor().interrupted();
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Publication, Transfers, stage};
    use std::{ffi::c_void, fs, net::TcpStream, sync::atomic::AtomicBool, thread};

    fn last_event() -> (Stage, Detail, u32) {
        diagnostics::EVENTS.with_borrow(|log| {
            let &(_, stage, detail, value) = log.last().unwrap();
            (stage, detail, value)
        })
    }

    #[test]
    #[ignore = "requires an external protocol peer and exclusive use of the camera port"]
    fn cross_peer() {
        let folder = std::env::temp_dir().join(format!("rec-peer-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let mut sink = Sink {
            allow: true,
            photos: vec![],
            folder: folder.clone(),
        };
        let key = std::env::var("VIRTUAL")
            .ok()
            .map(|path| fs::read(path).unwrap())
            .unwrap_or(vec![7; 32]);
        let listener = Listener {
            socket: TcpListener::bind((Ipv4Addr::LOCALHOST, 55743)).unwrap(),
            camera: "X70".into(),
            key: key.as_slice().try_into().unwrap(),
            folder: &folder,
            trace: None,
            probe: Default::default(),
            push: Default::default(),
        };
        let mut image = vec![0x5a; CHUNK * 35 + 13];
        image[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        image[CHUNK * 35 + 11..].copy_from_slice(&[0xff, 0xd9]);
        for attempt in 0..if key == vec![7; 32] { 2 } else { 1 } {
            sink.allow = attempt != 3;
            let shell = Shell {
                context: std::ptr::from_mut(&mut sink).cast(),
                callback: publish,
                core: &Transfers::default(),
                canceled: &AtomicBool::new(false),
            };

            if key != vec![7; 32] {
                println!("waiting on loopback");
                listener.accept(&shell).unwrap();
                fs::write(std::env::var("PEER_OUTPUT").unwrap(), &sink.photos[0]).unwrap();
            } else {
                fs::write(folder.join("pair"), [7; 36]).unwrap();
                fs::write(folder.join("image"), &image).unwrap();
                // Exercise both a signed refusal and a fresh position on
                // the real listener before accepting any JPEG bytes.
                use crate::{
                    connection::Fix,
                    geolocation::{GeoMode, Geolocation},
                };
                let mut geo = Geolocation::default();
                geo.select(
                    if attempt == 0 {
                        GeoMode::Record
                    } else {
                        GeoMode::Push
                    },
                    shell.core,
                    Some(&listener.camera),
                );
                geo.permission(true, shell.core);
                geo.sample(
                    Fix {
                        time: time::OffsetDateTime::now_utc().unix_timestamp() as f64
                            - 978_307_201.,
                        latitude: -45.5,
                        longitude: 90.25,
                        accuracy: 100.,
                    },
                    shell.core,
                );
                let probe = std::process::Command::new(std::env::var("PEER").unwrap())
                    .arg(folder.join("pair"))
                    .arg("location")
                    .arg(r"DCIM\100_FUJI\DSCF0001.JPG")
                    .arg(if attempt == 0 { "-" } else { "two" })
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                    .unwrap();
                listener.accept(&shell).unwrap();
                if attempt == 0 {
                    let result = probe.wait_with_output().unwrap();
                    assert_eq!(result.status.code(), Some(1));
                    assert!(result.stdout.is_empty());
                } else {
                    use std::io::{BufRead, BufReader};
                    let mut probe = probe;
                    let mut fixes = BufReader::new(probe.stdout.take().unwrap()).lines();
                    assert!(
                        fixes
                            .next()
                            .unwrap()
                            .unwrap()
                            .starts_with("4530.000000,S 09015.000000,E ")
                    );
                    geo.sample(
                        Fix {
                            time: time::OffsetDateTime::now_utc().unix_timestamp() as f64
                                - 978_307_200.,
                            latitude: 46.,
                            longitude: 90.25,
                            accuracy: 100.,
                        },
                        shell.core,
                    );
                    assert!(
                        fixes
                            .next()
                            .unwrap()
                            .unwrap()
                            .starts_with("4600.000000,N 09015.000000,E ")
                    );
                    assert_eq!(probe.wait().unwrap().code(), Some(3));
                }
                assert_eq!(sink.photos.len(), attempt);
                let child = std::process::Command::new(std::env::var("PEER").unwrap())
                    .arg(folder.join("pair"))
                    .arg(folder.join("image"))
                    .arg(r"DCIM\100_FUJI\DSCF0001.JPG")
                    .arg("20261212T111213")
                    .spawn()
                    .unwrap();
                listener.accept(&shell).unwrap();
                assert!(child.wait_with_output().unwrap().status.success());
                assert_eq!(sink.photos, [image.clone()]);
            }
        }
        fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn nonce_and_proof_failures_are_distinct() {
        struct Broken(Option<io::ErrorKind>);
        impl Read for Broken {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                if let Some(kind) = self.0 {
                    return Err(kind.into());
                }
                b.fill(1);
                Ok(b.len())
            }
        }
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        for (kind, detail) in [
            (io::ErrorKind::WouldBlock, Detail::Timeout),
            (io::ErrorKind::TimedOut, Detail::Timeout),
            (io::ErrorKind::UnexpectedEof, Detail::Eof),
            (io::ErrorKind::ConnectionReset, Detail::IO),
        ] {
            assert!(
                authenticate(&mut Broken(Some(kind)), &[1; 32], Connection::accepted()).is_err()
            );
            assert_eq!(last_event(), (Stage::ReadNonce, detail, 0));
        }
        assert!(authenticate(&mut Broken(None), &[1; 32], Connection::accepted()).is_err());
        assert_eq!(last_event(), (Stage::SendProof, Detail::IO, 0));
    }

    #[test]
    fn bounded_unverified_reports_and_exact_offer_bytes() {
        use hmac::{Hmac, Mac};
        let session = Session::new(&[1; 32], &[2; 64]);
        // Unknown field 99 precedes a noncanonical offer (explicit zero depth).
        let raw = [0x98, 6, 1, 0x1a, 2, 0x20, 0];
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&[1; 32]).unwrap();
        mac.update(b"Fujimod REC");
        mac.update(&[2; 64]);
        mac.update(&1u32.to_be_bytes());
        mac.update(&raw);
        let mut tagged = vec![raw.len() as u8];
        tagged.extend(raw);
        tagged.extend(&mac.finalize().into_bytes()[..16]);
        // Includes paused and unknown field 99.
        let report = [
            17, 18, 15, 8, 9, 16, 1, 24, 8, 32, 7, 40, 6, 48, 5, 0x98, 6, 1,
        ];
        for n in 0..=5 {
            let conn = Connection::accepted();
            let mut wire = report.repeat(n);
            wire.extend_from_slice(&tagged);
            let mut input = wire.as_slice();
            let result = read_offer(&mut input, &session, conn);
            if n == 5 {
                assert!(result.is_err());
                assert_eq!(
                    last_event(),
                    (Stage::ReadOffer, Detail::TooManyAdvisories, 0)
                );
                assert_eq!(input, tagged);
            } else {
                assert_eq!(
                    result.unwrap(),
                    Request::Photo(live_protocol::Offer::default())
                );
                assert!(input.is_empty());
            }
            let id = diagnostics::EVENTS.with_borrow(|log| log.last().unwrap().0);
            let reports = diagnostics::REPORTS.take();
            assert_eq!(reports, vec![[id, 9, 8, 7, 6, 5]; n.min(4)]);
        }
        tagged.pop();
        assert!(read_offer(&mut tagged.as_slice(), &session, Connection::accepted()).is_err());
        assert_eq!(last_event(), (Stage::VerifyOffer, Detail::Eof, 0));
    }

    #[test]
    fn publication_and_receipt_failures_keep_their_stage() {
        struct Peer {
            input: io::Cursor<Vec<u8>>,
            sent_want: bool,
        }
        impl Read for Peer {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                self.input.read(bytes)
            }
        }
        impl Write for Peer {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.sent_want {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                self.sent_want = true;
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        extern "C" fn no_preparation(
            _: *mut c_void,
            _: *const u8,
            _: usize,
            _: *mut Publication,
        ) -> bool {
            true
        }
        for case in 0..3 {
            let folder =
                std::env::temp_dir().join(format!("rec-receipt-{}-{case}", std::process::id()));
            fs::create_dir(&folder).unwrap();
            let mut sink = Sink {
                allow: true,
                photos: vec![],
                folder: folder.clone(),
            };
            let shell = Shell {
                context: std::ptr::from_mut(&mut sink).cast(),
                callback: if case == 0 { no_preparation } else { publish },
                core: &Transfers::default(),
                canceled: &AtomicBool::new(false),
            };
            let photo = Photo {
                filename: "DSCF0001.JPG".into(),
                capture_date: "20261212T111213".into(),
                size: 4,
            };
            if case == 1 {
                // A directory at the destination forces the journal rename to fail.
                fs::create_dir(folder.join(format!("{}.saved", stage::id("X70", &photo)))).unwrap();
            }
            let session = Session::new(&[1; 32], &[2; 64]);
            let mut wire = Vec::new();
            session
                .send(
                    &mut wire,
                    3,
                    Some(Body::Jpeg(vec![255, 216, 255, 217].into())),
                )
                .unwrap();
            let mut peer = Peer {
                input: io::Cursor::new(wire),
                sent_want: false,
            };
            let mut inbox = Inbox::new(&folder, &shell).unwrap();
            let result = block_on(receive(
                &mut peer,
                &session,
                None,
                1,
                "X70",
                photo,
                &mut inbox,
                &shell,
                Connection::accepted(),
                &mut |_| {},
            ));
            drop(inbox);
            assert_eq!(result.is_ok(), case == 2);
            assert_eq!(
                last_event(),
                match case {
                    0 => (Stage::Photos, Detail::MissingPreparation, 4),
                    1 => (Stage::RecordReceipt, Detail::Storage, 4),
                    _ => (Stage::SendReceipt, Detail::Timeout, 0),
                }
            );
            if case == 2 {
                assert_eq!(stage::history(&folder).len(), 1);
            }
            fs::remove_dir_all(folder).unwrap();
        }
    }

    struct Sink {
        allow: bool,
        photos: Vec<Vec<u8>>,
        folder: std::path::PathBuf,
    }
    extern "C" fn publish(
        context: *mut c_void,
        _: *const u8,
        _: usize,
        out: *mut Publication,
    ) -> bool {
        if out.is_null() {
            return true;
        }
        let sink = unsafe { &mut *context.cast::<Sink>() };
        if !sink.allow {
            return false;
        }
        sink.photos
            .push(fs::read(sink.folder.join("incoming.part")).unwrap());
        unsafe { crate::fm_prepare_photo(out, c"asset".as_ptr(), false) }
    }

    #[test]
    fn delivery_trace_numbers_connections_without_photo_data() {
        let folder = std::env::temp_dir().join(format!("trace-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let trace = Trace::open(&folder).unwrap();
        trace.record(Step::Accepted);
        trace.record(Step::Authenticated);
        trace.record(Step::Accepted);
        let log = fs::read_to_string(folder.join("delivery.trace")).unwrap();
        let mut lines = log.lines();
        assert_eq!(lines.next(), Some("connection elapsed_us event"));
        let mut previous = 0;
        for (sequence, event) in [("1", "Accepted"), ("1", "Authenticated"), ("2", "Accepted")] {
            let mut fields = lines.next().unwrap().split_whitespace();
            assert_eq!(fields.next(), Some(sequence));
            let elapsed = fields.next().unwrap().parse::<u64>().unwrap();
            assert!(elapsed >= previous);
            previous = elapsed;
            assert_eq!(fields.next(), Some(event));
            assert_eq!(fields.next(), None);
        }
        assert_eq!(lines.next(), None);
        trace.file.set_len(Trace::LIMIT).unwrap();
        trace.record(Step::Accepted);
        assert!(Trace::open(&folder).is_err());
        assert_eq!(trace.file.metadata().unwrap().len(), Trace::LIMIT);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn ready_requires_authentication_and_is_not_a_location_request() {
        let session = Session::new(&[1; 32], &[2; 64]);
        for body in [
            Body::Ready(true),
            Body::Ready(false),
            Body::Location(Default::default()),
        ] {
            let mut req = Vec::new();
            session.send(&mut req, 1, Some(body.clone())).unwrap();
            let decoded = read_offer(&mut req.as_slice(), &session, Connection::accepted());
            assert_eq!(
                decoded.ok(),
                (body == Body::Ready(true)).then_some(Request::Ready)
            );
            *req.last_mut().unwrap() ^= 1;
            assert!(read_offer(&mut req.as_slice(), &session, Connection::accepted()).is_err());
        }
    }

    #[test]
    fn movement_pushes_without_camera_requests_and_revocation_closes_the_socket() {
        use crate::{
            connection::Fix,
            geolocation::{GeoMode, Geolocation},
        };
        let core = Transfers::default();
        let mut geo = Geolocation::default();
        let session = || Session::new(&[1; 32], &[2; 64]);
        let connect = |camera| {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let push = start_push(listener.accept().unwrap().0, session(), &core, camera).unwrap();
            (client, push)
        };
        let read = |stream: &mut TcpStream, record| {
            let wire = live_protocol::read_frame(stream).unwrap();
            session().verify(stream, record, &wire).unwrap();
            live_protocol::Frame::decode(wire).unwrap().body
        };
        let time = time::OffsetDateTime::now_utc().unix_timestamp() as f64 - 978_307_204.;
        let fix = Fix {
            time,
            latitude: -45.5,
            longitude: 90.25,
            accuracy: 100.,
        };
        for mode in [GeoMode::Push, GeoMode::Record, GeoMode::Both, GeoMode::Off] {
            geo.select(mode, &core, Some("camera"));
            geo.permission(true, &core);
            let (mut other, _) = connect("other");
            assert_eq!(read(&mut other, FIRST_PUSH), None);
            geo.sample(
                Fix {
                    time: time - 61.,
                    ..fix.clone()
                },
                &core,
            );
            let (mut camera, writer) = connect("camera");
            assert_eq!(writer.is_some(), geo.pushes());
            geo.sample(fix.clone(), &core);
            assert_eq!(
                core.closest(time).is_some(),
                matches!(mode, GeoMode::Record | GeoMode::Both)
            );
            assert!(!geo.busy());
            if geo.pushes() {
                let Some(Body::Location(bytes)) = read(&mut camera, FIRST_PUSH) else {
                    panic!()
                };
                assert!(bytes.starts_with(b"4530.000000,S 09015.000000,E "));
                geo.sample(
                    Fix {
                        time: time - 1.,
                        latitude: 0.,
                        ..fix.clone()
                    },
                    &core,
                );
                geo.sample(
                    Fix {
                        time: time + 1.,
                        latitude: 46.,
                        ..fix.clone()
                    },
                    &core,
                );
                let Some(Body::Location(bytes)) = read(&mut camera, FIRST_PUSH + 1) else {
                    panic!()
                };
                assert!(bytes.starts_with(b"4600.000000,N "));
                geo.permission(false, &core);
                assert_eq!(read(&mut camera, FIRST_PUSH + 2), None);
            } else {
                assert_eq!(read(&mut camera, FIRST_PUSH), None);
            }
            assert_eq!(camera.read(&mut [0]).unwrap(), 0);
        }
    }

    #[test]
    fn live_listener_requires_an_explicit_pairing() {
        let mut opts = Options {
            folder: ".".into(),
            name: "FUJI".into(),
            camera: Some("X70".into()),
            guid: [0; 16],
            live_key: None,
            loopback_port: None,
            direct: None,
            trace: false,
        };
        assert!(Listener::bind(&opts, None).unwrap().is_none());
        opts.live_key = Some([0; 32]);
        assert!(Listener::bind(&opts, None).is_err());
    }

    #[test]
    fn paired_photo_commits_while_waiting_for_pc_auto_save() {
        use fujimod_fuji_wireless::discovery::{Purpose, listener};
        use std::net::SocketAddrV4;

        let folder = std::env::temp_dir().join(format!("rec-direct-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let key = [7; 32];
        let opts = Options {
            folder: folder.clone(),
            name: "FUJI".into(),
            camera: Some("stock name".into()),
            guid: [0; 16],
            live_key: Some(key),
            loopback_port: Some(0),
            direct: Some(Ipv4Addr::LOCALHOST.to_string()),
            trace: false,
        };
        let mut sink = Sink {
            allow: true,
            photos: vec![],
            folder: folder.clone(),
        };
        let canceled = AtomicBool::new(false);
        let shell = Shell {
            context: std::ptr::from_mut(&mut sink).cast(),
            callback: publish,
            core: &Transfers::default(),
            canceled: &canceled,
        };
        let live = Listener::bind(&opts, Some(shell.core)).unwrap().unwrap();
        let address = live.socket.local_addr().unwrap();
        let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
        // Drop the temporary listener so PC AUTO SAVE keeps retrying NOTIFY.
        let notify = TcpListener::bind(local).unwrap();
        let mut pc = super::super::Ports {
            register: listener::Listener::bind_at(
                Purpose::Register,
                &opts.name,
                local,
                notify.local_addr().unwrap().port(),
            )
            .unwrap(),
            import: listener::Listener::bind_at(
                Purpose::Import,
                &opts.name,
                local,
                notify.local_addr().unwrap().port(),
            )
            .unwrap(),
        };
        drop(notify);
        let ip = opts.direct.as_deref().unwrap().parse().unwrap();
        let (_tx, actions) = std::sync::mpsc::channel();
        let image = [0xff, 0xd8, 0xff, 0xd9];
        thread::scope(|scope| {
            scope.spawn(|| {
                struct Stop<'a>(&'a AtomicBool);
                impl Drop for Stop<'_> {
                    fn drop(&mut self) {
                        self.0.store(true, std::sync::atomic::Ordering::Release);
                    }
                }
                let _stop = Stop(&canceled);
                let mut stream = TcpStream::connect(address).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut salt = [1; 64];
                stream.write_all(&salt[..32]).unwrap();
                stream.read_exact(&mut salt[32..]).unwrap();
                let session = Session::new(&key, &salt);
                assert_eq!(session.read(&mut stream, 0, |_| {}).unwrap(), None);
                let offer = live_protocol::Offer {
                    erase_token: Default::default(),
                    filename: "DSCF0001.JPG".into(),
                    capture_date: "20261212T111213".into(),
                    size: image.len() as u32,
                    depth: 1,
                };
                session
                    .send(&mut stream, 1, Some(Body::Offer(offer)))
                    .unwrap();
                assert_eq!(
                    session.read(&mut stream, 2, |_| {}).unwrap(),
                    Some(Body::Decision(Decision::Want as i32))
                );
                let jpeg = Body::Jpeg(image.to_vec().into());
                session.send(&mut stream, 3, Some(jpeg)).unwrap();
                assert_eq!(
                    session.read(&mut stream, u32::MAX, |_| {}).unwrap(),
                    Some(Body::Decision(Decision::Stored as i32))
                );
            });
            pc.listen(Some(ip), Some(&live), &opts, &shell, &actions)
                .unwrap();
            assert!(shell.stopped());
        });
        assert_eq!(sink.photos, [image]);
        let receipts = stage::history(&folder);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].item.camera, crate::pairing::identity(&key));
        assert_eq!(receipts[0].item.photo.filename, "DSCF0001.JPG");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn authenticated_retries_and_duplicate_receipt() {
        let folder = std::env::temp_dir().join(format!("rec-retry-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let mut sink = Sink {
            allow: false,
            photos: vec![],
            folder: folder.clone(),
        };
        let listener = Listener {
            socket: TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap(),
            camera: "X70".into(),
            key: &[7; 32],
            folder: &folder,
            trace: None,
            probe: Default::default(),
            push: Default::default(),
        };
        let address = listener.socket.local_addr().unwrap();
        let mut image = vec![0x5a; CHUNK * 2 + 13];
        image[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        image[CHUNK * 2 + 11..].copy_from_slice(&[0xff, 0xd9]);
        let mut previous = 0;
        for attempt in 0..10 {
            diagnostics::EVENTS.take();
            sink.allow = attempt != 3;
            let shell = Shell {
                context: std::ptr::from_mut(&mut sink).cast(),
                callback: publish,
                core: &Transfers::default(),
                canceled: &AtomicBool::new(false),
            };
            let mut events = Vec::new();
            thread::scope(|scope| {
                let data = &image;
                let camera = scope.spawn(move || {
                    let mut stream = TcpStream::connect(address).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(4)))
                        .unwrap();
                    assert!(!stream.nodelay().unwrap());
                    let mut salt = [attempt; 64];
                    stream.write_all(&salt[..32]).unwrap();
                    if attempt == 4 {
                        live_protocol::send_unknown_advisory(&mut stream).unwrap();
                    }
                    stream.read_exact(&mut salt[32..]).unwrap();
                    let session =
                        Session::new(if attempt == 0 { &[8; 32] } else { &[7; 32] }, &salt);
                    let proof = session.read(&mut stream, 0, |_| {});
                    if attempt == 0 {
                        assert!(proof.is_err());
                        return;
                    }
                    assert_eq!(proof.unwrap(), None);
                    let filename = if attempt >= 5 {
                        "DSCF0002.JPG"
                    } else {
                        "DSCF0001.JPG"
                    };
                    let offer = live_protocol::Offer {
                        erase_token: Default::default(),
                        filename: filename.into(),
                        capture_date: "20261212T111213".into(),
                        size: data.len() as u32,
                        depth: if attempt == 8 { 0 } else { 1 },
                    };
                    if attempt >= 7 {
                        let mut wire = Vec::new();
                        let body = if attempt == 9 {
                            Body::Decision(1)
                        } else {
                            Body::Offer(offer)
                        };
                        session.send(&mut wire, 1, Some(body)).unwrap();
                        if attempt == 7 {
                            *wire.last_mut().unwrap() ^= 1;
                        }
                        stream.write_all(&wire).unwrap();
                        return;
                    }
                    session
                        .send(&mut stream, 1, Some(Body::Offer(offer)))
                        .unwrap();
                    let reply = session.read(&mut stream, 2, |_| {}).unwrap();
                    if attempt == 6 {
                        assert_eq!(reply, Some(Body::Decision(Decision::Stored as i32)));
                        return;
                    }
                    assert_eq!(reply, Some(Body::Decision(Decision::Want as i32)));
                    live_protocol::send_unknown_advisory(&mut stream).unwrap();
                    session
                        .send(
                            &mut stream,
                            4,
                            Some(Body::Advisory(live_protocol::Advisory {
                                depth: Some(3),
                                paused: None,
                                ..Default::default()
                            })),
                        )
                        .unwrap();
                    for (index, chunk) in data[..1]
                        .chunks(1)
                        .chain(data[1..].chunks(CHUNK))
                        .enumerate()
                    {
                        let bytes = Some(Body::Jpeg(prost::bytes::Bytes::copy_from_slice(chunk)));
                        // Truncation, then a JPEG field one byte over the chunk limit.
                        if attempt == 1 && index == 1 {
                            return;
                        }
                        if attempt == 2 && index == 1 {
                            session
                                .send(&mut stream, 6, Some(Body::Jpeg(vec![0; CHUNK + 1].into())))
                                .unwrap();
                            return;
                        }
                        session.send(&mut stream, index as u32 + 5, bytes).unwrap();
                    }
                    if attempt == 4 {
                        assert_eq!(
                            session.read(&mut stream, u32::MAX, |_| {}).unwrap(),
                            Some(Body::Decision(Decision::Stored as i32))
                        );
                    }
                    if attempt == 3 {
                        assert!(session.read(&mut stream, u32::MAX, |_| {}).is_err());
                    }
                    // Disconnect without reading the final acknowledgment on attempt 5.
                });
                assert_eq!(
                    listener
                        .accept_traced(&shell, |event| events.push(event))
                        .is_err(),
                    (1..=3).contains(&attempt)
                );
                camera.join().unwrap();
            });
            use Step::*;
            let success = [
                Accepted,
                Authenticated,
                FirstChunk,
                LastChunk,
                Published,
                Recorded,
                Replied,
            ];
            let expected: &[Step] = match attempt {
                0 | 7..=9 => &success[..1],
                1 | 2 => &success[..3],
                3 => &success[..4],
                4 => &success,
                // TCP may accept the write before observing the peer's close.
                5 if events.len() == 6 => &success[..6],
                5 => &success,
                6 => &[Accepted, Authenticated, Duplicate, Replied],
                _ => unreachable!(),
            };
            assert_eq!(events, expected, "attempt {attempt}");
            let view = &shell.core.monitor().view;
            match attempt {
                0 | 7 | 9 => {
                    assert!(view.peer.is_none() && view.last_contact_ms.is_none());
                    assert!(view.issue.is_some());
                }
                1..=3 => {
                    assert_eq!(view.current.as_ref().unwrap().status, "Waiting for Camera");
                    assert!(view.issue.is_some());
                }
                4 => {
                    assert_eq!(view.peer.as_deref(), Some("127.0.0.1"));
                    let p = view.current.as_ref().unwrap();
                    assert_eq!((p.completed, p.depth, p.total), (1, 2, 3));
                    assert!(view.issue.is_none());
                }
                6 => {
                    assert!(view.current.is_none());
                    assert_eq!(view.history[0].title, "Already saved");
                }
                _ => (),
            }
            diagnostics::EVENTS.with_borrow(|log| {
                let id = log[0].0;
                assert!(id > previous);
                previous = id;
                assert_eq!(log[0], (id, Stage::Accepted, Detail::Success, 0));
                assert!(log.iter().all(|item| item.0 == id));
                if attempt == 4 {
                    assert_eq!(diagnostics::REPORTS.take(), [[id, 0, 0, 0, 0, 0]]);
                    assert!(log.contains(&(
                        id,
                        Stage::Authenticated,
                        Detail::Success,
                        image.len() as u32
                    )));
                }
            });
            let size = image.len() as u32;
            let end = match attempt {
                0 => (Stage::ReadOffer, Detail::Eof, 0),
                1 => (Stage::ReadTransfer, Detail::Eof, 1),
                2 => (Stage::ReadTransfer, Detail::InvalidChunk, 1),
                3 => (Stage::Photos, Detail::PhotosFailed, size),
                5 if events.len() == 6 => (Stage::SendReceipt, Detail::IO, 0),
                4..=6 => (Stage::Replied, Detail::Success, 0),
                7 => (Stage::VerifyOffer, Detail::BadTag, 0),
                8 => (Stage::ValidateMetadata, Detail::InvalidMetadata, 0),
                9 => (Stage::ReadOffer, Detail::WrongFrame, 0),
                _ => unreachable!(),
            };
            assert_eq!(last_event(), end, "attempt {attempt}");
            assert_eq!(
                stage::history(&folder).len(),
                usize::from(attempt >= 4) + usize::from(attempt >= 5)
            );
            assert!(!folder.join("incoming.part").exists());
        }
        assert_eq!(sink.photos, [image.clone(), image]);
        fs::remove_dir_all(folder).unwrap();
    }
}
