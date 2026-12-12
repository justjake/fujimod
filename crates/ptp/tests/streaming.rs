use fujimod_ptp::*;
use futures_lite::io::{AsyncRead, AsyncWrite, Cursor};
use std::{
    collections::VecDeque,
    pin::Pin,
    task::{Context, Poll},
};
fn encoded(kind: ContainerKind, code: u16, transaction: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = ((payload.len() + 12) as u32).to_le_bytes().to_vec();
    b.extend((kind as u16).to_le_bytes());
    b.extend(code.to_le_bytes());
    b.extend(transaction.to_le_bytes());
    b.extend(payload);
    b
}
struct Fragmented {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
}
impl AsyncRead for Fragmented {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        b: &mut [u8],
    ) -> Poll<std::io::Result<usize>> {
        let n = b.len().min(3);
        Pin::new(&mut self.input).poll_read(cx, &mut b[..n])
    }
}
impl AsyncWrite for Fragmented {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        b: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let n = b.len().min(5);
        self.output.extend(&b[..n]);
        Poll::Ready(Ok(n))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
#[derive(Default)]
struct Sink {
    bytes: Vec<u8>,
    maximum: usize,
    cancel: bool,
}
impl ChunkSink for Sink {
    fn begin(&mut self, h: Container<usize>) -> Result<()> {
        if self.cancel {
            return Err(Error::Protocol("canceled".into()));
        }
        assert_eq!(h.payload, self.maximum);
        Ok(())
    }
    fn write(&mut self, b: &[u8]) -> Result<()> {
        assert!(b.len() <= 1024 * 1024);
        self.bytes.extend(b);
        Ok(())
    }
}
struct Pipe {
    reads: VecDeque<Vec<u8>>,
    writes: Vec<Vec<u8>>,
    packet: usize,
}
impl UsbPipe for Pipe {
    async fn write(&mut self, b: &[u8]) -> std::result::Result<(), String> {
        self.writes.push(b.to_vec());
        Ok(())
    }
    async fn read(&mut self, n: usize) -> std::result::Result<Vec<u8>, String> {
        let b = self.reads.pop_front().ok_or("no reads")?;
        assert!(b.len() <= n);
        Ok(b)
    }
    fn packet_size(&self) -> usize {
        self.packet
    }
}
#[test]
fn fragmented_stream_download_upload() {
    futures_lite::future::block_on(async {
        let payload = vec![42; 150_000];
        let mut input = encoded(ContainerKind::Event, 0x4002, 99, &4_u32.to_le_bytes());
        input.extend(encoded(ContainerKind::Data, 0, 1, &payload));
        input.extend(encoded(ContainerKind::Response, RESPONSE_OK, 1, &[]));
        let mut session = Session::attached(
            StreamTransport::new(Fragmented {
                input: Cursor::new(input),
                output: vec![],
            }),
            1,
        );
        let mut sink = Sink {
            maximum: payload.len(),
            ..Default::default()
        };
        session
            .download_to(GET_OBJECT, &[4], &mut sink)
            .await
            .unwrap();
        assert_eq!(sink.bytes, payload);
        let event = session.take_event().unwrap();
        assert_eq!(
            (event.code, event.transaction, event.params),
            (0x4002, 99, vec![4])
        );
        let input = encoded(ContainerKind::Response, RESPONSE_OK, 1, &[]);
        let mut session = Session::attached(
            StreamTransport::new(Fragmented {
                input: Cursor::new(input),
                output: vec![],
            }),
            1,
        );
        session
            .upload_from(
                SEND_OBJECT,
                &[],
                payload.len() as u32,
                &mut Cursor::new(&payload),
            )
            .await
            .unwrap();
        let bytes = session.into_inner().into_inner().output;
        assert!(bytes.ends_with(&encoded(ContainerKind::Data, SEND_OBJECT, 1, &payload)));
    });
}
#[test]
fn usb_exact_packet_upload_sends_zlp() {
    futures_lite::future::block_on(async {
        let pipe = Pipe {
            reads: VecDeque::new(),
            writes: vec![],
            packet: 512,
        };
        let mut transport = UsbTransport::new(pipe);
        transport
            .send_from(
                ContainerKind::Data,
                SEND_OBJECT,
                1,
                500,
                &mut Cursor::new(vec![1; 500]),
            )
            .await
            .unwrap();
        let pipe = transport.into_inner();
        assert_eq!(
            pipe.writes.iter().map(Vec::len).collect::<Vec<_>>(),
            [512, 0]
        );
    });
}
#[test]
fn usb_full_request_download_consumes_zlp() {
    futures_lite::future::block_on(async {
        let payload = vec![7; 1024 * 1024 - 12];
        let data = encoded(ContainerKind::Data, GET_OBJECT, 1, &payload);
        let pipe = Pipe {
            reads: VecDeque::from([
                data,
                vec![],
                encoded(ContainerKind::Response, RESPONSE_OK, 1, &[]),
            ]),
            writes: vec![],
            packet: 512,
        };
        let mut session = Session::attached(UsbTransport::new(pipe), 1);
        let mut sink = Sink {
            maximum: payload.len(),
            ..Default::default()
        };
        session
            .download_to(GET_OBJECT, &[4], &mut sink)
            .await
            .unwrap();
        assert_eq!(sink.bytes, payload);
        assert!(session.into_inner().into_inner().reads.is_empty());
    });
}
#[test]
fn cancellation_and_wrong_transaction_poison_session() {
    futures_lite::future::block_on(async {
        for (transaction, cancel) in [(1, true), (2, false)] {
            let input = encoded(ContainerKind::Data, GET_OBJECT, transaction, b"abc");
            let mut session = Session::attached(
                StreamTransport::new(Fragmented {
                    input: Cursor::new(input),
                    output: vec![],
                }),
                1,
            );
            let mut sink = Sink {
                maximum: 3,
                cancel,
                ..Default::default()
            };
            assert!(
                session
                    .download_to(GET_OBJECT, &[4], &mut sink)
                    .await
                    .is_err()
            );
            assert!(session.call(GET_DEVICE_INFO, &[], None).await.is_err());
            assert!(sink.bytes.is_empty());
        }
    });
}
#[test]
fn short_source_and_invalid_usb_packet_fail() {
    futures_lite::future::block_on(async {
        let mut session = Session::attached(
            StreamTransport::new(Fragmented {
                input: Cursor::new(vec![]),
                output: vec![],
            }),
            1,
        );
        assert!(
            session
                .upload_from(SEND_OBJECT, &[], 5, &mut Cursor::new(b"abc"))
                .await
                .is_err()
        );
        assert!(session.call(GET_DEVICE_INFO, &[], None).await.is_err());
        let mut usb = UsbTransport::new(Pipe {
            reads: VecDeque::new(),
            writes: vec![],
            packet: 0,
        });
        assert!(
            usb.send_from(ContainerKind::Data, SEND_OBJECT, 1, 0, &mut Cursor::new([]))
                .await
                .is_err()
        );
    });
}

#[test]
fn rejects_wrong_operation_missing_data_and_oversized_control() {
    futures_lite::future::block_on(async {
        for input in [
            encoded(ContainerKind::Data, GET_THUMB, 1, b"abc"),
            encoded(ContainerKind::Response, RESPONSE_OK, 1, &[]),
            encoded(ContainerKind::Response, RESPONSE_OK, 1, &[0; 24]),
        ] {
            let mut session = Session::attached(
                StreamTransport::new(Fragmented {
                    input: Cursor::new(input),
                    output: vec![],
                }),
                1,
            );
            let mut sink = Sink {
                maximum: 3,
                ..Default::default()
            };
            assert!(
                session
                    .download_to(GET_OBJECT, &[4], &mut sink)
                    .await
                    .is_err()
            );
            assert!(sink.bytes.is_empty());
        }
    });
}
#[test]
fn usb_missing_terminating_zlp_fails() {
    futures_lite::future::block_on(async {
        let payload = vec![1; 1024 * 1024 - 12];
        let pipe = Pipe {
            reads: VecDeque::from([
                encoded(ContainerKind::Data, GET_OBJECT, 1, &payload),
                encoded(ContainerKind::Response, RESPONSE_OK, 1, &[]),
            ]),
            writes: vec![],
            packet: 512,
        };
        let mut session = Session::attached(UsbTransport::new(pipe), 1);
        let mut sink = Sink {
            maximum: payload.len(),
            ..Default::default()
        };
        assert!(
            session
                .download_to(GET_OBJECT, &[4], &mut sink)
                .await
                .is_err()
        );
        assert!(session.call(GET_DEVICE_INFO, &[], None).await.is_err());
    });
}

#[test]
fn bounded_download_collects_payload_response_parameters_and_events() {
    futures_lite::future::block_on(async {
        for payload in [vec![], vec![7; 19]] {
            let mut input = encoded(ContainerKind::Event, 0x4002, 99, &42u32.to_le_bytes());
            input.extend(encoded(
                ContainerKind::Data,
                GET_PARTIAL_OBJECT,
                1,
                &payload,
            ));
            input.extend(encoded(
                ContainerKind::Response,
                RESPONSE_OK,
                1,
                &(payload.len() as u32).to_le_bytes(),
            ));
            let mut s = Session::attached(
                StreamTransport::new(Fragmented {
                    input: Cursor::new(input),
                    output: vec![],
                }),
                1,
            );
            let reply = s
                .download_bounded(GET_PARTIAL_OBJECT, &[42, 0, 19], payload.len())
                .await
                .unwrap();
            assert_eq!(reply.data, payload);
            assert_eq!(reply.params, [payload.len() as u32]);
            assert_eq!(s.take_event().unwrap().params, [42]);
            let io = s.into_inner().into_inner();
            assert_eq!(
                io.output,
                encoded(
                    ContainerKind::Command,
                    GET_PARTIAL_OBJECT,
                    1,
                    &[42u32.to_le_bytes(), 0u32.to_le_bytes(), 19u32.to_le_bytes()].concat()
                )
            );
        }
    });
}

#[test]
fn bounded_download_rejects_oversize_before_payload_and_cannot_resume() {
    futures_lite::future::block_on(async {
        let input = encoded(ContainerKind::Data, GET_OBJECT, 1, b"oversized");
        let mut s = Session::attached(
            StreamTransport::new(Fragmented {
                input: Cursor::new(input),
                output: vec![],
            }),
            1,
        );
        assert!(s.download_bounded(GET_OBJECT, &[42], 2).await.is_err());
        assert!(s.download_bounded(GET_OBJECT, &[42], 20).await.is_err());
        let io = s.into_inner().into_inner();
        assert_eq!(io.input.position(), 12, "payload must remain unread");
        assert_eq!(
            io.output,
            encoded(ContainerKind::Command, GET_OBJECT, 1, &42u32.to_le_bytes())
        );
    });
}
