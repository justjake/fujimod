//! How a camera finds the PC it saves to: the messages of PC AUTO SAVE's
//! discovery and registration, without the sockets that carry them.
//!
//! 1. The camera joins the network and broadcasts a [`Discover`] datagram to
//!    UDP [`REGISTER_PORT`] (to register a PC) or [`IMPORT_PORT`] (to import
//!    into the registered PC, which the datagram names).
//! 2. A PC that answers connects to the camera's TCP [`NOTIFY_PORT`], sends
//!    [`Discover::notify`] and reads the camera's acknowledgment
//!    ([`accepted`]).
//! 3. The camera connects to the PC's TCP port of the same number as the
//!    datagram's and sends a [`Request`], which ends with its last header
//!    line ([`complete`]). The PC writes [`Request::answer`] and closes.
//! 4. After an import request, the PC opens the PTP connection to the
//!    camera's [`crate::PTP_PORT`].
pub mod listener;

use crate::{Error, Result};
use std::net::Ipv4Addr;

/// The camera's TCP port that takes `NOTIFY`.
pub const NOTIFY_PORT: u16 = 51540;
/// The UDP port of an import's `DISCOVER`, and the PC's TCP port for `IMPORT`.
pub const IMPORT_PORT: u16 = 51541;
/// The UDP port of a registration's `DISCOVER`, and the PC's TCP port for `REGISTER`.
pub const REGISTER_PORT: u16 = 51542;

/// What the camera is looking for a PC to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Register,
    Import,
}

impl Purpose {
    /// The purpose of a `DISCOVER` that arrived on `port`.
    pub fn from_port(port: u16) -> Option<Self> {
        match port {
            REGISTER_PORT => Some(Self::Register),
            IMPORT_PORT => Some(Self::Import),
            _ => None,
        }
    }

    /// The UDP port its `DISCOVER` goes to, and the PC's TCP port for its request.
    pub fn port(self) -> u16 {
        match self {
            Self::Register => REGISTER_PORT,
            Self::Import => IMPORT_PORT,
        }
    }
}

/// A camera's `DISCOVER` broadcast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discover {
    pub purpose: Purpose,
    /// The registered PC the camera wants, or `None` for any PC (`*`).
    pub importer: Option<String>,
    /// The camera's address (`DSCADDR`).
    pub camera: Ipv4Addr,
}

impl Discover {
    /// Parse a datagram that arrived on UDP `port`.
    pub fn parse(port: u16, datagram: &[u8]) -> Result<Self> {
        let purpose = Purpose::from_port(port)
            .ok_or_else(|| protocol(format!("port {port} takes no DISCOVER")))?;
        let message = Message::parse(datagram);
        let [method, target, _] = message.request_line()?;
        if method != "DISCOVER" {
            return Err(protocol(format!("{method} is not DISCOVER")));
        }
        let camera = message
            .header("DSCADDR")
            .ok_or_else(|| protocol("DISCOVER has no DSCADDR".into()))?;
        Ok(Self {
            purpose,
            importer: (target != "*").then(|| target.to_owned()),
            camera: camera
                .parse()
                .map_err(|_| protocol(format!("DSCADDR {camera} is not an IPv4 address")))?,
        })
    }

    /// Whether the PC named `name` should answer.
    pub fn is_for(&self, name: &str) -> bool {
        self.importer
            .as_deref()
            .is_none_or(|importer| importer == name)
    }

    /// The `NOTIFY` the PC named `name` sends to the camera's [`NOTIFY_PORT`].
    pub fn notify(&self, name: &str) -> Vec<u8> {
        format!(
            "NOTIFY * HTTP/1.1\r\nHOST: {}:{NOTIFY_PORT}\r\nIMPORTER: {name}\r\n",
            self.camera
        )
        .into_bytes()
    }
}

/// Whether the camera's reply to `NOTIFY` accepts the PC.
pub fn accepted(reply: &[u8]) -> bool {
    reply.starts_with(OK)
}

/// Whether `bytes` hold a whole request: the camera ends it after its last
/// header line, without a blank line.
pub fn complete(bytes: &[u8]) -> bool {
    bytes.ends_with(b"\r\n")
}

/// The camera's `REGISTER` or `IMPORT` request to the PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub purpose: Purpose,
    /// The camera's network name (`DSCNAME`), such as `FUJIFILM-X70-CAFE`.
    pub camera_name: Option<String>,
    /// The camera's model (`DSCMODEL`), sent when registering.
    pub model: Option<String>,
}

impl Request {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let message = Message::parse(bytes);
        let [method, ..] = message.request_line()?;
        let purpose = match method {
            "REGISTER" => Purpose::Register,
            "IMPORT" => Purpose::Import,
            _ => return Err(protocol(format!("{method} is not REGISTER or IMPORT"))),
        };
        Ok(Self {
            purpose,
            camera_name: message.header("DSCNAME").map(str::to_owned),
            model: message.header("DSCMODEL").map(str::to_owned),
        })
    }

    /// The PC's answer, after which it closes the connection. A registration
    /// learns the folder and service the PC saves under.
    pub fn answer(&self) -> &'static [u8] {
        match self.purpose {
            Purpose::Register => {
                b"HTTP/1.1 200 OK\r\nFOLDER: guest\r\nServiceName: PCAUTOSAVE/1.0\r\n"
            }
            Purpose::Import => OK,
        }
    }
}

const OK: &[u8] = b"HTTP/1.1 200 OK\r\n";

/// HTTP-like text: a request line, then `NAME:value` header lines. Cameras
/// write some header values as raw bytes (X70 1.10 ends `HOST` with a stray
/// byte), so text is read lossily.
struct Message {
    lines: Vec<String>,
}

impl Message {
    fn parse(bytes: &[u8]) -> Self {
        Self {
            lines: String::from_utf8_lossy(bytes)
                .split("\r\n")
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
        }
    }

    fn request_line(&self) -> Result<[&str; 3]> {
        let line = self.lines.first().map(String::as_str).unwrap_or_default();
        let mut words = line.split(' ');
        match (words.next(), words.next(), words.next(), words.next()) {
            (Some(method), Some(target), Some(version), None) if version.starts_with("HTTP/") => {
                Ok([method, target, version])
            }
            _ => Err(protocol(format!("{line:?} is not a request line"))),
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.lines.iter().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

fn protocol(message: String) -> Error {
    Error::Protocol(message)
}
