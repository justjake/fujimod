#[path = "handoff/ble.rs"]
mod ble;
#[path = "common/ble_contract.rs"]
mod ble_contract;
#[path = "handoff/lifecycle.rs"]
mod lifecycle;
#[path = "handoff/sdk_tether.rs"]
mod sdk_tether;
use fujimod::camera::{
    bluetooth::{WifiAuthentication, WifiCredentials, WifiFunction},
    handoff::{CleanupError, Link, Network},
    wireless::{
        Error, PTP_PORT, Result,
        client::Access,
        remote::{EVENT_PORT, VIDEO_PORT},
        remote_session::{Connector, Entry},
    },
};
use futures_lite::{
    future::{block_on, pending},
    io::{AsyncRead, AsyncWrite, Cursor},
};
use std::{
    io,
    net::Ipv4Addr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};

const TIME: Duration = Duration::from_secs(3);
const ACCESS: Access = Access {
    polls: 1,
    interval: Duration::ZERO,
};

#[derive(Clone, Default)]
struct Log {
    ports: Vec<u16>,
    sent: Vec<u8>,
    joins: usize,
    departures: usize,
    camera_network_selected: bool,
}
type History = Arc<Mutex<Log>>;

struct Stream {
    bytes: Cursor<Vec<u8>>,
    stall_at_eof: bool,
    history: History,
}
impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        dst: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        if self.stall_at_eof && self.bytes.position() == self.bytes.get_ref().len() as u64 {
            return Poll::Pending;
        }
        Pin::new(&mut self.bytes).poll_read(cx, dst)
    }
}
impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.history.lock().unwrap().sent.extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
#[derive(Default)]
struct Adapter {
    history: History,
    replies: Vec<u8>,
    hang: bool,
    fail_departure: bool,
    fail_video: bool,
    fail_socket: bool,
    stall_at_eof: bool,
    stall_first_leave: bool,
}
impl Network for Adapter {
    async fn join(&mut self, c: &WifiCredentials) -> Result<Ipv4Addr> {
        assert_eq!(c.ssid, "TEST-AP");
        assert_eq!(c.authentication, WifiAuthentication::Open);
        {
            let mut log = self.history.lock().unwrap();
            assert!(!log.camera_network_selected);
            log.camera_network_selected = true;
            log.joins += 1;
        }
        if self.hang {
            pending::<()>().await;
        }
        Ok(Ipv4Addr::new(192, 168, 0, 7))
    }
    async fn leave(&mut self) -> Result<()> {
        self.history.lock().unwrap().departures += 1;
        if std::mem::take(&mut self.stall_first_leave) {
            pending::<()>().await;
        }
        if std::mem::take(&mut self.fail_departure) {
            return Err(Error::Protocol("leave".into()));
        }
        let mut log = self.history.lock().unwrap();
        assert!(log.camera_network_selected);
        log.camera_network_selected = false;
        Ok(())
    }
}
impl Connector for Adapter {
    type Stream = Stream;
    async fn connect(&mut self, port: u16) -> Result<Stream> {
        self.history.lock().unwrap().ports.push(port);
        if self.fail_socket {
            return Err(Error::Ptp(fujimod::camera::ptp::Error::Transport(
                "socket denied".into(),
            )));
        }
        if self.fail_video && port == VIDEO_PORT {
            return Err(Error::Protocol("video".into()));
        }
        Ok(Stream {
            bytes: Cursor::new(std::mem::take(&mut self.replies)),
            stall_at_eof: self.stall_at_eof,
            history: self.history.clone(),
        })
    }
}
fn packet(kind: u16, code: u16, transaction: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = ((12 + body.len()) as u32).to_le_bytes().to_vec();
    bytes.extend(kind.to_le_bytes());
    bytes.extend(code.to_le_bytes());
    bytes.extend(transaction.to_le_bytes());
    bytes.extend(body);
    bytes
}
fn ok(transaction: u32) -> Vec<u8> {
    packet(3, 0x2001, transaction, &[])
}
fn data(transaction: u32, payload: &[u8]) -> Vec<u8> {
    [packet(2, 0, transaction, payload), ok(transaction)].concat()
}
fn intro() -> Vec<u8> {
    let mut bytes = vec![36, 0, 0, 0, 2, 0, 0, 0];
    bytes.extend([0; 20]);
    bytes.extend(b"X\x007\x000\x00\x00\x00");
    bytes.extend(ok(1));
    bytes
}
fn access(remote: bool) -> Vec<u8> {
    let mut bytes = intro();
    bytes.extend(data(2, &[1, 0, 0, 0xdf, 2, 0, 0, 0]));
    for index in 3..=6 {
        bytes.extend(data(
            index,
            &u32::from(index == 3 || (remote && index == 4)).to_le_bytes(),
        ));
    }
    bytes
}

#[test]
fn gallery_keeps_ble_name_and_bound_interface_and_releases_once() {
    block_on(async {
        let (mut platform, handoff) = ble::ready(WifiFunction::InCameraViewing).await;
        let net = Adapter {
            replies: [
                access(false),
                ok(7),
                data(8, &[0, 0]),
                data(9, &[1, 0]),
                ok(10),
                data(11, &[2, 0]),
                data(12, &[0, 0]),
                ok(13),
            ]
            .concat(),
            ..Default::default()
        };
        let history = net.history.clone();
        let mut link = Link::new(handoff, net);
        link.connect(TIME, pending()).await.unwrap();
        assert_eq!(link.camera().unwrap().name, "X70");
        assert!(link.connect(TIME, pending()).await.is_err());
        assert!(link.import().is_none());
        assert!(
            link.start_remote(Entry::XApp, ACCESS, 1024, TIME, pending())
                .await
                .is_err()
        );
        let limits = fujimod::camera::photos::CatalogLimits {
            max_objects: 5,
            max_page: 2,
            max_thumbnail_bytes: 1024,
        };
        assert!(link.photos(limits).is_err());
        link.open_gallery(ACCESS, 5, TIME, pending()).await.unwrap();
        assert_eq!(link.photos(limits).unwrap().len(), 2);
        assert_eq!(link.gallery().unwrap().1.gallery.handles, [1, 2]);
        assert_eq!(platform.disconnects, 0);
        link.close(&mut platform, TIME).await.unwrap();
        link.close(&mut platform, TIME).await.unwrap();
        assert!(link.gallery().is_none());
        assert!(link.photos(limits).is_err());
        assert_eq!(platform.disconnects, 1);
        let log = history.lock().unwrap();
        assert_eq!((log.joins, log.departures), (1, 1));
        assert_eq!(log.ports, [PTP_PORT]);
        assert_eq!(&log.sent[24..28], &[7, 0, 168, 192]);
        assert_eq!(&log.sent[28..42], b"T\0E\0S\0T\0A\0P\0P\0");
        assert!(log.sent.ends_with(&packet(1, 0x1003, 13, &[])));
    });
}
#[test]
fn direct_remote_terminates_capture_even_on_video_connection_failure() {
    block_on(async {
        for fail_video in [false, true] {
            let (mut platform, handoff) = ble::ready(WifiFunction::RemoteShooting).await;
            let net = Adapter {
                replies: [
                    access(true),
                    ok(7),
                    data(8, &[1, 0]),
                    ok(9),
                    data(10, &[4, 0]),
                    ok(11),
                    data(12, &[0, 0]),
                    ok(13),
                    ok(14),
                ]
                .concat(),
                fail_video,
                ..Default::default()
            };
            let history = net.history.clone();
            let mut link = Link::new(handoff, net);
            link.connect(TIME, pending()).await.unwrap();
            assert!(
                link.open_gallery(ACCESS, 10, TIME, pending())
                    .await
                    .is_err()
            );
            let result = link
                .start_remote(Entry::LegacyDirect, ACCESS, 1024, TIME, pending())
                .await;
            assert_eq!(result.is_err(), fail_video, "{result:?}");
            assert_eq!(link.remote().is_some(), !fail_video);
            link.close(&mut platform, TIME).await.unwrap();
            let log = history.lock().unwrap();
            assert_eq!(log.ports, [PTP_PORT, EVENT_PORT, VIDEO_PORT]);
            assert!(
                log.sent.ends_with(
                    &[
                        packet(1, 0x1018, 13, &11u32.to_le_bytes()),
                        packet(1, 0x1003, 14, &[])
                    ]
                    .concat()
                )
            );
        }
    });
}
#[test]
fn interrupted_join_retains_registration_and_cleanup_errors() {
    block_on(async {
        let (mut platform, handoff) = ble::ready(WifiFunction::ImportImage).await;
        let saved = handoff.registered.saved().clone();
        let net = Adapter {
            hang: true,
            fail_departure: true,
            ..Default::default()
        };
        let history = net.history.clone();
        let mut link = Link::new(handoff, net);
        assert!(matches!(
            link.connect(TIME, futures_timer::Delay::new(Duration::from_millis(20)))
                .await,
            Err(Error::Canceled)
        ));
        assert_eq!(link.saved(), &saved);
        assert!(link.connect(TIME, pending()).await.is_err());
        platform.fail_disconnect = true;
        let errors = link.close(&mut platform, TIME).await.unwrap_err();
        assert!(matches!(
            errors.as_slice(),
            [CleanupError::Network(_), CleanupError::Disconnect(_)]
        ));
        platform.fail_disconnect = false;
        link.close(&mut platform, TIME).await.unwrap();
        assert_eq!(platform.disconnects, 2);
        let log = history.lock().unwrap();
        assert_eq!((log.joins, log.departures), (1, 2));
        assert!(log.ports.is_empty());
    });
}
#[test]
fn import_leaves_initial_events_to_receiver_and_close_proceeds_after_ptp_failure() {
    block_on(async {
        let (mut platform, handoff) = ble::ready(WifiFunction::ImportImage).await;
        let net = Adapter {
            replies: [intro(), packet(3, 0x2002, 2, &[])].concat(),
            ..Default::default()
        };
        let history = net.history.clone();
        let mut link = Link::new(handoff, net);
        link.connect(TIME, pending()).await.unwrap();
        assert_eq!(link.import().unwrap().next_transaction(), 2);
        let errors = link.close(&mut platform, TIME).await.unwrap_err();
        assert!(matches!(errors.as_slice(), [CleanupError::Command(_)]));
        assert_eq!(history.lock().unwrap().departures, 1);
        assert_eq!(platform.disconnects, 1);
    });
}

#[test]
fn reject_unmatched_remote_before_mode_writes() {
    block_on(async {
        let (mut platform, handoff) = ble::ready(WifiFunction::RemoteShooting).await;
        let net = Adapter {
            replies: [access(false), ok(7)].concat(),
            ..Default::default()
        };
        let history = net.history.clone();
        let mut link = Link::new(handoff, net);
        link.connect(TIME, pending()).await.unwrap();
        assert!(
            link.start_remote(Entry::XApp, ACCESS, 1024, TIME, pending())
                .await
                .is_err()
        );
        assert!(link.remote().is_none());
        link.close(&mut platform, TIME).await.unwrap();
        let log = history.lock().unwrap();
        assert_eq!(log.ports, [PTP_PORT]);
        assert!(log.sent.ends_with(&packet(1, 0x1003, 7, &[])));
    });
}

#[test]
fn dropped_join_and_preflight_rejection_leave_only_acquired_resources() {
    block_on(async {
        for bad_name in [true, false] {
            let name = if bad_name {
                "012345678901234567890123456"
            } else {
                "TESTAPP"
            };
            let (mut platform, handoff) = ble::named(WifiFunction::InCameraViewing, name).await;
            let net = Adapter {
                hang: true,
                ..Default::default()
            };
            let history = net.history.clone();
            let mut link = Link::new(handoff, net);
            if bad_name {
                assert!(link.connect(TIME, pending()).await.is_err());
            } else {
                assert!(
                    futures_lite::future::poll_once(link.connect(TIME, pending()))
                        .await
                        .is_none()
                );
            }
            link.close(&mut platform, TIME).await.unwrap();
            assert_eq!(platform.disconnects, 1);
            let log = history.lock().unwrap();
            assert_eq!(log.joins, usize::from(!bad_name));
            assert_eq!(log.departures, log.joins);
            assert!(log.ports.is_empty());
        }
    });
}
