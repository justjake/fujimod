//! One authenticated JPEG per connection. Each side contributes fresh randomness.
//! One session key covers both directions, with disjoint record numbers.
//! Record 0 proves the phone knows the key before the camera sends metadata.
//! 1 is metadata, 2 is the decision, 3.. are chunks, and MAX is the receipt.
//! All integers are big endian. Nagle remains enabled.
use super::{DEADLINE, Options, Result};
use crate::{Event, Shell, stage::Inbox};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use fujimod_fuji_wireless::{
    Photo,
    import::{Destination, Progress},
};
use fujimod_photo_metadata::CaptureTime;
use futures_lite::future::block_on;
use hkdf::Hkdf;
use sha2::Sha256;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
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
const CHUNK: usize = 8192;
const WANT: u8 = 1;
const STORED: u8 = 2;

pub(super) struct Listener<'a> {
    socket: TcpListener,
    camera: &'a str,
    key: &'a [u8; 32],
    folder: &'a Path,
    trace: Option<Trace>,
}

impl<'a> Listener<'a> {
    pub(super) fn bind(opts: &'a Options) -> Result<Option<Self>> {
        let (Some(key), Some(camera)) = (&opts.live_key, opts.camera.as_deref()) else {
            return Ok(None);
        };
        if camera.is_empty() || key == &[0; 32] {
            return Err("Invalid transfer pairing".into());
        }
        let socket = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
        socket.set_nonblocking(true)?;
        Ok(Some(Self {
            socket,
            camera,
            key,
            folder: &opts.folder,
            trace: opts.trace.then(|| Trace::open(&opts.folder).ok()).flatten(),
        }))
    }

    pub(super) fn wait_and_accept(&self, shell: &Shell) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let mut descriptor = libc::pollfd {
                fd: self.socket.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one writable descriptor, borrowed from the listener for the call.
            if unsafe { libc::poll(&mut descriptor, 1, 1000) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    return Ok(());
                }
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
        let (mut stream, _) = match self.socket.accept() {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        trace(Step::Accepted);
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        stream.set_write_timeout(Some(DEADLINE))?;
        // Unauthenticated probes must not emit UI events or touch staging.
        let Ok((session, photo)) = authenticate(&mut stream, self.key) else {
            return Ok(());
        };
        trace(Step::Authenticated);
        stream.set_read_timeout(Some(DEADLINE))?;
        shell.event(Event::Connecting(self.camera.into()));
        let mut inbox = Inbox::new(self.folder, shell)?;
        let status = block_on(receive(
            &mut stream,
            &session,
            self.camera,
            photo,
            &mut inbox,
            shell,
            &mut trace,
        ))?;
        shell.event(Event::Finished(status));
        Ok(())
    }
}

struct Session(ChaCha20Poly1305);
fn nonce(record: u32) -> Nonce {
    let mut value = Nonce::default();
    value[8..].copy_from_slice(&record.to_be_bytes());
    value
}
impl Session {
    fn new(key: &[u8; 32], salt: &[u8; 64]) -> Self {
        let mut secret = [0; 32];
        Hkdf::<Sha256>::new(Some(salt), key)
            .expand(b"FujiMod REC v1", &mut secret)
            .expect("32 bytes fit in HKDF-SHA256");
        Self(ChaCha20Poly1305::new((&secret).into()))
    }
    fn send(&self, stream: &mut impl Write, record: u32, data: &[u8]) -> Result<()> {
        let bytes = self
            .0
            .encrypt(&nonce(record), data)
            .map_err(|_| "Could not seal transfer")?;
        stream.write_all(&bytes)?;
        Ok(())
    }
    fn read(&self, stream: &mut impl Read, record: u32, size: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![0; size + 16];
        stream.read_exact(&mut bytes)?;
        self.0
            .decrypt(&nonce(record), bytes.as_ref())
            .map_err(|_| "Invalid transfer record".into())
    }
}

fn authenticate(stream: &mut TcpStream, key: &[u8; 32]) -> Result<(Session, Photo)> {
    let mut salt = [0; 64];
    stream.read_exact(&mut salt[..32])?;
    getrandom::fill(&mut salt[32..]).map_err(|_| "No transfer entropy")?;
    let session = Session::new(key, &salt);
    let mut response = salt[32..].to_vec();
    session.send(&mut response, 0, &[])?;
    stream.write_all(&response)?;
    let metadata = session.read(stream, 1, 31)?;
    let filename = std::str::from_utf8(&metadata[..12])?;
    let capture_date = std::str::from_utf8(&metadata[12..27])?;
    let size = u32::from_be_bytes(metadata[27..].try_into()?);
    if !(4..=64 * 1024 * 1024).contains(&size)
        || !filename.ends_with(".JPG")
        || !metadata[..8]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return Err("Invalid REC file".into());
    }
    CaptureTime::parse_ptp(capture_date)?;
    Ok((
        session,
        Photo {
            filename: filename.into(),
            capture_date: capture_date.into(),
            size,
        },
    ))
}

async fn receive(
    stream: &mut TcpStream,
    session: &Session,
    camera: &str,
    photo: Photo,
    inbox: &mut Inbox<'_>,
    shell: &Shell<'_>,
    trace: &mut impl FnMut(Step),
) -> Result<Progress> {
    let mut status = Progress {
        offered: 1,
        ..Progress::default()
    };
    if shell.stopped() {
        return Err("Stopped".into());
    }
    if inbox.saved(camera, &photo) {
        trace(Step::Duplicate);
        session.send(stream, 2, &[STORED])?;
        trace(Step::Replied);
        return Ok(status);
    }
    // The next session gets a new key. Restart incomplete files from zero.
    inbox.resume(camera, &photo).await?;
    status.total = 1;
    status.size = photo.size;
    session.send(stream, 2, &[WANT])?;
    let mut record = 3;
    while status.bytes < photo.size {
        if shell.stopped() {
            return Err("Stopped".into());
        }
        let size = CHUNK.min((photo.size - status.bytes) as usize);
        let bytes = session.read(stream, record, size)?;
        if status.bytes == 0 && !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            return Err("Invalid REC JPEG".into());
        }
        if status.bytes == 0 {
            trace(Step::FirstChunk);
        }
        if status.bytes + size as u32 == photo.size {
            trace(Step::LastChunk);
        }
        inbox.write(status.bytes, &bytes).await?;
        status.bytes += size as u32;
        if record == 3 || record % 32 == 0 {
            shell.event(Event::Transfer(status));
        }
        record += 1;
    }
    inbox.finish(camera, &photo, || trace(Step::Published))?;
    trace(Step::Recorded);
    status.saved = 1;
    // A lost reply is harmless. The next offer gets STORED without a file body.
    if session.send(stream, u32::MAX, &[STORED]).is_ok() {
        trace(Step::Replied);
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Publication, Transfers, stage};
    use std::{ffi::c_void, fs, sync::atomic::AtomicBool, thread};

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
    fn live_only_requires_an_explicit_pairing() {
        let mut opts = Options {
            folder: ".".into(),
            name: "FUJI".into(),
            camera: Some("X70".into()),
            guid: [0; 16],
            live_key: None,
            live_only: true,
            trace: false,
        };
        assert!(opts.live_only);
        assert!(Listener::bind(&opts).unwrap().is_none());
        opts.live_key = Some([0; 32]);
        assert!(Listener::bind(&opts).is_err());
    }

    #[test]
    fn authenticated_retries_and_duplicate_receipt() {
        let folder = std::env::temp_dir().join(format!("rec-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let mut sink = Sink {
            allow: false,
            photos: vec![],
            folder: folder.clone(),
        };
        let listener = Listener {
            socket: TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap(),
            camera: "X70",
            key: &[7; 32],
            folder: &folder,
            trace: None,
        };
        let address = listener.socket.local_addr().unwrap();
        let mut image = vec![0x5a; CHUNK * 2 + 13];
        image[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        image[CHUNK * 2 + 11..].copy_from_slice(&[0xff, 0xd9]);
        for attempt in 0..7 {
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
                    stream.read_exact(&mut salt[32..]).unwrap();
                    let session =
                        Session::new(if attempt == 0 { &[8; 32] } else { &[7; 32] }, &salt);
                    let proof = session.read(&mut stream, 0, 0);
                    if attempt == 0 {
                        assert!(proof.is_err());
                        return;
                    }
                    proof.unwrap();
                    let filename = if attempt >= 5 {
                        b"DSCF0002.JPG"
                    } else {
                        b"DSCF0001.JPG"
                    };
                    let mut metadata = filename.to_vec();
                    metadata.extend_from_slice(b"20261212T111213");
                    metadata.extend((data.len() as u32).to_be_bytes());
                    session.send(&mut stream, 1, &metadata).unwrap();
                    let reply = session.read(&mut stream, 2, 1).unwrap();
                    if attempt == 6 {
                        assert_eq!(reply, [STORED]);
                        return;
                    }
                    assert_eq!(reply, [WANT]);
                    for (index, bytes) in data.chunks(CHUNK).enumerate() {
                        // Truncation, then a replay of a record at the wrong offset.
                        if attempt == 1 && index == 1 {
                            return;
                        }
                        if attempt == 2 && index == 1 {
                            session.send(&mut stream, 3, bytes).unwrap();
                            return;
                        }
                        session.send(&mut stream, index as u32 + 3, bytes).unwrap();
                    }
                    if attempt == 4 {
                        assert_eq!(session.read(&mut stream, u32::MAX, 1).unwrap(), [STORED]);
                    }
                    if attempt == 3 {
                        assert!(session.read(&mut stream, u32::MAX, 1).is_err());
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
                0 => &success[..1],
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
