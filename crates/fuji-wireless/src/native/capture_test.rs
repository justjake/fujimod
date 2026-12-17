//! Three independent loopback sockets. Wait for real requests before replying
//! so the client cannot get the completion event before fetching the preview.
use super::*;
use crate::{client::Access, remote_session::Entry};
use async_net::TcpListener;
use fujimod_ptp::{Container, ContainerKind, StreamTransport, Transport};
use futures_lite::{
    future::{block_on, zip},
    io::{AsyncReadExt, AsyncWriteExt},
};
use std::future::pending;

const TIME: Duration = Duration::from_secs(10);
const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
struct Routes {
    events: SocketAddrV4,
    video: SocketAddrV4,
    opened: Vec<u16>,
}
impl Connector for Routes {
    type Stream = TcpStream;
    async fn connect(&mut self, port: u16) -> Result<TcpStream> {
        self.opened.push(port);
        let addr = match port {
            EVENT_PORT => self.events,
            VIDEO_PORT => self.video,
            _ => panic!("unexpected port"),
        };
        Ok(tcp(addr, Some(LOCAL)).await?.0)
    }
}
async fn listener() -> (TcpListener, SocketAddrV4) {
    let listener = TcpListener::bind((LOCAL, 0)).await.unwrap();
    let SocketAddr::V4(addr) = listener.local_addr().unwrap() else {
        unreachable!()
    };
    (listener, addr)
}

async fn reply(
    stream: &mut StreamTransport<TcpStream>,
    tx: u32,
    op: u16,
    params: &[u32],
    body: &[u8],
) -> Result<()> {
    let command = stream.receive().await?;
    assert_eq!(command.kind, ContainerKind::Command);
    assert_eq!((command.code, command.transaction), (op, tx));
    assert_eq!(
        command.payload,
        params
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect::<Vec<_>>()
    );
    if op == 0x1016 {
        let phase = stream.receive().await?;
        assert_eq!(phase.kind, ContainerKind::Data);
        assert_eq!((phase.code, phase.transaction), (op, tx));
        assert_eq!(phase.payload, body);
    } else if !body.is_empty() {
        stream
            .send(Container {
                kind: ContainerKind::Data,
                code: op,
                transaction: tx,
                payload: body,
            })
            .await?;
    }
    stream
        .send(Container {
            kind: ContainerKind::Response,
            code: 0x2001,
            transaction: tx,
            payload: &[],
        })
        .await?;
    Ok(())
}

async fn notify(stream: &mut TcpStream, code: u16, tx: u32, size: u32) -> Result<()> {
    let mut packet = vec![28, 0, 0, 0, 4, 0];
    packet.extend(code.to_le_bytes());
    for word in [1, tx, tx, size, 0] {
        packet.extend(word.to_le_bytes());
    }
    for chunk in packet.chunks(7) {
        stream.write_all(chunk).await.map_err(io)?;
    }
    Ok(())
}

async fn grant_legacy_access(commands: &TcpListener) -> Result<StreamTransport<TcpStream>> {
    let (mut socket, _) = commands.accept().await.map_err(io)?;
    socket.read_exact(&mut [0; 82]).await.map_err(io)?;
    let mut ack = vec![36, 0, 0, 0, 2, 0, 0, 0];
    ack.extend([0; 20]);
    ack.extend(b"X\x007\x000\x00\x00\x00");
    socket.write_all(&ack).await.map_err(io)?;
    let mut stream = StreamTransport::new(socket);
    let cmd = &mut stream;
    reply(cmd, 1, 0x1002, &[1], &[]).await?;
    reply(cmd, 2, 0x1015, &[0xd212], &[1, 0, 0, 0xdf, 2, 0, 0, 0]).await?;
    for (tx, property, value) in [
        (3, 0xdf22, 1u32),
        (4, 0xdf24, 1),
        (5, 0xdf25, 0),
        (6, 0xdf28, 0),
    ] {
        reply(cmd, tx, 0x1015, &[property], &value.to_le_bytes()).await?;
    }
    Ok(stream)
}

#[test]
fn location_uses_one_command_connection_and_closes_after_one_write() {
    block_on(async {
        let (commands, addr) = listener().await;
        let fix = crate::geotag::LegacyLocation::from_degrees(-10., 20., "2026:01:01 01:02:03.004")
            .unwrap();
        let camera = async {
            let cmd = &mut grant_legacy_access(&commands).await?;
            reply(cmd, 7, 0x1016, &[0xdf01], &10u16.to_le_bytes()).await?;
            reply(cmd, 8, 0x1015, &[0xdf31], &2u32.to_le_bytes()).await?;
            reply(cmd, 9, 0x1016, &[0xdf31], &2u32.to_le_bytes()).await?;
            reply(cmd, 10, 0x1016, &[0xd500], &fix.encode()).await?;
            reply(cmd, 11, 0x1003, &[], &[]).await
        };
        let phone = async {
            let mut link = open_at(
                addr,
                Some(LOCAL),
                "FujiMod",
                Purpose::Geotag,
                TIME,
                pending(),
            )
            .await?;
            let access = Access {
                polls: 1,
                interval: Duration::ZERO,
            };
            assert!(link.session.import().is_none());
            link.session
                .send_location(access, TIME, pending(), || Some(fix.clone()))
                .await?;
            assert!(
                link.session
                    .send_location(access, TIME, pending(), || panic!("repeat disclosure"))
                    .await
                    .is_err()
            );
            link.session.close(TIME).await.unwrap();
            Ok(())
        };
        let (a, b) = zip(
            bounded(TIME, pending(), camera),
            bounded(TIME, pending(), phone),
        )
        .await;
        a.unwrap();
        b.unwrap();
    });
}

#[test]
fn legacy_live_frame_exposure_preview_and_teardown() {
    block_on(async {
        let (commands, addr) = listener().await;
        let (events, event_addr) = listener().await;
        let (video, video_addr) = listener().await;
        let camera = async {
            let cmd = &mut grant_legacy_access(&commands).await?;
            reply(cmd, 7, 0x1016, &[0xdf01], &[5, 0]).await?;
            reply(cmd, 8, 0x1015, &[0xdf24], &[1, 0]).await?;
            reply(cmd, 9, 0x1016, &[0xdf24], &0x200ffu32.to_le_bytes()).await?;
            reply(cmd, 10, 0x902b, &[], &[4, 0, 0, 0]).await?;
            reply(cmd, 11, 0x101c, &[0, 0], &[]).await?;
            reply(cmd, 12, 0x1015, &[0xd212], &[0, 0]).await?;
            let (mut events, _) = events.accept().await.map_err(io)?;
            let (mut video, _) = video.accept().await.map_err(io)?;
            let mut frame = [0; 21];
            frame[0] = 21;
            frame[18..].copy_from_slice(b"abc");
            video.write_all(&frame).await.map_err(io)?;
            reply(cmd, 13, 0x100e, &[0, 0], &[]).await?;
            notify(&mut events, 0xc004, 13, 0).await?;
            notify(&mut events, 0xc001, 13, 5).await?;
            reply(cmd, 14, 0x9022, &[], b"still").await?;
            notify(&mut events, 0x400d, 14, 0).await?;
            reply(cmd, 15, 0x1018, &[11], &[]).await?;
            reply(cmd, 16, 0x1003, &[], &[]).await?;
            Ok(())
        };
        let operator = async {
            let mut direct =
                open_at(addr, Some(LOCAL), "APP", Purpose::Remote, TIME, pending()).await?;
            let mut routes = Routes {
                events: event_addr,
                video: video_addr,
                opened: vec![],
            };
            let access = Access {
                polls: 1,
                interval: Duration::ZERO,
            };
            direct
                .session
                .start_remote(
                    &mut routes,
                    Entry::LegacyDirect,
                    access,
                    1024,
                    TIME,
                    pending(),
                )
                .await?;
            assert_eq!(routes.opened, [EVENT_PORT, VIDEO_PORT]);
            let remote = direct.session.remote().unwrap();
            assert_eq!(remote.streams.frame(TIME, pending()).await?.payload, b"abc");
            assert_eq!(
                remote
                    .shooting
                    .capture_photo(&mut remote.streams.events, 1024, TIME, pending())
                    .await?,
                b"still"
            );
            assert_eq!(remote.shooting.take_capture_notifications().len(), 3);
            direct.session.close(TIME).await.unwrap();
            Ok(())
        };
        let (server, client) = zip(
            bounded(TIME, pending(), camera),
            bounded(TIME, pending(), operator),
        )
        .await;
        client.unwrap();
        server.unwrap();
    });
}
