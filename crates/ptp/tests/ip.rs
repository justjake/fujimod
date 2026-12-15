use fujimod_ptp::{Container, ContainerKind, EventSource, Session, Transport, ip::*};
use futures_lite::{
    future::{block_on, poll_once},
    io::{AsyncRead, AsyncWrite},
};
use std::{
    collections::VecDeque,
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
#[derive(Clone)]
struct Sent(Arc<Mutex<Vec<u8>>>);
struct Socket {
    input: VecDeque<u8>,
    sent: Sent,
    fragment: usize,
    pending: bool,
}
impl Socket {
    fn new(input: Vec<u8>) -> (Self, Sent) {
        let sent = Sent(Arc::new(Mutex::new(vec![])));
        (
            Self {
                input: input.into(),
                sent: sent.clone(),
                fragment: 3,
                pending: false,
            },
            sent,
        )
    }
}
impl AsyncRead for Socket {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        out: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        if self.input.is_empty() && self.pending {
            return Poll::Pending;
        }
        let n = out.len().min(self.fragment).min(self.input.len());
        for b in &mut out[..n] {
            *b = self.input.pop_front().unwrap();
        }
        Poll::Ready(Ok(n))
    }
}
impl AsyncWrite for Socket {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let n = data.len().min(self.fragment);
        self.sent.0.lock().unwrap().extend(&data[..n]);
        Poll::Ready(Ok(n))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
fn packet(kind: u32, body: &[u8]) -> Vec<u8> {
    let mut p = ((8 + body.len()) as u32).to_le_bytes().to_vec();
    p.extend(kind.to_le_bytes());
    p.extend(body);
    p
}
fn ack() -> Vec<u8> {
    let mut b = 42u32.to_le_bytes().to_vec();
    b.extend([9; 16]);
    for unit in "Camera 🌎".encode_utf16().chain([0]) {
        b.extend(unit.to_le_bytes());
    }
    b.extend(VERSION.to_le_bytes());
    packet(2, &b)
}
fn control(kind: u32, code: u16, tid: u32, params: &[u32]) -> Vec<u8> {
    let mut b = code.to_le_bytes().to_vec();
    b.extend(tid.to_le_bytes());
    for p in params {
        b.extend(p.to_le_bytes());
    }
    packet(kind, &b)
}
fn data_start(tid: u32, len: u64) -> Vec<u8> {
    let mut b = tid.to_le_bytes().to_vec();
    b.extend(len.to_le_bytes());
    packet(9, &b)
}
fn data(kind: u32, tid: u32, bytes: &[u8]) -> Vec<u8> {
    let mut b = tid.to_le_bytes().to_vec();
    b.extend(bytes);
    packet(kind, &b)
}
fn initiator() -> Initiator {
    Initiator {
        guid: [1; 16],
        name: "Host".into(),
    }
}
fn sent_packets(sent: &Sent) -> Vec<(u32, Vec<u8>)> {
    let bytes = sent.0.lock().unwrap();
    let mut rest = bytes.as_slice();
    let mut out = vec![];
    while !rest.is_empty() {
        let length = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        out.push((
            u32::from_le_bytes(rest[4..8].try_into().unwrap()),
            rest[8..length].to_vec(),
        ));
        rest = &rest[length..];
    }
    out
}
async fn connected(
    command: Vec<u8>,
    event: Vec<u8>,
    limits: Limits,
) -> (CommandChannel<Socket>, EventChannel<Socket>, Sent, Sent) {
    let (c, cs) = Socket::new([ack(), command].concat());
    let (e, es) = Socket::new([packet(4, &[]), event].concat());
    let (c, e, _) = initialize(c, e, &initiator(), limits).await.unwrap();
    (c, e, cs, es)
}
#[test]
fn handshakes_bind_event_socket_and_preserve_unicode() {
    block_on(async {
        let (c, cs) = Socket::new(ack());
        let (e, es) = Socket::new(packet(4, &[]));
        let (_, _, peer) = initialize(c, e, &initiator(), Limits::default())
            .await
            .unwrap();
        assert_eq!(peer.connection_number, 42);
        assert_eq!(peer.name, "Camera 🌎");
        let command = sent_packets(&cs);
        assert_eq!(command[0].0, 1);
        assert_eq!(&command[0].1[..16], &[1; 16]);
        assert_eq!(
            &command[0].1[16..],
            &[72, 0, 111, 0, 115, 0, 116, 0, 0, 0, 0, 0, 1, 0]
        );
        assert_eq!(sent_packets(&es), vec![(3, 42u32.to_le_bytes().to_vec())]);
    });
}
#[test]
fn session_open_and_close_use_operation_packets() {
    block_on(async {
        let (c, _, sent, _) = connected(
            [control(7, 0x2001, 0, &[]), control(7, 0x2001, 1, &[])].concat(),
            vec![],
            Limits::default(),
        )
        .await;
        let session = Session::open(c).await.unwrap();
        session.close().await.unwrap();
        let p = sent_packets(&sent);
        assert_eq!(p.len(), 3);
        assert_eq!(p[1].0, 6);
        assert_eq!(&p[1].1[..4], &1u32.to_le_bytes());
        assert_eq!(&p[1].1[4..6], &0x1002u16.to_le_bytes());
        assert_eq!(&p[1].1[10..], &1u32.to_le_bytes());
        assert_eq!(&p[2].1[4..6], &0x1003u16.to_le_bytes());
    });
}
#[test]
fn inbound_data_assembles_and_validates_end_before_response() {
    block_on(async {
        let replies = [
            data_start(7, 5),
            data(10, 7, &[1, 2]),
            packet(13, &[]),
            data(12, 7, &[3, 4, 5]),
            control(7, 0x2001, 7, &[5]),
        ]
        .concat();
        let (c, _, sent, _) = connected(replies, vec![], Limits::default()).await;
        let mut s = Session::attached(c, 7);
        let reply = s.call(0x1009, &[9], None).await.unwrap();
        assert_eq!(reply.data, [1, 2, 3, 4, 5]);
        assert_eq!(reply.params, [5]);
        assert!(sent_packets(&sent).contains(&(14, vec![])));
    });
}
#[test]
fn outbound_data_selects_phase_two_and_splits_at_limit() {
    block_on(async {
        let limits = Limits {
            packet_bytes: 64,
            ..Limits::default()
        };
        let (c, _, sent, _) = connected(control(7, 0x2001, 3, &[]), vec![], limits).await;
        let mut s = Session::attached(c, 3);
        s.call(0x100d, &[], Some(&[7; 80])).await.unwrap();
        let packets = sent_packets(&sent);
        assert_eq!(
            packets.iter().map(|p| p.0).collect::<Vec<_>>(),
            [1, 6, 9, 10, 12]
        );
        assert_eq!(&packets[1].1[..4], &2u32.to_le_bytes());
        assert_eq!(&packets[2].1[4..], &80u64.to_le_bytes());
        assert_eq!(packets[3].1.len(), 56);
        assert_eq!(packets[4].1.len(), 32);
    });
}
#[test]
fn empty_upload_still_sends_terminal_packet() {
    block_on(async {
        let (c, _, sent, _) =
            connected(control(7, 0x2001, 1, &[]), vec![], Limits::default()).await;
        Session::attached(c, 1)
            .call(0x100d, &[], Some(&[]))
            .await
            .unwrap();
        let p = sent_packets(&sent);
        assert_eq!(p.iter().map(|p| p.0).collect::<Vec<_>>(), [1, 6, 9, 12]);
        assert_eq!(p[3].1, 1u32.to_le_bytes());
    });
}
#[test]
fn independent_event_socket_services_ping() {
    block_on(async {
        let event = [packet(13, &[]), control(8, 0x4002, 99, &[0x12345678])].concat();
        let (_, mut e, _, sent) = connected(vec![], event, Limits::default()).await;
        let event = e.next_event().await.unwrap();
        assert_eq!(event.code, 0x4002);
        assert_eq!(event.transaction, 99);
        assert_eq!(event.params, [0x12345678]);
        assert_eq!(
            sent_packets(&sent),
            vec![(3, 42u32.to_le_bytes().to_vec()), (14, vec![])]
        );
    });
}
#[test]
fn idle_probe_handles_crossed_ping() {
    block_on(async {
        let (mut c, _, sent, _) = connected(
            [packet(13, &[]), packet(14, &[])].concat(),
            vec![],
            Limits::default(),
        )
        .await;
        c.ping().await.unwrap();
        assert_eq!(
            sent_packets(&sent).iter().map(|p| p.0).collect::<Vec<_>>(),
            [1, 13, 14]
        );
    });
}
#[test]
fn initialization_refusal_preserves_reason() {
    block_on(async {
        let (c, _) = Socket::new(packet(5, &3u32.to_le_bytes()));
        let (e, sent) = Socket::new(vec![]);
        let error = initialize(c, e, &initiator(), Limits::default())
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("0x00000003"));
        assert!(sent_packets(&sent).is_empty());
    });
}
#[test]
fn malformed_ack_names_and_versions_are_rejected() {
    block_on(async {
        let mut body = 42u32.to_le_bytes().to_vec();
        body.extend([0; 16]);
        body.extend([0, 0]);
        body.extend(VERSION.to_le_bytes());
        for bytes in [
            body[..20].to_vec(),
            {
                let mut b = body.clone();
                b[20] = 65;
                b
            },
            {
                let mut b = body.clone();
                let len = b.len();
                b[len - 1] = 2;
                b
            },
            {
                let mut b = body.clone();
                b.insert(20, 1);
                b
            },
        ] {
            let (c, _) = Socket::new(packet(2, &bytes));
            let (e, _) = Socket::new(packet(4, &[]));
            assert!(
                initialize(c, e, &initiator(), Limits::default())
                    .await
                    .is_err()
            );
        }
    });
}
#[test]
fn length_attacks_fail_before_body_allocation() {
    block_on(async {
        for h in [
            [7u32.to_le_bytes(), 2u32.to_le_bytes()].concat(),
            [u32::MAX.to_le_bytes(), 2u32.to_le_bytes()].concat(),
        ] {
            let (c, _) = Socket::new(h);
            let (e, _) = Socket::new(vec![]);
            assert!(
                initialize(c, e, &initiator(), Limits::default())
                    .await
                    .is_err()
            );
        }
    });
}
#[test]
fn invalid_data_sequences_poison_channel() {
    block_on(async {
        for replies in [
            [data_start(1, 3), data(12, 1, &[1, 2])].concat(),
            [data_start(1, 2), data(12, 1, &[1, 2, 3])].concat(),
            [data_start(1, 3), data(12, 2, &[1, 2, 3])].concat(),
            [data_start(1, 3), data(10, 1, &[]), data(12, 1, &[1, 2, 3])].concat(),
            [data_start(1, 3), control(7, 0x2001, 1, &[])].concat(),
            data_start(1, u64::MAX),
            control(7, 0x2001, 9, &[]),
            packet(11, &1u32.to_le_bytes()),
        ] {
            let (mut c, _, _, _) = connected(replies, vec![], Limits::default()).await;
            c.send(Container {
                kind: ContainerKind::Command,
                code: 0x1009,
                transaction: 1,
                payload: &[],
            })
            .await
            .unwrap();
            assert!(c.receive().await.is_err());
            assert!(c.is_poisoned());
            assert!(c.receive().await.is_err());
        }
    });
}
#[test]
fn response_error_finishes_transaction_without_poison() {
    block_on(async {
        let (c, _, _, _) = connected(
            [control(7, 0x2009, 1, &[]), control(7, 0x2001, 2, &[])].concat(),
            vec![],
            Limits::default(),
        )
        .await;
        let mut s = Session::attached(c, 1);
        assert!(s.call(0x1009, &[1], None).await.is_err());
        assert!(s.call(0x1003, &[], None).await.is_ok());
        assert!(!s.into_inner().is_poisoned());
    });
}
#[test]
fn canceled_read_cannot_resume_half_packet() {
    block_on(async {
        let (c, _) = Socket::new(ack());
        let (e, _) = Socket::new(packet(4, &[]));
        let (mut channel, _, _) = initialize(c, e, &initiator(), Limits::default())
            .await
            .unwrap();
        // Use a socket that stalls after its handshake, without a runtime or timeout.
        let (mut pending, _) = Socket::new(ack());
        pending.pending = true;
        let (event, _) = Socket::new(packet(4, &[]));
        let (mut channel2, _, _) = initialize(pending, event, &initiator(), Limits::default())
            .await
            .unwrap();
        channel2
            .send(Container {
                kind: ContainerKind::Command,
                code: 0x1001,
                transaction: 1,
                payload: &[],
            })
            .await
            .unwrap();
        assert!(poll_once(channel2.receive()).await.is_none());
        assert!(channel2.is_poisoned());
        assert!(channel2.receive().await.is_err());
        // A clean idle channel is unaffected by another channel's canceled work.
        assert!(!channel.is_poisoned());
        assert!(
            channel
                .send(Container {
                    kind: ContainerKind::Data,
                    code: 1,
                    transaction: 1,
                    payload: &[]
                })
                .await
                .is_err()
        );
    });
}
#[test]
fn keepalive_flood_is_bounded() {
    block_on(async {
        let limits = Limits {
            packets: 2,
            ..Limits::default()
        };
        let (mut c, _, _, _) = connected(
            [packet(13, &[]), packet(13, &[]), packet(14, &[])].concat(),
            vec![],
            limits,
        )
        .await;
        assert!(c.ping().await.is_err());
        assert!(c.is_poisoned());
    });
}

#[test]
fn event_handshake_and_control_lengths_are_strict() {
    block_on(async {
        for reply in [
            packet(4, &[1]),
            packet(2, &[]),
            packet(5, &2u32.to_le_bytes()),
        ] {
            let (c, _) = Socket::new(ack());
            let (e, _) = Socket::new(reply);
            assert!(
                initialize(c, e, &initiator(), Limits::default())
                    .await
                    .is_err()
            );
        }
        let (_, mut e, _, _) = connected(
            vec![],
            control(8, 0x4002, 1, &[1, 2, 3, 4]),
            Limits::default(),
        )
        .await;
        assert!(e.next_event().await.is_err());
        assert!(e.is_poisoned());
    });
}
#[test]
fn missing_terminal_packet_and_duplicate_data_are_not_success() {
    block_on(async {
        let replies = [
            data_start(1, 1),
            data(10, 1, &[1]),
            control(7, 0x2001, 1, &[]),
        ]
        .concat();
        let (c, _, _, _) = connected(replies, vec![], Limits::default()).await;
        assert!(
            Session::attached(c, 1)
                .call(0x1009, &[9], None)
                .await
                .is_err()
        );
        let replies = [
            data_start(1, 0),
            data(12, 1, &[]),
            data_start(1, 0),
            data(12, 1, &[]),
        ]
        .concat();
        let (c, _, _, _) = connected(replies, vec![], Limits::default()).await;
        assert!(
            Session::attached(c, 1)
                .call(0x1009, &[9], None)
                .await
                .is_err()
        );
    });
}
#[test]
fn explicit_limits_and_invalid_names_refuse_before_writes() {
    block_on(async {
        for name in ["too long".to_string(), "a\0b".to_string()] {
            let (c, sent) = Socket::new(vec![]);
            let (e, _) = Socket::new(vec![]);
            let limits = Limits {
                name_units: 3,
                ..Limits::default()
            };
            assert!(
                initialize(
                    c,
                    e,
                    &Initiator {
                        guid: [0; 16],
                        name
                    },
                    limits
                )
                .await
                .is_err()
            );
            assert!(sent_packets(&sent).is_empty());
        }
        let (c, sent) = Socket::new(vec![]);
        let (e, _) = Socket::new(vec![]);
        assert!(
            initialize(
                c,
                e,
                &initiator(),
                Limits {
                    packets: 0,
                    ..Limits::default()
                }
            )
            .await
            .is_err()
        );
        assert!(sent_packets(&sent).is_empty());
    });
}

#[derive(Default)]
struct Sink {
    lengths: Vec<usize>,
    writes: Vec<Vec<u8>>,
    refuse: bool,
}
impl fujimod_ptp::ChunkSink for Sink {
    fn begin(&mut self, header: Container<usize>) -> fujimod_ptp::Result<()> {
        assert_eq!(header.kind, ContainerKind::Data);
        assert_eq!(header.code, fujimod_ptp::GET_OBJECT);
        self.lengths.push(header.payload);
        Ok(())
    }
    fn write(&mut self, bytes: &[u8]) -> fujimod_ptp::Result<()> {
        if self.refuse {
            return Err(fujimod_ptp::Error::Transport("disk full".into()));
        }
        self.writes.push(bytes.to_vec());
        Ok(())
    }
}

#[test]
fn streaming_retains_packet_boundaries_and_accepts_empty_terminal_data() {
    block_on(async {
        let incoming = [
            data_start(7, 83),
            data(10, 7, &[1; 52]),
            packet(13, &[]),
            data(12, 7, &[2; 31]),
            control(7, 0x2001, 7, &[83]),
            data_start(8, 0),
            data(12, 8, &[]),
            control(7, 0x2001, 8, &[]),
            control(7, 0x2002, 9, &[]),
            control(7, 0x2001, 10, &[11]),
        ]
        .concat();
        let (c, _, sent, _) = connected(
            incoming,
            vec![],
            Limits {
                packet_bytes: 64,
                ..Limits::default()
            },
        )
        .await;
        let mut s = Session::attached(c, 7);
        let mut sink = Sink::default();
        let response = s.download_to(0x1009, &[3], &mut sink).await.unwrap();
        assert_eq!(response, [83]);
        s.download_to(0x1009, &[4], &mut sink).await.unwrap();
        assert!(matches!(
            s.download_to(0x1009, &[5], &mut sink).await,
            Err(fujimod_ptp::Error::Response { code: 0x2002, .. })
        ));
        assert_eq!(s.call(0x1004, &[], None).await.unwrap().params, [11]);
        assert_eq!(sink.lengths, [83, 0]);
        assert_eq!(sink.writes, [vec![1; 52], vec![2; 31]]);
        assert!(sent_packets(&sent).contains(&(14, vec![])));
    })
}

#[test]
fn streaming_rejects_bad_lengths_before_payload_and_poisoned_streams_do_not_resume() {
    block_on(async {
        for (input, refuse, expected_headers) in [
            (data_start(1, 101), false, 0),
            (data_start(1, u64::MAX), false, 0),
            ([data_start(1, 3), data(12, 1, &[1, 2])].concat(), false, 1),
            (
                [data_start(1, 3), data(12, 1, &[1, 2, 3, 4])].concat(),
                false,
                1,
            ),
            (
                [data_start(1, 3), data(12, 2, &[1, 2, 3])].concat(),
                false,
                1,
            ),
            (
                [data_start(1, 3), data(12, 1, &[1, 2, 3])].concat(),
                true,
                1,
            ),
        ] {
            let (c, _, _, _) = connected(
                input,
                vec![],
                Limits {
                    data_bytes: 100,
                    ..Limits::default()
                },
            )
            .await;
            let mut s = Session::attached(c, 1);
            let mut sink = Sink {
                refuse,
                ..Default::default()
            };
            assert!(s.download_to(0x1009, &[1], &mut sink).await.is_err());
            assert_eq!(sink.lengths.len(), expected_headers);
            assert!(sink.writes.is_empty());
            assert!(s.call(0x1004, &[], None).await.is_err());
            assert!(s.into_inner().is_poisoned());
        }
    });
}

#[test]
fn streaming_upload_consumes_only_declared_bytes_and_rejects_short_input() {
    block_on(async {
        for n in [0, 52, 53, 104] {
            let (c, _, sent, _) = connected(
                control(7, 0x2001, 1, &[]),
                vec![],
                Limits {
                    packet_bytes: 64,
                    ..Limits::default()
                },
            )
            .await;
            let mut s = Session::attached(c, 1);
            let input = vec![7; n + 1];
            let mut source = &input[..];
            s.upload_from(0x100d, &[], n as u32, &mut source)
                .await
                .unwrap();
            assert_eq!(source, &[7]);
            let packets = sent_packets(&sent);
            assert_eq!(&packets[2].1[4..], &(n as u64).to_le_bytes());
            assert_eq!(packets.last().unwrap().0, 12);
            let payloads = &packets[3..];
            assert_eq!(payloads.len(), n.div_ceil(52).max(1));
            let mut length = 0;
            for (kind, body) in payloads {
                assert!(matches!(*kind, 10 | 12));
                assert_eq!(&body[..4], &1u32.to_le_bytes());
                assert!(body.len() <= 56);
                assert!(body[4..].iter().all(|v| *v == 7));
                length += body.len() - 4;
            }
            assert_eq!(length, n);
        }
        let (c, _, sent, _) = connected(vec![], vec![], Limits::default()).await;
        let mut s = Session::attached(c, 1);
        assert!(
            s.upload_from(0x100d, &[], 4, &mut &[1u8, 2][..])
                .await
                .is_err()
        );
        assert!(s.into_inner().is_poisoned());
        assert_eq!(sent_packets(&sent).last().unwrap().0, 9);
    });
}
