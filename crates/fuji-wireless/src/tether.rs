//! Wireless tether discovery messages (PCSS), independent of socket ownership.
use crate::{Error, Result};
use futures_lite::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use std::net::{Ipv4Addr, SocketAddrV4};
pub const INVITE_PORT: u16 = 51560;
pub const DISCOVERY_PORT: u16 = 51562;
/// Endpoint used by the SDK discovery flow documented on GFX100RF 1.12.
pub const SDK_COMMAND_PORT: u16 = 15740;

/// Explicit wire variants; do not infer a transport from the camera model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryProfile {
    /// libfuji discovery: an unterminated UDP beacon and advertised DSCPORT.
    AdvertisedPort,
    /// SDK discovery: NUL-terminated beacon, ordered PCSS invitation and port 15740.
    Sdk,
}

/// Compute a directed broadcast from the caller-selected interface and its real
/// netmask. /31 and /32 interfaces have no directed broadcast for this protocol.
pub fn subnet_broadcast(local: Ipv4Addr, netmask: Ipv4Addr) -> Result<Ipv4Addr> {
    let address = u32::from(local);
    let mask = u32::from(netmask);
    let host = !mask;
    if mask == 0 || host < 3 || host & host.wrapping_add(1) != 0 {
        return Err(Error::Protocol("invalid broadcast subnet mask".into()));
    }
    Ok(Ipv4Addr::from(address | host))
}

/// A socket plan, not a socket owner. Bind the listener, UDP beacon sender and
/// subsequent command connection to this interface in the platform adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryPlan {
    pub listen: SocketAddrV4,
    pub broadcast: SocketAddrV4,
    pub profile: DiscoveryProfile,
}
impl DiscoveryPlan {
    pub fn new(local: Ipv4Addr, netmask: Ipv4Addr, profile: DiscoveryProfile) -> Result<Self> {
        Ok(Self {
            listen: SocketAddrV4::new(local, INVITE_PORT),
            broadcast: SocketAddrV4::new(subnet_broadcast(local, netmask)?, DISCOVERY_PORT),
            profile,
        })
    }
    pub fn beacon(&self) -> Vec<u8> {
        discovery_with_profile(*self.listen.ip(), self.profile)
    }
}

pub fn discovery_with_profile(local_ip: Ipv4Addr, profile: DiscoveryProfile) -> Vec<u8> {
    let mut message = discovery(local_ip);
    if profile == DiscoveryProfile::Sdk {
        message.push(0);
    }
    message
}

/// Broadcast this UDP message to the caller's selected subnet on DISCOVERY_PORT,
/// while listening on TCP INVITE_PORT. No interface or subnet is guessed.
pub fn discovery(local_ip: Ipv4Addr) -> Vec<u8> {
    format!("DISCOVERY * HTTP/1.1\r\nHOST: {local_ip}\r\nMX: 5\r\nSERVICE: PCSS/1.0\r\n")
        .into_bytes()
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub camera: SocketAddrV4,
    pub name: String,
}
impl Invitation {
    /// Parse complete header lines. DSC, DSCPORT and CAMERANAME are mandatory;
    /// duplicate fields and non-IPv4 endpoints are rejected.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_profile(bytes, DiscoveryProfile::AdvertisedPort)
    }
    /// SDK endpoint selection is explicit: the source reports a fixed 15740,
    /// even when the invitation's fourth line contains another port.
    pub fn parse_with_profile(bytes: &[u8], profile: DiscoveryProfile) -> Result<Self> {
        if bytes.len() > 4096 {
            return Err(Error::Protocol("tether invitation too large".into()));
        }
        let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        let text = std::str::from_utf8(bytes)
            .map_err(|_| Error::Protocol("invitation is not UTF-8".into()))?;
        if !text.ends_with("\r\n") {
            return Err(Error::Protocol("incomplete invitation line".into()));
        }
        if text.contains('\0') {
            return Err(Error::Protocol("embedded NUL in invitation".into()));
        }
        if profile == DiscoveryProfile::Sdk {
            let lines: Vec<&str> = text.strip_suffix("\r\n").unwrap().split("\r\n").collect();
            if lines.len() != 6
                || lines[0] != "NOTIFY * HTTP/1.1"
                || !lines[1].starts_with("DSC:")
                || !lines[2].starts_with("CAMERANAME:")
                || lines[4] != "MX: 5"
                || lines[5] != "SERVICE: PCSS/1.0"
            {
                return Err(Error::Protocol("invalid SDK PCSS invitation".into()));
            }
        }
        let mut ip = None;
        let mut port = None;
        let mut name = None;
        for line in text.split("\r\n") {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "DSC" => {
                    if ip.is_some() {
                        return Err(Error::Protocol("duplicate DSC".into()));
                    }
                    ip = Some(
                        value
                            .parse::<Ipv4Addr>()
                            .map_err(|_| Error::Protocol("invalid camera address".into()))?,
                    );
                }
                "DSCPORT" if profile == DiscoveryProfile::AdvertisedPort => {
                    if port.is_some() {
                        return Err(Error::Protocol("duplicate DSCPORT".into()));
                    }
                    port = Some(
                        value
                            .parse::<u16>()
                            .ok()
                            .filter(|p| *p != 0)
                            .ok_or_else(|| Error::Protocol("invalid camera port".into()))?,
                    );
                }
                "CAMERANAME" => {
                    if name.is_some() || value.is_empty() || value.chars().any(char::is_control) {
                        return Err(Error::Protocol("invalid camera name".into()));
                    }
                    name = Some(value.to_string());
                }
                _ => {}
            }
        }
        Ok(Self {
            camera: SocketAddrV4::new(
                ip.ok_or_else(|| Error::Protocol("missing DSC".into()))?,
                if profile == DiscoveryProfile::Sdk {
                    SDK_COMMAND_PORT
                } else {
                    port.ok_or_else(|| Error::Protocol("missing DSCPORT".into()))?
                },
            ),
            name: name.ok_or_else(|| Error::Protocol("missing CAMERANAME".into()))?,
        })
    }
}
/// Read until all required fields are complete, write the source-observed reply,
/// then return the advertised PTP endpoint. Caller validates the network peer and
/// closes this invitation stream before opening PTP. Caller supplies a deadline.
pub async fn accept<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S) -> Result<Invitation> {
    accept_with_profile(stream, DiscoveryProfile::AdvertisedPort).await
}
/// Accept the selected discovery wire variant. The caller enforces deadlines
/// and validates the returned address against its peer/subnet or relay policy.
pub async fn accept_with_profile<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    profile: DiscoveryProfile,
) -> Result<Invitation> {
    let mut bytes = Vec::new();
    let mut byte = [0; 1];
    loop {
        if bytes.len() >= 4096 {
            return Err(Error::Protocol("tether invitation too large".into()));
        }
        stream.read_exact(&mut byte).await.map_err(io)?;
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n") {
            // Only attempt final parsing after all fields have appeared, so an
            // invalid value is reported rather than mistaken for fragmentation.
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| Error::Protocol("invitation is not UTF-8".into()))?;
            let complete = match profile {
                DiscoveryProfile::AdvertisedPort => ["DSC:", "DSCPORT:", "CAMERANAME:"]
                    .iter()
                    .all(|key| text.split("\r\n").any(|line| line.starts_with(key))),
                DiscoveryProfile::Sdk => text.split_terminator("\r\n").count() >= 6,
            };
            if complete {
                let invite = Invitation::parse_with_profile(&bytes, profile)?;
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\n\0")
                    .await
                    .map_err(io)?;
                stream.flush().await.map_err(io)?;
                return Ok(invite);
            }
        }
    }
}
fn io(e: std::io::Error) -> Error {
    Error::Ptp(fujimod_ptp::Error::Transport(e.to_string()))
}
