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
    time::Duration,
};

const PORT: u16 = 55743;
const CHUNK: usize = 8192;
const WANT: u8 = 1;
const STORED: u8 = 2;

pub(super) struct Listener<'a> {
    socket: TcpListener,
    camera: &'a str,
    key: &'a [u8; 32],
    folder: &'a Path,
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
        }))
    }

    // Serial with stock imports. Neither path can replace the other's incoming.part.
    pub(super) fn accept(&self, shell: &Shell) -> Result<()> {
        let (mut stream, _) = match self.socket.accept() {
            Ok(value) => value,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        stream.set_write_timeout(Some(DEADLINE))?;
        // Unauthenticated probes must not emit UI events or touch staging.
        let Ok((session, photo)) = authenticate(&mut stream, self.key) else {
            return Ok(());
        };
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
) -> Result<Progress> {
    let mut status = Progress {
        offered: 1,
        ..Progress::default()
    };
    if shell.stopped() {
        return Err("Stopped".into());
    }
    if inbox.saved(camera, &photo) {
        session.send(stream, 2, &[STORED])?;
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
        inbox.write(status.bytes, &bytes).await?;
        status.bytes += size as u32;
        if record == 3 || record % 32 == 0 {
            shell.event(Event::Transfer(status));
        }
        record += 1;
    }
    inbox.complete(camera, &photo).await?;
    status.saved = 1;
    // A lost reply is harmless. The next offer gets STORED without a file body.
    let _ = session.send(stream, u32::MAX, &[STORED]);
    Ok(status)
}
