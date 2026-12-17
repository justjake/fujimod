//! The opening exchange on the camera's PTP port, then a PTP session.
use crate::{Error, Result};
use fujimod_ptp::{Session, StreamTransport};
use futures_lite::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The camera's TCP port for PTP.
pub const PTP_PORT: u16 = 55740;

/// Candidate phone address on a camera-hosted network. X70 1.10 uses
/// 192.168.0.1/16 and assigns 192.168.<low clock byte>.2 to the phone.
/// This is a route hint only. Verify the actual camera greeting separately.
pub fn camera_remote_local(ip: std::net::Ipv4Addr) -> bool {
    matches!(ip.octets(), [192, 168, 0, 2..=254] | [192, 168, _, 2])
}

const REQUEST_LENGTH: usize = 82;
const REQUEST: u32 = 1;
const ACKNOWLEDGE: u32 = 2;
const REFUSE: u32 = 5;
const PROTOCOL: u32 = 0x8f53_e4f2;
const NAME_OFFSET: usize = 28;
/// UTF-16 units of the name, leaving room for its terminator.
pub(crate) const NAME_UNITS: usize = (REQUEST_LENGTH - NAME_OFFSET - 1) / 2;
/// The longest acknowledgement accepted.
const ACKNOWLEDGE_LIMIT: usize = 1024;

/// How the client introduces itself; the camera shows `name`.
#[derive(Clone, Debug)]
pub struct Client {
    pub name: String,
    pub guid: [u8; 16],
}

impl Client {
    /// Camera Remote / XApp introduction. Use the name supplied during BLE
    /// registration. Some clients send an unspecified local address.
    pub fn camera_remote(name: &str, local: std::net::Ipv4Addr) -> Result<Self> {
        if name.is_empty() || name.contains('\0') || name.encode_utf16().count() > NAME_UNITS {
            return Err(Error::Protocol("invalid Camera Remote client name".into()));
        }
        let mut guid = [
            0xad, 0xa5, 0x48, 0x5d, 0x87, 0xb2, 0x7f, 0x0b, 0xd3, 0xd5, 0xde, 0xd0, 0, 0, 0, 0,
        ];
        guid[12..].copy_from_slice(&u32::from(local).to_le_bytes());
        Ok(Self {
            name: name.to_owned(),
            guid,
        })
    }
}

/// The camera, as its acknowledgement names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub guid: [u8; 16],
    pub name: String,
}

pub type Connection<S> = Session<StreamTransport<S>>;

/// Introduce `client` on a stream to the camera's PTP port and open the session.
pub async fn connect<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    client: &Client,
) -> Result<(Connection<S>, Camera)> {
    connect_with_delay(stream, client, std::time::Duration::ZERO).await
}

/// Camera Remote and XApp require a settling interval after the introduction
/// acknowledgment. PC AUTO SAVE continues using `connect` without this delay.
pub async fn connect_camera_remote<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    client: &Client,
) -> Result<(Connection<S>, Camera)> {
    connect_with_delay(stream, client, std::time::Duration::from_millis(50)).await
}
async fn connect_with_delay<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    client: &Client,
    delay: std::time::Duration,
) -> Result<(Connection<S>, Camera)> {
    stream.write_all(&request(client)).await.map_err(io)?;
    stream.flush().await.map_err(io)?;
    let camera = acknowledgement(&mut stream).await?;
    if !delay.is_zero() {
        futures_timer::Delay::new(delay).await;
    }
    let session = Session::open_at(StreamTransport::new(stream), 1).await?;
    Ok((session, camera))
}

pub(crate) fn request(client: &Client) -> [u8; REQUEST_LENGTH] {
    let mut out = [0; REQUEST_LENGTH];
    out[0..4].copy_from_slice(&(REQUEST_LENGTH as u32).to_le_bytes());
    out[4..8].copy_from_slice(&REQUEST.to_le_bytes());
    out[8..12].copy_from_slice(&PROTOCOL.to_le_bytes());
    out[12..28].copy_from_slice(&client.guid);
    for (index, unit) in client.name.encode_utf16().take(NAME_UNITS).enumerate() {
        let at = NAME_OFFSET + 2 * index;
        out[at..at + 2].copy_from_slice(&unit.to_le_bytes());
    }
    out
}

async fn acknowledgement<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Camera> {
    let mut header = [0; 8];
    stream.read_exact(&mut header).await.map_err(io)?;
    let length = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
    let kind = u32::from_le_bytes(header[4..8].try_into().unwrap());
    if !(8..=ACKNOWLEDGE_LIMIT).contains(&length) {
        return Err(Error::Protocol(format!("{length}-byte acknowledgement")));
    }
    let mut body = vec![0; length - 8];
    stream.read_exact(&mut body).await.map_err(io)?;
    match kind {
        ACKNOWLEDGE => parse_acknowledgement(&body),
        REFUSE => Err(Error::Refused(
            body.first_chunk::<4>()
                .map_or(0, |b| u32::from_le_bytes(*b)),
        )),
        other => Err(Error::Protocol(format!("acknowledgement type {other}"))),
    }
}

/// A connection number, the camera's GUID, then its name in UTF-16LE.
fn parse_acknowledgement(body: &[u8]) -> Result<Camera> {
    let guid: [u8; 16] = body
        .get(4..20)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| Error::Protocol("acknowledgement without a GUID".into()))?;
    let units: Vec<u16> = body[20..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|u| *u != 0)
        .collect();
    Ok(Camera {
        guid,
        name: String::from_utf16_lossy(&units),
    })
}

fn io(error: std::io::Error) -> Error {
    Error::Ptp(fujimod_ptp::Error::Transport(error.to_string()))
}
