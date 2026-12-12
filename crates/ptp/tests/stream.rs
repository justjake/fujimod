use fujimod_ptp::{END, Error, Session, StreamTransport, Transport};
use futures_lite::{
    future::block_on,
    io::{AsyncRead, AsyncWrite, Cursor},
};
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};

#[derive(Default)]
struct MemoryStream {
    replies: Cursor<Vec<u8>>,
    sent: Cursor<Vec<u8>>,
}

impl AsyncRead for MemoryStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let count = bytes.len().min(3);
        Pin::new(&mut self.replies).poll_read(cx, &mut bytes[..count])
    }
}

impl AsyncWrite for MemoryStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.sent).poll_write(cx, &bytes[..bytes.len().min(5)])
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[test]
fn session_exchanges_containers_over_a_fragmented_stream() {
    block_on(async {
        let replies = Cursor::new(vec![
            12, 0, 0, 0, 3, 0, 1, 0x20, 0, 0, 0, 0, // OpenSession response
            15, 0, 0, 0, 2, 0, 9, 0x10, 1, 0, 0, 0, 6, 7, 8, // GetObject data
            16, 0, 0, 0, 3, 0, 1, 0x20, 1, 0, 0, 0, 3, 2, 1, 0, // GetObject response
            12, 0, 0, 0, 3, 0, 1, 0x20, 2, 0, 0, 0, // SetDevicePropValue response
            12, 0, 0, 0, 3, 0, 1, 0x20, 3, 0, 0, 0, // CloseSession response
        ]);
        let transport = StreamTransport::new(MemoryStream {
            replies,
            ..Default::default()
        });
        let mut session = Session::open(transport).await.unwrap();
        let reply = session
            .call(fujimod_ptp::GET_OBJECT, &[42], None)
            .await
            .unwrap();
        assert_eq!(reply.data, [6, 7, 8]);
        assert_eq!(reply.params, [0x0001_0203]);
        let reply = session
            .call(
                fujimod_ptp::SET_DEVICE_PROP_VALUE,
                &[0x5010],
                Some(&[17, 18]),
            )
            .await
            .unwrap();
        assert!(reply.data.is_empty());
        assert!(reply.params.is_empty());

        let stream = session.close().await.unwrap().into_inner();
        assert_eq!(
            stream.sent.into_inner(),
            [
                16, 0, 0, 0, 1, 0, 2, 0x10, 0, 0, 0, 0, 1, 0, 0, 0, // OpenSession
                16, 0, 0, 0, 1, 0, 9, 0x10, 1, 0, 0, 0, 42, 0, 0, 0, // GetObject
                16, 0, 0, 0, 1, 0, 0x16, 0x10, 2, 0, 0, 0, 0x10, 0x50, 0,
                0, // SetDevicePropValue
                14, 0, 0, 0, 2, 0, 0x16, 0x10, 2, 0, 0, 0, 17, 18, // SetDevicePropValue data
                12, 0, 0, 0, 1, 0, 3, 0x10, 3, 0, 0, 0, // CloseSession
            ],
        );
    });
}

#[test]
fn rejects_invalid_length_and_truncated_payload() {
    block_on(async {
        for header in [
            [11, 0, 0, 0, 2, 0, 9, 0x10, 0, 0, 0, 0],
            [255, 255, 255, 255, 2, 0, 9, 0x10, 0, 0, 0, 0],
        ] {
            let mut transport = StreamTransport::new(Cursor::new(header.to_vec()));
            assert!(matches!(transport.receive().await, Err(Error::Protocol(_))));
        }
    });
}

#[test]
fn either_side_ends_the_session_with_the_end_marker() {
    block_on(async {
        let mut replies = vec![12, 0, 0, 0, 3, 0, 1, 0x20, 0, 0, 0, 0]; // OpenSession response
        replies.extend(END);
        let transport = StreamTransport::new(MemoryStream {
            replies: Cursor::new(replies),
            ..Default::default()
        });
        let mut session = Session::open(transport).await.unwrap();
        let ended = session.call(fujimod_ptp::GET_OBJECT, &[1], None).await;
        assert!(matches!(ended, Err(Error::Ended)));

        let transport = StreamTransport::new(MemoryStream::default());
        let stream = transport.end().await.unwrap();
        assert_eq!(stream.sent.into_inner(), END);
    });
}

#[test]
fn buffered_limit_rejects_before_reading_payload_and_leaves_streaming_independent() {
    block_on(async {
        let data = [15, 0, 0, 0, 2, 0, 9, 0x10, 1, 0, 0, 0, 6, 7, 8];
        let reply = [12, 0, 0, 0, 3, 0, 1, 0x20, 1, 0, 0, 0];
        let memory = || MemoryStream {
            replies: Cursor::new([&data[..], &reply[..]].concat()),
            ..Default::default()
        };
        let transport = || StreamTransport::new(memory()).with_max_buffered_payload(2);
        let mut session = Session::attached(transport(), 1);
        assert!(matches!(session.object(1).await, Err(Error::Protocol(_))));
        assert!(session.object(1).await.is_err());
        assert_eq!(session.into_inner().into_inner().replies.position(), 12);

        let mut session = Session::attached(transport(), 1);
        assert_eq!(
            session
                .download_bounded(fujimod_ptp::GET_OBJECT, &[1], 3)
                .await
                .unwrap()
                .data,
            [6, 7, 8]
        );
        let mut session = Session::attached(
            StreamTransport::new(memory()).with_max_buffered_payload(3),
            1,
        );
        assert_eq!(session.object(1).await.unwrap(), [6, 7, 8]);
    })
}
