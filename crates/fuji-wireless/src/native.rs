//! Direct Camera Remote / XApp TCP access on a network already selected by the host.
//! For platforms requiring per-socket interface binding use a custom Connector.
use crate::{
    Camera, Client, Error, PTP_PORT, Result,
    client::{CameraSession, Purpose},
    connect_camera_remote,
    remote::{EVENT_PORT, VIDEO_PORT},
    remote_session::{Connector, bounded},
};
use async_net::TcpStream;
use std::{
    future::Future,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

/// One camera, including the command connection's observed local IPv4 address.
pub struct Sockets {
    camera: Ipv4Addr,
    local: Ipv4Addr,
}
impl Sockets {
    pub fn local(&self) -> Ipv4Addr {
        self.local
    }
    pub fn peer(&self) -> Ipv4Addr {
        self.camera
    }
}

fn io(error: std::io::Error) -> Error {
    Error::Ptp(fujimod_ptp::Error::Transport(error.to_string()))
}

async fn tcp(address: SocketAddrV4, expected: Option<Ipv4Addr>) -> Result<(TcpStream, Ipv4Addr)> {
    let stream = TcpStream::connect(SocketAddr::V4(address))
        .await
        .map_err(io)?;
    let SocketAddr::V4(local) = stream.local_addr().map_err(io)? else {
        return Err(Error::Protocol("expected an IPv4 camera network".into()));
    };
    if expected.is_some_and(|addr| addr != *local.ip()) {
        return Err(Error::Protocol("camera route changed local address".into()));
    }
    // The camera separates command and data by TCP read. Keep Nagle enabled.
    if stream.nodelay().map_err(io)? {
        return Err(Error::Protocol(
            "camera TCP socket has Nagle disabled".into(),
        ));
    }
    Ok((stream, *local.ip()))
}

impl Connector for Sockets {
    type Stream = TcpStream;
    async fn connect(&mut self, port: u16) -> Result<TcpStream> {
        if !matches!(port, EVENT_PORT | VIDEO_PORT) {
            return Err(Error::Protocol("unexpected camera stream port".into()));
        }
        Ok(tcp(SocketAddrV4::new(self.camera, port), Some(self.local))
            .await?
            .0)
    }
}

/// The caller owns shutdown. Call session.close even after setup or command errors.
#[must_use = "close the camera session before dropping the direct link"]
pub struct Direct {
    pub camera: Camera,
    pub session: CameraSession<TcpStream>,
    pub sockets: Sockets,
}

/// Connect once to the camera's command port. If supplied, check the local
/// address before identifying the client. This checks routing after TCP connect
/// and cannot select or authenticate a network.
pub async fn open(
    camera: Ipv4Addr,
    expected_local: Option<Ipv4Addr>,
    name: &str,
    purpose: Purpose,
    timeout: Duration,
    canceled: impl Future<Output = ()>,
) -> Result<Direct> {
    open_at(
        SocketAddrV4::new(camera, PTP_PORT),
        expected_local,
        name,
        purpose,
        timeout,
        canceled,
    )
    .await
}

async fn open_at(
    address: SocketAddrV4,
    expected_local: Option<Ipv4Addr>,
    name: &str,
    purpose: Purpose,
    timeout: Duration,
    canceled: impl Future<Output = ()>,
) -> Result<Direct> {
    let ip = *address.ip();
    if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
        return Err(Error::Protocol("expected a single camera address".into()));
    }
    Client::camera_remote(name, Ipv4Addr::UNSPECIFIED)?;
    bounded(timeout, canceled, async {
        let (socket, local) = tcp(address, expected_local).await?;
        let client = Client::camera_remote(name, local)?;
        let (command, camera) = connect_camera_remote(socket, &client).await?;
        Ok(Direct {
            camera,
            session: CameraSession::new(command, purpose),
            sockets: Sockets { camera: ip, local },
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Access;
    use futures_lite::{
        future::{block_on, zip},
        io::{AsyncReadExt, AsyncWriteExt},
    };
    use std::future::pending;
    const TIME: Duration = Duration::from_secs(3);
    const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

    async fn listener() -> (async_net::TcpListener, SocketAddrV4) {
        let listener = async_net::TcpListener::bind((LOCAL, 0)).await.unwrap();
        let SocketAddr::V4(addr) = listener.local_addr().unwrap() else {
            unreachable!()
        };
        (listener, addr)
    }

    #[test]
    fn direct_introduction_preserves_offer_and_closes_once() {
        block_on(async {
            let (l, addr) = listener().await;
            let peer = async {
                let (mut stream, _) = l.accept().await.map_err(io)?;
                let mut intro = [0; 82];
                stream.read_exact(&mut intro).await.map_err(io)?;
                assert_eq!(&intro[24..28], &u32::from(LOCAL).to_le_bytes());
                assert_eq!(&intro[28..36], b"A\0P\0P\0\0\0");
                let mut ack = vec![36, 0, 0, 0, 2, 0, 0, 0];
                ack.extend([0; 20]);
                ack.extend(b"X\x007\x000\x00\x00\x00");
                stream.write_all(&ack).await.map_err(io)?;
                for (code, tx, length) in [(2, 1, 16), (3, 2, 12)] {
                    let mut cmd = vec![0; length];
                    stream.read_exact(&mut cmd).await.map_err(io)?;
                    assert_eq!(&cmd[4..12], &[1, 0, code, 0x10, tx, 0, 0, 0]);
                    stream
                        .write_all(&[12, 0, 0, 0, 3, 0, 1, 0x20, tx, 0, 0, 0])
                        .await
                        .map_err(io)?;
                }
                assert_eq!(stream.read(&mut [0; 1]).await.map_err(io)?, 0);
                Ok(())
            };
            let client = async {
                let mut direct =
                    open_at(addr, Some(LOCAL), "APP", Purpose::Receive, TIME, pending())
                        .await
                        .unwrap();
                assert_eq!(direct.camera.name, "X70");
                assert_eq!(direct.sockets.local(), LOCAL);
                assert_eq!(direct.sockets.peer(), LOCAL);
                assert!(direct.sockets.connect(PTP_PORT).await.is_err());
                let access = Access {
                    polls: 1,
                    interval: Duration::ZERO,
                };
                assert!(
                    direct
                        .session
                        .open_gallery(access, 1, TIME, pending())
                        .await
                        .is_err()
                );
                assert_eq!(direct.session.import().unwrap().next_transaction(), 2);
                direct.session.close(TIME).await.unwrap();
                assert!(direct.session.import().is_none());
                direct.session.close(TIME).await.unwrap();
            };
            zip(bounded(TIME, pending(), peer), client).await.0.unwrap();
        })
    }

    #[test]
    fn mismatched_route_never_sends_an_introduction() {
        block_on(async {
            let (l, addr) = listener().await;
            let peer = async {
                let (mut stream, _) = l.accept().await.map_err(io)?;
                assert_eq!(stream.read(&mut [0; 1]).await.map_err(io)?, 0);
                Ok(())
            };
            let request = open_at(
                addr,
                Some(Ipv4Addr::new(192, 0, 2, 9)),
                "APP",
                Purpose::Browse,
                TIME,
                pending(),
            );
            let (received, opened) = zip(bounded(TIME, pending(), peer), request).await;
            received.unwrap();
            assert!(matches!(opened, Err(Error::Protocol(_))));
        })
    }

    #[test]
    fn reject_bad_addresses_names_and_cancellation_before_connect() {
        block_on(async {
            for ip in [
                Ipv4Addr::UNSPECIFIED,
                Ipv4Addr::BROADCAST,
                Ipv4Addr::new(224, 0, 0, 1),
            ] {
                assert!(matches!(
                    open(ip, None, "APP", Purpose::Remote, TIME, pending()).await,
                    Err(Error::Protocol(_))
                ));
            }
            assert!(matches!(
                open(LOCAL, None, "", Purpose::Browse, TIME, pending()).await,
                Err(Error::Protocol(_))
            ));
            assert!(matches!(
                open(LOCAL, None, "APP", Purpose::Browse, TIME, async {}).await,
                Err(Error::Canceled)
            ));
        });
    }
}

#[cfg(test)]
mod capture_test;
