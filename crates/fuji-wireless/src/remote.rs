//! Wi-Fi open-capture control and independently scheduled event/video streams.
use crate::gallery::{Profile, echo, get, set};
use crate::{CAMERA_STATE, CLIENT_STATE, Error, Result, events};
use fujimod_ptp::{
    Event, EventSource, INITIATE_OPEN_CAPTURE, Session, TERMINATE_OPEN_CAPTURE, Transport,
};
use futures_lite::io::{AsyncRead, AsyncReadExt};

pub const EVENT_PORT: u16 = 55741;
pub const VIDEO_PORT: u16 = 55742;
pub const REMOTE_VERSION: u16 = 0xdf24;
pub const GET_PROPERTY_DESCRIPTORS: u16 = 0x902b;
/// The transaction ID passed to TerminateOpenCapture is the original start ID,
/// not the current session transaction or a magic constant.
#[derive(Debug, PartialEq, Eq)]
pub struct LiveView {
    transaction: u32,
    descriptor_bytes: Vec<u8>,
}
impl LiveView {
    /// Decode the legacy 0x902B response on demand. Newer cameras can
    /// return a different layout without preventing live view.
    pub fn properties(&self) -> Result<Vec<fujimod_ptp::Property>> {
        parse_properties(&self.descriptor_bytes)
    }
    pub fn descriptor_bytes(&self) -> &[u8] {
        &self.descriptor_bytes
    }
    pub fn transaction(&self) -> u32 {
        self.transaction
    }
}
/// Negotiate remote mode and start capture. The caller then connects dedicated
/// event/video streams to EVENT_PORT and VIDEO_PORT. Keep command TCP Nagle on.
pub async fn start<T: Transport>(s: &mut Session<T>, profile: Profile) -> Result<LiveView> {
    if profile == Profile::Legacy {
        return Err(Error::Protocol(
            "legacy non-remote profile has no live view".into(),
        ));
    }
    set(s, CAMERA_STATE, &6u16.to_le_bytes()).await?;
    if profile == Profile::XApp {
        set(s, CLIENT_STATE, &22u16.to_le_bytes()).await?;
        echo(s, 0xdf2a).await?;
    } else {
        events(s).await?;
        set(s, CLIENT_STATE, &5u16.to_le_bytes()).await?;
        get(s, REMOTE_VERSION).await?;
        set(s, REMOTE_VERSION, &0x2000cu32.to_le_bytes()).await?;
        events(s).await?;
    }
    open_capture(s).await
}

/// Enter remote mode directly on older Camera Remote bodies, after access
/// has been granted. This is a different sequence from switching a gallery.
pub async fn start_legacy<T: Transport>(s: &mut Session<T>) -> Result<LiveView> {
    set(s, CLIENT_STATE, &5u16.to_le_bytes()).await?;
    get(s, REMOTE_VERSION).await?;
    set(s, REMOTE_VERSION, &0x200ffu32.to_le_bytes()).await?;
    open_capture(s).await
}
async fn open_capture<T: Transport>(s: &mut Session<T>) -> Result<LiveView> {
    let descriptor_bytes = s.call(GET_PROPERTY_DESCRIPTORS, &[], None).await?.data;
    let transaction = s.next_transaction();
    s.call(INITIATE_OPEN_CAPTURE, &[0, 0], None).await?;
    // Return the start token immediately: a failed optional status poll must not
    // strand an open capture without its termination transaction ID.
    Ok(LiveView {
        transaction,
        descriptor_bytes,
    })
}
pub async fn stop<T: Transport>(s: &mut Session<T>, capture: &LiveView) -> Result<()> {
    s.call(TERMINATE_OPEN_CAPTURE, &[capture.transaction], None)
        .await?;
    Ok(())
}
/// A bounded reader for Fujifilm's 18-byte video framing. Header fields other
/// than total length are preserved as opaque bytes; they are not guessed flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    pub header: [u8; 18],
    pub payload: Vec<u8>,
}
pub struct VideoStream<S> {
    stream: S,
    max_frame: usize,
    failed: bool,
}
impl<S> VideoStream<S> {
    pub fn new(stream: S, max_frame: usize) -> Self {
        Self {
            stream,
            max_frame,
            failed: false,
        }
    }
    pub fn into_inner(self) -> S {
        self.stream
    }
}
impl<S: AsyncRead + Unpin> VideoStream<S> {
    /// A canceled/failed read poisons framing; reopen the socket before reuse.
    pub async fn next_frame(&mut self) -> Result<VideoFrame> {
        if self.failed {
            return Err(Error::Protocol("video stream requires reconnect".into()));
        }
        self.failed = true;
        let mut header = [0; 18];
        self.stream.read_exact(&mut header).await.map_err(io)?;
        let total = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        if total < 18 || total - 18 > self.max_frame {
            return Err(Error::Protocol("video frame length exceeds bounds".into()));
        }
        let mut payload = Vec::new();
        (&mut self.stream)
            .take((total - 18) as u64)
            .read_to_end(&mut payload)
            .await
            .map_err(io)?;
        if payload.len() != total - 18 {
            return Err(Error::Protocol("truncated video frame".into()));
        }
        self.failed = false;
        Ok(VideoFrame { header, payload })
    }
}
/// Dedicated event socket reader for legacy Fuji notifications and short PTP
/// event containers. Requires only AsyncRead and never sends a command.
pub struct EventStream<S> {
    stream: S,
    failed: bool,
}
impl<S> EventStream<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            failed: false,
        }
    }
    pub fn into_inner(self) -> S {
        self.stream
    }
}
/// Legacy Fuji notification framing has an extra opaque word before the
/// transaction ID. Evidence: malc0mn/ptp-ip 992d64b, ip/packets_fuji.go (MIT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub event: Event,
    /// Preserved without assigning session/count semantics.
    pub opaque: u32,
}
impl Notification {
    pub fn parse(packet: &[u8]) -> Result<Self> {
        if packet.len() != 28 || packet[..4] != 28u32.to_le_bytes() || packet[4..6] != [4, 0] {
            return Err(Error::Protocol("invalid legacy notification frame".into()));
        }
        let word = |offset| u32::from_le_bytes(packet[offset..offset + 4].try_into().unwrap());
        Ok(Self {
            opaque: word(8),
            event: Event {
                code: u16::from_le_bytes(packet[6..8].try_into().unwrap()),
                transaction: word(12),
                params: vec![word(16), word(20), word(24)],
            },
        })
    }
}
impl<S: AsyncRead + Unpin> EventStream<S> {
    async fn packet(&mut self) -> Result<Vec<u8>> {
        if self.failed {
            return Err(Error::Protocol("event stream requires reconnect".into()));
        }
        self.failed = true;
        let mut size = [0; 4];
        self.stream.read_exact(&mut size).await.map_err(io)?;
        let len = u32::from_le_bytes(size) as usize;
        if !(12..=28).contains(&len) || !len.is_multiple_of(4) {
            return Err(Error::Protocol("event length exceeds bounds".into()));
        }
        let mut packet = vec![0; len];
        packet[..4].copy_from_slice(&size);
        self.stream.read_exact(&mut packet[4..]).await.map_err(io)?;
        Ok(packet)
    }
    /// Read the established 28-byte legacy layout, retaining the opaque word.
    pub async fn next_notification(&mut self) -> Result<Notification> {
        let packet = self.packet().await?;
        let notification = Notification::parse(&packet)?;
        self.failed = false;
        Ok(notification)
    }
}
impl<S: AsyncRead + Unpin> EventSource for EventStream<S> {
    async fn next_event(&mut self) -> fujimod_ptp::Result<Event> {
        let packet = self.packet().await.map_err(|e| match e {
            Error::Ptp(cause) => cause,
            other => fujimod_ptp::Error::Protocol(other.to_string()),
        })?;
        let event = if packet.len() == 28 {
            Notification::parse(&packet)
                .map_err(|e| fujimod_ptp::Error::Protocol(e.to_string()))?
                .event
        } else {
            Event::parse(&packet)?
        };
        self.failed = false;
        Ok(event)
    }
}

fn io(e: std::io::Error) -> Error {
    Error::Ptp(fujimod_ptp::Error::Transport(e.to_string()))
}

/// Legacy remote descriptors have a four-byte prefix followed by individually
/// length-prefixed PTP property descriptors. Preserve the prefix as opaque.
pub fn parse_properties(data: &[u8]) -> Result<Vec<fujimod_ptp::Property>> {
    let mut r = fujimod_ptp::Reader::new(data);
    r.take(4)?;
    let mut properties = vec![];
    while r.remaining() > 0 {
        if properties.len() >= 4096 {
            return Err(Error::Protocol("too many remote properties".into()));
        }
        let len = r
            .u32()?
            .checked_sub(4)
            .ok_or_else(|| Error::Protocol("invalid remote property size".into()))?;
        properties.push(fujimod_ptp::Property::parse(r.take(len as usize)?)?);
    }
    Ok(properties)
}

/// One-based focus grid. Supply the actual dimensions for this camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusGrid {
    pub columns: u8,
    pub rows: u8,
}
impl FocusGrid {
    pub const X_T100: Self = Self {
        columns: 13,
        rows: 7,
    };
    pub async fn focus<T: Transport>(self, s: &mut Session<T>, column: u8, row: u8) -> Result<()> {
        if !(1..=self.columns).contains(&column) || !(1..=self.rows).contains(&row) {
            return Err(Error::Protocol("focus point outside camera grid".into()));
        }
        s.call(0x9026, &[u32::from_le_bytes([row, column, 2, 3])], None)
            .await?;
        Ok(())
    }
}
pub async fn unlock_focus<T: Transport>(s: &mut Session<T>) -> Result<()> {
    s.call(0x9027, &[], None).await?;
    Ok(())
}
/// Relative exposure commands on legacy Camera Remote bodies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum ExposureControl {
    ShutterSpeed = 0x902c,
    Aperture = 0x902d,
    Compensation = 0x902e,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum StepDirection {
    Decrement = 0,
    Increment = 1,
}
/// Request one step. Poll changed properties to observe the resulting value.
pub async fn step<T: Transport>(
    s: &mut Session<T>,
    control: ExposureControl,
    direction: StepDirection,
) -> Result<()> {
    s.call(control as u16, &[direction as u32], None).await?;
    Ok(())
}

/// Request a still in the legacy remote session. Wait for camera events
/// separately before requesting the preview. An ACK alone is not a new photo.
pub async fn shutter<T: Transport>(s: &mut Session<T>) -> Result<()> {
    Ok(s.capture(0, 0).await?)
}
pub async fn last_preview<T: Transport>(s: &mut Session<T>) -> Result<Vec<u8>> {
    Ok(s.call(0x9022, &[], None).await?.data)
}
#[derive(Debug)]
#[must_use = "stop the recording with stop_movie on the same session"]
pub struct Recording(u32);
pub async fn start_movie<T: Transport>(s: &mut Session<T>) -> Result<Recording> {
    let id = s.next_transaction();
    s.call(0x9020, &[0, 0], None).await?;
    Ok(Recording(id))
}
pub async fn stop_movie<T: Transport>(s: &mut Session<T>, recording: &Recording) -> Result<()> {
    s.call(0x9021, &[recording.0], None).await?;
    Ok(())
}
