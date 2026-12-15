//! SDK-profile PCSS followed by a caller-selected standard PTP/IP peer.
//! This tests composition of the public APIs. The discovery port does not
//! establish the command dialect used by any physical camera.
use super::{History, Stream, block_on};
use fujimod::camera::{
    fuji::tether::{Tether, Timing},
    ptp::{self, ip},
    wireless::tether::{DiscoveryPlan, DiscoveryProfile, accept_with_profile},
};
use futures_lite::io::{AsyncWriteExt, Cursor};
use std::net::{Ipv4Addr, SocketAddrV4};

fn stream(bytes: Vec<u8>) -> Stream {
    Stream {
        bytes: Cursor::new(bytes),
        stall_at_eof: false,
        history: History::default(),
    }
}

fn packet(kind: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = ((8 + body.len()) as u32).to_le_bytes().to_vec();
    bytes.extend(kind.to_le_bytes());
    bytes.extend(body);
    bytes
}

fn identity(guid: u8, name: &str) -> Vec<u8> {
    let mut body = vec![guid; 16];
    for u in name.encode_utf16().chain([0]) {
        body.extend(u.to_le_bytes());
    }
    body.extend(ip::VERSION.to_le_bytes());
    body
}

fn device_info(properties: &[u16]) -> Vec<u8> {
    let mut bytes = vec![100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let operations = [
        ptp::OPEN_SESSION,
        ptp::CLOSE_SESSION,
        ptp::GET_DEVICE_INFO,
        ptp::GET_DEVICE_PROP_VALUE,
        ptp::SET_DEVICE_PROP_VALUE,
    ];
    for values in [operations.as_slice(), &[], properties, &[], &[]] {
        bytes.extend((values.len() as u32).to_le_bytes());
        bytes.extend(values.iter().flat_map(|v| v.to_le_bytes()));
    }
    for text in ["FUJIFILM", "TEST", "1", ""] {
        ptp::write_string(&mut bytes, text);
    }
    bytes
}

fn phase(out: &mut Vec<u8>, tx: u32, data: &[u8]) {
    let mut start = tx.to_le_bytes().to_vec();
    start.extend((data.len() as u64).to_le_bytes());
    out.extend(packet(9, &start));
    let mut end = tx.to_le_bytes().to_vec();
    end.extend(data);
    out.extend(packet(12, &end));
}

struct Peer {
    replies: Vec<u8>,
    expected: Vec<u8>,
    tx: u32,
}

impl Peer {
    fn new(properties: &[u16]) -> Self {
        let mut ack = 42u32.to_le_bytes().to_vec();
        ack.extend(identity(3, "PTP name"));
        let mut peer = Self {
            replies: packet(2, &ack),
            expected: packet(1, &identity(1, "Host")),
            tx: 1,
        };
        peer.operation(ptp::OPEN_SESSION, &[1], None, None, &[]);
        peer.operation(
            ptp::GET_DEVICE_INFO,
            &[],
            None,
            Some(&device_info(properties)),
            &[],
        );
        peer
    }

    fn operation(
        &mut self,
        code: u16,
        params: &[u32],
        upload: Option<u16>,
        download: Option<&[u8]>,
        response: &[u32],
    ) {
        let mut body = if upload.is_some() { 2u32 } else { 1u32 }
            .to_le_bytes()
            .to_vec();
        body.extend(code.to_le_bytes());
        body.extend(self.tx.to_le_bytes());
        body.extend(params.iter().flat_map(|v| v.to_le_bytes()));
        self.expected.extend(packet(6, &body));
        if let Some(value) = upload {
            phase(&mut self.expected, self.tx, &value.to_le_bytes());
        }
        if let Some(bytes) = download {
            phase(&mut self.replies, self.tx, bytes);
        }
        let mut result = ptp::RESPONSE_OK.to_le_bytes().to_vec();
        result.extend(self.tx.to_le_bytes());
        result.extend(response.iter().flat_map(|v| v.to_le_bytes()));
        self.replies.extend(packet(7, &result));
        self.tx += 1;
    }

    fn read_priority(&mut self, value: u16) {
        self.operation(
            ptp::GET_DEVICE_PROP_VALUE,
            &[0xd207],
            None,
            Some(&value.to_le_bytes()),
            &[],
        );
    }
    fn set_priority(&mut self, value: u16) {
        self.operation(
            ptp::SET_DEVICE_PROP_VALUE,
            &[0xd207],
            Some(value),
            None,
            &[],
        );
    }

    async fn exercise(mut self, should_acquire: bool) {
        self.operation(ptp::CLOSE_SESSION, &[], None, None, &[]);
        let plan = DiscoveryPlan::new(
            Ipv4Addr::new(192, 0, 2, 7),
            Ipv4Addr::new(255, 255, 255, 192),
            DiscoveryProfile::Sdk,
        )
        .unwrap();
        assert_eq!(
            plan.broadcast,
            "192.0.2.63:51562".parse::<SocketAddrV4>().unwrap()
        );
        assert_eq!(plan.listen.port(), 51560);
        assert_eq!(
            plan.beacon(),
            b"DISCOVERY * HTTP/1.1\r\nHOST: 192.0.2.7\r\nMX: 5\r\nSERVICE: PCSS/1.0\r\n\0"
        );
        let mut incoming = stream(b"NOTIFY * HTTP/1.1\r\nDSC: 192.0.2.12\r\nCAMERANAME: PCSS name\r\nDSCPORT: 55740\r\nMX: 5\r\nSERVICE: PCSS/1.0\r\n".to_vec());
        let invitation = accept_with_profile(&mut incoming, plan.profile)
            .await
            .unwrap();
        incoming.close().await.unwrap();
        assert_eq!(
            incoming.history.lock().unwrap().sent,
            b"HTTP/1.1 200 OK\r\n\0"
        );
        assert_eq!(invitation.name, "PCSS name");
        assert_eq!(
            invitation.camera,
            SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 12), ip::PORT)
        );
        let initiator = ip::Initiator {
            guid: [1; 16],
            name: "Host".into(),
        };
        let (command, event, responder) = ip::initialize(
            stream(self.replies),
            stream(packet(4, &[])),
            &initiator,
            ip::Limits::default(),
        )
        .await
        .unwrap();
        assert_eq!(responder.name, "PTP name");
        let mut session = ptp::Session::open_at(command, 1).await.unwrap();
        if should_acquire {
            let mut tether = Tether::wireless(&mut session, Timing::default())
                .await
                .unwrap();
            tether.release().await.unwrap();
            tether.release().await.unwrap();
        } else {
            assert!(matches!(
                Tether::wireless(&mut session, Timing::default()).await,
                Err(ptp::Error::Protocol(_))
            ));
        }
        let command = session.close().await.unwrap().into_inner();
        assert_eq!(command.history.lock().unwrap().sent, self.expected);
        assert_eq!(
            command.bytes.position() as usize,
            command.bytes.get_ref().len()
        );
        assert_eq!(
            event.into_inner().history.lock().unwrap().sent,
            packet(3, &42u32.to_le_bytes())
        );
    }
}

#[test]
fn sdk_discovery_then_standard_ptpip_returns_camera_priority_once() {
    block_on(async {
        for priority in [1, 2] {
            let mut peer = Peer::new(&[0xd207, 0xd208]);
            peer.read_priority(priority);
            if priority == 1 {
                peer.set_priority(2);
                peer.read_priority(2);
            }
            peer.read_priority(2);
            peer.set_priority(1);
            peer.read_priority(1);
            peer.exercise(true).await;
        }
    });
}

#[test]
fn malformed_priority_or_missing_controls_never_authorize_a_write() {
    block_on(async {
        Peer::new(&[0xd207]).exercise(false).await;
        let mut peer = Peer::new(&[0xd207, 0xd208]);
        peer.operation(
            ptp::GET_DEVICE_PROP_VALUE,
            &[0xd207],
            None,
            Some(&[1, 0]),
            &[2],
        );
        peer.exercise(false).await;
    });
}
